//! Phone Bridge transport: an iroh QUIC [`Node`] that only talks to paired
//! peers, the pairing exchange, and [`Session`]s carrying control messages.
//!
//! Privacy defaults: `presets::Minimal` (no n0 relay, no DNS/pkarr publishing),
//! so nothing leaves the local network unless a relay is configured later.
//! GSO is disabled on Android (see docs/DECISIONS.md, finding 1).

pub mod addr_rank;
pub mod audio;
pub mod camera;
pub mod discovery;
pub mod discovery2;
pub mod files;
#[cfg(any(test, feature = "test-hooks"))]
pub mod impair;
pub mod input;
pub mod link;
pub mod notify;
pub mod pairing;
pub mod partials;
pub mod presence;
pub mod quota;
pub mod screen;
pub mod tuning;

use std::{
    collections::{HashMap, HashSet},
    fmt,
    net::{IpAddr, SocketAddr},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};

use iroh::{
    endpoint::{presets, Connection, ConnectionError, RecvStream, SendStream},
    Endpoint, EndpointAddr, EndpointId, RelayMode, SecretKey, TransportAddr,
};
use pairing::{HostPairing, JoinPairing, PairError, Ticket};
use pb_identity::{Identity, PairedPeer, PeerId, PeerStore};
pub use pb_protocol::UpdateSide;
use pb_protocol::{
    control::{Control, ControlMsg, Heartbeat, Pair, PairConfirm, PairMsg, PairingCode},
    decode_frame, encode_frame, Hello,
};
use prost::Message;
use tokio::sync::{mpsc, oneshot};

pub const SESSION_ALPN: &[u8] = b"pb/0";
pub const PAIR_ALPN: &[u8] = b"pb-pair/0";

/// Heartbeat interval; a session with no traffic for 3 intervals is dead.
pub const HEARTBEAT: Duration = Duration::from_secs(5);
/// How long [`Session::finish`] waits for the acknowledgement: a large text on weak Wi-Fi takes seconds.
const CONFIRM: Duration = Duration::from_secs(10);
/// How long a dial runs before the peer is also looked for on the network. A peer that is where it was answers in
/// milliseconds.
const LOOK_AFTER: Duration = Duration::from_millis(500);
/// How long a session waits for anything from a peer before it is called dead.
pub const DEFAULT_WATCHDOG: Duration = Duration::from_secs(15);
/// The same for audio: a Wi-Fi outage of tens of seconds is waited out, as the sound comes back by
/// itself when the link does. It must stay under [`tuning::IDLE_TIMEOUT`].
pub const AUDIO_WATCHDOG: Duration = Duration::from_secs(45);
/// Unauthenticated handshake steps must finish within this.
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(20);
/// An incoming QUIC handshake on a local link takes milliseconds; one that
/// dawdles is holding a connection slot.
const INCOMING_HANDSHAKE: Duration = Duration::from_secs(5);
/// Incoming connections handled at once.
const MAX_INCOMING: usize = 16;
/// Pairing connections handled at once, from their own pool: idle ones
/// (anyone on the LAN can open them while a code is shown) must not take
/// the slots paired devices connect through.
const MAX_PAIRING: usize = pairing::MAX_PAIRING_SLOTS;
/// How long either side waits for the user to confirm the SAS.
pub const CONFIRM_TIMEOUT: Duration = Duration::from_secs(120);

const CLOSE_NOT_PAIRED: u32 = 403;
/// The reason sent with [`CLOSE_NOT_PAIRED`] only when a person removed the peer here.
const REASON_UNPAIRED: &[u8] = b"unpaired";
const CLOSE_PAIR_FAILED: u32 = 400;
/// Closed by a side whose watchdog ran out: if the link is back before the other side notices, it reads this and
/// still treats the session as a lost link (it may resume), not as a stop.
pub(crate) const CLOSE_LINK_DOWN: u32 = 408;

/// Whether the other side ended this session on purpose.
pub(crate) fn peer_ended_it(conn: &Connection) -> bool {
    matches!(
        conn.close_reason(),
        Some(ConnectionError::ApplicationClosed(c)) if c.error_code != CLOSE_LINK_DOWN.into()
    )
}
/// A paired peer opened more sessions than its quota allows (M7.8).
const CLOSE_BUSY: u32 = 429;
/// This device closed every connection ("Disconnect everything"); the pairing is untouched.
const CLOSE_DISCONNECTED: u32 = 410;
/// The joiner could not save the pairing: the host takes its own back.
const CLOSE_PAIR_NOT_SAVED: u32 = 500;
/// The peer's `Hello` names a protocol version this build does not speak.
const CLOSE_INCOMPATIBLE: u32 = 426;
/// The peer closed a link it holds only while its screen is on: it is still there (see `link`).
pub const CLOSE_IDLE: u32 = 204;
/// The peer is going away: it quit, was paused, is suspending or was switched off.
pub const CLOSE_GOING_AWAY: u32 = 503;
/// A reader of a session read what was sent and took it (see [`Session::close_taken`]).
const CLOSE_TAKEN: u32 = 200;
/// A reader refused what was sent: it is not allowed there.
pub const CLOSE_DECLINED: u32 = 406;

#[derive(Debug)]
pub enum Error {
    Transport(String),
    Protocol(String),
    NotPaired,
    UnknownPeer,
    Pairing(PairError),
    Rejected,
    Timeout,
    /// The dial never connected: nothing answered at any address in time (the phone is off, away or on another
    /// network). Not [`Error::Timeout`]: the other device was never asked.
    Unreachable,
    Closed,
    /// The other device declined the offer.
    Declined,
    /// The offer exceeds the size limit.
    TooLarge,
    /// The receiving device's disk is full. Trying again changes nothing.
    NoSpace,
    /// Something answers at the saved address but is not the paired device:
    /// it was reinstalled or reset (its identity is new), or another device
    /// answers there.
    PeerChanged,
    /// The received bytes do not match the sender's SHA-256.
    HashMismatch,
    /// This device cancelled the transfer.
    Cancelled,
    /// The other device cancelled the transfer.
    PeerCancelled,
    Io(String),
    /// The peer's `Hello` does not list audio: it predates the feature.
    Unsupported,
    /// The peer, or this node's own slot, refused an audio request for this
    /// reason (`Declined` has its own variant).
    AudioRefused(pb_protocol::control::AudioReason),
    /// The list of paired devices could not be saved, so the change the user
    /// asked for (pair, remove) did not happen.
    Storage(String),
    /// The two devices can't talk: the named side needs a newer Relay.
    VersionMismatch(UpdateSide),
    /// The other device has too many requests from this one open or recent; try again in a moment.
    Busy,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Transport(e) => write!(f, "transport error: {e}"),
            Self::Protocol(e) => write!(f, "protocol error: {e}"),
            Self::NotPaired => f.write_str("peer is not paired with this device"),
            Self::UnknownPeer => f.write_str("no such paired peer"),
            Self::Pairing(e) => write!(f, "pairing failed: {e}"),
            Self::Rejected => f.write_str("pairing refused: the code expired or was already used, or the other device declined"),
            Self::Timeout => f.write_str("timed out"),
            Self::NoSpace => f.write_str("there is no room for the file"),
            Self::Unreachable => f.write_str("could not be reached"),
            Self::Closed => f.write_str("connection closed"),
            Self::Declined => f.write_str("the other device declined"),
            Self::TooLarge => f.write_str("too large to send"),
            Self::PeerChanged => f.write_str("another device answers for this peer: if it was reinstalled or reset, remove it and pair again"),
            Self::HashMismatch => f.write_str("file was corrupted in transit (hash mismatch); nothing was saved"),
            Self::Busy => f.write_str("the other device is busy with too many requests from this one; try again in a moment"),
            Self::Cancelled => f.write_str("transfer cancelled"),
            Self::PeerCancelled => f.write_str("the other device cancelled the transfer"),
            Self::Io(e) => write!(f, "file error: {e}"),
            Self::Unsupported => f.write_str("the other device does not support this yet: update it"),
            Self::AudioRefused(r) => write!(f, "audio refused: {r:?}"),
            Self::VersionMismatch(UpdateSide::ThisDevice) => f.write_str("this device runs an older version of Relay than the other device: update Relay here"),
            Self::VersionMismatch(UpdateSide::OtherDevice) => f.write_str("the other device runs an older version of Relay: update Relay there"),
            Self::VersionMismatch(UpdateSide::Both) => f.write_str("the other device runs a different version of Relay: update both to the latest version"),
            Self::Storage(e) => write!(f, "could not save the list of paired devices ({e}): nothing changed, try again"),
        }
    }
}

impl std::error::Error for Error {}

impl From<PairError> for Error {
    fn from(e: PairError) -> Self {
        Self::Pairing(e)
    }
}

fn tx<E: fmt::Display>(e: E) -> Error {
    Error::Transport(e.to_string())
}

fn storage(e: std::io::Error) -> Error {
    Error::Storage(e.to_string())
}

/// A failed batch included a learned address that is not saved: a
/// wrong-key answer may have come from it, not from a saved address.
fn has_unsaved_candidate(cands: &[SocketAddr], saved: &[String]) -> bool {
    cands.iter().any(|c| !saved.contains(&c.to_string()))
}

/// A dial that failed because the device answering is not the paired one:
/// TLS rejects its certificate (its key is not the saved peer's).
/// The first of two attempts to succeed. When neither does, the first one's error stands; the second may not try.
async fn first_ok<T>(
    a: impl std::future::Future<Output = Result<T, Error>>,
    b: impl std::future::Future<Output = Option<Result<T, Error>>>,
) -> Result<T, Error> {
    tokio::pin!(a, b);
    tokio::select! {
        r = &mut a => match r {
            Ok(v) => Ok(v),
            Err(e) => match b.await {
                Some(Ok(v)) => Ok(v),
                _ => Err(e),
            },
        },
        s = &mut b => match s {
            Some(Ok(v)) => Ok(v),
            _ => a.await,
        },
    }
}

