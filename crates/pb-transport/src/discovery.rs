//! Finding paired devices again after a network change (new Wi-Fi, new IP).
//!
//! Relay and public discovery are off by design, so a device only knows the
//! addresses its peers had at pairing time. When those go stale, a node sends
//! a small UDP probe on the local network (broadcast per interface plus every
//! last known address) and the paired peer answers directly.
//!
//! Safety of what is learned: a probe or answer only adds an in-memory
//! *candidate* address. It is saved to the peer store only after an
//! authenticated QUIC connection to the peer's key succeeded through it, so a
//! forged or replayed probe can neither replace good addresses nor cause disk
//! writes; at worst it costs one failed dial.
//!
//! Privacy: a probe carries no name and no key, only
//! `tag = SHA-256("pb-discovery/1" || sender id || 30-minute window)[..16]`.
//! Only a device holding the sender's public key can recognise it; the tag
//! changes every 30 minutes. Probes are sent on demand (start, network change,
//! failed dial), never periodically.
//!
//! Packet (23 bytes): `"PBD1" | kind u8 (1 probe, 2 answer) | quic port u16 LE | tag [16]`.

use std::{
    collections::HashMap,
    io::ErrorKind,
    net::{IpAddr, Ipv4Addr, SocketAddr},
    sync::Arc,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use pb_identity::PeerId;
use sha2::{Digest, Sha256};
use tokio::{net::UdpSocket, task::JoinHandle};

use crate::{
    discovery2::{self, ANSWER2, PROBE2},
    lock, Node,
};

/// UDP port for probes on every device.
pub const DISCOVERY_PORT: u16 = 47199;

const MAGIC: &[u8; 4] = b"PBD1";
const PROBE: u8 = 1;
const ANSWER: u8 = 2;
const LEN: usize = 23;
/// Tag window; neighbours on either side are accepted (clock skew).
const WINDOW_SECS: u64 = 30 * 60;
/// Unverified candidate addresses kept per peer.
const MAX_CANDIDATES: usize = 4;
/// Verified addresses kept per peer in the store.
const MAX_ADDRS: usize = 6;

fn window(offset: i64) -> u64 {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() / WINDOW_SECS)
        .unwrap_or(0);
    now.saturating_add_signed(offset)
}

fn tag(id: &PeerId, window: u64) -> [u8; 16] {
    let mut h = Sha256::new();
    h.update(b"pb-discovery/1");
    h.update(id.as_bytes());
    h.update(window.to_le_bytes());
    let d = h.finalize();
    let mut t = [0u8; 16];
    t.copy_from_slice(&d[..16]);
    t
}

fn packet(kind: u8, port: u16, tag: [u8; 16]) -> [u8; LEN] {
    let mut p = [0u8; LEN];
    p[..4].copy_from_slice(MAGIC);
    p[4] = kind;
    p[5..7].copy_from_slice(&port.to_le_bytes());
    p[7..].copy_from_slice(&tag);
    p
}

fn parse(buf: &[u8]) -> Option<(u8, u16, [u8; 16])> {
    if buf.len() != LEN || &buf[..4] != MAGIC || !matches!(buf[4], PROBE | ANSWER) {
        return None;
    }
    let port = u16::from_le_bytes([buf[5], buf[6]]);
    let mut t = [0u8; 16];
    t.copy_from_slice(&buf[7..]);
    Some((buf[4], port, t))
}

/// The packet parser, for the fuzz targets in `tools/fuzz/`.
#[cfg(feature = "fuzzing")]
pub fn fuzz_parse(buf: &[u8]) -> Option<(u8, u16, [u8; 16])> {
    parse(buf)
}

/// Directed broadcast address (`ip | !mask`) of each usable local IPv4
/// network, using the interface's real prefix length.
pub(crate) fn directed_broadcasts(ifaces: &[(Ipv4Addr, u8)]) -> Vec<Ipv4Addr> {
    let mut out = Vec::new();
    for &(ip, prefix) in ifaces {
        // /31 and /32 have no broadcast; below /8 is not a LAN.
        if !(8..=30).contains(&prefix)
            || ip.is_loopback()
            || ip.is_link_local()
            || ip.is_unspecified()
            || ip.is_multicast()
            || ip.is_broadcast()
        {
            continue;
        }
        let b = Ipv4Addr::from(u32::from(ip) | (u32::MAX >> prefix));
        if !out.contains(&b) {
            out.push(b);
        }
    }
    out
}