fn is_identity_mismatch(e: &Error) -> bool {
    matches!(e, Error::Transport(m) if m.contains("invalid peer certificate"))
}

pub type SharedStore = Arc<Mutex<dyn PeerStore + Send>>;

pub struct NodeConfig {
    /// User-visible name of this device, sent only to paired / pairing peers.
    pub device_name: String,
    /// Fixed UDP port; `None` picks a free one.
    pub port: Option<u16>,
    /// UDP port for finding paired devices again after a network change
    /// (`discovery::DISCOVERY_PORT` in the apps); `None` disables it.
    pub discovery_port: Option<u16>,
    /// QUIC transport settings; the default is what the apps use.
    pub tuning: tuning::Tuning,
}

/// A pairing request waiting for the local user's decision.
pub struct PendingPairing {
    pub peer: PeerId,
    pub peer_name: String,
    pub sas: String,
    decide: oneshot::Sender<bool>,
    done: oneshot::Receiver<Result<PairedPeer, Error>>,
    conn: Connection,
}

impl PendingPairing {
    /// Resolves when the other device gave up (declined, cancelled, went
    /// away) before this user decided: close the prompt. Owns what it needs,
    /// so it can run in its own task while the prompt holds `self`.
    pub fn withdrawn(&self) -> impl std::future::Future<Output = ()> + Send + 'static {
        let conn = self.conn.clone();
        async move {
            let _ = conn.closed().await;
        }
    }

    /// Report the user's decision and wait for the outcome (both sides must accept).
    pub async fn decide(self, accept: bool) -> Result<PairedPeer, Error> {
        let _ = self.decide.send(accept);
        self.done.await.map_err(|_| Error::Closed)?
    }
}

/// The joiner's side after the SAS is known.
pub struct Joining {
    pub peer_name: String,
    pub sas: String,
    conn: Connection,
    send: SendStream,
    recv: FrameReader,
    peer: PairedPeer,
    node: Node,
}

/// A handle on a pairing this device joined, usable while [`Joining::decide`] waits.
#[derive(Clone)]
pub struct JoinWatch(Connection);

impl JoinWatch {
    /// Resolves when the pairing is over, also when the other user said no before this one answered
    /// ([`Error::Rejected`]); a lost link reads as what it is.
    pub async fn ended(&self) -> Error {
        let _ = self.0.closed().await;
        closed_by_peer(&self.0, Error::Closed)
    }

    /// The user stopped waiting. If the other device just saved the pairing, it takes it back.
    pub fn cancel(&self) {
        self.0.close(CLOSE_PAIR_NOT_SAVED.into(), b"cancelled");
    }
}

impl Joining {
    pub fn watch(&self) -> JoinWatch {
        JoinWatch(self.conn.clone())
    }

    pub async fn decide(self, accept: bool) -> Result<PairedPeer, Error> {
        let conn = self.conn.clone();
        // The host closes at once when its user says no: that, not "connection closed", is what happened.
        self.settle(accept)
            .await
            .map_err(|e| closed_by_peer(&conn, e))
    }

    async fn settle(mut self, accept: bool) -> Result<PairedPeer, Error> {
        write_frame(
            &mut self.send,
            &Pair::from(PairMsg::Confirm(PairConfirm { accepted: accept })),
        )
        .await?;
        if !accept {
            // Nothing to wait for: the outcome is "not paired" whatever the
            // other user answers. Closing tells the host at once.
            let _ = self.send.finish();
            self.conn.close(CLOSE_PAIR_FAILED.into(), b"declined");
            return Err(Error::Rejected);
        }
        let theirs = tokio::time::timeout(CONFIRM_TIMEOUT, self.recv.next::<Pair>())
            .await
            .map_err(|_| Error::Timeout)??;
        // The host sends `accepted: true` only once it has saved the pairing
        // (it reads our Confirm before sending its own).
        let remote_ok = matches!(
            theirs.and_then(|p| p.msg),
            Some(PairMsg::Confirm(PairConfirm { accepted: true }))
        );
        // Close handshake: the host finishes its stream right after its
        // Confirm, so once we see its end-of-stream closing discards nothing.
        let _ = self.send.finish();
        let _ = tokio::time::timeout(Duration::from_secs(5), self.recv.next::<Pair>()).await;
        if !(accept && remote_ok) {
            self.conn.close(0u32.into(), b"not paired");
            return Err(Error::Rejected);
        }
        if let Err(e) = self.node.store_try_pin(self.peer.clone()).await {
            // The host waits for this close and takes its pairing back.
            self.conn
                .close(CLOSE_PAIR_NOT_SAVED.into(), b"pairing not saved");
            return Err(e);
        }
        if matches!(
            self.conn.close_reason(),
            Some(ConnectionError::LocallyClosed)
        ) {
            // Cancelled while it was being saved: the host takes its side back too.
            let _ = self.node.store_try_remove(self.peer.id).await;
            return Err(Error::Rejected);
        }
        self.conn.close(0u32.into(), b"paired");
        // Paired again just now: whatever answered before is this device.
        self.node.forget_changed(&self.peer.id);
        Ok(self.peer)
    }
}

struct Inner {
    endpoint: Endpoint,
    me: PeerId,
    device_name: String,
    store: SharedStore,
    ticket: Mutex<Option<Ticket>>,
    /// Wrong pairing tokens, per source and in total (outlives the rotation of the code).
    bad_tokens: Mutex<pairing::BadTokenLimits>,
    /// Per-peer limits on open sessions and file offers.
    quotas: quota::PeerQuotas,
    /// What each peer's last `Hello` listed.
    peer_caps: Mutex<HashMap<PeerId, Vec<String>>>,
    /// This device's identity, for the per-pair discovery keys (PBD2).
    identity: Identity,
    /// Peers known to speak PBD2 (a file next to the peer list, never a field of it).
    marks: Mutex<discovery2::Marks>,
    /// Peers whose clocks are far from this one (a file next to the marks).
    clocks: Mutex<discovery2::Clocks>,
    /// Derived discovery keys of paired peers, so a packet costs hashing and not a key agreement.
    dkeys: Mutex<HashMap<PeerId, Arc<pb_identity::DiscoveryKey>>>,
    /// `(peer, nonce)` pairs of authenticated PBD2 packets, to refuse replays.
    replay: Mutex<discovery2::ReplayCache>,
    /// Nonces of the PBD2 packets this node sent lately: one that comes back is its own packet (a reflector or a
    /// looped-back interface), not the peer.
    sent_nonces: Mutex<std::collections::VecDeque<[u8; 16]>>,
    pairings: mpsc::Sender<PendingPairing>,
    sessions: mpsc::Sender<Session>,
    discovery: Mutex<Option<discovery::Discovery>>,
    candidates: discovery::Candidates,
    /// Open connections per peer, so unpairing can cut them at once. Weak:
    /// a connection still closes when its last user drops it.
    live: Mutex<Vec<(PeerId, iroh::endpoint::WeakConnectionHandle)>>,
    /// When a failed dial last probed the network (see `dial_known`).
    last_probe: Mutex<HashMap<PeerId, Instant>>,
    /// Paired peers whose last dial reached a device with a different identity.
    changed: Mutex<Changed>,
    /// What this device knows about each peer (see [`presence`]); the counter changes when a shown state does.
    presence: Mutex<presence::Presence>,
    presence_tx: tokio::sync::watch::Sender<u64>,
    /// A paired peer was just heard from (an authenticated discovery packet, or a session it opened).
    contact_tx: tokio::sync::broadcast::Sender<PeerId>,
    /// Pairings counted per peer: a removal heard on a connection of an earlier pairing is stale.
    pairing_no: Mutex<HashMap<PeerId, u64>>,
    /// Remove a peer here when it removed this device ([`Node::set_follow_removal`]).
    follow_removal: std::sync::atomic::AtomicBool,
    /// The pairings whose removal by the peer was reported and not followed.
    removal_told: Mutex<HashMap<PeerId, u64>>,
    removals: mpsc::Sender<RemovedByPeer>,
    /// Set while this device refuses every new session (the PC is paused): the reason sent with the refusal.
    away: Mutex<Option<&'static [u8]>>,
    /// The quiet sessions held while this device's screen is on (see [`link`]).
    links: link::Links,
    /// What is said over them about battery and network.
    states: link::States,
}

/// The "reinstalled or reset" bookkeeping, under one lock.
#[derive(Default)]
struct Changed {
    /// Paired peers whose last dial reached a device with a different identity.
    peers: Vec<PeerId>,
    /// Per peer, bumped whenever that peer proves itself, pairs again or is
    /// unpaired: its dial that started before then and fails with a
    /// mismatch afterwards is stale. Another peer's news changes nothing.
    epochs: HashMap<PeerId, u64>,
    /// Peers whose wrong-key answers prove nothing: a dial that included
    /// discovery candidates (anyone on the LAN can plant one) met a
    /// different identity. iroh 1.3 keeps every address it dialled as a
    /// path for that id and sends to all of them on later connects, with
    /// no way to drop one, so the forged address can answer again even
    /// when only saved addresses are asked. The endpoint (and so that
    /// memory) lives as long as the process, so this does too: unpair and
    /// pairing the same device again do not clear it. A real reset of such
    /// a peer is reported after the next restart only.
    untrusted: Vec<PeerId>,
}

fn lock<T: ?Sized>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

/// This device on the network.
#[derive(Clone)]
pub struct Node {
    inner: Arc<Inner>,
    audio_slots: audio::AudioSlots,
}

/// Receivers for events the node produces; keep them polled.
pub struct NodeEvents {
    pub pairings: mpsc::Receiver<PendingPairing>,
    pub sessions: mpsc::Receiver<Session>,
    pub removals: mpsc::Receiver<RemovedByPeer>,
}

/// The person at the other device removed this one there (its "unpaired" close; a device that only lost its list
/// says "not paired", which proves nothing and removes nothing).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemovedByPeer {
    pub peer: PeerId,
    pub name: String,
    /// It was removed here too ([`Node::set_follow_removal`]). `false` is reported once per pairing.
    pub removed: bool,
}

/// Ports to try in turn: the fixed one, then any port the system picks.
pub(crate) fn bind_attempts(fixed: Option<u16>) -> Vec<Option<u16>> {
    match fixed {
        Some(p) => vec![Some(p), None],
        None => vec![None],
    }
}

impl Node {
    /// [Node::bind], falling back to a port the system picks when the fixed one can't be bound
    /// (another app, or a Windows excluded port range). Peers learn the port from discovery and
    /// the pairing code, so only the first contact after a change may take longer.
    pub async fn bind_or_any(
        identity: &Identity,
        store: SharedStore,
        config: NodeConfig,
    ) -> Result<(Self, NodeEvents), Error> {
        let mut last = None;
        for port in bind_attempts(config.port) {
            let attempt = NodeConfig {
                device_name: config.device_name.clone(),
                port,
                discovery_port: config.discovery_port,
                tuning: config.tuning.clone(),
            };
            match Self::bind(identity, store.clone(), attempt).await {
                Ok(bound) => return Ok(bound),
                Err(e) => last = Some(e),
            }
        }
        Err(last.expect("at least one attempt"))
    }

    /// Whether the discovery port could be bound: when it can't, other devices can't find this
    /// one after it moves network until it is paired or its address is entered again.
    pub fn discovery_active(&self) -> bool {
        lock(&self.inner.discovery).is_some()
    }

    pub async fn bind(
        identity: &Identity,
        store: SharedStore,
        config: NodeConfig,
    ) -> Result<(Self, NodeEvents), Error> {
        let transport = config.tuning.transport_config();
        let mut builder = Endpoint::builder(presets::Minimal)
            .secret_key(SecretKey::from_bytes(&identity.seed()))
            .alpns(vec![SESSION_ALPN.to_vec(), PAIR_ALPN.to_vec()])
            .transport_config(transport)
            .relay_mode(RelayMode::Disabled);
        if let Some(port) = config.port {
            builder = builder
                .bind_addr(SocketAddr::from(([0, 0, 0, 0], port)))
                .map_err(tx)?;
        }
        let endpoint = builder.bind().await.map_err(tx)?;
        let (pair_tx, pair_rx) = mpsc::channel(4);
        let (sess_tx, sess_rx) = mpsc::channel(16);
        let (removal_tx, removal_rx) = mpsc::channel(16);
        let node = Self {
            audio_slots: Default::default(),
            inner: Arc::new(Inner {
                endpoint,
                me: identity.peer_id(),
                device_name: config.device_name,
                store,
                ticket: Mutex::new(None),
                bad_tokens: Mutex::default(),
                quotas: quota::PeerQuotas::default(),
                peer_caps: Mutex::default(),
                identity: Identity::from_seed(identity.seed()),
                marks: Mutex::default(),
                clocks: Mutex::default(),
                dkeys: Mutex::default(),
                replay: Mutex::default(),
                sent_nonces: Mutex::default(),
                pairings: pair_tx,
                sessions: sess_tx,
                discovery: Mutex::new(None),
                candidates: Mutex::default(),
                live: Mutex::default(),
                last_probe: Mutex::default(),
                changed: Mutex::default(),
                presence: Mutex::default(),
                presence_tx: tokio::sync::watch::channel(0u64).0,
                contact_tx: tokio::sync::broadcast::channel(16).0,
                pairing_no: Mutex::default(),
                follow_removal: std::sync::atomic::AtomicBool::new(false),
                removal_told: Mutex::default(),
                removals: removal_tx,
                away: Mutex::new(None),
                links: link::Links::new(),
                states: Default::default(),
            }),
        };
        tokio::spawn(node.clone().accept_loop());
        if let Some(port) = config.discovery_port {
            node.start_discovery(port).await;
        }
        Ok((
            node,
            NodeEvents {
                pairings: pair_rx,
                sessions: sess_rx,
                removals: removal_rx,
            },
        ))
    }

    pub fn peer_id(&self) -> PeerId {
        self.inner.me
    }

    /// Direct addresses other devices can dial (`ip:port`).
    /// Best first (the real LAN before virtual adapters): pairing keeps only the first few.
    pub fn addrs(&self) -> Vec<String> {
        let addrs: Vec<std::net::SocketAddr> =
            self.inner.endpoint.addr().ip_addrs().copied().collect();
        addr_rank::rank_addrs(addrs, &addr_rank::local_ifaces())
            .into_iter()
            .map(|a| a.to_string())
            .collect()
    }

    /// The bound IPv4 UDP port.
    pub fn port(&self) -> u16 {
        self.inner
            .endpoint
            .bound_sockets()
            .iter()
            .find(|s| s.is_ipv4())
            .map(|s| s.port())
            .unwrap_or(0)
    }

    pub fn paired_peers(&self) -> Vec<PairedPeer> {
        lock(&self.inner.store).list()
    }

    /// True when the last attempt to reach this paired peer found a device
    /// with a different identity: the other side was reinstalled or reset
    /// and must be paired again.
    pub fn peer_changed(&self, peer: &PeerId) -> bool {
        lock(&self.inner.changed).peers.contains(peer)
    }

    /// Taken before a dial to `_peer`; `note_mismatch` compares it.
    fn changed_epoch(&self, peer: &PeerId) -> u64 {
        lock(&self.inner.changed)
            .epochs
            .get(peer)
            .copied()
            .unwrap_or(0)
    }

    /// A dial that started at `epoch` reached a device with a different
    /// identity: flag the peer. True when it was flagged.
    /// Not flagged when the peer proved itself or was unpaired since
    /// (`epoch` moved on), is no longer paired, or its mismatches are
    /// untrusted (see `Changed::untrusted`).
    fn note_mismatch(&self, peer: &PeerId, epoch: u64) -> bool {
        // Never both locks at once (the store is shared with the app).
        // `unpair` removes from the store and then bumps the epoch: if it
        // runs between this check and the lock below, the epoch has moved;
        // if after the push, its own clean-up removes the entry.
        if lock(&self.inner.store).get(peer).is_none() {
            return false;
        }
        let mut ch = lock(&self.inner.changed);
        if ch.epochs.get(peer).copied().unwrap_or(0) != epoch || ch.untrusted.contains(peer) {
            return false;
        }
        if !ch.peers.contains(peer) {
            ch.peers.push(*peer);
        }
        true
    }

    /// A dial that included discovery candidates met a different identity.
    fn distrust_mismatches(&self, peer: &PeerId) {
        let mut ch = lock(&self.inner.changed);
        if !ch.untrusted.contains(peer) {
            ch.untrusted.push(*peer);
        }
    }

    /// The peer proved its paired identity (paired again, or connected to
    /// us with it): an earlier "changed" result no longer holds.
    fn forget_changed(&self, peer: &PeerId) {
        let mut ch = lock(&self.inner.changed);
        ch.peers.retain(|p| p != peer);
        *ch.epochs.entry(*peer).or_default() += 1;
    }

    /// Revoke a peer: removed from the store, so it can no longer connect,
    /// and anything it has open now (a transfer, a control session) ends.
    /// False when it was not paired, and also when the removal could not be
    /// saved (it is then still paired); [`Self::try_unpair`] tells them apart.
    /// Closes every open connection with `reason` (the "Disconnect everything" action). Pairing is untouched:
    /// the peers can connect again whenever this device allows it.
    pub async fn close_all(&self, reason: &[u8]) {
        let conns: Vec<_> = lock(&self.inner.live)
            .drain(..)
            .filter_map(|(_, w)| w.upgrade())
            .collect();
        for c in &conns {
            c.close(CLOSE_DISCONNECTED.into(), reason);
        }
    }

    /// Admits a file offer from `peer` against its quota (at most 30 a minute, and its in-flight bytes plus this
    /// one must fit in `free`, the free space on the disk). Hold the permit while the file is received; dropping
    /// it releases the reservation. A refusal is the answer to send back (too many requests, or no space).
    pub fn offer_permit(
        &self,
        peer: PeerId,
        size: u64,
        free: u64,
    ) -> Result<quota::OfferPermit, quota::QuotaRefusal> {
        self.inner.quotas.offer(peer, size, free, Instant::now())
    }

    /// Whether `peer`'s last `Hello` in this run listed `cap`: false until a session with it was opened.
    pub fn peer_supports(&self, peer: &PeerId, cap: &str) -> bool {
        lock(&self.inner.peer_caps)
            .get(peer)
            .is_some_and(|c| c.iter().any(|c| c == cap))
    }

    /// Ask a phone to ring (or to stop). [`Error::Declined`] when it does not allow it.
    pub async fn ring(&self, peer: &PeerId, on: bool) -> Result<(), Error> {
        let msg = ControlMsg::Ring(pb_protocol::control::Ring { on });
        self.request(peer, pb_protocol::CAP_RING, msg).await
    }

    /// Ask a PC to lock its screen. [`Error::Declined`] when it does not allow it.
    pub async fn lock_pc(&self, peer: &PeerId) -> Result<(), Error> {
        let msg = ControlMsg::LockPc(pb_protocol::control::LockPc {});
        self.request(peer, pb_protocol::CAP_LOCK_PC, msg).await
    }

    /// Ask a PC to start a share of this phone's screen, camera or audio, or of its own audio, as its own button
    /// does. [`Error::Declined`] when it cannot right now.
    pub async fn start_here(
        &self,
        peer: &PeerId,
        kind: pb_protocol::control::StartKind,
    ) -> Result<(), Error> {
        let msg = ControlMsg::StartHere(pb_protocol::control::StartHere { kind: kind as i32 });
        self.request(peer, pb_protocol::CAP_START_HERE, msg).await
    }

    /// Tell a phone that the start it asked for will not happen.
    pub async fn start_refused(
        &self,
        peer: &PeerId,
        kind: pb_protocol::control::StartKind,
    ) -> Result<(), Error> {
        let kind = kind as i32;
        let msg = ControlMsg::StartRefused(pb_protocol::control::StartRefused { kind });
        self.request(peer, pb_protocol::CAP_START_HERE, msg).await
    }