/// Whether `ip` lies inside one of the networks in `ifaces`.
fn on_known_network(ip: Ipv4Addr, ifaces: &[(Ipv4Addr, u8)]) -> bool {
    ifaces.iter().any(|&(net, prefix)| {
        let mask = u32::MAX
            .checked_shl(32 - u32::from(prefix.min(32)))
            .unwrap_or(0);
        prefix > 0 && u32::from(ip) & mask == u32::from(net) & mask
    })
}

/// Every address a probe goes to, in send order: the limited broadcast, the
/// directed broadcast of every local interface (real prefix), a `/24` guess
/// for any iroh address on no known interface (all of them when the
/// interface list is unavailable: the previous behaviour), then each last
/// known peer address.
pub(crate) fn probe_targets(
    port: u16,
    interfaces: &[(Ipv4Addr, u8)],
    iroh_addrs: &[String],
    saved_peer_addrs: &[String],
) -> Vec<SocketAddr> {
    let mut targets = vec![SocketAddr::from((Ipv4Addr::BROADCAST, port))];
    let mut push = |t: SocketAddr| {
        if !targets.contains(&t) {
            targets.push(t);
        }
    };
    for b in directed_broadcasts(interfaces) {
        push(SocketAddr::from((b, port)));
    }
    for a in iroh_addrs {
        if let Ok(SocketAddr::V4(v4)) = a.parse::<SocketAddr>() {
            if on_known_network(*v4.ip(), interfaces) {
                continue;
            }
            let o = v4.ip().octets();
            push(SocketAddr::from((
                Ipv4Addr::new(o[0], o[1], o[2], 255),
                port,
            )));
        }
    }
    // Across routers that drop broadcast.
    for a in saved_peer_addrs {
        if let Ok(sa) = a.parse::<SocketAddr>() {
            push(SocketAddr::new(sa.ip(), port));
        }
    }
    targets
}

/// IPv4 address and prefix length of every up, non-loopback interface
/// (VPN adapters included: harmless). Empty when the OS gives no answer.
pub(crate) fn local_ipv4_interfaces() -> Vec<(Ipv4Addr, u8)> {
    netdev::get_interfaces()
        .into_iter()
        .filter(|i| i.is_up() && !i.is_loopback())
        .flat_map(|i| i.ipv4.into_iter().map(|n| (n.addr(), n.prefix_len())))
        .collect()
}

/// Source addresses we never accept as a peer location.
fn usable(addr: &SocketAddr) -> bool {
    let ip = addr.ip();
    addr.port() != 0
        && !ip.is_unspecified()
        && !ip.is_multicast()
        && !matches!(ip, IpAddr::V4(v4) if v4.is_broadcast())
        && (cfg!(test) || !ip.is_loopback())
}

pub(crate) struct Discovery {
    sock: Arc<UdpSocket>,
    port: u16,
    task: JoinHandle<()>,
}

/// Candidate addresses per peer (learned, not yet verified).
pub(crate) type Candidates = std::sync::Mutex<HashMap<PeerId, Vec<SocketAddr>>>;