    /// One message on its own session, to a peer that lists `cap`, answered by how the reader closes.
    async fn request(&self, peer: &PeerId, cap: &str, msg: ControlMsg) -> Result<(), Error> {
        let s = self.connect(peer).await?;
        if !s.remote_hello.supports(cap) {
            return Err(Error::Unsupported);
        }
        s.send(msg).await?;
        s.finish().await
    }

    pub fn unpair(&self, peer: &PeerId) -> bool {
        self.try_unpair(peer).unwrap_or(false)
    }

    /// [`Self::unpair`] for the user's Remove button: `Ok(false)` when it was
    /// not paired, [`Error::Storage`] when the removal could not be saved.
    /// After an error nothing changed: it is still paired (in memory and on
    /// disk), its connections stay open, and the user must be told.
    pub fn try_unpair(&self, peer: &PeerId) -> Result<bool, Error> {
        let removed = self.remove_peer(peer, REASON_UNPAIRED)?;
        if removed {
            // Off or away right now: it is told when it next asks (`accept_session`).
            lock(&self.inner.store).note_removed(peer);
        }
        Ok(removed)
    }

    /// Remove a peer here too when the person at the other device removed this one there. Off until the app says so.
    pub fn set_follow_removal(&self, on: bool) {
        self.inner
            .follow_removal
            .store(on, std::sync::atomic::Ordering::SeqCst);
    }

    fn pairing_no(&self, peer: &PeerId) -> u64 {
        lock(&self.inner.pairing_no).get(peer).copied().unwrap_or(0)
    }

    /// The peer closed a connection of pairing `pairing_no` with "unpaired".
    async fn removed_by_peer(self, peer: PeerId, pairing_no: u64) {
        let Some(known) = lock(&self.inner.store).get(&peer) else {
            return;
        };
        if self.pairing_no(&peer) != pairing_no {
            return;
        }
        let follow = self
            .inner
            .follow_removal
            .load(std::sync::atomic::Ordering::SeqCst);
        let node = self.clone();
        // The store writes and flushes a file. A removal that can't be saved is tried again at the next contact.
        let removed = follow
            && tokio::task::spawn_blocking(move || node.remove_peer(&peer, b"not paired"))
                .await
                .is_ok_and(|r| r.is_ok_and(|gone| gone));
        if !removed && lock(&self.inner.removal_told).insert(peer, pairing_no) == Some(pairing_no) {
            return;
        }
        let _ = self.inner.removals.try_send(RemovedByPeer {
            peer,
            name: known.name,
            removed,
        });
    }

    /// Takes a peer out of the store and out of everything this node keeps about it, and closes its connections.
    fn remove_peer(&self, peer: &PeerId, reason: &'static [u8]) -> Result<bool, Error> {
        // Store first: a mismatch noted after the bump below sees it gone.
        let removed = lock(&self.inner.store).try_remove(peer).map_err(storage)?;
        // `untrusted` stays (see there). The epoch entry stays too, so a
        // later pairing never reuses a value an old dial captured.
        self.forget_changed(peer);
        lock(&self.inner.candidates).remove(peer);
        self.inner.quotas.forget(peer);
        lock(&self.inner.peer_caps).remove(peer);
        lock(&self.inner.clocks).set(*peer, None);
        // No discovery key or PBD2 mark outlives a pairing.
        lock(&self.inner.marks).unmark(peer);
        lock(&self.inner.dkeys).remove(peer);
        self.note_presence(|p, _| p.forget(peer));
        // The typed close first, the link's own connection included; then its task.
        lock(&self.inner.live).retain(|(p, w)| {
            if p != peer {
                return true;
            }
            if let Some(c) = w.upgrade() {
                c.close(CLOSE_NOT_PAIRED.into(), reason);
            }
            false
        });
        self.stop_link(peer);
        self.forget_link_failure(peer);
        self.inner.states.forget(peer);
        Ok(removed)
    }

    /// Save a pairing the user is told about, off the async threads (the
    /// store writes and flushes a file).
    async fn store_try_pin(&self, peer: PairedPeer) -> Result<(), Error> {
        *lock(&self.inner.pairing_no).entry(peer.id).or_default() += 1;
        let store = self.inner.store.clone();
        tokio::task::spawn_blocking(move || lock(&store).try_pin(peer))
            .await
            .map_err(|e| Error::Storage(e.to_string()))?
            .map_err(storage)
    }

    /// A paired device is shown by what it calls itself now: a renamed one, or a PC whose older Relay sent only the
    /// first 15 letters. Never by a name another paired device has: the prompts for the screen and the camera name
    /// the device that asks.
    async fn follow_name(&self, session: &mut Session) {
        let name = pb_identity::clean_peer_name(&session.remote_hello.device_name)
            .trim()
            .to_owned();
        if name.is_empty() || name == session.peer_name {
            return;
        }
        let (store, peer, new) = (self.inner.store.clone(), session.peer, name.clone());
        let renamed = tokio::task::spawn_blocking(move || {
            let mut store = lock(&store);
            let same = |p: &PairedPeer| p.name.trim().to_lowercase() == new.to_lowercase();
            if store.list().iter().any(|p| p.id != peer && same(p)) {
                return false;
            }
            store.get(&peer).is_some_and(|mut p| {
                p.name = new;
                store.try_pin(p).is_ok()
            })
        })
        .await;
        if renamed.unwrap_or(false) {
            session.peer_name = name;
        }
    }

    /// Take back a pairing saved by [`Self::store_try_pin`].
    async fn store_try_remove(&self, peer: PeerId) -> Result<bool, Error> {
        let store = self.inner.store.clone();
        tokio::task::spawn_blocking(move || lock(&store).try_remove(&peer))
            .await
            .map_err(|e| Error::Storage(e.to_string()))?
            .map_err(storage)
    }

    /// Remember an authenticated connection (and forget finished ones). The returned mark is told when the
    /// connection finishes its Hello ([`ConnMark::opened`]); a watcher tells presence how it ended.
    fn track(&self, peer: PeerId, conn: &Connection) -> Arc<ConnMark> {
        let weak = conn.weak_handle();
        {
            let mut live = lock(&self.inner.live);
            live.retain(|(_, w)| w.upgrade().is_some_and(|c| c.close_reason().is_none()));
            live.push((peer, weak.clone()));
        }
        let mark = Arc::new(ConnMark {
            peer,
            state: std::sync::atomic::AtomicU8::new(MARK_PENDING),
            opened_ms: std::sync::atomic::AtomicU64::new(0),
            inner: Arc::downgrade(&self.inner),
        });
        // The watcher keeps neither the connection nor the node alive. It registers now, while the connection is
        // surely alive: registered inside the task, a connection dropped before its first poll would read as
        // closed here and not as lost.
        let watched = mark.clone();
        let closed = weak.closed();
        let pairing_no = self.pairing_no(&peer);
        tokio::spawn(async move {
            let closed = closed.await;
            watched.ended(match &closed {
                Some(closed) => end_of(&closed.reason),
                // Dropped without a close: this device let it go.
                None => presence::End::Local,
            });
            if closed.is_some_and(|c| removed_us(&c.reason)) {
                if let Some(inner) = watched.inner.upgrade() {
                    let node = Node {
                        inner,
                        audio_slots: Default::default(),
                    };
                    node.removed_by_peer(peer, pairing_no).await;
                }
            }
        });
        mark
    }

    /// Apply one presence event; subscribers are told when a shown state changed.
    pub(crate) fn note_presence(&self, f: impl FnOnce(&mut presence::Presence, u64) -> bool) {
        note_presence_in(&self.inner, f);
    }

    /// Fires when a paired peer was just heard from: an authenticated discovery packet, or a session it opened.
    pub fn subscribe_contact(&self) -> tokio::sync::broadcast::Receiver<PeerId> {
        self.inner.contact_tx.subscribe()
    }

    /// `Some(reason)`: this device is away (the PC is paused). Every open connection is closed as "going away"
    /// and new sessions are refused before Hello with the same code, so peers read Away and stop asking.
    /// `None`: back to normal.
    pub fn set_away(&self, reason: Option<&'static [u8]>) {
        *lock(&self.inner.away) = reason;
        if let Some(reason) = reason {
            let conns: Vec<_> = lock(&self.inner.live)
                .drain(..)
                .filter_map(|(_, w)| w.upgrade())
                .collect();
            for c in &conns {
                c.close(CLOSE_GOING_AWAY.into(), reason);
            }
        }
    }

    /// The state of every paired peer, for the screens that show it.
    pub fn link_states(&self) -> Vec<presence::LinkInfo> {
        let peers: Vec<PeerId> = lock(&self.inner.store)
            .list()
            .iter()
            .map(|k| k.id)
            .collect();
        let p = lock(&self.inner.presence);
        peers.into_iter().map(|id| p.info(id)).collect()
    }

    /// The address an open connection to `peer` uses, if there is one.
    pub fn peer_addr(&self, peer: &PeerId) -> Option<SocketAddr> {
        let live = lock(&self.inner.live);
        live.iter()
            .filter(|(p, _)| p == peer)
            .filter_map(|(_, w)| w.upgrade())
            .find(|c| c.close_reason().is_none())
            .and_then(|c| used_addr(&c))
    }

    /// Changes whenever a peer's shown state or what it says about itself does (read [`Self::link_states`] then).
    pub fn subscribe_links(&self) -> tokio::sync::watch::Receiver<u64> {
        self.inner.presence_tx.subscribe()
    }

    /// The paired peers that have at least one open connection right now, each once.
    pub fn connected_peers(&self) -> Vec<PeerId> {
        let mut out: Vec<PeerId> = Vec::new();
        for (p, w) in lock(&self.inner.live).iter() {
            if w.upgrade().is_some_and(|c| c.close_reason().is_none()) && !out.contains(p) {
                out.push(*p);
            }
        }
        out
    }