impl Node {
    /// Bind the probe socket and answer probes from paired peers. Failure to
    /// bind (port in use) only disables rediscovery; [Node::discovery_active] reports it.
    pub(crate) async fn start_discovery(&self, port: u16) -> bool {
        let sock = match UdpSocket::bind(SocketAddr::from((Ipv4Addr::UNSPECIFIED, port))).await {
            Ok(s) => s,
            Err(_) => return false,
        };
        let _ = sock.set_broadcast(true);
        let sock = Arc::new(sock);
        let node = self.clone();
        let rx = sock.clone();
        let task = tokio::spawn(async move {
            let mut buf = [0u8; discovery2::MAX_PACKET2];
            // At most one answer per peer per second (no reflection floods).
            let mut answered: Vec<(PeerId, Instant)> = Vec::new();
            let mut failures = 0u32;
            loop {
                let (n, from) = match rx.recv_from(&mut buf).await {
                    Ok(v) => {
                        failures = 0;
                        v
                    }
                    // Windows reports an earlier send to a closed port (ICMP
                    // unreachable) as an error on the next receive: ignore it.
                    Err(e) if is_per_packet_error(&e) => continue,
                    Err(_) => {
                        failures = failures.saturating_add(1);
                        tokio::time::sleep(recv_error_pause(failures)).await;
                        continue;
                    }
                };
                // Keyed discovery (PBD2): bounds first, then the keys of marked peers, then the replay check.
                if buf[..n].starts_with(discovery2::MAGIC2) {
                    node.handle_v2(&rx, from, &buf[..n], &mut answered).await;
                    continue;
                }
                let Some((kind, quic_port, t)) = parse(&buf[..n]) else {
                    continue;
                };
                let Some(peer) = node.peer_for_tag(&t) else {
                    continue;
                };
                // Once a peer has announced PBD2, its PBD1 probes are not answered and teach nothing.
                if lock(&node.inner.marks).contains(&peer) {
                    continue;
                }
                node.add_candidate(peer, SocketAddr::new(from.ip(), quic_port));
                if kind == PROBE {
                    answered.retain(|(_, at)| at.elapsed() < Duration::from_secs(1));
                    if answered.iter().any(|(p, _)| *p == peer) {
                        continue;
                    }
                    let my_port = node.port();
                    if my_port == 0 {
                        continue;
                    }
                    answered.push((peer, Instant::now()));
                    let reply = packet(ANSWER, my_port, tag(&node.inner.me, window(0)));
                    let _ = rx.send_to(&reply, from).await;
                }
            }
        });
        *lock(&self.inner.discovery) = Some(Discovery { sock, port, task });
        true
    }

    /// Stop answering probes and release the port (called from shutdown).
    pub(crate) fn stop_discovery(&self) {
        if let Some(d) = lock(&self.inner.discovery).take() {
            d.task.abort();
        }
    }

    /// Ask paired peers on this network where they are. Answers become
    /// candidate addresses tried on the next connect.
    pub async fn rediscover(&self) {
        // Away (paused): no probe either; it would read as "back" on the phones.
        if lock(&self.inner.away).is_some() {
            return;
        }
        let Some((sock, port)) = lock(&self.inner.discovery)
            .as_ref()
            .map(|d| (d.sock.clone(), d.port))
        else {
            return;
        };
        let my_port = self.port();
        if my_port == 0 {
            return;
        }
        // One PBD2 probe per marked peer (padded with dummies); PBD1 only while some peer is not marked.
        let paired = lock(&self.inner.store).list().len();
        let keys = self.marked_keys();
        let plan = discovery2::probe_plan(paired, keys.len());
        let mut packets: Vec<Vec<u8>> = Vec::new();
        for i in 0..plan.v2 {
            let nonce = random16();
            self.note_sent_nonce(nonce);
            match keys.get(i) {
                Some((_, k)) => packets.push(discovery2::build_probe(k, my_port, nonce, window(0))),
                None => packets.push(discovery2::build_dummy_probe(my_port, nonce, random16())),
            }
        }
        if plan.v1 {
            packets.push(packet(PROBE, my_port, tag(&self.inner.me, window(0))).to_vec());
        }
        let saved: Vec<String> = lock(&self.inner.store)
            .list()
            .into_iter()
            .flat_map(|p| p.addrs)
            .collect();
        // Interface enumeration is a blocking OS call.
        let ifaces = tokio::task::spawn_blocking(local_ipv4_interfaces)
            .await
            .unwrap_or_default();
        let targets = probe_targets(port, &ifaces, &self.addrs(), &saved);
        for t in targets {
            for pkt in &packets {
                let _ = sock.send_to(pkt, t).await;
            }
        }
    }

    /// Where the PBD2 marks are kept (next to the peer list); loads what is there.
    pub fn set_discovery2_path(&self, path: std::path::PathBuf) {
        *lock(&self.inner.clocks) = discovery2::Clocks::load(path.with_extension("clocks"));
        *lock(&self.inner.marks) = discovery2::Marks::load(path);
    }

    /// A session's `Hello` says whether the peer speaks PBD2: mark it, or drop an old mark.
    pub(crate) fn note_peer_capabilities(&self, peer: PeerId, hello: &pb_protocol::Hello) {
        lock(&self.inner.peer_caps).insert(peer, hello.capabilities.clone());
        if hello.unix_time != 0 {
            let theirs = hello.unix_time / WINDOW_SECS;
            // Both far below i64::MAX after the division.
            let off = theirs as i64 - window(0) as i64;
            lock(&self.inner.clocks).set(peer, (off != 0).then_some(off));
        }
        if hello.supports(pb_protocol::CAP_DISCOVERY2) {
            lock(&self.inner.marks).mark(peer);
        } else if lock(&self.inner.marks).unmark(&peer) {
            lock(&self.inner.dkeys).remove(&peer);
        }
    }

    /// The discovery key shared with `peer`, derived once and kept. `None` when the peer is not paired or its key is
    /// unusable.
    fn discovery_key(&self, peer: &PeerId) -> Option<Arc<pb_identity::DiscoveryKey>> {
        if let Some(k) = lock(&self.inner.dkeys).get(peer) {
            return Some(k.clone());
        }
        lock(&self.inner.store).get(peer)?;
        let key = Arc::new(self.inner.identity.discovery_key(peer).ok()?);
        lock(&self.inner.dkeys).insert(*peer, key.clone());
        Some(key)
    }

    /// The keys of peers that are paired and marked PBD2.
    fn marked_keys(&self) -> Vec<(PeerId, Arc<pb_identity::DiscoveryKey>)> {
        let marked: Vec<PeerId> = lock(&self.inner.marks).peers().to_vec();
        marked
            .into_iter()
            .filter_map(|p| self.discovery_key(&p).map(|k| (p, k)))
            .collect()
    }

    /// One PBD2 packet: authenticated against the marked peers' keys, then checked for replay, and only then used.
    /// A probe is answered (at most once a second per peer) with this device's addresses under the pair's mac; an
    /// answer's addresses, which the mac covers, become candidates. Nothing unauthenticated is acted on.
    async fn handle_v2(
        &self,
        sock: &UdpSocket,
        from: SocketAddr,
        pkt: &[u8],
        answered: &mut Vec<(PeerId, Instant)>,
    ) {
        let Some(p) = discovery2::parse2(pkt) else {
            return;
        };
        // Our own packet come back: the pair's mac verifies, but it says nothing about the peer.
        if lock(&self.inner.sent_nonces).contains(&p.nonce) {
            return;
        }
        let keys = self.marked_keys();
        let ring: Vec<(PeerId, &pb_identity::DiscoveryKey)> =
            keys.iter().map(|(id, k)| (*id, &**k)).collect();
        let Some(peer) = ring
            .iter()
            .find_map(|k| discovery2::authenticate(&[*k], &self.windows_for(&k.0), &p))
        else {
            return;
        };
        if !lock(&self.inner.replay).insert(peer, p.nonce) {
            return;
        }
        // Authenticated with the pair's key and fresh: the peer's node is up right now.
        self.note_presence(|s, now| s.heard(peer, now));
        // Whoever waits for this peer (a link that is down) may try it now.
        let _ = self.inner.contact_tx.send(peer);
        match p.kind {
            PROBE2 => {
                // Away (paused): not answered, so a phone keeps reading this PC as away.
                if lock(&self.inner.away).is_some() {
                    return;
                }
                answered.retain(|(_, at)| at.elapsed() < Duration::from_secs(1));
                if answered.iter().any(|(q, _)| *q == peer) {
                    return;
                }
                let my_port = self.port();
                let Some((_, key)) = keys.iter().find(|(id, _)| *id == peer) else {
                    return;
                };
                if my_port == 0 {
                    return;
                }
                answered.push((peer, Instant::now()));
                let own = random16();
                self.note_sent_nonce(own);
                let addrs: Vec<SocketAddr> = self
                    .addrs()
                    .iter()
                    .filter_map(|a| a.parse::<SocketAddr>().ok())
                    .collect();
                let reply = discovery2::build_answer(key, my_port, p.nonce, own, &addrs, window(0));
                let _ = sock.send_to(&reply, from).await;
            }
            ANSWER2 => {
                for a in p.addrs {
                    self.add_candidate(peer, a);
                }
            }
            _ => {}
        }
    }

    /// The windows accepted from `peer`: this clock's and its neighbours, and the same around the peer's clock when
    /// its last `Hello` showed it in another window.
    fn windows_for(&self, peer: &PeerId) -> Vec<u64> {
        let theirs = lock(&self.inner.clocks).get(peer);
        std::iter::once(0)
            .chain(theirs)
            .flat_map(|o| [-1, 0, 1].map(|d| window(o.saturating_add(d))))
            .collect()
    }

    /// Which marked peer a PBD2 packet is from (the check `handle_v2` makes, without the replay cache).
    #[cfg(test)]
    pub(crate) fn sender_of(&self, p: &discovery2::Parsed2<'_>) -> Option<PeerId> {
        self.marked_keys()
            .iter()
            .find_map(|(id, k)| discovery2::authenticate(&[(*id, &**k)], &self.windows_for(id), p))
    }