    /// Connections still open (tests check nothing is kept alive).
    #[cfg(test)]
    fn live_count(&self) -> usize {
        lock(&self.inner.live)
            .iter()
            .filter(|(_, w)| w.upgrade().is_some_and(|c| c.close_reason().is_none()))
            .count()
    }

    /// Open a pairing window and return the code to show. Replaces any
    /// earlier code. Valid for [`pairing::PAIRING_TTL`], single use.
    pub fn open_pairing(&self, addrs: Vec<String>) -> Result<PairingCode, Error> {
        self.open_pairing_for(addrs, pairing::PAIRING_TTL)
    }

    /// Like [`Self::open_pairing`] with a shorter lifetime, for rotating
    /// codes. Issuing a new code invalidates the previous one immediately.
    pub fn open_pairing_for(
        &self,
        addrs: Vec<String>,
        ttl: Duration,
    ) -> Result<PairingCode, Error> {
        let ticket = Ticket::with_ttl(Instant::now(), ttl)?;
        let code = PairingCode {
            host_id: *self.inner.me.as_bytes(),
            token: ticket.token(),
            addrs,
        };
        *lock(&self.inner.ticket) = Some(ticket);
        // A new code starts its global count again; a source that was blocked stays blocked.
        lock(&self.inner.bad_tokens).new_ticket();
        Ok(code)
    }

    pub fn close_pairing(&self) {
        *lock(&self.inner.ticket) = None;
    }

    /// Join a pairing window on another device using its code.
    pub async fn join(&self, code: &PairingCode) -> Result<Joining, Error> {
        let host =
            PeerId::from_bytes(code.host_id).map_err(|_| Error::Pairing(PairError::Malformed))?;
        let conn = self.dial(host, &code.addrs, PAIR_ALPN).await?;
        let (mut send, recv) = conn.open_bi().await.map_err(tx)?;
        let mut recv = FrameReader::new(recv);
        let (join, start) = JoinPairing::start(
            code,
            self.inner.me,
            self.inner.device_name.clone(),
            self.addrs(),
        )?;
        write_frame(&mut send, &Pair::from(PairMsg::Start(start))).await?;
        // A refused code makes the host close the connection (code 400).
        let first = tokio::time::timeout(HANDSHAKE_TIMEOUT, recv.next::<Pair>())
            .await
            .map_err(|_| Error::Timeout)?
            .map_err(|e| closed_by_peer(&conn, e))?;
        let nonce = match first.and_then(|p| p.msg) {
            Some(PairMsg::Nonce(n)) => n,
            _ => {
                conn.close(CLOSE_PAIR_FAILED.into(), b"pairing refused");
                return Err(Error::Rejected);
            }
        };
        let (reveal, sas) = join.on_nonce(&nonce)?;
        write_frame(&mut send, &Pair::from(PairMsg::Reveal(reveal))).await?;
        let peer = PairedPeer {
            id: host,
            name: pb_identity::clean_peer_name(&nonce.device_name),
            addrs: pb_identity::clean_peer_addrs(&code.addrs),
        };
        Ok(Joining {
            peer_name: pb_identity::clean_peer_name(&nonce.device_name),
            sas,
            conn,
            send,
            recv,
            peer,
            node: self.clone(),
        })
    }

    /// Open a session to a paired peer using its stored addresses.
    pub async fn connect(&self, peer: &PeerId) -> Result<Session, Error> {
        self.connect_with(peer, Duration::from_secs(15), true)
            .await
            .0
    }

    /// A quick look at whether a paired peer answers (someone opened a window that shows it): one dial capped at
    /// `cap`, no rediscovery. A failure reads Can't reach, as any failed dial does.
    pub async fn check_peer(&self, peer: &PeerId, cap: Duration) -> Result<Session, Error> {
        self.connect_with(peer, cap, false).await.0
    }

    /// [`Self::connect`] with the first dial capped at `first_wait`, and the slower rediscovery after a failure only
    /// when `rediscover`. Also returns how the peer ended the connection when it closed it during the handshake.
    pub(crate) async fn connect_with(
        &self,
        peer: &PeerId,
        first_wait: Duration,
        rediscover: bool,
    ) -> (Result<Session, Error>, Option<presence::End>) {
        let Some(known) = lock(&self.inner.store).get(peer) else {
            return (Err(Error::UnknownPeer), None);
        };
        let epoch = self.changed_epoch(peer);
        // Reads "Connecting" until this returns, whichever way it goes.
        let _dialing = Dialing::begin(self, *peer);
        let conn = match self
            .dial_known(*peer, &known.addrs, first_wait, rediscover)
            .await
        {
            Ok(c) => {
                self.forget_changed(peer);
                c
            }
            // Known limit: iroh keeps every address dialled for this peer as
            // a path and tries them all on the next connect. If another
            // device keeps answering at an old *saved* address while the
            // paired one is reachable elsewhere, its handshake can win and
            // land here although the peer did not change. The phone's next
            // incoming session clears the flag (`accept_session`); a real fix
            // needs a way to drop a remote path in iroh. Forged discovery
            // candidates that fail a dial are handled in `dial_known` (one
            // retry with the saved addresses, then `Changed::untrusted`).
            // Remaining gap, accepted: a planted address that was dialled in
            // a batch that SUCCEEDED (or timed out) stays a remembered path
            // but the peer is not distrusted, so if the phone then goes
            // offline and the planter answers there, this can still read as
            // a reset. The user-facing copy says another device may be the
            // cause, and removing the pairing asks for confirmation.
            Err(e) if is_identity_mismatch(&e) => {
                if self.note_mismatch(peer, epoch) {
                    return (Err(Error::PeerChanged), None);
                }
                if lock(&self.inner.store).get(peer).is_none() {
                    return (Err(Error::UnknownPeer), None);
                }
                return (
                    Err(Error::Transport(
                        "a device with another identity answered for this peer".into(),
                    )),
                    None,
                );
            }
            Err(e) => {
                // It was not reached: a screen should say so until the peer is heard again. However the dial
                // failed (a timeout, nothing to dial, no network), the caller is told that, so a queued file
                // waits for the device instead of failing.
                if matches!(e, Error::Unreachable | Error::Timeout | Error::Transport(_)) {
                    self.note_presence(|p, _| p.dial_failed(*peer));
                    return (Err(Error::Unreachable), None);
                }
                return (Err(e), None);
            }
        };
        let mark = self.track(*peer, &conn);
        // Unpaired while we were dialling: do not use the new connection.
        if lock(&self.inner.store).get(peer).is_none() {
            conn.close(CLOSE_NOT_PAIRED.into(), REASON_UNPAIRED);
            return (Err(Error::UnknownPeer), None);
        }
        let started = async {
            let (send, recv) = conn.open_bi().await.map_err(tx)?;
            Session::start(
                conn.clone(),
                *peer,
                send,
                recv,
                &self.inner.device_name,
                &known.name,
            )
            .await
        }
        .await;
        // Whichever step noticed the peer's close, report why it closed.
        let mut session = match started {
            Ok(s) => s,
            Err(e) => {
                let end = conn.close_reason().map(|r| end_of(&r));
                return (Err(closed_by_peer(&conn, e)), end);
            }
        };
        session.quotas = self.inner.quotas.clone();
        self.note_peer_capabilities(*peer, &session.remote_hello);
        self.follow_name(&mut session).await;
        // Hello is done: only now does it count as connected.
        mark.opened();
        session.mark = Some(mark);
        (Ok(session), None)
    }

    /// Tell the node the device's network changed (a roam, another band, a new address). iroh can't
    /// see this on Android, so the app says so; calling it when nothing changed does no harm.
    pub async fn network_changed(&self) {
        self.inner.endpoint.network_change().await;
    }

    pub async fn shutdown(&self) {
        // Say why first, links included: a link task stopped first would drop its connection with an ordinary
        // close, and closing the endpoint alone reads as one too.
        let conns: Vec<_> = lock(&self.inner.live)
            .drain(..)
            .filter_map(|(_, w)| w.upgrade())
            .collect();
        for c in &conns {
            c.close(CLOSE_GOING_AWAY.into(), b"going away");
        }
        self.stop_links();
        self.stop_discovery();
        self.inner.endpoint.close().await;
    }