    pub(crate) fn peer_for_tag(&self, t: &[u8; 16]) -> Option<PeerId> {
        let ids: Vec<PeerId> = lock(&self.inner.store)
            .list()
            .into_iter()
            .map(|p| p.id)
            .collect();
        ids.into_iter()
            .find(|id| self.windows_for(id).iter().any(|w| tag(id, *w) == *t))
    }

    fn add_candidate(&self, peer: PeerId, addr: SocketAddr) {
        if !usable(&addr) {
            return;
        }
        let mut c = lock(&self.inner.candidates);
        let list = c.entry(peer).or_default();
        list.retain(|a| *a != addr);
        list.insert(0, addr);
        list.truncate(MAX_CANDIDATES);
    }

    /// What a discovery packet carrying `peer`'s tag from `addr` leaves
    /// (any host on the LAN can send one; tests plant it directly).
    #[cfg(test)]
    pub(crate) fn test_add_candidate(&self, peer: PeerId, addr: SocketAddr) {
        self.add_candidate(peer, addr);
    }

    /// Unverified addresses learned for `peer`, newest first.
    pub(crate) fn candidates(&self, peer: &PeerId) -> Vec<SocketAddr> {
        lock(&self.inner.candidates)
            .get(peer)
            .cloned()
            .unwrap_or_default()
    }

    /// A dial through these candidates failed: forget them.
    pub(crate) fn drop_candidates(&self, peer: &PeerId, failed: &[SocketAddr]) {
        let mut c = lock(&self.inner.candidates);
        if let Some(list) = c.get_mut(peer) {
            list.retain(|a| !failed.contains(a));
            if list.is_empty() {
                c.remove(peer);
            }
        }
    }

    /// An authenticated connection succeeded through `addrs`: save them first
    /// in the peer's address list and forget the candidates.
    ///
    /// Runs off the async threads (the store flushes a file). A save that
    /// fails changes nothing: the old addresses stay, in memory as on disk,
    /// and the next connection tries again. Nobody waits on this to report it.
    pub(crate) async fn confirm_addrs(&self, peer: &PeerId, addrs: &[SocketAddr]) {
        lock(&self.inner.candidates).remove(peer);
        let store = self.inner.store.clone();
        let peer = *peer;
        let new: Vec<String> = addrs.iter().map(|a| a.to_string()).collect();
        let _ = tokio::task::spawn_blocking(move || {
            let mut store = lock(&store);
            let Some(mut p) = store.get(&peer) else {
                return;
            };
            if p.addrs.starts_with(&new) {
                return;
            }
            p.addrs.retain(|x| !new.contains(x));
            let mut merged = new;
            merged.append(&mut p.addrs);
            merged.truncate(MAX_ADDRS);
            p.addrs = merged;
            let _ = store.try_pin(p);
        })
        .await;
    }
}

fn random16() -> [u8; 16] {
    let mut b = [0u8; 16];
    // A failure leaves zeros: a nonce that repeats only costs the replay check one false positive.
    let _ = getrandom::fill(&mut b);
    b
}

/// The current discovery window (tests build packets by hand).
#[cfg(test)]
pub(crate) fn test_window() -> u64 {
    window(0)
}

impl Node {
    /// Whether `peer` is marked as speaking PBD2.
    #[cfg(test)]
    pub(crate) fn test_is_marked(&self, peer: &PeerId) -> bool {
        lock(&self.inner.marks).contains(peer)
    }

    /// Marks `peer` as speaking PBD2 without a session (what a Hello listing it does).
    #[cfg(test)]
    pub(crate) fn test_mark_discovery2(&self, peer: PeerId) {
        lock(&self.inner.marks).mark(peer);
    }

    #[cfg(test)]
    pub(crate) fn test_note_sent_nonce(&self, nonce: [u8; 16]) {
        self.note_sent_nonce(nonce);
    }

    /// Remembers the last 64 nonces this node put on the wire.
    fn note_sent_nonce(&self, nonce: [u8; 16]) {
        let mut q = lock(&self.inner.sent_nonces);
        if q.len() >= 64 {
            q.pop_front();
        }
        q.push_back(nonce);
    }
}

#[cfg(test)]
pub(crate) fn test_tag_at(id: &PeerId, window: u64) -> [u8; 16] {
    tag(id, window)
}