    /// Dial a paired peer, recovering from a network change: addresses
    /// learned by discovery and the saved ones are tried together; if none has
    /// answered after [`LOOK_AFTER`], the local network is probed too and what
    /// answers is tried at the same time. Learned addresses are saved only
    /// after the authenticated connection succeeds.
    async fn dial_known(
        &self,
        peer: PeerId,
        saved: &[String],
        first_wait: Duration,
        rediscover: bool,
    ) -> Result<Connection, Error> {
        let try_candidates = |cands: Vec<SocketAddr>, also: &[String], wait: Duration| {
            let mut strs: Vec<String> = cands.iter().map(|a| a.to_string()).collect();
            strs.extend(
                also.iter()
                    .filter(|a| !strs.contains(a))
                    .cloned()
                    .collect::<Vec<_>>(),
            );
            async move {
                match self.dial_for(peer, &strs, SESSION_ALPN, wait).await {
                    Ok(c) => {
                        // Save only the address the authenticated connection
                        // actually uses (QUIC validated it with the peer's key),
                        // never the rest of the batch. It may be neither a
                        // candidate nor saved: iroh can move to a better path.
                        if let Some(used) = used_addr(&c) {
                            self.confirm_addrs(&peer, &[used]).await;
                        }
                        Ok(c)
                    }
                    Err(e) => {
                        // Stale or forged: do not try them again on every connect.
                        self.drop_candidates(&peer, &cands);
                        Err(e)
                    }
                }
            }
        };
        // All paths are tried at once, so a stale or forged candidate costs
        // nothing when a saved address works (and vice versa).
        let cands = self.candidates(&peer);
        let tried = cands.clone();
        let failed = AtomicBool::new(false);
        let first = async {
            let had_candidates = !cands.is_empty();
            let unsaved = has_unsaved_candidate(&cands, saved);
            let mut first = try_candidates(cands, saved, first_wait).await;
            if had_candidates && matches!(&first, Err(e) if is_identity_mismatch(e)) {
                // The wrong key may have come from a planted candidate (any LAN
                // host can send the discovery tag); those were dropped above.
                // Ask the saved addresses alone once. iroh may still send to the
                // planted address (it remembers dialled paths), so from now on
                // this peer's mismatches prove nothing (`Changed::untrusted`).
                if unsaved {
                    self.distrust_mismatches(&peer);
                }
                if !saved.is_empty() {
                    first = try_candidates(Vec::new(), saved, first_wait).await;
                }
            }
            failed.store(first.is_err(), Ordering::SeqCst);
            first
        };
        if !rediscover || lock(&self.inner.discovery).is_none() {
            return first.await;
        }
        // Maybe the network changed: look for the peer while the old address is still being tried.
        let look = async {
            tokio::time::sleep(LOOK_AFTER).await;
            // While a peer is away, every copy or send gets here: probe for it at most every 30 s.
            {
                let mut last = lock(&self.inner.last_probe);
                if last
                    .get(&peer)
                    .is_some_and(|t| t.elapsed() < Duration::from_secs(30))
                {
                    return None;
                }
                last.insert(peer, Instant::now());
            }
            self.rediscover().await;
            let probed = Instant::now();
            loop {
                // While the first try runs, only an address it does not have; once it has failed (its learned
                // addresses dropped), whatever answered is fresh.
                let gave_up = failed.load(Ordering::SeqCst);
                let found: Vec<SocketAddr> = self
                    .candidates(&peer)
                    .into_iter()
                    .filter(|a| gave_up || (!tried.contains(a) && !saved.contains(&a.to_string())))
                    .collect();
                if !found.is_empty() {
                    let unsaved = has_unsaved_candidate(&found, saved);
                    let r = try_candidates(found, &[], Duration::from_secs(10)).await;
                    if matches!(&r, Err(e) if is_identity_mismatch(e)) {
                        // Only learned addresses were asked: the saved ones give their own answer.
                        if unsaved {
                            self.distrust_mismatches(&peer);
                        }
                        return None;
                    }
                    return Some(r);
                }
                if gave_up && probed.elapsed() >= Duration::from_secs(3) {
                    return None;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        };
        first_ok(first, look).await
    }

    async fn dial(&self, peer: PeerId, addrs: &[String], alpn: &[u8]) -> Result<Connection, Error> {
        self.dial_for(peer, addrs, alpn, Duration::from_secs(15))
            .await
    }

    async fn dial_for(
        &self,
        peer: PeerId,
        addrs: &[String],
        alpn: &[u8],
        wait: Duration,
    ) -> Result<Connection, Error> {
        let id = EndpointId::from_bytes(peer.as_bytes()).map_err(tx)?;
        let parts = addrs
            .iter()
            .filter_map(|a| a.parse::<SocketAddr>().ok())
            .map(TransportAddr::Ip);
        let addr = EndpointAddr::from_parts(id, parts);
        tokio::time::timeout(wait, self.inner.endpoint.connect(addr, alpn))
            .await
            .map_err(|_| Error::Unreachable)?
            .map_err(tx)
    }

    async fn accept_loop(self) {
        // Bound the work any LAN host can make us do: a few connections in
        // flight at once; the rest are refused until one finishes.
        let slots = Arc::new(tokio::sync::Semaphore::new(MAX_INCOMING));
        let pair_slots = Arc::new(tokio::sync::Semaphore::new(MAX_PAIRING));
        let pairing_from = Arc::new(Mutex::new(HashSet::new()));
        while let Some(incoming) = self.inner.endpoint.accept().await {
            let Ok(permit) = slots.clone().try_acquire_owned() else {
                drop(incoming);
                continue;
            };
            let node = self.clone();
            let pair_slots = pair_slots.clone();
            let pairing_from = pairing_from.clone();
            // Relays are disabled, so every connection has an IP; anything else would share one source.
            let source = match TransportAddr::from(incoming.remote_addr()) {
                TransportAddr::Ip(a) => a.ip().to_canonical(),
                _ => IpAddr::from([0, 0, 0, 0]),
            };
            tokio::spawn(async move {
                let Ok(Ok(conn)) = tokio::time::timeout(INCOMING_HANDSHAKE, incoming).await else {
                    return;
                };
                let Ok(peer) = PeerId::from_bytes(*conn.remote_id().as_bytes()) else {
                    return;
                };
                if conn.alpn() == PAIR_ALPN {
                    // Pairing is only possible while this device shows a code.
                    if lock(&node.inner.ticket).is_none() {
                        conn.close(CLOSE_PAIR_FAILED.into(), b"not pairing");
                        return;
                    }
                    drop(permit);
                    // One attempt per address: its silent connections cannot fill every pairing slot.
                    // shortcut: a host with two addresses still gets two, and a first attempt that died silently keeps
                    // its address until it times out (about a minute), so an immediate retry reads as busy. Let the
                    // newer attempt take over if either is met in practice.
                    let Some(_from) = PairingFrom::claim(&pairing_from, source) else {
                        conn.close(CLOSE_BUSY.into(), b"busy");
                        return;
                    };
                    let Ok(_pairing) = pair_slots.try_acquire_owned() else {
                        conn.close(CLOSE_BUSY.into(), b"busy");
                        return;
                    };
                    // Time-boxed as a whole: a stalled peer cannot hold the slot for ever.
                    let _ = pairing::within_slot(node.host_pairing(conn, peer)).await;
                } else {
                    // A paired peer is authenticated: free the slot for the
                    // next handshake while its session runs.
                    drop(permit);
                    node.accept_session(conn, peer).await;
                }
            });
        }
    }

    async fn accept_session(&self, conn: Connection, peer: PeerId) {
        // Authorisation happens before any application stream is read.
        let (known, was_removed) = {
            let store = lock(&self.inner.store);
            (store.get(&peer), store.was_removed(&peer))
        };
        let Some(known) = known else {
            // It proved its key in the handshake, so it learns that the person removed it here.
            let reason: &[u8] = if was_removed {
                REASON_UNPAIRED
            } else {
                b"not paired"
            };
            conn.close(CLOSE_NOT_PAIRED.into(), reason);
            return;
        };
        // Away (the PC is paused): refused before Hello, with the reason, so the peer never reads this as a
        // connection and does not keep asking.
        if let Some(reason) = *lock(&self.inner.away) {
            conn.close(CLOSE_GOING_AWAY.into(), reason);
            return;
        }
        // A paired peer may only have so many sessions open at once; the rest are told it is busy.
        let Some(permit) = self.inner.quotas.open_session(peer) else {
            conn.close(CLOSE_BUSY.into(), b"busy");
            return;
        };
        // The slot is held for as long as the connection lives. Watched, not held: holding it would keep a dropped
        // session's connection open. Registered here, while the connection is surely alive (as in `track`).
        let closed = conn.weak_handle().closed();
        tokio::spawn(async move {
            let _ = closed.await;
            drop(permit);
        });
        // The TLS handshake proved it holds the paired key: not changed.
        self.forget_changed(&peer);
        let mark = self.track(peer, &conn);
        // Unpaired between the check above and `track`: `unpair` closed only
        // the connections it could see, not this one.
        if lock(&self.inner.store).get(&peer).is_none() {
            conn.close(CLOSE_NOT_PAIRED.into(), REASON_UNPAIRED);
            return;
        }
        let Ok(Ok((send, recv))) = tokio::time::timeout(HEARTBEAT * 3, conn.accept_bi()).await
        else {
            return;
        };
        if let Ok(mut session) =
            Session::start(conn, peer, send, recv, &self.inner.device_name, &known.name).await
        {
            session.quotas = self.inner.quotas.clone();
            self.note_peer_capabilities(peer, &session.remote_hello);
            self.follow_name(&mut session).await;
            mark.opened();
            session.mark = Some(mark);
            // It proved its key on this address: the next dial from here starts with it.
            if let Some(used) = used_addr(&session.conn) {
                self.confirm_addrs(&peer, &[used]).await;
            }
            // A session the peer opened is a contact: whoever waits for this peer may try it now.
            let _ = self.inner.contact_tx.send(peer);
            let _ = self.inner.sessions.send(session).await;
        }
    }

    async fn host_pairing(&self, conn: Connection, joiner: PeerId) -> Result<(), Error> {
        let fail = |conn: &Connection| conn.close(CLOSE_PAIR_FAILED.into(), b"pairing failed");
        // The joiner is not authenticated yet: every step before the user's
        // decision is time-boxed.
        let (mut send, recv) = tokio::time::timeout(HANDSHAKE_TIMEOUT, conn.accept_bi())
            .await
            .map_err(|_| Error::Timeout)?
            .map_err(tx)?;
        let mut recv = FrameReader::new(recv);
        let first = tokio::time::timeout(HANDSHAKE_TIMEOUT, recv.next::<Pair>())
            .await
            .map_err(|_| Error::Timeout)??;
        let Some(PairMsg::Start(start)) = first.and_then(|p| p.msg) else {
            fail(&conn);
            return Err(Error::Protocol("expected PairStart".into()));
        };
        let started = {
            let mut ticket = lock(&self.inner.ticket);
            let mut limits = lock(&self.inner.bad_tokens);
            // The remote IP is the source; a relayed connection has none, so those share one source.
            let source = used_addr(&conn).map_or(std::net::IpAddr::from([0, 0, 0, 0]), |a| a.ip());
            HostPairing::start(
                &mut ticket,
                &mut limits,
                source,
                self.inner.me,
                joiner,
                &start,
                Instant::now(),
            )
        };
        let (host, mut nonce) = match started {
            Ok(v) => v,
            Err(e) => {
                fail(&conn);
                return Err(e.into());
            }
        };
        nonce.device_name = self.inner.device_name.clone();
        write_frame(&mut send, &Pair::from(PairMsg::Nonce(nonce))).await?;
        let second = tokio::time::timeout(HANDSHAKE_TIMEOUT, recv.next::<Pair>())
            .await
            .map_err(|_| Error::Timeout)??;
        let Some(PairMsg::Reveal(reveal)) = second.and_then(|p| p.msg) else {
            fail(&conn);
            return Err(Error::Protocol("expected PairReveal".into()));
        };
        let sas = match host.reveal(&reveal) {
            Ok(s) => s,
            Err(e) => {
                fail(&conn);
                return Err(e.into());
            }
        };

        let (decide_tx, decide_rx) = oneshot::channel();
        let (done_tx, done_rx) = oneshot::channel();
        let pending = PendingPairing {
            peer: joiner,
            peer_name: pb_identity::clean_peer_name(&start.device_name),
            sas,
            decide: decide_tx,
            done: done_rx,
            conn: conn.clone(),
        };
        if self.inner.pairings.send(pending).await.is_err() {
            fail(&conn);
            return Err(Error::Closed);
        }
        // A joiner that leaves first ends this at once (its prompt is shut
        // through `PendingPairing::withdrawn`).
        let accept = tokio::select! {
            r = tokio::time::timeout(CONFIRM_TIMEOUT, decide_rx) => r.unwrap_or(Ok(false)).unwrap_or(false),
            _ = conn.closed() => false,
        };
        if !accept {
            // The other user learns it now, also when still comparing the codes.
            conn.close(CLOSE_PAIR_FAILED.into(), b"declined");
            let _ = done_tx.send(Err(Error::Rejected));
            return Ok(());
        }
        // The joiner sends its Confirm before reading ours, so read it first:
        // the pairing is then saved (or not) before we answer, and the joiner
        // never believes in a pairing this side failed to save.
        let theirs = tokio::time::timeout(CONFIRM_TIMEOUT, recv.next::<Pair>()).await;
        let remote_ok = matches!(
            theirs,
            Ok(Ok(Some(Pair {
                msg: Some(PairMsg::Confirm(PairConfirm { accepted: true }))
            })))
        );
        let peer = PairedPeer {
            id: joiner,
            name: pb_identity::clean_peer_name(&start.device_name),
            addrs: pb_identity::clean_peer_addrs(&start.addrs),
        };
        let mut result = if remote_ok {
            self.store_try_pin(peer.clone()).await.map(|()| peer)
        } else {
            Err(Error::Rejected)
        };
        let confirmed = write_frame(
            &mut send,
            &Pair::from(PairMsg::Confirm(PairConfirm {
                accepted: result.is_ok(),
            })),
        )
        .await;
        let _ = send.finish();
        // Our finish tells the joiner it may close; wait for that rather than
        // closing abruptly. Its close code says whether it kept the pairing.
        let closed = match confirmed {
            Ok(()) => tokio::time::timeout(Duration::from_secs(5), conn.closed())
                .await
                .ok(),
            Err(_) => None,
        };
        let joiner_lost_it = matches!(
            &closed,
            Some(ConnectionError::ApplicationClosed(c))
                if c.error_code == CLOSE_PAIR_NOT_SAVED.into()
        );
        if let Ok(p) = &result {
            if joiner_lost_it || confirmed.is_err() {
                // The joiner did not get, or could not keep, the pairing:
                // take ours back so neither side is paired alone.
                let _ = self.store_try_remove(p.id).await;
                result = Err(Error::Storage(
                    "the other device could not save the pairing".into(),
                ));
            } else {
                self.forget_changed(&p.id);
            }
        }
        let _ = done_tx.send(result);
        Ok(())
    }
}

/// The one pairing attempt a source address may have running, freed on drop.
struct PairingFrom(Arc<Mutex<HashSet<IpAddr>>>, IpAddr);

impl PairingFrom {
    fn claim(running: &Arc<Mutex<HashSet<IpAddr>>>, from: IpAddr) -> Option<Self> {
        lock(running)
            .insert(from)
            .then(|| Self(running.clone(), from))
    }
}

impl Drop for PairingFrom {
    fn drop(&mut self) {
        lock(&self.0).remove(&self.1);
    }
}

/// Turn a failure on a connection the peer closed into a meaningful error.
/// The direct address a connection is using (the selected path).
fn used_addr(conn: &Connection) -> Option<SocketAddr> {
    let paths = conn.paths();
    let mut any = None;
    for p in paths.iter() {
        if let TransportAddr::Ip(a) = p.remote_addr() {
            if p.is_selected() {
                return Some(*a);
            }
            any.get_or_insert(*a);
        }
    }
    any
}

fn note_presence_in(inner: &Inner, f: impl FnOnce(&mut presence::Presence, u64) -> bool) {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64);
    let changed = {
        let mut p = lock(&inner.presence);
        let before = p.contact_stamp();
        // A newer last contact alone is news too: the apps show "last seen" from it.
        f(&mut p, now) || p.contact_stamp() != before
    };
    if changed {
        inner.presence_tx.send_modify(|n| *n = n.wrapping_add(1));
    }
}

const MARK_PENDING: u8 = 0;
const MARK_OPEN: u8 = 1;
const MARK_ENDED: u8 = 2;

/// One tracked connection's place in [`presence`]: whether it was counted as open, and whether it has ended.
/// The state only changes under the presence lock, so an end that races the Hello is never counted as open.
pub struct ConnMark {
    peer: PeerId,
    state: std::sync::atomic::AtomicU8,
    /// When it counted as open (presence clock), so a later loss can tell whether a newer one opened since.
    opened_ms: std::sync::atomic::AtomicU64,
    inner: std::sync::Weak<Inner>,
}

impl ConnMark {
    /// The connection finished its Hello: it counts as open from now.
    fn opened(&self) {
        use std::sync::atomic::Ordering::SeqCst;
        let Some(inner) = self.inner.upgrade() else {
            return;
        };
        note_presence_in(&inner, |p, now| {
            let first = self
                .state
                .compare_exchange(MARK_PENDING, MARK_OPEN, SeqCst, SeqCst)
                .is_ok();
            if first {
                self.opened_ms.store(now, SeqCst);
            }
            first && p.opened(self.peer, now)
        });
    }