/// The current probe tag for `id` (tests build probes by hand).
#[cfg(test)]
pub(crate) fn test_tag(id: &PeerId) -> [u8; 16] {
    tag(id, window(0))
}

/// A receive error about one packet, not about the socket: an earlier send to a closed port (ICMP unreachable, read as
/// a reset) or a datagram bigger than the buffer (Windows WSAEMSGSIZE, 10040). The socket is fine; no back-off.
pub(crate) fn is_per_packet_error(e: &std::io::Error) -> bool {
    e.kind() == ErrorKind::ConnectionReset || e.raw_os_error() == Some(10040)
}

/// How long to wait after the `failures`-th receive error in a row: 200 ms, doubling, at most 30 s. A socket that keeps
/// failing used to be retried every 200 ms for ever.
pub(crate) fn recv_error_pause(failures: u32) -> Duration {
    let doublings = failures.saturating_sub(1).min(8);
    Duration::from_millis(200 << doublings).min(Duration::from_secs(30))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Part 5 D3: a socket that keeps failing used to be retried every 200 ms for ever (5 wakeups a second, idle).
    /// The pause doubles from 200 ms and stops at 30 s; one good packet starts it over.
    /// Review of Part 5: one oversized packet from any LAN host makes `recv_from` fail on Windows (WSAEMSGSIZE, 10040)
    /// but the socket is fine: that must not feed the back-off, or real probes wait up to 30 s.
    #[test]
    fn a_single_bad_packet_is_not_a_failing_socket() {
        assert!(is_per_packet_error(&std::io::Error::from_raw_os_error(
            10040
        )));
        assert!(is_per_packet_error(&std::io::Error::from(
            ErrorKind::ConnectionReset
        )));
        assert!(!is_per_packet_error(&std::io::Error::from(
            ErrorKind::PermissionDenied
        )));
    }

    #[test]
    fn a_failing_receive_backs_off_to_30_seconds() {
        assert_eq!(recv_error_pause(1), Duration::from_millis(200));
        assert_eq!(recv_error_pause(2), Duration::from_millis(400));
        assert_eq!(recv_error_pause(3), Duration::from_millis(800));
        assert_eq!(recv_error_pause(8), Duration::from_millis(25_600));
        assert_eq!(recv_error_pause(9), Duration::from_secs(30));
        assert_eq!(recv_error_pause(10_000), Duration::from_secs(30));
        assert_eq!(
            recv_error_pause(0),
            Duration::from_millis(200),
            "never zero"
        );
    }

    #[test]
    fn packets_round_trip_and_reject_noise() {
        let t = [7u8; 16];
        let p = packet(PROBE, 47100, t);
        assert_eq!(parse(&p), Some((PROBE, 47100, t)));
        assert_eq!(parse(&p[..22]), None);
        let mut bad = p;
        bad[0] = b'X';
        assert_eq!(parse(&bad), None);
        let mut kind = p;
        kind[4] = 9;
        assert_eq!(parse(&kind), None);
    }

    #[test]
    fn tags_rotate_and_depend_on_the_id() {
        let a = pb_identity::Identity::from_seed([1; 32]).peer_id();
        let b = pb_identity::Identity::from_seed([2; 32]).peer_id();
        assert_ne!(tag(&a, 100), tag(&a, 101));
        assert_ne!(tag(&a, 100), tag(&b, 100));
        assert_eq!(tag(&a, 100), tag(&a, 100));
    }

    #[test]
    fn unusable_sources_are_rejected() {
        assert!(!usable(&"10.0.0.5:0".parse().unwrap()));
        assert!(!usable(&"0.0.0.0:47100".parse().unwrap()));
        assert!(!usable(&"224.0.0.1:47100".parse().unwrap()));
        assert!(!usable(&"255.255.255.255:47100".parse().unwrap()));
        assert!(usable(&"10.73.190.167:47100".parse().unwrap()));
    }

    fn v4(s: &str) -> Ipv4Addr {
        s.parse().unwrap()
    }

    #[test]
    fn a_slash_24_gives_the_previous_dot_255() {
        assert_eq!(
            directed_broadcasts(&[(v4("192.168.1.5"), 24)]),
            vec![v4("192.168.1.255")]
        );
    }

    #[test]
    fn directed_broadcast_uses_the_real_prefix() {
        assert_eq!(
            directed_broadcasts(&[(v4("10.21.7.75"), 20)]),
            vec![v4("10.21.15.255")]
        );
        assert_eq!(
            directed_broadcasts(&[(v4("192.168.1.5"), 16)]),
            vec![v4("192.168.255.255")]
        );
        assert_eq!(
            directed_broadcasts(&[(v4("10.1.2.3"), 8), (v4("10.0.0.9"), 30)]),
            vec![v4("10.255.255.255"), v4("10.0.0.11")]
        );
    }

    #[test]
    fn point_to_point_loopback_link_local_and_nonsense_give_nothing() {
        let ifaces = [
            (v4("10.0.0.1"), 31),
            (v4("10.0.0.1"), 32),
            (v4("10.0.0.1"), 0),
            (v4("10.0.0.1"), 7),
            (v4("10.0.0.1"), 33),
            (v4("127.0.0.1"), 8),
            (v4("169.254.10.20"), 16),
            (v4("0.0.0.0"), 24),
        ];
        assert!(directed_broadcasts(&ifaces).is_empty());
    }

    #[test]
    fn duplicates_across_interfaces_collapse_in_order() {
        let ifaces = [
            (v4("10.21.7.75"), 20),
            (v4("192.168.1.5"), 24),
            (v4("10.21.12.26"), 20),
            (v4("192.168.1.9"), 24),
        ];
        assert_eq!(
            directed_broadcasts(&ifaces),
            vec![v4("10.21.15.255"), v4("192.168.1.255")]
        );
    }

    fn sa(s: &str) -> SocketAddr {
        s.parse().unwrap()
    }

    #[test]
    fn probe_targets_reach_the_real_subnet_broadcast() {
        // The user's PC: Wi-Fi 10.21.7.75/20 plus a VPN adapter; iroh lists
        // the Wi-Fi address; the only saved peer address is from another network.
        let t = probe_targets(
            47199,
            &[(v4("10.21.7.75"), 20), (v4("10.2.0.2"), 32)],
            &["10.21.7.75:51000".into()],
            &["10.57.6.22:47100".into()],
        );
        assert_eq!(
            t,
            vec![
                sa("255.255.255.255:47199"),
                sa("10.21.15.255:47199"),
                sa("10.57.6.22:47199"),
            ]
        );
        // The wrong /24 guess is gone once the real prefix is known.
        assert!(!t.contains(&sa("10.21.7.255:47199")));
    }

    #[test]
    fn every_interface_is_probed_even_if_iroh_omits_it() {
        let t = probe_targets(
            47199,
            &[(v4("10.21.7.75"), 20), (v4("192.168.137.1"), 24)],
            &["10.21.7.75:51000".into()],
            &[],
        );
        assert!(t.contains(&sa("192.168.137.255:47199")));
        assert!(t.contains(&sa("10.21.15.255:47199")));
    }

    #[test]
    fn without_interface_info_the_old_slash_24_guess_is_kept() {
        let t = probe_targets(
            47199,
            &[],
            &[
                "10.21.7.75:51000".into(),
                "[fe80::1]:51000".into(),
                "10.21.7.80:51001".into(),
            ],
            &["10.57.6.22:47100".into(), "10.21.7.75:47100".into()],
        );
        assert_eq!(
            t,
            vec![
                sa("255.255.255.255:47199"),
                sa("10.21.7.255:47199"),
                sa("10.57.6.22:47199"),
                sa("10.21.7.75:47199"),
            ]
        );
    }

    #[test]
    fn an_iroh_address_outside_every_known_interface_still_gets_the_guess() {
        let t = probe_targets(
            47199,
            &[(v4("10.21.7.75"), 20)],
            &["10.21.7.75:51000".into(), "172.20.1.4:51000".into()],
            &[],
        );
        assert_eq!(
            t,
            vec![
                sa("255.255.255.255:47199"),
                sa("10.21.15.255:47199"),
                sa("172.20.1.255:47199"),
            ]
        );
    }

    /// Prints the live probe targets of this machine (real-world check):
    /// `cargo test -p pb-transport live_probe_targets -- --ignored --nocapture`.
    #[test]
    #[ignore = "reads this machine's interfaces; run by hand"]
    fn live_probe_targets() {
        let ifaces = local_ipv4_interfaces();
        println!("interfaces: {ifaces:?}");
        for t in probe_targets(DISCOVERY_PORT, &ifaces, &[], &[]) {
            println!("target: {t}");
        }
    }
}