    fn ended(&self, end: presence::End) {
        use std::sync::atomic::Ordering::SeqCst;
        let Some(inner) = self.inner.upgrade() else {
            return;
        };
        note_presence_in(&inner, |p, now| match self.state.swap(MARK_ENDED, SeqCst) {
            MARK_ENDED => false,
            was => {
                let open = was == MARK_OPEN;
                let since = open.then(|| self.opened_ms.load(SeqCst));
                p.closed_since(self.peer, end, open, since, now)
            }
        });
    }

    /// A session's watchdog gave up on the peer: as far as anyone can tell, it is gone.
    fn lost(&self) {
        self.ended(presence::End::Lost);
    }
}

/// The peer said that the person there removed this device.
fn removed_us(reason: &ConnectionError) -> bool {
    matches!(reason, ConnectionError::ApplicationClosed(c)
        if c.error_code == CLOSE_NOT_PAIRED.into() && c.reason.as_ref() == REASON_UNPAIRED)
}

/// How a connection ended, from its close reason.
fn end_of(reason: &ConnectionError) -> presence::End {
    use presence::End;
    match reason {
        ConnectionError::ApplicationClosed(c) => {
            let is = |code: u32| c.error_code == code.into();
            if is(CLOSE_IDLE) {
                End::PeerIdle
            } else if is(CLOSE_GOING_AWAY) || is(CLOSE_DISCONNECTED) {
                End::PeerAway
            } else if is(CLOSE_NOT_PAIRED)
                || is(CLOSE_BUSY)
                || is(CLOSE_INCOMPATIBLE)
                || is(CLOSE_PAIR_FAILED)
                || is(CLOSE_PAIR_NOT_SAVED)
            {
                End::PeerRefused
            } else {
                End::PeerDone
            }
        }
        // The peer's own QUIC stack closed it: it was there to do so.
        ConnectionError::ConnectionClosed(_) => End::PeerDone,
        ConnectionError::LocallyClosed => End::Local,
        _ => End::Lost,
    }
}

/// Marks a dial in flight in [`presence`] until dropped.
struct Dialing<'a>(&'a Node, PeerId);

impl<'a> Dialing<'a> {
    fn begin(node: &'a Node, peer: PeerId) -> Self {
        node.note_presence(|p, _| p.dialing(peer, true));
        Dialing(node, peer)
    }
}

impl Drop for Dialing<'_> {
    fn drop(&mut self) {
        self.0.note_presence(|p, _| p.dialing(self.1, false));
    }
}

fn closed_by_peer(conn: &Connection, fallback: Error) -> Error {
    match conn.close_reason() {
        Some(ConnectionError::ApplicationClosed(c)) if c.error_code == CLOSE_NOT_PAIRED.into() => {
            Error::NotPaired
        }
        Some(ConnectionError::ApplicationClosed(c)) if c.error_code == CLOSE_PAIR_FAILED.into() => {
            Error::Rejected
        }
        Some(ConnectionError::ApplicationClosed(c)) if c.error_code == CLOSE_BUSY.into() => {
            Error::Busy
        }
        Some(ConnectionError::ApplicationClosed(c))
            if c.error_code == CLOSE_INCOMPATIBLE.into() =>
        {
            Error::VersionMismatch(pb_protocol::side_from_close_reason(&c.reason))
        }
        _ => fallback,
    }
}

/// Reads length-prefixed frames from a QUIC stream.
struct FrameReader {
    recv: RecvStream,
    buf: Vec<u8>,
}

impl FrameReader {
    fn new(recv: RecvStream) -> Self {
        Self {
            recv,
            buf: Vec::new(),
        }
    }

    /// Next message, or `None` when the peer finished the stream.
    async fn next<M: Message + Default>(&mut self) -> Result<Option<M>, Error> {
        loop {
            if let Some((msg, used)) =
                decode_frame::<M>(&self.buf).map_err(|e| Error::Protocol(e.to_string()))?
            {
                self.buf.drain(..used);
                return Ok(Some(msg));
            }
            let mut chunk = [0u8; 4096];
            match self.recv.read(&mut chunk).await.map_err(tx)? {
                Some(n) => self.buf.extend_from_slice(&chunk[..n]),
                None if self.buf.is_empty() => return Ok(None),
                None => return Err(Error::Protocol("stream ended mid-frame".into())),
            }
        }
    }
}

async fn write_frame<M: Message>(send: &mut SendStream, msg: &M) -> Result<(), Error> {
    let bytes = encode_frame(msg).map_err(|e| Error::Protocol(e.to_string()))?;
    send.write_all(&bytes).await.map_err(tx)
}

/// An authenticated session with a paired peer.
pub struct Session {
    pub peer: PeerId,
    pub peer_name: String,
    pub remote_hello: Hello,
    conn: Connection,
    send: Arc<tokio::sync::Mutex<SendStream>>,
    recv: FrameReader,
    heartbeat: tokio::task::JoinHandle<()>,
    /// How long `recv` waits for the peer before [`Error::Timeout`].
    watchdog: Duration,
    /// When the peer last sent anything: `recv`'s deadline counts from here,
    /// not from each call, so a `select!` that keeps cancelling `recv` still
    /// notices a silent peer.
    last_rx: Instant,
    /// The node's per-peer quotas, so an app can admit a file offer (see [`Session::offer_permit`]).
    quotas: quota::PeerQuotas,
    /// This connection's place in the node's presence, told when the watchdog gives up on the peer.
    mark: Option<Arc<ConnMark>>,
    /// Set once this session carries device states (see [`link`]).
    sharing: Option<link::Sharing>,
}

impl Session {
    /// Admits a file offer on this session against its peer's quota: at most 30 a minute, and the peer's
    /// in-flight bytes plus this one (plus a safety margin) must fit in `free`, the free bytes on the disk
    /// (see [`files::free_bytes`]). Hold the permit while the file is received. A refusal is the answer to
    /// give: too many requests, or not enough space.
    pub fn offer_permit(
        &self,
        size: u64,
        free: u64,
    ) -> Result<quota::OfferPermit, quota::QuotaRefusal> {
        self.quotas.offer(self.peer, size, free, Instant::now())
    }

    /// [`Session::offer_permit`] for a file offer, batches included (see [`quota::PeerQuotas::offer_file`]): ask
    /// [`quota::OfferPermit::verdict`] what to do with it.
    pub fn admit(
        &self,
        offer: &pb_protocol::control::Offer,
        free: u64,
    ) -> Result<quota::OfferPermit, quota::QuotaRefusal> {
        self.quotas
            .offer_file(self.peer, offer, free, Instant::now())
    }

    /// The person's answer about a whole batch (`Ask::Batch`).
    pub fn answer_batch(&self, id: u64, accept: bool) {
        self.quotas.answer_batch(self.peer, id, accept);
    }

    async fn start(
        conn: Connection,
        peer: PeerId,
        mut send: SendStream,
        recv: RecvStream,
        my_name: &str,
        peer_name: &str,
    ) -> Result<Self, Error> {
        let mut hello = Hello::new(my_name, pb_protocol::local_capabilities());
        hello.unix_time = files::unix_now();
        write_frame(&mut send, &Control::from(ControlMsg::Hello(hello))).await?;
        let mut recv = FrameReader::new(recv);
        let first = tokio::time::timeout(HEARTBEAT * 3, recv.next::<Control>()).await;
        let remote_hello = match first {
            Ok(Ok(Some(Control {
                msg: Some(ControlMsg::Hello(h)),
            }))) => h,
            Ok(Err(e)) => return Err(closed_by_peer(&conn, e)),
            Err(_) => return Err(Error::Timeout),
            _ => return Err(Error::Protocol("expected Hello".into())),
        };
        let local = Hello::new(my_name, Vec::new());
        if let Some(side) = pb_protocol::update_side(&local, &remote_hello) {
            // Its own code: 400 reads as "pairing refused" on the other side. The reason says
            // which device must update, so the other side can name it too.
            conn.close(
                CLOSE_INCOMPATIBLE.into(),
                pb_protocol::close_reason_for(side),
            );
            return Err(Error::VersionMismatch(side));
        }
        let send = Arc::new(tokio::sync::Mutex::new(send));
        let hb_send = send.clone();
        let heartbeat = tokio::spawn(async move {
            let mut seq = 0u64;
            loop {
                tokio::time::sleep(HEARTBEAT).await;
                seq += 1;
                let msg = Control::from(ControlMsg::Heartbeat(Heartbeat { seq }));
                if write_frame(&mut *hb_send.lock().await, &msg).await.is_err() {
                    break;
                }
            }
        });
        Ok(Self {
            peer,
            peer_name: peer_name.to_owned(),
            remote_hello,
            conn,
            send,
            recv,
            heartbeat,
            watchdog: DEFAULT_WATCHDOG,
            last_rx: Instant::now(),
            quotas: quota::PeerQuotas::default(),
            mark: None,
            sharing: None,
        })
    }

    /// Waits this long for a silent peer instead of [`DEFAULT_WATCHDOG`].
    pub fn set_watchdog(&mut self, watchdog: Duration) {
        self.watchdog = watchdog;
    }

    pub async fn send(&self, msg: ControlMsg) -> Result<(), Error> {
        write_frame(&mut *self.send.lock().await, &Control::from(msg)).await
    }

    /// Next application message. Heartbeats are consumed here; silence for the
    /// watchdog (three heartbeat intervals unless set) ends the session with [`Error::Timeout`].
    pub async fn recv(&mut self) -> Result<Option<ControlMsg>, Error> {
        loop {
            let deadline = tokio::time::Instant::from_std(self.last_rx + self.watchdog);
            let next = match tokio::time::timeout_at(deadline, self.recv.next::<Control>()).await {
                Ok(next) => next?,
                Err(_) => {
                    // Silent for the whole watchdog. QUIC may hold the connection for up to a minute more (its
                    // own idle timeout); what is shown must not wait for that.
                    if let Some(m) = &self.mark {
                        m.lost();
                    }
                    self.forget_state();
                    return Err(Error::Timeout);
                }
            };
            self.last_rx = Instant::now();
            match next.map(|c| c.msg) {
                None => return Ok(None),
                Some(Some(ControlMsg::Heartbeat(_))) | Some(None) => continue,
                Some(Some(ControlMsg::DeviceState(s))) => self.heard_state(s),
                Some(Some(m)) => return Ok(Some(m)),
            }
        }
    }

    /// Ends the sending side and waits for the reader's answer. `Ok` only when the reader took what was sent:
    /// [`Error::Declined`] when it refused it, [`Error::Closed`] or [`Error::Timeout`] when it may not have arrived.
    pub async fn finish(self) -> Result<(), Error> {
        self.heartbeat.abort();
        let _ = self.send.lock().await.finish();
        let closed = tokio::time::timeout(CONFIRM, self.conn.closed()).await;
        // A Relay without this capability closes with 0 whether it read or not.
        let older = !self.remote_hello.supports(pb_protocol::CAP_DEVICE_STATE);
        self.conn.close(0u32.into(), b"bye");
        match closed {
            Ok(ConnectionError::ApplicationClosed(c)) => match u64::from(c.error_code) {
                code if code == u64::from(CLOSE_TAKEN) => Ok(()),
                code if code == u64::from(CLOSE_DECLINED) => Err(Error::Declined),
                0 if older => Ok(()),
                _ => Err(Error::Closed),
            },
            Ok(_) => Err(Error::Closed),
            Err(_) => Err(Error::Timeout),
        }
    }

    /// Ends a session this side read to the end and took: the sender's [`Self::finish`] is `Ok`.
    pub fn close_taken(self) {
        self.heartbeat.abort();
        self.conn.close(CLOSE_TAKEN.into(), b"taken");
    }

    /// Ends a session whose content is not allowed here: the sender's [`Self::finish`] says [`Error::Declined`].
    pub fn close_declined(self) {
        self.heartbeat.abort();
        self.conn.close(CLOSE_DECLINED.into(), b"declined");
    }

    /// Ends a link held only while this device's screen is on: the peer reads "still there", not "gone".
    pub fn close_idle(self) {
        self.heartbeat.abort();
        self.conn.close(CLOSE_IDLE.into(), b"idle");
    }
}

/// Ends a session from elsewhere, e.g. the user stops PC control while the
/// input loop owns the [`Session`]. Weak: it does not keep the connection open.
#[derive(Clone)]
pub struct SessionCloser(iroh::endpoint::WeakConnectionHandle);

impl SessionCloser {
    pub fn close(&self, reason: &[u8]) {
        if let Some(c) = self.0.upgrade() {
            c.close(0u32.into(), reason);
        }
    }

    /// Ends it as "going away" (paused, quitting): the other side reads Away and does not ask again by itself.
    pub fn close_going_away(&self, reason: &[u8]) {
        if let Some(c) = self.0.upgrade() {
            c.close(CLOSE_GOING_AWAY.into(), reason);
        }
    }
}

impl Session {
    /// Resolves when the connection closes (either side, or timeout).
    pub async fn closed(&self) {
        let _ = self.conn.closed().await;
    }

    /// How the connection ended, in a few words for a log line, once it has ended (`None` while open).
    pub fn end_word(&self) -> Option<&'static str> {
        use presence::End;
        self.conn.close_reason().map(|r| match end_of(&r) {
            End::PeerIdle => "went idle",
            End::PeerAway => "is going away",
            End::PeerRefused => "refused it",
            End::PeerDone => "closed it",
            End::Local => "closed here",
            End::Lost => "lost (no answer)",
        })
    }

    /// The peer's address on the path this session uses now.
    pub fn remote_addr(&self) -> Option<SocketAddr> {
        used_addr(&self.conn)
    }

    /// A handle that can end this session from another task.
    pub fn closer(&self) -> SessionCloser {
        SessionCloser(self.conn.weak_handle())
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.heartbeat.abort();
        self.forget_state();
    }
}

#[cfg(test)]
mod tests;
