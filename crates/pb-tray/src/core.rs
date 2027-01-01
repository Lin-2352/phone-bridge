//! Platform-independent tray core: owns the node on a small tokio runtime and
//! talks to the UI thread through [`Cmd`] (UI -> core) and [`UiEvent`]
//! (core -> UI). No `unsafe` here.

use crate::pages::home::SessionKind;
use std::{
    collections::HashMap,
    io::Write,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Instant,
};

use pb_identity::{FilePeerStore, PeerId};
use pb_protocol::control::{ClipboardText, ClipboardUpdate, ControlMsg, MAX_CLIPBOARD_TEXT};
use pb_transport::{
    files::{receive_offer_with, Received, TransferOpts, DEFAULT_MAX_FILE},
    quota::{Ask, Verdict},
    Node, NodeConfig, PendingPairing, Session, SharedStore,
};
use sha2::{Digest, Sha256};
use tokio::sync::{mpsc, oneshot};

use crate::transfers as tr;

use crate::settings::Settings;

pub type SharedSettings = Arc<Mutex<Settings>>;

/// Adds an entry to the PC timeline when "Keep history" is on. Metadata only:
/// callers build the entry with the `timeline::*_entry` helpers.
pub fn record(settings: &SharedSettings, peer: &PeerId, mut e: crate::timeline::Entry) {
    e.peer = shown_name(&e.peer);
    e.peer_id = Some(peer.to_string());
    if settings.lock().map(|s| s.keep_history).unwrap_or(false) {
        crate::timeline::with(|t| t.add(e));
        crate::ui::wake_timeline();
    }
}

/// Universal Clipboard echo guard: the hash of the last text we received and
/// the last we sent, so neither side bounces the same text back and forth.
#[derive(Default)]
struct ClipSync {
    text: crate::clip_image::EchoGuard,
    /// The same guard for pictures.
    image: crate::clip_image::ImageGuard,
}

fn clip_hash(text: &str) -> [u8; 32] {
    Sha256::digest(text.as_bytes()).into()
}

/// Rotating pairing codes, like an authenticator: a fresh code every
/// `ROTATE`, each valid a little longer (scan-to-connect grace), and the
/// whole pairing window closes after `ROUNDS` codes.
pub const ROTATE: std::time::Duration = std::time::Duration::from_secs(30);
const CODE_TTL: std::time::Duration = std::time::Duration::from_secs(35);
const ROUNDS: u32 = 4;

/// Paired devices that answered at their saved address as a different device
/// (reinstalled or reset): the transport's flags, copied by
/// [`Cmd::CheckPeers`], unpair and pairing, and per device when a session
/// opens or closes (an incoming session clears the transport's flag).
static CHANGED: Mutex<Vec<PeerId>> = Mutex::new(Vec::new());

/// Where a file that broke mid-transfer is kept so it can continue (M9.2); set once by [`run`].
static RESUME: std::sync::OnceLock<pb_transport::files::Resume> = std::sync::OnceLock::new();

pub fn is_changed(id: &PeerId) -> bool {
    CHANGED.lock().map(|g| g.contains(id)).unwrap_or(false)
}

/// What the phone last said about itself; `None` with no link to it.
pub fn device_state(id: &PeerId) -> Option<pb_protocol::control::DeviceState> {
    NODE.get()?.device_state(id)
}

/// Where the transport's "changed" flags come from: the node (or a test
/// stand-in).
pub(crate) trait ChangedFlags {
    fn changed(&self, id: &PeerId) -> bool;
    fn paired(&self) -> Vec<PeerId>;
}

impl ChangedFlags for Node {
    fn changed(&self, id: &PeerId) -> bool {
        self.peer_changed(id)
    }
    fn paired(&self) -> Vec<PeerId> {
        self.paired_peers().into_iter().map(|p| p.id).collect()
    }
}

/// Tells the UI the cache changed (set once by `run`).
static ON_CHANGED: std::sync::OnceLock<Box<dyn Fn() + Send + Sync>> = std::sync::OnceLock::new();

fn changed_cache() {
    if let Some(f) = ON_CHANGED.get() {
        f();
    }
}

/// Puts `id`'s flag in `cache`; true if that changed it (the UI repaints).
fn set_changed(cache: &mut Vec<PeerId>, id: &PeerId, changed: bool) -> bool {
    let had = cache.contains(id);
    if changed && !had {
        cache.push(*id);
    } else if !changed && had {
        cache.retain(|p| p != id);
    }
    had != changed
}

// Lock order: CHANGED, then the transport's own locks (read inside, so two
// overlapping updates cannot write a stale value last). The transport never
// takes CHANGED, and nothing here takes CHANGED while holding a transport
// lock.

/// Copies the transport's flag for `id` into the cache; the UI repaints if
/// it changed.
fn note_changed(flags: &impl ChangedFlags, id: &PeerId) {
    let changed = {
        let mut g = CHANGED.lock().unwrap_or_else(|p| p.into_inner());
        let now = flags.changed(id);
        set_changed(&mut g, id, now)
    };
    if changed {
        changed_cache();
    }
}

/// Copies every paired device's flag (and drops unpaired ones).
fn refresh_changed(flags: &impl ChangedFlags) {
    let changed = {
        let mut g = CHANGED.lock().unwrap_or_else(|p| p.into_inner());
        let list: Vec<PeerId> = flags
            .paired()
            .into_iter()
            .filter(|id| flags.changed(id))
            .collect();
        let differs = *g != list;
        *g = list;
        differs
    };
    if changed {
        changed_cache();
    }
}

/// Any dial of `peer` (connect, send, open a session): the transport clears
/// its flag when the connection works and sets it on `PeerChanged`, so the
/// note follows the attempt either way. Every tray-side dial goes through
/// here (`every_dial_notes_the_changed_flag`).
pub(crate) async fn dial<T>(
    flags: &impl ChangedFlags,
    peer: &PeerId,
    attempt: impl std::future::Future<Output = T>,
) -> T {
    let r = attempt.await;
    note_changed(flags, peer);
    r
}

/// Runs a session; the note follows the transport when it opens (an
/// incoming session clears the flag) and when it closes.
async fn with_session_notes<T>(
    flags: &impl ChangedFlags,
    peer: &PeerId,
    session: impl std::future::Future<Output = T>,
) -> T {
    note_changed(flags, peer);
    let r = session.await;
    note_changed(flags, peer);
    r
}

/// Paired (again): the transport cleared the device's flag.
fn on_paired(flags: &impl ChangedFlags) {
    refresh_changed(flags);
}

/// What the tray knows about reaching a paired device this run (in memory).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Contact {
    /// Sessions from it open now (each `pump`).
    pub open: u32,
    /// Unix seconds of the last successful exchange.
    pub last_seen: Option<u64>,
    /// How this PC reached it last this run (from the adapter that routes
    /// to the address the exchange used).
    pub path: crate::netpath::Path,
    /// The address its last session used (ruling P18).
    pub addr: Option<std::net::SocketAddr>,
    /// The hardware address seen at `addr` while it was in contact, and the address it was seen at.
    pub mac: Option<(std::net::Ipv4Addr, [u8; 6])>,
    /// The last failed check found it on this network (the same hardware address at `addr`).
    pub here: bool,
    /// The last failed check found this PC's route to `addr` leaving through a VPN tunnel.
    pub own_vpn: bool,
    /// What the last failed check read about this PC's network.
    pub net: crate::diagnose::Net,
    /// It lists the `ring` capability, as far as the last exchange said.
    pub can_ring: bool,
}

/// A link change: "on this network" and "through this PC's VPN" are answers of a failed check, over once it is up.
fn after_link(c: &mut Contact, link: pb_transport::presence::Link) {
    if link == pb_transport::presence::Link::Connected {
        c.here = false;
        c.own_vpn = false;
        c.net = Default::default();
    }
}

/// After a failed check of `id`: is it on this network, and does this PC route it into a VPN? Blocking.
fn neighbor_answer(c: &Contact) -> (bool, bool) {
    let Some(addr) = c.addr else {
        return (false, false);
    };
    if crate::netpath::route_is_tunnel(addr) {
        return (false, true);
    }
    let answer = crate::neighbor::lookup_ip(Some(addr)).and_then(crate::neighbor::hardware_addr);
    (
        crate::neighbor::on_network(c.mac.map(|(_, m)| m), answer),
        false,
    )
}

static CONTACT: Mutex<Vec<(PeerId, Contact)>> = Mutex::new(Vec::new());

/// What the transport knows about each paired phone (pb-transport `presence`), kept by `watch_links`.
static LINKS: Mutex<Vec<pb_transport::presence::LinkInfo>> = Mutex::new(Vec::new());

/// A phone can be reached now when its link reads Connected, or Ready (screen off, answered last time).
/// Away (this PC or the phone paused), Can't reach and nothing known are not.
pub fn link_reachable(link: Option<pb_transport::presence::Link>) -> bool {
    use pb_transport::presence::Link;
    matches!(link, Some(Link::Connected | Link::Ready))
}

#[cfg(test)]
mod declined_tests {
    use super::*;

    #[test]
    fn a_refusal_is_said_for_its_phone_until_it_runs_out() {
        let peer = |n| pb_identity::Identity::from_seed([n; 32]).peer_id();
        let last = Some((peer(1), SessionKind::Camera, 105));
        assert_eq!(
            declined_of(last, peer(1), 104),
            Some((SessionKind::Camera, 105))
        );
        assert_eq!(declined_of(last, peer(1), 105), None);
        assert_eq!(declined_of(last, peer(2), 100), None);
    }
}

#[cfg(test)]
mod neighbor_answer_tests {
    use pb_transport::presence::Link;

    #[test]
    fn only_connected_or_ready_is_reachable() {
        assert!(super::link_reachable(Some(Link::Connected)));
        assert!(super::link_reachable(Some(Link::Ready)));
        assert!(!super::link_reachable(Some(Link::Away)));
        assert!(!super::link_reachable(Some(Link::CantReach)));
        assert!(!super::link_reachable(None));
    }

    /// Part 9: "on this network" is the answer of the last check only; a link that comes up again ends it.
    #[test]
    fn the_answer_goes_when_the_link_changes() {
        let mut c = super::Contact {
            here: true,
            own_vpn: true,
            ..Default::default()
        };
        super::after_link(&mut c, Link::CantReach);
        assert!(c.here && c.own_vpn, "a failed check keeps its answer");
        super::after_link(&mut c, Link::Connected);
        assert!(!c.here && !c.own_vpn);
    }
}

#[cfg(test)]
mod retry_rule_tests {
    /// Review I3: a reconnect to a phone that is no longer paired ends at once (it showed 30 s of "Reconnecting…").
    #[test]
    fn a_reconnect_to_a_removed_phone_gives_up_at_once() {
        assert!(!super::retry_after(&pb_transport::Error::UnknownPeer));
        assert!(!super::retry_after(&pb_transport::Error::Declined));
        assert!(super::retry_after(&pb_transport::Error::Timeout));
    }
}

#[cfg(test)]
mod check_tests {
    use pb_transport::presence::Link;

    /// The PC checks a phone when someone looks; one already Connected needs no dial (and costs the phone nothing).
    #[test]
    fn a_connected_phone_is_not_dialled_to_check_it() {
        assert!(!super::needs_check(Link::Connected));
        // Review I2: Ready is a phone whose screen is off; dialling it every 30 s wakes it for nothing.
        assert!(!super::needs_check(Link::Ready));
        for l in [Link::Unknown, Link::CantReach, Link::Away, Link::Connecting] {
            assert!(super::needs_check(l), "{l:?}");
        }
    }
}

#[cfg(test)]
mod link_line_tests {
    use super::*;
    use pb_transport::presence::{Link, LinkInfo};

    fn info(n: u8, link: Link, at: Option<u64>) -> LinkInfo {
        LinkInfo {
            peer: pb_identity::Identity::from_seed([n; 32]).peer_id(),
            link,
            last_contact_ms: at,
        }
    }

    /// The PC's log says when a phone's link state changes (and only then: a new last contact is no new line).
    #[test]
    fn a_link_line_is_written_only_when_the_state_changes() {
        let old = vec![
            info(1, Link::Ready, Some(1)),
            info(2, Link::Connected, Some(1)),
        ];
        let new = vec![
            info(1, Link::Connected, Some(5)),
            info(2, Link::Connected, Some(9)),
        ];
        let ch = link_changes(&old, &new);
        assert_eq!(ch.len(), 1);
        assert_eq!(ch[0].1, Link::Connected);
        assert!(link_changes(&new, &new).is_empty());
        assert_eq!(
            link_changes(&[], &new).len(),
            2,
            "the first look is a change"
        );
    }
}

#[cfg(test)]
mod retry_slot_tests {
    use super::*;

    fn phone(n: u8) -> PeerId {
        pb_identity::Identity::from_seed([n; 32]).peer_id()
    }

    /// Removing one phone ended another phone's screen or camera reconnect.
    #[tokio::test(flavor = "multi_thread")]
    async fn removing_another_phone_keeps_its_retry() {
        static SLOT: RetrySlot = Mutex::new(None);
        let a = tokio::spawn(std::future::pending::<()>());
        keep_retry(&SLOT, phone(1), a.abort_handle());
        assert!(
            !cancel_retry_for(&SLOT, &phone(2)),
            "not that phone's retry"
        );
        assert!(!a.is_finished() && SLOT.lock().unwrap().is_some());
        assert!(cancel_retry_for(&SLOT, &phone(1)));
        assert!(a.await.unwrap_err().is_cancelled());
    }

    /// Audit c1: a reconnect task is kept so Stop, Pause or a new request can end it; a newer one replaces the old.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_kept_retry_is_cancelled_and_a_newer_one_replaces_it() {
        static SLOT: RetrySlot = Mutex::new(None);
        let a = tokio::spawn(std::future::pending::<()>());
        keep_retry(&SLOT, phone(1), a.abort_handle());
        let b = tokio::spawn(std::future::pending::<()>());
        keep_retry(&SLOT, phone(1), b.abort_handle());
        assert!(
            a.await.unwrap_err().is_cancelled(),
            "the older retry is ended"
        );
        assert!(cancel_retry(&SLOT), "a pending retry was cancelled");
        assert!(!cancel_retry(&SLOT), "nothing left to cancel");
        assert!(b.await.unwrap_err().is_cancelled());
        assert!(SLOT.lock().unwrap().is_none());
    }
}

pub fn link_of(id: &PeerId) -> Option<pb_transport::presence::LinkInfo> {
    LINKS
        .lock()
        .ok()
        .and_then(|g| g.iter().find(|l| l.peer == *id).copied())
}

/// Keeps [`LINKS`] current; the views that show it repaint on their own timer while open.
/// The phones whose link state differs between two looks (a newer last contact alone is no change).
fn link_changes(
    old: &[pb_transport::presence::LinkInfo],
    new: &[pb_transport::presence::LinkInfo],
) -> Vec<(PeerId, pb_transport::presence::Link)> {
    new.iter()
        .filter(|n| !old.iter().any(|o| o.peer == n.peer && o.link == n.link))
        .map(|n| (n.peer, n.link))
        .collect()
}

fn watch_links(node: &Node, log: Log, peers: Peers, ui: Arc<dyn Fn(UiEvent) + Send + Sync>) {
    let node = node.clone();
    let mut changes = node.subscribe_links();
    tokio::spawn(async move {
        loop {
            let now = node.link_states();
            let old = LINKS
                .lock()
                .map(|mut g| std::mem::replace(&mut *g, now.clone()))
                .unwrap_or_default();
            let changed = link_changes(&old, &now);
            for (peer, link) in &changed {
                let name = peers
                    .lock()
                    .ok()
                    .and_then(|g| g.iter().find(|(p, _)| p == peer).map(|(_, n)| n.clone()))
                    .unwrap_or_else(|| "phone".into());
                log.line(&format!("LINK \"{name}\" {link:?}"));
                with_contact(peer, |c| after_link(c, *link));
                // A link this PC dialled has no session of its own to note the path from.
                if *link == pb_transport::presence::Link::Connected && contact(peer).addr.is_none()
                {
                    seen(&node, peer);
                }
            }
            // Home, the flyout and the tooltip read the state when they draw: repaint them now.
            ui(UiEvent::PeersChecked);
            if changes.changed().await.is_err() {
                break;
            }
        }
    });
}

pub fn contact(id: &PeerId) -> Contact {
    CONTACT
        .lock()
        .ok()
        .and_then(|g| g.iter().find(|(p, _)| p == id).map(|(_, c)| c.clone()))
        .unwrap_or_default()
}

/// This PC's route to `id`'s last address leaves through a VPN tunnel (a quick routing-table query).
fn own_vpn_to(id: &PeerId) -> bool {
    let addr = CONTACT
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .iter()
        .find(|(p, _)| p == id)
        .and_then(|(_, c)| c.addr);
    addr.is_some_and(crate::netpath::route_is_tunnel)
}

fn with_contact(id: &PeerId, f: impl FnOnce(&mut Contact)) {
    let mut g = CONTACT.lock().unwrap_or_else(|p| p.into_inner());
    if let Some((_, c)) = g.iter_mut().find(|(p, _)| p == id) {
        f(c);
    } else {
        let mut c = Contact::default();
        f(&mut c);
        g.push((*id, c));
    }
}

/// `id` is in contact now (an exchange worked, or a session runs).
pub fn touch(id: &PeerId) {
    let now = crate::timeline::now_unix();
    with_contact(id, |c| c.last_seen = Some(now));
}

/// An outgoing exchange with `id` worked: stamp it and note the path. A
/// successful dial moves the address it used to the front of the saved
/// list, so that is the address used now.
fn seen(node: &Node, id: &PeerId) {
    let addr = node
        .paired_peers()
        .into_iter()
        .find(|p| p.id == *id)
        .and_then(|p| p.addrs.into_iter().next())
        .and_then(|a| a.parse().ok());
    seen_at(id, addr);
    let rings = node.peer_supports(id, pb_protocol::CAP_RING);
    with_contact(id, |c| c.can_ring = rings);
}

/// The phone asked to ring, and until when it does (its own limit is 60 s).
static RINGING: Mutex<Option<(String, Instant)>> = Mutex::new(None);

/// Whether the phone `id` (hex) is ringing for this PC; `None` for one that cannot be rung.
pub fn ring_state(id: &str) -> Option<bool> {
    let can = CONTACT
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .iter()
        .any(|(p, c)| c.can_ring && p.to_string() == id);
    let ringing = RINGING.lock().unwrap_or_else(|p| p.into_inner());
    can.then(|| {
        ringing
            .as_ref()
            .is_some_and(|(p, until)| p == id && Instant::now() < *until)
    })
}

/// What the PC does after a pairing: asks once about sharing the clipboard, or only says what happened.
fn after_pairing(id: PeerId, name: &str, sharing: bool, included: bool) -> UiEvent {
    if sharing && !included {
        UiEvent::AskShareClipboard {
            id,
            name: name.to_owned(),
        }
    } else {
        UiEvent::Info(paired_notice(name, sharing))
    }
}

/// Whether the phone took an automatic or typed send of a copy, and only then does it go in History. A refusal is
/// said once per phone and kind until it takes one of that kind again; `said` holds those already told.
fn copy_taken(
    said: &mut Vec<(PeerId, bool)>,
    id: PeerId,
    name: &str,
    picture: bool,
    r: &Result<(), pb_transport::Error>,
    ui: &(impl Fn(UiEvent) + ?Sized),
) -> bool {
    match r {
        Ok(()) => said.retain(|m| *m != (id, picture)),
        Err(pb_transport::Error::Declined) if !said.contains(&(id, picture)) => {
            said.push((id, picture));
            // A phone refuses a picture for either switch.
            let why = if picture {
                "the picture. Share clipboard or Share images is off on the phone"
            } else {
                "the copy. Share clipboard is off for this PC on the phone"
            };
            ui(UiEvent::Pill(format!("{name} didn't take {why}"), 8));
        }
        Err(_) => {}
    }
    r.is_ok()
}

/// The phones already told about a refusal.
static REFUSED: Mutex<Vec<(PeerId, bool)>> = Mutex::new(Vec::new());

fn refused() -> std::sync::MutexGuard<'static, Vec<(PeerId, bool)>> {
    REFUSED.lock().unwrap_or_else(|p| p.into_inner())
}

/// Includes one phone in Share clipboard; the others keep what they had.
fn include_clipboard(id: &PeerId) {
    let key = id.to_string();
    update_devices(|d| {
        let mut p = d.perms(&key);
        p.clipboard = true;
        d.set_perms(&key, &p)
    });
}

/// Where this PC's copies go now, for Settings, the tray window and the tray menu.
#[allow(dead_code)] // shown by those screens from task 1.6
pub fn clipboard_reach(
    settings: &SharedSettings,
    phones: &[(PeerId, String)],
) -> crate::clip_access::Reach {
    let (sharing, paused) = settings
        .lock()
        .map(|s| (s.universal_clipboard, s.paused))
        .unwrap_or((false, false));
    crate::clip_access::reach(
        sharing,
        paused,
        phones.iter().map(|(id, name)| {
            let included = clipboard_allowed(settings, &id.to_string(), false, false);
            (name.as_str(), included)
        }),
    )
}

/// The words for a send this PC will not make because the phone is left out.
fn not_shared_with(name: &str) -> String {
    format!("Clipboard isn't shared with {name}. Include it in Settings, Clipboard")
}

/// What a linked phone is told about this PC.
fn told_state(
    path: &crate::netpath::Path,
    battery: Option<u32>,
    charging: bool,
) -> pb_protocol::control::DeviceState {
    pb_protocol::control::DeviceState {
        // Only a shared Wi-Fi's own name means anything on the phone.
        network: match path {
            crate::netpath::Path::Wifi(name) if !name.is_empty() => Some(name.clone()),
            _ => None,
        },
        battery,
        charging,
        notifications: None,
    }
}

/// Keeps what was found for `asked`; true when the contact changed.
fn apply_path(c: &mut Contact, asked: std::net::SocketAddr, path: crate::netpath::Path) -> bool {
    if c.addr.map(|a| a.ip()) != Some(asked.ip()) || c.path == path {
        return false;
    }
    c.path = path;
    true
}

/// The running node, for what is learnt away from its own loop (set once by `run`).
static NODE: std::sync::OnceLock<Node> = std::sync::OnceLock::new();

/// This PC's battery in percent and whether it is charging.
static POWER: Mutex<(Option<u32>, bool)> = Mutex::new((None, false));

/// Only stores: the window thread calls this, and [`tell_phones`] waits on the peer store (send `Cmd::TellPhones`).
pub fn set_power(battery: Option<u32>, charging: bool) {
    *POWER.lock().unwrap_or_else(|p| p.into_inner()) = (battery, charging);
}

/// Tells each paired phone how this PC is; the link sends it on when it differs.
fn tell_phones() {
    let Some(node) = NODE.get() else {
        return;
    };
    let (battery, charging) = *POWER.lock().unwrap_or_else(|p| p.into_inner());
    for p in node.paired_peers() {
        node.set_device_state(&p.id, told_state(&contact(&p.id).path, battery, charging));
    }
}

/// Asks Windows, off this thread, how `addr` is reached and keeps the answer if the phone is still there.
fn look_again(id: PeerId, addr: std::net::SocketAddr) {
    let Ok(rt) = tokio::runtime::Handle::try_current() else {
        return;
    };
    rt.spawn_blocking(move || {
        let mut phone = vec![addr.ip()];
        if let Some(p) = NODE
            .get()
            .and_then(|n| n.paired_peers().into_iter().find(|p| p.id == id))
        {
            phone.extend(
                p.addrs
                    .iter()
                    .filter_map(|a| a.parse::<std::net::SocketAddr>().ok())
                    .map(|a| a.ip()),
            );
        }
        let path = crate::netpath::look(addr, &phone);
        let mut changed = false;
        with_contact(&id, |c| changed = apply_path(c, addr, path));
        // Also when nothing changed here: a new address was already marked unknown, and the phones still hold the
        // old name. A repeat is not sent again.
        tell_phones();
        if changed {
            changed_cache();
        }
    });
}

/// This PC's network changed: phones with a session open are looked up again, the others' answers are dropped.
fn refresh_paths() {
    let all = CONTACT.lock().unwrap_or_else(|p| p.into_inner()).clone();
    for (id, c) in all {
        let Some(addr) = c.addr else {
            continue;
        };
        let linked =
            link_of(&id).is_some_and(|l| l.link == pb_transport::presence::Link::Connected);
        if c.open > 0 || linked {
            look_again(id, addr);
        } else {
            with_contact(&id, |c| c.path = crate::netpath::Path::Unknown);
        }
    }
    tell_phones();
}

/// Contact with `id` over `addr` (when known): stamp it and note the path.
fn seen_at(id: &PeerId, addr: Option<std::net::SocketAddr>) {
    touch(id);
    if let Some(a) = addr {
        let mut ask = None;
        let mut unnamed = false;
        with_contact(id, |c| {
            // The last answer holds while the address is the same.
            if c.addr.map(|x| x.ip()) != Some(a.ip()) {
                c.path = crate::netpath::Path::Unknown;
            }
            unnamed = c.path == crate::netpath::Path::Unknown;
            c.addr = Some(a);
            c.here = false;
            c.own_vpn = false;
            c.net = Default::default();
            // The hardware address at a new address is noted once, while the phone is surely there (ruling P18).
            ask = crate::neighbor::lookup_ip(Some(a))
                .filter(|ip| c.mac.map(|(at, _)| at) != Some(*ip));
        });
        if unnamed {
            look_again(*id, a);
        }
        if let (Some(ip), Ok(rt)) = (ask, tokio::runtime::Handle::try_current()) {
            let id = *id;
            rt.spawn_blocking(move || {
                if let Some(m) = crate::neighbor::hardware_addr(ip) {
                    with_contact(&id, |c| c.mac = Some((ip, m)));
                }
            });
        }
    }
}

/// Counts a session from a phone as open for as long as it lives.
struct OpenSession(PeerId);

impl OpenSession {
    fn new(id: PeerId, addr: Option<std::net::SocketAddr>) -> Self {
        seen_at(&id, addr);
        with_contact(&id, |c| c.open += 1);
        Self(id)
    }
}

impl Drop for OpenSession {
    fn drop(&mut self) {
        touch(&self.0);
        with_contact(&self.0, |c| c.open = c.open.saturating_sub(1));
    }
}

/// A PC -> phone control request still waiting for the phone's answer.
static CONTROL_REQUEST: Mutex<Option<tokio::task::AbortHandle>> = Mutex::new(None);
/// The task that is setting up the camera or waiting for the phone's answer.
static CAMERA_REQUEST: Mutex<Option<tokio::task::AbortHandle>> = Mutex::new(None);
/// The task that is waiting for the phone to accept a screen request.
static SCREEN_REQUEST: Mutex<Option<tokio::task::AbortHandle>> = Mutex::new(None);
/// The reconnect after a dropped screen or camera session (audit c1: kept so Stop, Pause and a new request end it,
/// instead of it closing or replacing a window the person opened since).
static SCREEN_RETRY: RetrySlot = Mutex::new(None);
static CAMERA_RETRY: RetrySlot = Mutex::new(None);

/// The pending reconnect and the phone it dials.
type RetrySlot = Mutex<Option<(PeerId, tokio::task::AbortHandle)>>;

/// A screen or camera session ended by itself: `retry` tries it again, `over` closes what it left.
fn share_ended(
    retries: bool,
    why: String,
    ui: &dyn Fn(UiEvent),
    retry: impl FnOnce(),
    over: impl FnOnce(),
) {
    if retries {
        retry();
        // Nothing else happens until the retry answers: the tray would read "Sharing" all that time.
        ui(UiEvent::PeersChecked);
    } else {
        over();
        ui(UiEvent::Info(why));
    }
}

fn keep_retry(slot: &RetrySlot, peer: PeerId, h: tokio::task::AbortHandle) {
    if let Some((_, old)) = slot
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .replace((peer, h))
    {
        old.abort();
    }
}

/// `true` when a reconnect was pending (its window or camera is then the caller's to close).
fn cancel_retry(slot: &RetrySlot) -> bool {
    end_retry(slot.lock().unwrap_or_else(|p| p.into_inner()).take())
}

/// [`cancel_retry`], only when the pending reconnect is for `peer`.
fn cancel_retry_for(slot: &RetrySlot, peer: &PeerId) -> bool {
    end_retry(
        slot.lock()
            .unwrap_or_else(|p| p.into_inner())
            .take_if(|(p, _)| p == peer),
    )
}

fn end_retry(taken: Option<(PeerId, tokio::task::AbortHandle)>) -> bool {
    taken.is_some_and(|(_, h)| {
        let pending = !h.is_finished();
        h.abort();
        pending
    })
}

/// The phone drives this PC's mouse and keyboard right now.
pub fn phone_controlling() -> bool {
    !phone_control().all.is_empty()
}

/// Whether a check dials this phone: one Connected is known to be there, and one Ready answered last time and has
/// its screen off (its link is idle); dialling it every 30 s would wake it for nothing (review I2).
fn needs_check(l: pb_transport::presence::Link) -> bool {
    !matches!(
        l,
        pb_transport::presence::Link::Connected | pb_transport::presence::Link::Ready
    )
}

/// Whether a screen or camera reconnect tries again after `e`: not when the phone said no, and not for a phone that
/// is no longer paired (review I3).
fn retry_after(e: &pb_transport::Error) -> bool {
    !matches!(
        e,
        pb_transport::Error::Declined
            | pb_transport::Error::UnknownPeer
            | pb_transport::Error::NoSpace
    )
}
/// The "Get phone clipboard" request in flight (one at a time).
static PULL: Mutex<crate::clip_pull::PullState> = Mutex::new(crate::clip_pull::PullState::new());

/// Whether any paired phone would be sent what is copied on this PC now.
pub fn copies_go_somewhere(settings: &SharedSettings, peers: &Peers, image: bool) -> bool {
    let phones = peers.lock().map(|g| g.clone()).unwrap_or_default();
    phones
        .iter()
        .any(|(id, _)| clipboard_allowed(settings, &id.to_string(), false, image))
}

/// Whether a copy of `len` bytes is over `max` and so is not shared; said once per copy, in a pill and the log.
pub fn say_if_too_large(content: &[u8], len: usize, max: usize, log: &Log) -> bool {
    static SAID: std::sync::LazyLock<Mutex<crate::clip_image::EchoGuard>> =
        std::sync::LazyLock::new(Default::default);
    let h = Sha256::digest(content).into();
    let mut said = SAID.lock().unwrap_or_else(|p| p.into_inner());
    if crate::clip_image::over_limit(&mut said, h, len, max, Instant::now()) {
        log.line("CLIPSYNC skipped: the copy is over the size limit");
        crate::ui::pill("Not shared: the copy is too large", 6);
    }
    len > max
}

/// When the automatic request in flight went out; `None` for a key press, whose answer is always wanted.
fn auto_since(pull: &crate::clip_pull::PullState) -> Option<Instant> {
    pull.is_auto().then(|| pull.started_at()).flatten()
}
/// Entries that each remove only themselves.
struct Running<T> {
    next: u64,
    all: Vec<(u64, T)>,
}

impl<T> Running<T> {
    const fn new() -> Self {
        Self {
            next: 0,
            all: Vec::new(),
        }
    }

    fn add(&mut self, v: T) -> u64 {
        self.next += 1;
        self.all.push((self.next, v));
        self.next
    }

    fn remove(&mut self, id: u64) {
        self.all.retain(|(i, _)| *i != id);
    }
}

/// The phone -> PC control sessions running now, so turning the setting off ends every one.
static PHONE_CONTROL: Mutex<Running<pb_transport::SessionCloser>> = Mutex::new(Running::new());

fn phone_control() -> std::sync::MutexGuard<'static, Running<pb_transport::SessionCloser>> {
    PHONE_CONTROL.lock().unwrap_or_else(|p| p.into_inner())
}

/// Pause Relay now (the setting is already on): every open session ends and
/// the requests still waiting for a phone are dropped. The caller stops what
/// lives on the UI side (screen window, control hooks, camera).
/// The answer channel of an incoming-offer dialog. The wait on the core
/// side drops it when the offer is dead; the dialog polls [`alive`].
///
/// [`alive`]: OfferReply::alive
#[derive(Clone)]
pub struct OfferReply(Arc<Mutex<Option<oneshot::Sender<bool>>>>);

impl OfferReply {
    pub fn new(tx: oneshot::Sender<bool>) -> Self {
        Self(Arc::new(Mutex::new(Some(tx))))
    }

    /// True while the core still waits for an answer.
    pub fn alive(&self) -> bool {
        self.0
            .lock()
            .map(|g| g.as_ref().is_some_and(|t| !t.is_closed()))
            .unwrap_or(false)
    }

    /// Deliver the answer; false if the offer is dead or was answered.
    pub fn answer(&self, yes: bool) -> bool {
        let tx = self.0.lock().ok().and_then(|mut g| g.take());
        tx.is_some_and(|t| t.send(yes).is_ok())
    }
}

/// True while the request in `slot` still waits for the phone.
fn request_pending(slot: &Mutex<Option<tokio::task::AbortHandle>>) -> bool {
    slot.lock()
        .unwrap_or_else(|p| p.into_inner())
        .as_ref()
        .is_some_and(|h| !h.is_finished())
}

/// Aborts the request in `slot`; true if one was still waiting.
fn cancel_request(slot: &Mutex<Option<tokio::task::AbortHandle>>) -> bool {
    match slot.lock().unwrap_or_else(|p| p.into_inner()).take() {
        Some(h) if !h.is_finished() => {
            h.abort();
            true
        }
        _ => false,
    }
}

/// A phone-screen request is waiting for the phone's answer (not a window yet).
pub fn screen_pending() -> bool {
    request_pending(&SCREEN_REQUEST)
}

pub fn pause_now() {
    // Transfers first: they end as "Relay is paused" (and tell the peer),
    // not as a vanished connection.
    crate::transfers::cancel_all(crate::transfers::CancelBy::Pause);
    crate::pause::close_all();
    stop_phone_control();
    cancel_retry(&SCREEN_RETRY);
    cancel_retry(&CAMERA_RETRY);
    for slot in [&CONTROL_REQUEST, &CAMERA_REQUEST, &SCREEN_REQUEST] {
        if let Some(h) = slot.lock().unwrap_or_else(|p| p.into_inner()).take() {
            h.abort();
        }
    }
}

/// End phone -> PC control now (the user turned "Let my phone control this PC" off).
pub fn stop_phone_control() {
    let all = std::mem::take(&mut phone_control().all);
    for (_, c) in all {
        c.close(b"stopped on the PC");
    }
}

pub enum Cmd {
    /// `Some(reason)`: refuse new sessions and close open ones as "going away" (paused, or the PC is going to
    /// sleep); `None`: back, and a discovery probe so the phones' links come back at once.
    Away(Option<&'static [u8]>),
    /// This PC's own network changed (P15): look for the phones again.
    NetworkChanged,
    /// Ring the phone (hex id), or stop it.
    Ring(String, bool),
    Pair,
    /// Try each paired device once, to learn which ones answer as someone else now.
    CheckPeers,
    /// The user closed the QR window: kill the current code now.
    CancelPair,
    /// The clipboard's text, to the phone with this id (hex), or to the default phone.
    SendClipboard(Option<String>, String),
    /// Files chosen in the dialog, dropped on the flyout, or sent via Explorer.
    /// To the phone with this id (hex), or to the default phone.
    SendFiles(Option<String>, Vec<PathBuf>),
    /// Queue: the next file waits (the one sending finishes).
    QueuePause,
    /// Queue: send what waits, phone by phone.
    QueueResume,
    /// Queue: take one waiting file out (it is not sending, so nothing to cancel on the wire).
    QueueRemove {
        peer: String,
        id: u64,
    },
    /// Queue: hold one file (a file already sending is stopped and kept with its token; the rest go on).
    QueueHold {
        peer: String,
        id: u64,
    },
    /// Queue: hold the file being sent from this path to this phone (a Transfers row knows no queue id).
    QueueHoldPath {
        peer: String,
        path: PathBuf,
    },
    /// Queue: let a held file go again.
    QueueRelease {
        peer: String,
        id: u64,
    },
    /// Queue: cancel everything, what waits and what sends.
    QueueCancelAll,
    /// "Get phone clipboard" (hotkey or menu): ask the default phone for what it has copied.
    /// Ask the phone for its clipboard. `auto`: the PC asks by itself when its user comes back to it, and stays
    /// quiet when there is nothing to say; `pc_changed_ago_ms` is how long ago the PC's own clipboard changed.
    PullClipboard {
        auto: bool,
        pc_changed_ago_ms: u64,
    },
    /// The local clipboard changed (from the clipboard listener).
    ClipboardChanged {
        text: String,
        sensitive: bool,
    },
    /// The local clipboard holds a new picture (PNG bytes).
    ClipboardImageChanged {
        png: Vec<u8>,
    },
    /// Start driving the phone with this PC's mouse and keyboard.
    ControlPhone,
    /// Show a phone's screen in a window: the phone with this id (hex), or the default one.
    ShowScreen(Option<String>),
    /// Give up on a phone-screen request the phone has not answered yet.
    CancelScreen,
    /// Use the phone's camera as a webcam on this PC.
    /// The camera of this phone (`None`: the default one).
    StartCamera(Option<String>),
    /// Stop the phone camera (and remove the virtual camera).
    StopCamera,
    /// Start audio sharing in this direction (the PC dials).
    /// Audio with this phone (`None`: the default one).
    StartAudio(crate::audio_state::Dir, Option<String>),
    /// Stop or cancel audio sharing in this direction.
    StopAudio(crate::audio_state::Dir),
    /// Switch the phone camera's lens (front or back).
    SwitchCameraLens,
    /// Install the camera again (one UAC prompt), then forget the start error.
    RepairCamera,
    /// Remove the camera from this PC (stop, sweep, one UAC prompt).
    RemoveCamera,
    /// Text or a link shared from Windows (share sheet).
    SendText {
        text: String,
        link: bool,
        /// The phone's id (hex); `None`: the default phone.
        to: Option<String>,
    },
    Decide {
        id: u64,
        accept: bool,
    },
    Unpair(PeerId),
    /// What this PC says about itself changed: tell the phones, away from the window thread.
    TellPhones,
    /// Include one phone in Share clipboard.
    IncludeClipboard {
        id: PeerId,
    },
    /// The name this PC shows for a phone; blank goes back to the phone's own.
    Rename {
        id: PeerId,
        name: String,
    },
    /// Remove a phone here too when the person removed this PC on it.
    FollowRemoval(bool),
    /// Act on a phone notification (from a toast).
    NotifyAction {
        peer: PeerId,
        key: String,
        kind: pb_protocol::control::NotifyActionKind,
        index: u32,
        text: String,
    },
}

pub enum UiEvent {
    /// A phone asked for a start: send this, as the PC's own button does.
    PhoneAsks(Cmd),
    /// A phone just paired while Share clipboard is on: share with it too?
    AskShareClipboard {
        id: PeerId,
        name: String,
    },
    /// The person removed this PC on that phone; `removed`: the phone is removed here too.
    RemovedByPhone {
        id: PeerId,
        name: String,
        removed: bool,
    },
    Ready {
        fingerprint: String,
        /// Something to tell the user once at start (a taken discovery port).
        note: Option<&'static str>,
    },
    /// New QR code; `closes_in` is the time left for the whole pairing window.
    Code {
        code: String,
        refresh_in: std::time::Duration,
        closes_in: std::time::Duration,
    },
    /// Pairing window ended without anyone joining.
    PairingClosed,
    Sas {
        id: u64,
        peer_name: String,
        sas: String,
    },
    /// The comparison can no longer be answered (the phone left, or Relay went away): close that prompt and say
    /// `why`.
    SasWithdrawn {
        id: u64,
        why: &'static str,
    },
    Clipboard {
        peer_id: String,
        from: String,
        text: String,
        sensitive: bool,
    },
    /// Text shared from the phone's share sheet: offered on a toast with
    /// Copy; on the clipboard at once only with "Copy shared text
    /// automatically".
    SharedText {
        from: String,
        text: String,
    },
    /// A link shared from the other device: offered to open, clipboard untouched.
    Link {
        from: String,
        url: String,
    },
    /// Control-phone session accepted; the UI installs its input hooks.
    ControlReady {
        name: String,
        sender: pb_transport::input::InputSender,
    },
    /// Universal Clipboard: text copied on the other device.
    RemoteClipboard {
        peer_id: String,
        pulled: bool,
        from: String,
        text: String,
        sensitive: bool,
    },
    /// Universal Clipboard: a picture copied on the other device (PNG bytes).
    RemoteImage {
        peer_id: String,
        from: String,
        png: Vec<u8>,
    },
    FileReceived {
        from: String,
        path: PathBuf,
        size: u64,
        /// For a whole set: what it is called, and the save folder.
        set: Option<(String, PathBuf)>,
    },
    /// A phone wants to control this PC and the user has not allowed it yet.
    AskControl {
        from: String,
        /// The asking phone's id (hex): "Always allow" is stored for this phone.
        peer_id: String,
        reply: oneshot::Sender<bool>,
    },
    /// Ask the user whether to accept (only when auto-accept is off). The
    /// dialog closes itself when `reply` is no longer alive (timed out,
    /// paused, the phone went away).
    IncomingOffer {
        from: String,
        /// The offering phone's id (hex).
        peer_id: String,
        /// The question may offer "Always accept from this phone" (an ordinary file from a phone not yet
        /// accepted automatically).
        can_always: bool,
        name: String,
        size: u64,
        /// Where it would be saved.
        folder: PathBuf,
        reply: OfferReply,
    },
    /// The paired devices' "reinstalled or reset" notes may differ now (a
    /// check finished, or a session opened or closed): the UI repaints.
    PeersChecked,
    Info(String),
    /// A text that did not leave, to put back where it was typed.
    TextNotSent(String),
    /// A phone is shown under another name now (old, new).
    Renamed(String, String),
    /// A pill only (no balloon), asked for from a thread that is not the UI thread.
    Pill(String, u32),
    /// A phone notification arrived (or was re-sent quietly).
    Notify {
        peer: PeerId,
        /// The session's device name (the Timeline row names it).
        from: String,
        n: Box<pb_protocol::control::Notification>,
        logo: Option<PathBuf>,
        picture: Option<PathBuf>,
    },
    NotifyRemoved {
        peer: PeerId,
        key: String,
    },
    /// The keys active on that phone; toasts for any others go.
    NotifySync {
        peer: PeerId,
        keys: Vec<String>,
    },
    /// Ask whether to play this PC's audio on the phone (when the Settings
    /// toggle does not skip the question). The dialog closes itself when
    /// `reply` is no longer alive.
    AskAudioShare {
        from: String,
        /// The asking phone's id (hex): "Always play" is stored for this phone.
        peer_id: String,
        reply: OfferReply,
    },
    /// An audio session started, ended or is being asked for: repaint.
    AudioChanged,
    /// The request for audio is waiting: show this on the pill only (no
    /// balloon, it would outlive the question).
    AudioAsking(String),
    /// The wait is over (started or cancelled): the pill goes.
    AudioAskEnded,
    /// The phone shares its screen: the "Asking…" pill goes.
    ScreenShown,
    /// The phone-screen window's Pin changed (to remember it).
    ScreenPinned(bool),
    ScreenDim(bool),
    ScreenTouch(bool),
    /// Files dropped on the phone-screen window.
    ScreenFiles(Vec<PathBuf>),
    /// An action on a toast did not work on the phone.
    NotifyActionFailed {
        reason: String,
        /// The reply text, so the user does not lose it.
        reply: Option<String>,
    },
}

pub struct Options {
    pub dir: PathBuf,
    pub port: u16,
    pub name: String,
    pub pair_on_start: bool,
}

/// What this PC remembers per phone, shared with the UI thread (set once by [`run`]).
static DEVICES: std::sync::OnceLock<(Arc<Mutex<crate::devices::DeviceStore>>, PathBuf)> =
    std::sync::OnceLock::new();

fn devices_not_saved(e: &std::io::Error) {
    crate::applog::emit(crate::applog::error(
        "devices",
        &format!("the phones' permissions were not saved: {e}"),
    ));
    // A permission the person just turned off would be on again at the next start: say so (b5).
    crate::ui::pill(
        "Couldn't save the phone's permissions. Relay keeps trying; until it can, a restart may bring the old ones back.",
        8,
    );
}

/// Runs `f` on the per-phone store and saves it when `f` returns true (something changed).
pub fn update_devices(f: impl FnOnce(&mut crate::devices::DeviceStore) -> bool) -> bool {
    let Some((store, path)) = DEVICES.get() else {
        return false;
    };
    let Ok(mut g) = store.lock() else {
        return false;
    };
    let changed = f(&mut g);
    drop(g);
    if changed {
        keep_saved(
            store,
            path,
            std::time::Duration::from_secs(10),
            devices_not_saved,
        );
    }
    changed
}

/// Removes the phone's record with its "Always" rights. A record left on disk would hand them to the next pairing.
fn forget_device(
    store: &Arc<Mutex<crate::devices::DeviceStore>>,
    path: &std::path::Path,
    id: &str,
    wait: std::time::Duration,
    failed: impl FnOnce(&std::io::Error),
) {
    let changed = store.lock().is_ok_and(|mut g| g.forget(id));
    if changed {
        keep_saved(store, path, wait, failed);
    }
}

/// The last chance before the process ends: permissions still not on disk are written now.
pub fn save_unsaved_devices() {
    if DEVICES_UNSAVED.load(std::sync::atomic::Ordering::SeqCst) {
        update_devices(|_| true);
    }
}

/// Set while the phones' permissions are not on disk (a thread is trying again).
static DEVICES_UNSAVED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Writes the per-phone store. A failed write is tried again every `wait` until it lands, by one thread at a time;
/// `failed` hears of the first failure of such a run. True when this write worked.
fn keep_saved(
    store: &Arc<Mutex<crate::devices::DeviceStore>>,
    path: &std::path::Path,
    wait: std::time::Duration,
    failed: impl FnOnce(&std::io::Error),
) -> bool {
    use std::sync::atomic::Ordering::SeqCst;
    let Ok(g) = store.lock() else {
        return false;
    };
    let Err(e) = g.save(path) else {
        DEVICES_UNSAVED.store(false, SeqCst);
        return true;
    };
    // Set under the store's lock: the retry thread clears it under the same lock, so no failure slips between.
    if DEVICES_UNSAVED.swap(true, SeqCst) {
        return false;
    }
    drop(g);
    failed(&e);
    // A store that could not be read at start is never written over: trying again cannot help.
    if store.lock().is_ok_and(|g| g.save_blocked()) {
        return false;
    }
    let (store, path) = (store.clone(), path.to_path_buf());
    std::thread::spawn(move || {
        let mut pause = wait;
        loop {
            std::thread::sleep(pause);
            // Slower each time, to six times the first wait.
            pause = (pause * 2).min(wait * 6);
            let Ok(g) = store.lock() else {
                return;
            };
            if !DEVICES_UNSAVED.load(SeqCst) {
                return;
            }
            if g.save(&path).is_ok() {
                DEVICES_UNSAVED.store(false, SeqCst);
                return;
            }
        }
    });
    false
}

/// Removes the half-received files in `dir` that were last written before `before`.
fn sweep_partials(dir: &std::path::Path, before: std::time::SystemTime) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let older = e
            .metadata()
            .and_then(|m| m.modified())
            .is_ok_and(|t| t < before);
        if name.starts_with('.') && name.contains(".partial-") && older {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

fn globals_of(s: &crate::settings::Settings) -> crate::devices::Globals {
    crate::devices::Globals {
        allow_control: s.allow_control,
        audio_skip_confirm: s.audio_skip_confirm_pc_to_phone,
        clipboard: s.universal_clipboard,
        notifications: s.notify_enabled,
        auto_accept: s.auto_accept,
    }
}

pub(crate) const SETTINGS_NOT_SAVED: &str =
    "Couldn't save settings. They apply now but will be lost when Relay restarts.";

/// Copies the old global switches to phones with no permissions of their own, on an install that has not done it yet.
fn migrate_globals(
    d: &mut crate::devices::DeviceStore,
    paired: &[String],
    s: &mut crate::settings::Settings,
) -> bool {
    let mut changed = false;
    if !s.perms_moved {
        let g = globals_of(s);
        changed |= d.migrate(paired, &g);
        changed |= d.migrate_clipboard_grant(paired, g.clipboard);
    }
    // Not marked while nothing could be copied: no phone to copy to, or the device file is not writable.
    s.perms_moved |= !paired.is_empty() && !d.save_blocked();
    changed
}

/// Gives every phone paired before per-phone permissions existed the old global switches, once, as the core
/// starts and before anything mirrors the globals (after that the globals mean "some phone has it", not the old
/// value). A phone that is still unmarked after this reads as closed.
pub fn migrate_paired_at_start(settings: &SharedSettings, paired: &[String]) {
    // A copy, so that the settings are never held while the device store is.
    let Ok(mut copy) = settings.lock().map(|s| s.clone()) else {
        return;
    };
    update_devices(|d| migrate_globals(d, paired, &mut copy));
    if let Ok(mut s) = settings.lock() {
        s.perms_moved = copy.perms_moved;
    }
    sync_mirror(settings);
}

/// This phone's permissions. Read only: a phone paired before M8 was migrated at start, a phone paired since was
/// marked with fresh defaults, and anything else reads as closed.
/// "Always allow" / "Always play" answered in a PC question: stored for that phone only (ruling P5).
pub fn remember_always(settings: &SharedSettings, peer_hex: &str, control: bool) {
    update_devices(|d| {
        let mut p = d.perms(peer_hex);
        if control {
            p.control = crate::devices::control_after(true, p.control);
        } else {
            p.audio_skip_confirm = true;
        }
        d.set_perms(peer_hex, &p)
    });
    sync_mirror(settings);
}

/// "Always accept from this phone", answered on an incoming file: stored for that phone only.
pub fn remember_auto_accept(settings: &SharedSettings, peer_hex: &str) {
    update_devices(|d| d.remember_auto_accept(peer_hex));
    sync_mirror(settings);
}

pub fn perms_of(_settings: &SharedSettings, id: &str) -> crate::devices::DevicePerms {
    DEVICES
        .get()
        .and_then(|(d, _)| d.lock().ok())
        .map(|d| d.perms(id))
        .unwrap_or_default()
}

/// What the PC tells its user right after a pairing it does not have to ask about (see [`after_pairing`]). A phone
/// paired now starts with the clipboard closed (THREAT_MODEL "Fresh devices start closed").
pub fn paired_notice(name: &str, share_clipboard_on: bool) -> String {
    if share_clipboard_on {
        format!("Paired with {name}.")
    } else {
        format!("Paired with {name}. Share clipboard is off: turn it on to include this phone, and allow it for this PC on the phone")
    }
}

/// Re-read authority at admission and delivery; queued data never preserves a revoked grant.
pub fn clipboard_allowed(settings: &SharedSettings, id: &str, explicit: bool, image: bool) -> bool {
    let Ok((sharing, paused, images)) = settings
        .lock()
        .map(|s| (s.universal_clipboard, s.paused, s.share_images))
    else {
        return false;
    };
    let access = crate::clip_access::Access {
        sharing,
        paused,
        images,
        peer: perms_of(settings, id).clipboard,
    };
    if image {
        access.image()
    } else {
        access.text(explicit)
    }
}

/// Keeps the global "control" and "auto-accept" switches (shown in the menu and Settings) equal to "some phone has
/// it on", so what the UI shows is what will happen.
pub fn sync_mirror(settings: &SharedSettings) {
    let (control, auto) = DEVICES
        .get()
        .and_then(|(d, _)| d.lock().ok())
        .map(|d| d.mirror_flags())
        .unwrap_or((false, false));
    if let Ok(mut s) = settings.lock() {
        s.allow_control = control;
        s.auto_accept = auto;
    }
}

/// Changes one permission for every paired phone (the global switches in the menu and Settings), then refreshes the
/// mirror. Phones from before per-phone permissions are migrated first, so none loses what it had.
pub fn set_all_perms(
    settings: &SharedSettings,
    paired: &[String],
    f: impl Fn(&mut crate::devices::DevicePerms),
) {
    update_devices(|d| {
        let mut changed = false;
        for id in paired {
            changed |= d.mark_new(id);
            let mut p = d.perms(id);
            f(&mut p);
            changed |= d.set_perms(id, &p);
        }
        changed
    });
    sync_mirror(settings);
}

/// Said when the phone chosen for a send was removed meanwhile.
const CHOSEN_GONE: &str = "That phone is no longer paired, so nothing was sent";

/// The phone a send goes to: `chosen` (hex) while it is still paired, never another one in its place; with none
/// chosen, [`default_target`]. The error is what to tell the person.
fn send_target(
    peers: &Peers,
    settings: &SharedSettings,
    chosen: Option<&str>,
) -> Result<(PeerId, String), &'static str> {
    let Some(want) = chosen else {
        return default_target(peers, settings).ok_or("Pair a phone first");
    };
    let g = peers.lock().map_err(|_| CHOSEN_GONE)?;
    let found = g.iter().find(|(id, _)| id.to_string() == want).cloned();
    found.ok_or(CHOSEN_GONE)
}

/// The phone things go to when none is chosen: the saved default while it is still paired, otherwise the first.
fn default_target(peers: &Peers, settings: &SharedSettings) -> Option<(PeerId, String)> {
    let saved = settings
        .lock()
        .map(|s| s.default_device.clone())
        .unwrap_or_default();
    let g = peers.lock().ok()?;
    let ids: Vec<String> = g.iter().map(|(id, _)| id.to_string()).collect();
    crate::devices::default_position(&ids, &saved).and_then(|i| g.get(i).cloned())
}

/// The phone each screen, camera and control session was asked of (audio keeps its own).
static SESSION_PHONE: Mutex<[Option<PeerId>; 3]> = Mutex::new([None, None, None]);
pub const SCREEN_PHONE: usize = 0;
pub const CAMERA_PHONE: usize = 1;
pub const CONTROL_PHONE: usize = 2;

pub fn session_phone(which: usize) -> Option<PeerId> {
    SESSION_PHONE.lock().unwrap_or_else(|p| p.into_inner())[which]
}

/// How long Home says that the phone refused a start.
const DECLINED_FOR_S: u64 = 5;
/// The start a phone refused last, and until when (Unix seconds) to say so.
static DECLINED: Mutex<Option<(PeerId, SessionKind, u64)>> = Mutex::new(None);
/// When the screen and camera shares began (Unix seconds), by `SCREEN_PHONE` and `CAMERA_PHONE`: the screen's
/// window opens with no event of its own to time it by, and a stopped camera posts none.
static STARTED: [std::sync::atomic::AtomicU64; 2] =
    [const { std::sync::atomic::AtomicU64::new(0) }; 2];

pub fn started_at(which: usize) -> u64 {
    STARTED[which].load(std::sync::atomic::Ordering::Relaxed)
}

fn note_started(which: usize) {
    STARTED[which].store(
        crate::timeline::now_unix(),
        std::sync::atomic::Ordering::Relaxed,
    );
}

pub(crate) fn note_declined(id: PeerId, kind: SessionKind) {
    let until = crate::timeline::now_unix() + DECLINED_FOR_S;
    *DECLINED.lock().unwrap_or_else(|p| p.into_inner()) = Some((id, kind, until));
}

/// The refusal to say for the phone `shown` at `now`.
fn declined_of(
    last: Option<(PeerId, SessionKind, u64)>,
    shown: PeerId,
    now: u64,
) -> Option<(SessionKind, u64)> {
    last.filter(|(id, _, until)| *id == shown && *until > now)
        .map(|(_, kind, until)| (kind, until))
}

pub fn declined(shown: PeerId, now: u64) -> Option<(SessionKind, u64)> {
    declined_of(
        *DECLINED.lock().unwrap_or_else(|p| p.into_inner()),
        shown,
        now,
    )
}

pub(crate) fn clear_declined(kind: SessionKind) {
    DECLINED
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .take_if(|d| d.1 == kind);
}

fn set_session_phone(which: usize, id: PeerId) {
    // A new start of the same kind takes the old refusal back.
    let kind = [
        SessionKind::Screen,
        SessionKind::Camera,
        SessionKind::Control,
    ][which];
    clear_declined(kind);
    SESSION_PHONE.lock().unwrap_or_else(|p| p.into_inner())[which] = Some(id);
}

/// Paired devices, readable by the UI to build its menu.
pub type Peers = Arc<Mutex<Vec<(PeerId, String)>>>;

/// Whether a queued file whose send failed with `e` waits for the phone instead of failing: the phone was never
/// reached (off, away, another network) or asked for a moment. Not a timeout: an unanswered prompt also ends in one.
fn keeps_its_place(e: &pb_transport::Error) -> bool {
    matches!(
        e,
        pb_transport::Error::Unreachable | pb_transport::Error::Busy
    )
}

/// The phone a retried send goes to: the one it was meant for, by id, or none.
fn retry_target(peers: &[(PeerId, String)], id: &str) -> Option<(PeerId, String)> {
    peers.iter().find(|(i, _)| i.to_string() == id).cloned()
}

#[cfg(test)]
mod log_rotation_tests {
    use super::*;

    /// tray.log was appended to for ever (Part 12, B4). At start a log over the limit becomes tray.old.log, the
    /// one before it goes, and a new log starts.
    #[test]
    fn a_large_tray_log_is_rotated_at_start() {
        let d = std::env::temp_dir().join(format!("pb-log-rot-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let log = d.join("tray.log");
        std::fs::write(d.join("tray.old.log"), b"older").unwrap();
        std::fs::write(&log, vec![b'x'; 100]).unwrap();
        assert!(!rotate_if_large(&log, 1000), "small: kept");
        assert!(rotate_if_large(&log, 50));
        assert!(!log.exists());
        assert_eq!(std::fs::read(d.join("tray.old.log")).unwrap().len(), 100);
        assert!(!rotate_if_large(&d.join("missing.log"), 50));
        let _ = std::fs::remove_dir_all(&d);
    }
}

#[cfg(test)]
mod queue_file_tests {
    use super::*;

    /// A queue.txt that could not be read was replaced by an empty queue at the next save: the waiting files and
    /// their resume tokens were gone (Part 12, B1). It is kept beside as queue.bad.txt; a missing one is no error.
    #[test]
    fn a_queue_that_cannot_be_read_is_not_overwritten() {
        let d = std::env::temp_dir().join(format!("pb-queue-bad-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let f = d.join("queue.txt");
        std::fs::write(&f, [0xFF, 0xFE, 0x00, 0x80]).unwrap();
        let (q, note, save_to) = load_queue_file(&f);
        assert_eq!(
            save_to.as_deref(),
            Some(f.as_path()),
            "set aside, so saving is safe"
        );
        assert!(q.peers_with_waiting().is_empty());
        assert!(note.is_some_and(|n| n.contains("queue.bad.txt")));
        assert_eq!(
            std::fs::read(d.join("queue.bad.txt")).unwrap(),
            [0xFF, 0xFE, 0x00, 0x80]
        );
        assert!(!f.exists());
        let (_, none, _) = load_queue_file(&d.join("missing.txt"));
        assert!(none.is_none());
        let _ = std::fs::remove_dir_all(&d);
    }

    /// When it cannot be set aside either, the next save must not write an empty queue over it.
    #[test]
    fn a_queue_that_cannot_be_set_aside_is_never_saved_over() {
        let d = std::env::temp_dir().join(format!("pb-queue-stuck-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        // A folder with something in it where the copy would go: the rename fails.
        std::fs::create_dir_all(d.join("queue.bad.txt")).unwrap();
        std::fs::write(d.join("queue.bad.txt").join("x"), b"x").unwrap();
        let f = d.join("queue.txt");
        std::fs::write(&f, [0xFF, 0xFE, 0x00, 0x80]).unwrap();
        let (_, note, save_to) = load_queue_file(&f);
        assert!(note.is_some());
        assert_eq!(save_to, None);
        assert!(
            queue_notice(save_to.as_deref()).is_some(),
            "the person is told"
        );
        assert!(queue_notice(Some(f.as_path())).is_none());
        assert_eq!(std::fs::read(&f).unwrap(), [0xFF, 0xFE, 0x00, 0x80]);
        let _ = std::fs::remove_dir_all(&d);
    }
}

#[cfg(test)]
mod retry_target_tests {
    use super::*;

    /// The phone went away (off, out of range): the rest of the queue failed within seconds and queue.txt was
    /// emptied (Part 12, T2). A file the phone was never reached for keeps its place; a refusal still fails.
    #[test]
    fn a_file_for_a_phone_that_is_not_there_keeps_its_place() {
        use pb_transport::Error;
        assert!(keeps_its_place(&Error::Unreachable));
        assert!(keeps_its_place(&Error::Busy));
        assert!(!keeps_its_place(&Error::Declined));
        assert!(!keeps_its_place(&Error::TooLarge));
        assert!(
            !keeps_its_place(&Error::Timeout),
            "an unanswered prompt is not re-offered"
        );
    }

    fn peer(n: u8) -> PeerId {
        pb_identity::Identity::from_seed([n; 32]).peer_id()
    }

    /// By id: two phones of one model carry one name, and a phone can be renamed.
    #[test]
    fn a_retry_never_goes_to_another_phone() {
        let peers = vec![
            (peer(1), "RMX3561".to_owned()),
            (peer(2), "RMX3561".to_owned()),
        ];
        assert_eq!(
            retry_target(&peers, &peer(2).to_string()).map(|(i, _)| i),
            Some(peer(2))
        );
        assert_eq!(retry_target(&peers, &peer(3).to_string()), None);
        assert_eq!(retry_target(&[], &peer(1).to_string()), None);
    }
}

#[cfg(test)]
mod queue_missing_phone_tests {
    use super::*;
    use pb_identity::PeerStore as _;

    /// A file for a phone that is not there keeps its place and is listed once, with one notice (Part 12, T2: its
    /// failed row, Retry button and all, stayed beside the waiting file, and two notices said two things).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_file_for_a_missing_phone_is_listed_once_and_said_once() {
        const NAME: &str = "Missing phone (queue test)";
        let d = std::env::temp_dir().join(format!("pb-queue-missing-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let file = d.join("relay-test-missing.bin");
        std::fs::write(&file, b"abc").unwrap();
        // A paired phone with no address to try.
        let phone = pb_identity::Identity::from_seed([0xE7; 32]).peer_id();
        let mut peers = pb_identity::MemoryPeerStore::default();
        peers.pin(pb_identity::PairedPeer {
            id: phone,
            name: NAME.into(),
            addrs: Vec::new(),
        });
        let store: SharedStore = Arc::new(Mutex::new(peers));
        let (node, _events) = Node::bind(
            &pb_identity::Identity::from_seed([0xE6; 32]),
            store,
            NodeConfig {
                device_name: "PC".into(),
                port: None,
                discovery_port: None,
                tuning: Default::default(),
            },
        )
        .await
        .unwrap();
        let key = phone.to_string();
        queues()
            .lock()
            .unwrap()
            .of(&key)
            .enqueue(file.clone(), "relay-test-missing.bin".into(), 3, [7; 16])
            .unwrap();
        let said = Mutex::new(Vec::new());
        drain_queue(
            &node,
            &phone,
            NAME,
            &Log::open(d.join("tray.log")),
            &|e| {
                if let UiEvent::Info(t) = e {
                    said.lock().unwrap().push(t);
                }
            },
            &SharedSettings::default(),
        )
        .await;
        let said = said.into_inner().unwrap();
        let rows: Vec<_> = crate::transfers::rows()
            .into_iter()
            .filter(|r| r.peer == NAME)
            .collect();
        assert!(
            rows.is_empty(),
            "the queue lists the file, not a failed row too: {} left",
            rows.len()
        );
        assert_eq!(said.len(), 1, "{said:#?}");
        assert!(said[0].contains("its files wait"), "{said:#?}");
        let mut q = queues().lock().unwrap();
        let queue = q.of(&key);
        assert!(queue.is_paused());
        assert_eq!(queue.rows().len(), 1);
        queue.clear_waiting();
        drop(q);
        let _ = std::fs::remove_dir_all(&d);
    }
}

/// Append-only log for diagnosis. Never receives clipboard content that was
/// marked sensitive.
#[derive(Clone)]
pub struct Log(Arc<Mutex<Option<std::fs::File>>>, Instant);

/// tray.log over this size is set aside at start (as tray.old.log, one kept).
pub const MAX_TRAY_LOG: u64 = 5 * 1024 * 1024;

/// Renames `path` to `<stem>.old.<ext>` (replacing the one there) when it is over `max` bytes. True when it did.
fn rotate_if_large(path: &std::path::Path, max: u64) -> bool {
    let big = std::fs::metadata(path).is_ok_and(|m| m.len() > max);
    if !big {
        return false;
    }
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("log");
    let ext = path.extension().and_then(|s| s.to_str()).unwrap_or("log");
    let old = path.with_file_name(format!("{stem}.old.{ext}"));
    let _ = std::fs::remove_file(&old);
    std::fs::rename(path, &old).is_ok()
}

/// Every device and file name in a log line is quoted: what the quotes hold is cut to what
/// [`pb_log::redact_name`] keeps. A line naming a file and a device is cut at its ` to "` or ` from "`, so the
/// sizes between them stay; otherwise first quote to last, so a quote inside a name leaks nothing.
/// A `test-hooks` build (never shipped) keeps the names for the local harness and the speed scripts.
fn redact_quoted(msg: &str) -> String {
    if cfg!(feature = "test-hooks") {
        return msg.to_string();
    }
    let joint = [" to \"", " from \""]
        .iter()
        .filter_map(|j| msg.rfind(j))
        .max()
        .unwrap_or(msg.len());
    let cut = |part: &str| match (part.find('"'), part.rfind('"')) {
        (Some(a), Some(b)) if a < b => format!(
            "{}{}{}",
            &part[..=a],
            pb_log::redact_name(&part[a + 1..b]),
            &part[b..]
        ),
        _ => part.to_string(),
    };
    cut(&msg[..joint]) + &cut(&msg[joint..])
}

impl Log {
    pub fn open(path: PathBuf) -> Self {
        let rotated = rotate_if_large(&path, MAX_TRAY_LOG);
        let f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .ok();
        let log = Self(Arc::new(Mutex::new(f)), Instant::now());
        if rotated {
            log.line("LOG the previous log was over 5 MB: it is kept as tray.old.log");
        }
        log
    }

    pub fn line(&self, msg: &str) {
        // The file gets the cut line; the structured log gets the line as it is, and cuts names itself.
        let shown = redact_quoted(msg);
        if let Ok(mut g) = self.0.lock() {
            if let Some(f) = g.as_mut() {
                let _ = writeln!(f, "[{:>8.3}] {shown}", self.1.elapsed().as_secs_f64());
                let _ = f.flush();
            }
        }
        crate::applog::from_line(msg);
    }
}

/// The transport keeps a paired phone's current name: take it over when this session brought a new one.
fn follow_name(node: &Node, peers: &Peers, s: &Session, ui: &(impl Fn(UiEvent) + ?Sized)) {
    let known = |g: &Vec<(PeerId, String)>| {
        g.iter()
            .any(|(id, name)| *id == s.peer && *name == shown_name(&s.peer_name))
    };
    if !peers.lock().is_ok_and(|g| known(&g)) {
        refresh(node, peers);
        ui(UiEvent::PeersChecked);
    }
}

/// (name the phone gives, name given to it here), for events that carry only the former.
static NICKNAMES: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());

pub fn shown_name(own: &str) -> String {
    let g = NICKNAMES.lock().unwrap_or_else(|p| p.into_inner());
    g.iter()
        .find(|(o, _)| o == own)
        .map_or_else(|| own.to_owned(), |(_, n)| n.clone())
}

fn nickname(id: &PeerId) -> Option<String> {
    let (store, _) = DEVICES.get()?;
    store.lock().ok()?.nickname(&id.to_string())
}

fn refresh(node: &Node, peers: &Peers) {
    let paired = node.paired_peers();
    if let Ok(mut g) = CONTACT.lock() {
        g.retain(|(id, _)| paired.iter().any(|p| p.id == *id));
    }
    let mut renamed = Vec::new();
    let list = paired
        .into_iter()
        .map(|p| match nickname(&p.id) {
            Some(n) => {
                renamed.push((p.name, n.clone()));
                (p.id, n)
            }
            None => (p.id, p.name),
        })
        .collect();
    *NICKNAMES.lock().unwrap_or_else(|p| p.into_inner()) = renamed;
    if let Ok(mut g) = peers.lock() {
        *g = list;
    }
}

/// Run the core until the command channel closes. `ui` must be cheap and
/// thread-safe (it posts a message to the UI thread).
pub async fn run(
    opts: Options,
    mut cmds: mpsc::UnboundedReceiver<Cmd>,
    peers: Peers,
    settings: SharedSettings,
    log: Log,
    ui: impl Fn(UiEvent) + Send + Sync + 'static,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let ui = Arc::new(ui);
    // The "reinstalled or reset" notes changed: the windows repaint.
    let _ = ON_CHANGED.set(Box::new({
        let ui = ui.clone();
        move || ui(UiEvent::PeersChecked)
    }));
    std::fs::create_dir_all(&opts.dir)?;
    // Files that were waiting when Relay last closed come back paused; the user resumes them.
    let qfile = opts.dir.join("queue.txt");
    let (loaded, note, save_to) = load_queue_file(&qfile);
    if let Ok(mut q) = queues().lock() {
        *q = loaded;
    }
    if let Some(n) = note {
        log.line(&n);
    }
    if let Some(t) = queue_notice(save_to.as_deref()) {
        ui(UiEvent::Info(t.into()));
    }
    if let Some(f) = save_to {
        let _ = QUEUE_FILE.set(f);
    }
    // Kept partial files live in the data folder (private to this account), never in the save folder.
    match pb_transport::files::Resume::open(&opts.dir.join("partials")) {
        Ok(resume) => {
            // Received files stay in the save folder here, so one deleted since is not "already saved".
            resume
                .store
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .files_stay();
            let _ = RESUME.set(resume);
        }
        Err(e) => log.line(&format!("RESUME partial store unavailable: {e}")),
    }
    // A virtual camera a crash left behind goes now (nothing is streaming).
    if crate::camera_register::is_registered() {
        let log = log.clone();
        std::thread::spawn(move || {
            crate::camera_device::sweep_leftovers(&|m| log.line(m));
            crate::camera::clear_frames();
        });
    }
    // Partial files left by a tray that was killed mid-transfer. On a thread of its own: the save folder
    // can be on a drive that takes long to answer, and the start must not wait for it.
    if let Ok(dir) = settings.lock().map(|s| s.save_dir.clone()) {
        let started = std::time::SystemTime::now();
        std::thread::spawn(move || sweep_partials(&dir, started));
    }
    // Toast images of a previous run are dropped here.
    let images = Arc::new(ToastImages::new(opts.dir.join("toast-images")));
    // What this PC remembers per paired device (their Relay version, for now).
    let devices_path = opts.dir.join("devices.txt");
    let loaded = crate::devices::DeviceStore::load(&devices_path);
    if loaded.save_blocked() {
        log.line("DEVICES couldn't be read: every phone is treated as closed this run, devices.txt left unchanged");
    }
    let devices = Arc::new(Mutex::new(loaded));
    let _ = DEVICES.set((devices.clone(), devices_path.clone()));
    let identity = pb_identity::vault::open_identity(&opts.dir, &pb_platform_win_wrapper())?;
    let store: SharedStore = Arc::new(Mutex::new(FilePeerStore::open(opts.dir.join("peers.txt"))?));
    // A taken port (another app, or a Windows excluded range) falls back to one the system picks.
    let (node, mut ev) = Node::bind_or_any(
        &identity,
        store,
        NodeConfig {
            device_name: opts.name.clone(),
            port: Some(opts.port),
            discovery_port: Some(pb_transport::discovery::DISCOVERY_PORT),
            tuning: Default::default(),
        },
    )
    .await?;
    // Which peers speak keyed discovery lives next to the peer list (never inside it).
    node.set_discovery2_path(opts.dir.join("discovery2.txt"));
    // Peers may have moved to a new network since we last saw them. The probe is also what tells a phone whose
    // link waits for this PC that it is back.
    tokio::spawn({
        let node = node.clone();
        async move { node.rediscover().await }
    });
    let _ = NODE.set(node.clone());
    tell_phones();
    watch_links(&node, log.clone(), peers.clone(), ui.clone());
    node.set_follow_removal(settings.lock().map(|s| s.follow_removal).unwrap_or(false));
    // Started paused: peers read this PC as away until it is resumed.
    if settings.lock().map(|s| s.paused).unwrap_or(false) {
        node.set_away(Some(b"paused"));
    }
    log.line(&format!(
        "READY id={} port={} discovery={}",
        node.peer_id(),
        node.port(),
        node.discovery_active()
    ));
    refresh(&node, &peers);
    {
        let ids: Vec<String> = peers
            .lock()
            .map(|g| g.iter().map(|(i, _)| i.to_string()).collect())
            .unwrap_or_default();
        let marked = || settings.lock().is_ok_and(|s| s.perms_moved);
        let before = marked();
        migrate_paired_at_start(&settings, &ids);
        if marked() != before {
            let path = opts.dir.join("settings.txt");
            if let Err(e) = crate::settings::save_shared(&settings, &path) {
                log.line(&format!("SETTINGS save failed: {e}"));
                ui(UiEvent::Info(SETTINGS_NOT_SAVED.into()));
            }
        }
    }
    // Retry in the transfer window restarts a failed or cancelled send.
    {
        let (node, log, ui, settings, peers, rt) = (
            node.clone(),
            log.clone(),
            ui.clone(),
            settings.clone(),
            peers.clone(),
            tokio::runtime::Handle::current(),
        );
        crate::transfers::set_retry_handler(Box::new(move |row, _cancel, info| {
            use crate::transfers as tr;
            if settings.lock().map(|s| s.paused).unwrap_or(false) {
                tr::cancel(row, tr::CancelBy::Pause);
                ui(UiEvent::Info("Relay is paused".into()));
                return;
            }
            let target = peers
                .lock()
                .ok()
                .and_then(|g| retry_target(&g, &info.peer_id));
            let Some((id, name)) = target else {
                tr::cancel(row, tr::CancelBy::User);
                ui(UiEvent::Info(format!(
                    "{} is no longer paired with this PC: send the file again from Home",
                    info.peer
                )));
                return;
            };
            if let Some(retry) = info.set {
                let again = retry.fresh.then(new_set_id);
                if let Ok(mut q) = queues().lock() {
                    q.of(&id.to_string()).retry_set(retry.set, again);
                }
                send_sets().insert(again.unwrap_or(retry.set), row);
                if queue_paused() {
                    tr::forget(row);
                }
                save_queues();
                let (node, log, ui, settings) =
                    (node.clone(), log.clone(), ui.clone(), settings.clone());
                rt.spawn(async move {
                    drain_queue(&node, &id, &name, &log, &*ui, &settings).await;
                });
                return;
            }
            // The same token as the failed attempt, so the phone's kept bytes are used.
            let token = retry_tokens()
                .lock()
                .ok()
                .and_then(|t| t.get(&(info.peer_id.clone(), info.path.clone())).copied())
                .unwrap_or_else(pb_transport::files::new_resume_token);
            let (node, log, ui, settings) =
                (node.clone(), log.clone(), ui.clone(), settings.clone());
            rt.spawn(async move {
                let path = info.path.clone();
                // Only the size: a file that can't be read any more says so when its turn comes.
                let size = tokio::task::spawn_blocking(move || {
                    std::fs::metadata(path).map_or(0, |m| m.len())
                })
                .await
                .unwrap_or(0);
                let file = crate::queue::Found {
                    path: info.path,
                    name: info.name.clone(),
                    size,
                    modified: 0,
                    folder: String::new(),
                };
                let added = queues().lock().ok().map(|mut q| {
                    let queue = q.of(&id.to_string());
                    let added = queue.send_again(file, token);
                    (added, queue.is_paused())
                });
                let (mut waiting, mut full) = (Vec::new(), Vec::new());
                match added {
                    Some((Ok(()), paused)) => {
                        // The queue lists it now: the old row would show it twice.
                        tr::forget(row);
                        if paused {
                            waiting.push(info.name);
                        }
                    }
                    _ => {
                        tr::cancel(row, tr::CancelBy::User);
                        full.push(info.name);
                    }
                }
                for text in queue_notices(&name, &waiting, &full) {
                    ui(UiEvent::Info(text));
                }
                save_queues();
                drain_queue(&node, &id, &name, &log, &*ui, &settings).await;
            });
        }));
    }
    ui(UiEvent::Ready {
        fingerprint: node.peer_id().fingerprint(),
        note: crate::strings::discovery_note(node.discovery_active()),
    });
    let clip: Arc<Mutex<ClipSync>> = Arc::default();
    // Ask each phone once what notifications it has (quiet copies and the
    // active keys), so toasts left from before match the phone again.
    let start_paused = settings.lock().map(|s| s.paused).unwrap_or(false);
    for p in node.paired_peers().into_iter().filter(|_| !start_paused) {
        let (node, peers, log, ui, settings, clip, images) = (
            node.clone(),
            peers.clone(),
            log.clone(),
            ui.clone(),
            settings.clone(),
            clip.clone(),
            images.clone(),
        );
        tokio::spawn(async move {
            match dial(&node, &p.id, node.notify_sync_request(&p.id)).await {
                // An older phone app never answers: do not keep the session
                // (and its heartbeats) open.
                Ok(s) => {
                    seen(&node, &p.id);
                    follow_name(&node, &peers, &s, &*ui);
                    let closer = s.closer();
                    let pumped = pump(s, node.clone(), log, ui, settings, clip, images);
                    if tokio::time::timeout(std::time::Duration::from_secs(30), pumped)
                        .await
                        .is_err()
                    {
                        closer.close(b"sync timeout");
                    }
                }
                Err(e) => log.line(&format!("NOTIFY sync with \"{}\" skipped: {e}", p.name)),
            }
        });
    }

    let mut pending: HashMap<u64, PendingPairing> = HashMap::new();
    let mut next_id = 0u64;
    // Ids of pairing prompts whose phone has left.
    let (gone_tx, mut gone_rx) = tokio::sync::mpsc::unbounded_channel::<u64>();
    let mut rotation: Option<tokio::task::JoinHandle<()>> = None;
    if opts.pair_on_start {
        rotation = Some(start_rotation(&node, &log, &ui));
    }
    let mut held = crate::pause::Held::default();
    let mut replay = std::collections::VecDeque::new();
    loop {
        tokio::select! {
            cmd = async {
                match replay.pop_front() {
                    Some(c) => Some(c),
                    None => cmds.recv().await,
                }
            } => match cmd {
                None => break,
                // Paused: nothing talks to a phone.
                Some(c) if crate::pause::needs_network(&c)
                    && settings.lock().map(|s| s.paused).unwrap_or(false) =>
                {
                    if let Some(reason) = crate::pause::clipboard_drop_log(&c) {
                        log.line(reason);
                    }
                    if let Some(words) = held.refuse(c) {
                        ui(UiEvent::Info(words.into()));
                    }
                }
                Some(Cmd::Pair) => {
                    if let Some(r) = rotation.take() {
                        r.abort();
                    }
                    rotation = Some(start_rotation(&node, &log, &ui));
                }
                Some(Cmd::CancelPair) => {
                    if let Some(r) = rotation.take() {
                        r.abort();
                        node.close_pairing();
                        log.line("PAIRING window closed by user; code revoked");
                    }
                }
                Some(Cmd::Decide { id, accept }) => {
                    if accept && !pending.contains_key(&id) {
                        // Paused or asleep while the yes was on its way (Windows Hello can take a while).
                        ui(UiEvent::Info("Pairing was cancelled".into()));
                    }
                    if let Some(p) = pending.remove(&id) {
                        let accept = crate::pause::pairing_answer(accept, settings.lock().map(|s| s.paused).unwrap_or(true));
                        let (node, peers, log, ui, settings) = (node.clone(), peers.clone(), log.clone(), ui.clone(), settings.clone());
                        tokio::spawn(async move {
                            match p.decide(accept).await {
                                Ok(peer) => {
                                    log.line(&format!("PAIRED {} \"{}\"", peer.id, peer.name));
                                    // A phone paired now starts from fresh defaults, never from the old global switches.
                                    update_devices(|d| d.mark_new(&peer.id.to_string()));
                                    refused().retain(|m| m.0 != peer.id);
                                    // The all-phones switches show the phones paired now.
                                    sync_mirror(&settings);
                                    on_paired(&node);
                                    refresh(&node, &peers);
                                    tell_phones();
                                    let sharing = settings.lock().map(|s| s.universal_clipboard).unwrap_or(false);
                                    let included = perms_of(&settings, &peer.id.to_string()).clipboard;
                                    ui(after_pairing(peer.id, &peer.name, sharing, included));
                                }
                                Err(e) => {
                                    log.line(&format!("PAIRING not completed: {e}"));
                                    ui(UiEvent::Info(format!("Pairing not completed: {e}")));
                                }
                            }
                        });
                    } else if accept {
                        ui(UiEvent::Info("Pairing was cancelled before your answer".into()));
                    }
                }
                Some(Cmd::Away(reason)) => {
                    node.set_away(reason);
                    if reason.is_none() {
                        replay = held.take();
                    }
                    // A comparison still on screen is answered no: Relay away must leave nothing to confirm.
                    if let Some(why) = reason {
                        for (id, p) in pending.drain() {
                            log.line(&format!("PAIRING prompt {id} refused: Relay is going away"));
                            ui(UiEvent::SasWithdrawn { id, why: crate::pause::pairing_withdrawn_text(why) });
                            tokio::spawn(p.decide(false));
                        }
                    }
                    if reason.is_none() {
                        // Back (unpaused, resumed): tell the phones. Repeated, because at resume the network may not
                        // be up for the first probe and a lost probe would leave a phone reading Away (audit, Part 8).
                        let node = node.clone();
                        tokio::spawn(async move {
                            // At 0, 5 and 20 s (the waits add up).
                            for wait in [0u64, 5, 15] {
                                tokio::time::sleep(std::time::Duration::from_secs(wait)).await;
                                node.rediscover().await;
                                // A network change while paused was dropped: the old names may not hold.
                                refresh_paths();
                            }
                        });
                    }
                }
                Some(Cmd::Ring(to, on)) => {
                    let known = peers.lock().map(|g| g.clone()).unwrap_or_default();
                    let Some((id, name)) = known.into_iter().find(|(i, _)| i.to_string() == to) else {
                        continue;
                    };
                    let (node, ui) = (node.clone(), ui.clone());
                    tokio::spawn(async move {
                        match node.ring(&id, on).await {
                            Ok(()) => {
                                let until = Instant::now() + std::time::Duration::from_secs(60);
                                *RINGING.lock().unwrap_or_else(|p| p.into_inner()) =
                                    on.then(|| (id.to_string(), until));
                                ui(UiEvent::PeersChecked);
                            }
                            Err(pb_transport::Error::Declined) => ui(UiEvent::Info(format!(
                                "{name} doesn't let this PC ring it. Turn on Ring my phone on the phone"
                            ))),
                            Err(_) => ui(UiEvent::Info(format!("Couldn't reach {name} to ring it"))),
                        }
                    });
                }
                Some(Cmd::NetworkChanged) => {
                    log.line("NETWORK this PC's network changed: looking for the phones");
                    // What was read about the old network says nothing about this one.
                    for (_, c) in CONTACT.lock().unwrap_or_else(|p| p.into_inner()).iter_mut() {
                        c.net = Default::default();
                    }
                    let node = node.clone();
                    tokio::spawn(async move {
                        // At once, and again after the new network has settled (a DHCP lease can take seconds).
                        for wait in [0u64, 5] {
                            tokio::time::sleep(std::time::Duration::from_secs(wait)).await;
                            node.rediscover().await;
                            refresh_paths();
                        }
                    });
                }
                Some(Cmd::CheckPeers) => {
                    let targets: Vec<PeerId> = peers.lock().map(|g| g.iter().map(|(id, _)| *id).collect()).unwrap_or_default();
                    let (node, ui, log) = (node.clone(), ui.clone(), log.clone());
                    tokio::spawn(async move {
                        for id in targets {
                            if !needs_check(link_of(&id).map_or(pb_transport::presence::Link::Unknown, |l| l.link)) {
                                continue;
                            }
                            // Only the outcome matters: the node records it.
                            // One capped dial: a phone that does not answer reads Not connected (finding b8), where
                            // a dropped dial would have left the Ready from before.
                            if let Ok(Ok(_)) = tokio::time::timeout(std::time::Duration::from_secs(6), dial(&node, &id, node.check_peer(&id, std::time::Duration::from_secs(4)))).await {
                                seen(&node, &id);
                            } else {
                                // Ruling P18: is the phone on this network although Relay there did not answer?
                                let c = contact(&id);
                                let (here, own_vpn, net) = tokio::task::spawn_blocking(move || {
                                    let (here, own_vpn) = neighbor_answer(&c);
                                    (here, own_vpn, crate::diagnose::read(c.addr))
                                })
                                .await
                                .unwrap_or_default();
                                let before = contact(&id);
                                if (before.here, before.own_vpn) != (here, own_vpn) {
                                    log.line(&format!("CHECK phone on this network={here} via this PC's VPN={own_vpn}"));
                                }
                                with_contact(&id, |c| {
                                    c.here = here;
                                    c.own_vpn = own_vpn;
                                    c.net = net;
                                });
                            }
                        }
                        refresh_changed(&node);
                        ui(UiEvent::PeersChecked);
                    });
                }
                Some(Cmd::FollowRemoval(on)) => node.set_follow_removal(on),
                Some(Cmd::Rename { id, name }) => {
                    let named = |peers: &Peers| {
                        let g = peers.lock().ok()?;
                        g.iter().find(|(p, _)| *p == id).map(|(_, n)| n.clone())
                    };
                    let old = named(&peers);
                    update_devices(|d| d.set_nickname(&id.to_string(), &name));
                    refresh(&node, &peers);
                    if let (Some(old), Some(new)) = (old, named(&peers)) {
                        if old != new {
                            ui(UiEvent::Renamed(old, new));
                        }
                    }
                    ui(UiEvent::PeersChecked);
                }
                Some(Cmd::TellPhones) => tell_phones(),
                Some(Cmd::IncludeClipboard { id }) => include_clipboard(&id),
                Some(Cmd::Unpair(id)) => {
                    // A local stop first: removing the device must not read as a lost link. Only what is with that phone.
                    crate::audio::stop_peer(&id);
                    // Nor may a screen or camera reconnect keep dialling a phone that is gone (review M11), and its
                    // window or camera must not stay up saying "Reconnecting…" (audit, Part 8).
                    if cancel_retry_for(&SCREEN_RETRY, &id) {
                        crate::screen_window::close();
                    }
                    if cancel_retry_for(&CAMERA_RETRY, &id) {
                        tokio::task::spawn_blocking(crate::camera::stop);
                    }
                    match node.try_unpair(&id) {
                        Ok(removed) => {
                            refresh_changed(&node);
                            log.line(&format!("UNPAIRED {id}"));
                            refused().retain(|m| m.0 != id);
                            if let Some(r) = RESUME.get() {
                                r.store.lock().unwrap_or_else(|p| p.into_inner()).forget_peer(id);
                            }
                            if let Ok(mut q) = queues().lock() {
                                q.forget(&id.to_string());
                            }
                            save_queues();
                            forget_device(&devices, &devices_path, &id.to_string(), std::time::Duration::from_secs(10), devices_not_saved);
                            // The all-phones switches stop counting the phone that is gone.
                            sync_mirror(&settings);
                            refresh(&node, &peers);
                            // If it was the default device, the next one by name takes over (or none).
                            let rest: Vec<(String, String)> = peers
                                .lock()
                                .map(|g| g.iter().map(|(i, n)| (i.to_string(), n.clone())).collect())
                                .unwrap_or_default();
                            let moved = settings.lock().is_ok_and(|mut s| {
                                let next = crate::devices::default_after_removal(
                                    &rest,
                                    &id.to_string(),
                                    &s.default_device,
                                );
                                let moved = next != s.default_device;
                                s.default_device = next;
                                moved
                            });
                            if moved {
                                let path = opts.dir.join("settings.txt");
                                if let Err(e) = crate::settings::save_shared(&settings, &path) {
                                    log.line(&format!("SETTINGS default phone not saved: {e}"));
                                    ui(UiEvent::Info(SETTINGS_NOT_SAVED.into()));
                                }
                            }
                            // Its toasts go with it.
                            ui(UiEvent::NotifySync { peer: id, keys: Vec::new() });
                            // Already gone when the phone removed this PC: that has its own message, saying why.
                            if removed {
                                ui(UiEvent::Info("Device removed".into()));
                            }
                        }
                        Err(e) => {
                            // Not saved: the device is still paired.
                            log.line(&format!("UNPAIR {id} failed: {e}"));
                            refresh(&node, &peers);
                            ui(UiEvent::Info(format!("Couldn't remove the device: {e}")));
                        }
                    }
                }
                Some(Cmd::NotifyAction { peer, key, kind, index, text }) => {
                    let name = peers
                        .lock()
                        .ok()
                        .and_then(|g| g.iter().find(|(id, _)| *id == peer).map(|(_, n)| n.clone()))
                        .unwrap_or_else(|| "your phone".into());
                    let (node, log, ui) = (node.clone(), log.clone(), ui.clone());
                    tokio::spawn(async move {
                        let reply = (kind == pb_protocol::control::NotifyActionKind::Reply).then(|| text.clone());
                        let action = pb_protocol::control::NotifyAction {
                            id: 0,
                            key: key.clone(),
                            kind: kind as i32,
                            index,
                            text,
                        };
                        let r = dial(&node, &peer, node.notify_action(&peer, action)).await;
                        let hash = pb_transport::notify::key_hash(&key);
                        if r.is_ok() {
                            seen(&node, &peer);
                        }
                        match r {
                            Ok(res) if res.ok => log.line(&format!("NOTIFY action {kind:?} key={hash} ok=true")),
                            Ok(res) => {
                                log.line(&format!("NOTIFY action {kind:?} key={hash} ok=false"));
                                // A clear that found nothing to clear is no news, above all after a pause.
                                if kind != pb_protocol::control::NotifyActionKind::Dismiss {
                                    ui(UiEvent::NotifyActionFailed { reason: res.reason, reply });
                                }
                            }
                            // A clear made while the phone is away fails quietly.
                            Err(e) if kind == pb_protocol::control::NotifyActionKind::Dismiss => {
                                log.line(&format!("NOTIFY action {kind:?} key={hash} failed: {e}"));
                            }
                            Err(e) => {
                                log.line(&format!("NOTIFY action {kind:?} key={hash} failed: {e}"));
                                ui(UiEvent::NotifyActionFailed {
                                    reason: crate::transfers::session_failure(&e, &name)
                                        .unwrap_or_else(|| {
                                            crate::transfers::reach_failed(&name, "do that", own_vpn_to(&peer))
                                        }),
                                    reply,
                                });
                            }
                        }
                    });
                }
                Some(Cmd::QueuePause) => {
                    queue_set_paused(true);
                    // Pause means pause: the file sending stops too and keeps its place and token. Files
                    // arriving from the phone go on (this queue only governs what the PC sends).
                    crate::transfers::cancel_all_sending(crate::transfers::CancelBy::Pause);
                    save_queues();
                    ui(UiEvent::PeersChecked);
                }
                Some(Cmd::QueueHold { peer, id }) => {
                    let sending = queues().lock().ok().and_then(|mut q| {
                        let s = q.of(&peer);
                        let path = s.items().iter().find(|i| i.id == id).map(|i| i.path.clone());
                        if s.hold(id) {
                            path
                        } else {
                            None
                        }
                    });
                    if let Some(path) = sending {
                        crate::transfers::cancel_sending_path(&peer, &path, crate::transfers::CancelBy::Pause);
                    }
                    save_queues();
                    ui(UiEvent::PeersChecked);
                }
                Some(Cmd::QueueHoldPath { peer, path }) => {
                    let held = queues().lock().is_ok_and(|mut q| q.of(&peer).hold_sending_path(&path));
                    if held {
                        crate::transfers::cancel_sending_path(&peer, &path, crate::transfers::CancelBy::Pause);
                    }
                    save_queues();
                    ui(UiEvent::PeersChecked);
                }
                Some(Cmd::QueueRelease { peer, id }) => {
                    if let Ok(mut q) = queues().lock() {
                        q.of(&peer).release(id);
                    }
                    save_queues();
                    ui(UiEvent::PeersChecked);
                    let known: Vec<(PeerId, String)> =
                        peers.lock().map(|g| g.clone()).unwrap_or_default();
                    if let Some((id, name)) = known.iter().find(|(i, _)| i.to_string() == peer).cloned() {
                        let (node, log, ui, settings) =
                            (node.clone(), log.clone(), ui.clone(), settings.clone());
                        tokio::spawn(async move {
                            drain_queue(&node, &id, &name, &log, &*ui, &settings).await;
                        });
                    }
                }
                Some(Cmd::QueueCancelAll) => {
                    // The queue first, so nothing starts behind the file that is stopped.
                    if let Ok(mut q) = queues().lock() {
                        q.clear_all_waiting();
                    }
                    crate::transfers::cancel_all_sending(crate::transfers::CancelBy::User);
                    save_queues();
                    ui(UiEvent::PeersChecked);
                }
                Some(Cmd::QueueRemove { peer, id }) => {
                    if let Ok(mut q) = queues().lock() {
                        q.of(&peer).remove_waiting(id);
                    }
                    save_queues();
                    ui(UiEvent::PeersChecked);
                }
                Some(Cmd::QueueResume) => {
                    queue_set_paused(false);
                    let (node, log, ui, settings, peers) =
                        (node.clone(), log.clone(), ui.clone(), settings.clone(), peers.clone());
                    // Off this loop, and off the lock: a share that is away answers only after seconds.
                    tokio::spawn(async move {
                        // Files that were missing (a USB stick, a share) are looked for again first.
                        let missing = queues().lock().map(|q| q.missing()).unwrap_or_default();
                        if !missing.is_empty() {
                            let back = tokio::task::spawn_blocking(move || {
                                missing.into_iter().filter(|p| p.exists()).collect::<Vec<_>>()
                            })
                            .await
                            .unwrap_or_default();
                            if let Ok(mut q) = queues().lock() {
                                q.recheck(|p| back.iter().any(|b| b == p));
                            }
                        }
                        save_queues();
                        ui(UiEvent::PeersChecked);
                        let waiting = queues()
                            .lock()
                            .map(|q| q.peers_with_waiting())
                            .unwrap_or_default();
                        let known: Vec<(PeerId, String)> =
                            peers.lock().map(|g| g.clone()).unwrap_or_default();
                        for (id, name) in known.into_iter().filter(|(i, _)| waiting.contains(&i.to_string())) {
                            let (node, log, ui, settings) =
                                (node.clone(), log.clone(), ui.clone(), settings.clone());
                            tokio::spawn(async move {
                                drain_queue(&node, &id, &name, &log, &*ui, &settings).await;
                            });
                        }
                    });
                }
                Some(Cmd::SendFiles(to, paths)) => {
                    let (node, log, ui, settings) =
                        (node.clone(), log.clone(), ui.clone(), settings.clone());
                    let target = send_target(&peers, &settings, to.as_deref());
                    tokio::spawn(async move {
                        let (id, name) = match target {
                            Ok(t) => t,
                            Err(why) => {
                                ui(UiEvent::Info(why.into()));
                                return;
                            }
                        };
                        send_batch(&node, &id, &name, paths, &log, &*ui, &settings).await;
                    });
                }
                Some(Cmd::PullClipboard { auto, pc_changed_ago_ms }) => {
                    let Some((id, name)) = default_target(&peers, &settings) else {
                        log.line("PULL skipped: no paired phone is connected");
                        if !auto {
                            ui(UiEvent::Pill("Pair a phone first".into(), 5));
                        }
                        continue;
                    };
                    // An automatic request needs Share clipboard on, like any background copy; a key press is explicit.
                    if !clipboard_allowed(&settings, &id.to_string(), !auto, false) {
                        log.line("PULL skipped: clipboard is off, paused, or not allowed for this phone");
                        if !auto {
                            ui(UiEvent::Pill(not_shared_with(&name), 6));
                        }
                        continue;
                    }
                    if auto {
                        let link = link_of(&id);
                        let ago = link.and_then(|l| l.last_contact_ms).map(|at| {
                            let now = std::time::SystemTime::now()
                                .duration_since(std::time::UNIX_EPOCH)
                                .map(|d| d.as_millis() as u64)
                                .unwrap_or(0);
                            now.saturating_sub(at)
                        });
                        if !crate::clip_auto::phone_in_use(link.map(|l| l.link), ago) {
                            // Once per quiet spell: this can come every few seconds while nobody is there.
                            if !PULL_SKIP_LOGGED.swap(true, std::sync::atomic::Ordering::Relaxed) {
                                log.line("PULL auto skipped: the phone's screen is off (not in use); said once until the next request");
                            }
                            continue;
                        }
                        PULL_SKIP_LOGGED.store(false, std::sync::atomic::Ordering::Relaxed);
                    }
                    let started = {
                        let mut g = PULL.lock().unwrap_or_else(|p| p.into_inner());
                        let now = std::time::Instant::now();
                        if auto { g.start_auto(now, &id.to_string()) } else { g.start(now, &id.to_string()) }
                    };
                    if !started {
                        log.line("PULL skipped: a request is already in flight");
                        continue;
                    }
                    let want_image = settings
                        .lock()
                        .map(|s| crate::clip_image::enabled(s.universal_clipboard, s.share_images))
                        .unwrap_or(false);
                    log.line(&format!("PULL asking \"{name}\" for its clipboard{}", if auto { " (automatic)" } else { "" }));
                    if !auto {
                        ui(UiEvent::Pill(format!("Asking {name} for its clipboard"), 3));
                    }
                    let (node, log, ui, settings): (_, _, Arc<dyn Fn(UiEvent) + Send + Sync>, _) = (node.clone(), log.clone(), ui.clone(), settings.clone());
                    tokio::spawn(async move {
                        let sent = async {
                            let mut s = dial(&node, &id, node.connect(&id)).await?;
                            if !clipboard_allowed(&settings, &id.to_string(), true, false) {
                                return Err(pb_transport::Error::Declined);
                            }
                            s.send(ControlMsg::ClipboardPull(pb_protocol::control::ClipboardPull { want_image, auto, pc_changed_ago_ms })).await?;
                            // A phone that cannot answer on a connection of its own refuses on this one.
                            let reply = crate::clip_pull::reply_on_request(&mut s, crate::clip_pull::REPLY_WAIT).await;
                            // The answer is here (or will not come): the phone's end is done with.
                            s.close_taken();
                            Ok::<_, pb_transport::Error>(reply)
                        }
                        .await;
                        match sent {
                            Ok(Some(r)) => pull_result(&id.to_string(), &name, r, &log, &*ui),
                            Ok(None) => {
                                tokio::time::sleep(crate::clip_pull::PULL_WAIT).await;
                                let timed_out = PULL.lock().unwrap_or_else(|p| p.into_inner()).timed_out_auto(std::time::Instant::now());
                                if let Some(was_auto) = timed_out {
                                    log.line("PULL no answer from the phone");
                                    if !was_auto {
                                        ui(UiEvent::Pill(crate::clip_pull::NO_ANSWER.into(), 6));
                                    }
                                }
                            }
                            Err(e) => {
                                PULL.lock().unwrap_or_else(|p| p.into_inner()).answered_from(&id.to_string());
                                log.line(&format!("PULL couldn't reach \"{name}\": {e}"));
                                if !auto {
                                    ui(UiEvent::Pill(format!("Couldn't reach {name}"), 6));
                                }
                            }
                        }
                    });
                }
                Some(Cmd::ClipboardChanged { text, sensitive }) => {
                    let on = settings.lock().map(|s| s.universal_clipboard).unwrap_or(false);
                    if !on || text.is_empty() {
                        continue;
                    }
                    let targets: Vec<(PeerId, String)> = peers.lock().map(|g| g.clone()).unwrap_or_default()
                        .into_iter().filter(|(id, _)| clipboard_allowed(&settings, &id.to_string(), false, false)).collect();
                    if targets.is_empty() { continue; }
                    if say_if_too_large(text.as_bytes(), text.len(), MAX_CLIPBOARD_TEXT, &log) { continue; }
                    let h = clip_hash(&text);
                    {
                        let mut c = clip.lock().unwrap_or_else(|p| p.into_inner());
                        // Don't echo what just arrived, or resend the same text.
                        if !c.text.should_send(h, std::time::Instant::now()) {
                            log.line("CLIPSYNC skipped: same text as a moment ago (echo or repeat)");
                            continue;
                        }
                    }
                    let (node, log, clip, settings, ui) =
                        (node.clone(), log.clone(), clip.clone(), settings.clone(), ui.clone());
                    let text = Arc::new(text);
                    tokio::spawn(async move {
                        let errors = crate::clip_fanout::send_all(targets, |(id, name)| {
                            let (node, log, clip, settings, text, ui) =
                                (node.clone(), log.clone(), clip.clone(), settings.clone(), text.clone(), ui.clone());
                            async move {
                                if !clipboard_allowed(&settings, &id.to_string(), false, false) {
                                    clip.lock().unwrap_or_else(|p| p.into_inner()).text.send_failed(h);
                                    return;
                                }
                                let r = match dial(&node, &id, node.connect(&id)).await {
                                    Ok(s) => {
                                        // Switched off here while dialling: not the phone's refusal.
                                        if !clipboard_allowed(&settings, &id.to_string(), false, false) {
                                            clip.lock().unwrap_or_else(|p| p.into_inner()).text.send_failed(h);
                                            return;
                                        }
                                        async {
                                            s.send(ControlMsg::ClipboardUpdate(ClipboardUpdate { text: (*text).clone(), hash: h.to_vec(), sensitive })).await?;
                                            s.finish().await
                                        }
                                        .await
                                    }
                                    Err(e) => Err(e),
                                };
                                if copy_taken(&mut refused(), id, &name, false, &r, &*ui) {
                                    seen(&node, &id);
                                    record(
                                        &settings,
                                        &id,
                                        crate::timeline::clip_text_entry(&name, crate::timeline::Dir::ToPhone, &text, sensitive),
                                    );
                                }
                                match r {
                                    Ok(()) if sensitive => log.line(&format!("CLIPSYNC sent a sensitive clip to \"{name}\"")),
                                    Ok(()) => log.line(&format!("CLIPSYNC sent {} chars to \"{name}\"", text.chars().count())),
                                    Err(e) => {
                                        log.line(&format!("CLIPSYNC to \"{name}\" failed: {e}"));
                                        // Not delivered: copying the same text again must retry.
                                        let mut c = clip.lock().unwrap_or_else(|p| p.into_inner());
                                        c.text.send_failed(h);
                                    }
                                }
                            }
                        }).await;
                        if !errors.is_empty() {
                            log.line("CLIPSYNC sender task failed; the copy remains retryable");
                            clip.lock().unwrap_or_else(|p| p.into_inner()).text.send_failed(h);
                        }
                    });
                }
                Some(Cmd::ClipboardImageChanged { png }) => {
                    let on = settings
                        .lock()
                        .map(|s| crate::clip_image::enabled(s.universal_clipboard, s.share_images))
                        .unwrap_or(false);
                    if !on {
                        continue;
                    }
                    let targets: Vec<(PeerId, String)> = peers.lock().map(|g| g.clone()).unwrap_or_default()
                        .into_iter().filter(|(id, _)| clipboard_allowed(&settings, &id.to_string(), false, true)).collect();
                    if targets.is_empty() { continue; }
                    if say_if_too_large(&png, png.len(), pb_protocol::control::MAX_CLIPBOARD_IMAGE, &log) { continue; }
                    let Some(h) = clip.lock().unwrap_or_else(|p| p.into_inner()).image.should_send(&png) else {
                        continue;
                    };
                    let (node, log, clip, settings, ui) =
                        (node.clone(), log.clone(), clip.clone(), settings.clone(), ui.clone());
                    let png: Arc<[u8]> = png.into();
                    tokio::spawn(async move {
                        let errors = crate::clip_fanout::send_all(targets, |(id, name)| {
                            let (node, log, clip, settings, png, ui) =
                                (node.clone(), log.clone(), clip.clone(), settings.clone(), png.clone(), ui.clone());
                            async move {
                                if !clipboard_allowed(&settings, &id.to_string(), false, true) {
                                    clip.lock().unwrap_or_else(|p| p.into_inner()).image.send_failed(h);
                                    return;
                                }
                                let r = dial(&node, &id, node.send_clipboard_image(&id, png.clone())).await;
                                copy_taken(&mut refused(), id, &name, true, &r, &*ui);
                                match r {
                                    Ok(()) => {
                                        seen(&node, &id);
                                        record(
                                            &settings,
                                            &id,
                                            crate::timeline::clip_image_entry(&name, crate::timeline::Dir::ToPhone, &png),
                                        );
                                        log.line(&format!("CLIPSYNC sent an image ({} bytes) to \"{name}\"", png.len()))
                                    }
                                    Err(e) => {
                                        log.line(&format!("CLIPSYNC image to \"{name}\" failed: {e}"));
                                        // Not delivered: copying the same picture again must retry.
                                        clip.lock().unwrap_or_else(|p| p.into_inner()).image.send_failed(h);
                                    }
                                }
                            }
                        }).await;
                        if !errors.is_empty() {
                            log.line("CLIPSYNC sender task failed; the copy remains retryable");
                            clip.lock().unwrap_or_else(|p| p.into_inner()).image.send_failed(h);
                        }
                    });
                }
                Some(Cmd::ShowScreen(to)) => {
                    let (id, name) = match send_target(&peers, &settings, to.as_deref()) {
                        Ok(t) => t,
                        Err(why) => {
                            ui(UiEvent::Info(why.into()));
                            continue;
                        }
                    };
                    // A new request from the person replaces a reconnect still pending for a window they closed.
                    if !crate::screen_window::is_open() {
                        cancel_retry(&SCREEN_RETRY);
                    }
                    let mut request = SCREEN_REQUEST.lock().unwrap_or_else(|p| p.into_inner());
                    // One request at a time: a second click must not ask the phone twice.
                    if crate::screen_window::is_open()
                        || request.as_ref().is_some_and(|h| !h.is_finished())
                    {
                        continue;
                    }
                    let (node, log, settings) = (node.clone(), log.clone(), settings.clone());
                    let ui: Arc<dyn Fn(UiEvent) + Send + Sync> = ui.clone();
                    set_session_phone(SCREEN_PHONE, id);
                    *request = Some(
                        tokio::spawn(show_screen(node, id, name, log, ui, settings, false))
                            .abort_handle(),
                    );
                }
                Some(Cmd::CancelScreen) => {
                    cancel_retry(&SCREEN_RETRY);
                    if cancel_request(&SCREEN_REQUEST) {
                        log.line("SCREEN request cancelled by the user");
                        ui(UiEvent::Info("You cancelled the screen request".into()));
                    }
                }
                Some(Cmd::StartCamera(to)) => {
                    let (id, name) = match send_target(&peers, &settings, to.as_deref()) {
                        Ok(t) => t,
                        Err(why) => {
                            ui(UiEvent::Info(why.into()));
                            continue;
                        }
                    };
                    let mut request = CAMERA_REQUEST.lock().unwrap_or_else(|p| p.into_inner());
                    if crate::camera::is_running() || request.as_ref().is_some_and(|h| !h.is_finished()) {
                        continue;
                    }
                    let (node, log) = (node.clone(), log.clone());
                    let ui: Arc<dyn Fn(UiEvent) + Send + Sync> = ui.clone();
                    set_session_phone(CAMERA_PHONE, id);
                    *request = Some(tokio::spawn(show_camera(node, id, name, log, ui, false)).abort_handle());
                }
                Some(Cmd::StopCamera) => {
                    cancel_retry(&CAMERA_RETRY);
                    // Stop also cancels a request the phone has not answered yet.
                    if let Some(h) = CAMERA_REQUEST.lock().unwrap_or_else(|p| p.into_inner()).take() {
                        if !h.is_finished() {
                            h.abort();
                            log.line("CAMERA request cancelled by the user");
                            // The "Asking…" pill goes with the request it described (audit, Part 8).
                            ui(UiEvent::AudioAskEnded);
                        }
                    }
                    log.line("CAMERA stopped by the user");
                    if crate::camera::is_streaming() {
                        if let Some(id) = session_phone(CAMERA_PHONE) {
                            touch(&id);
                        }
                    }
                    tokio::task::spawn_blocking(crate::camera::stop);
                }
                Some(Cmd::StartAudio(d, to)) => {
                    let (id, name) = match send_target(&peers, &settings, to.as_deref()) {
                        Ok(t) => t,
                        Err(why) => {
                            ui(UiEvent::Info(why.into()));
                            continue;
                        }
                    };
                    let ui: Arc<dyn Fn(UiEvent) + Send + Sync> = ui.clone();
                    if let Some(other) = crate::audio::busy_other(d) {
                        log.line("AUDIO start refused: the other direction is on (one share at a time)");
                        ui(UiEvent::Info(crate::audio_state::busy_text(d, other)));
                    } else if !crate::audio::start(node.clone(), id, name, d, log.clone(), ui, settings.clone()) {
                        log.line("AUDIO start ignored: already asking or running");
                    }
                }
                Some(Cmd::StopAudio(d)) => {
                    log.line("AUDIO stop requested by the user");
                    crate::audio::stop(d);
                }
                Some(Cmd::SwitchCameraLens) => crate::camera::switch_lens(),
                Some(Cmd::RepairCamera) => {
                    let (log, ui) = (log.clone(), ui.clone());
                    tokio::spawn(async move {
                        // Nothing may hold the old files while they are replaced.
                        let _ = tokio::task::spawn_blocking(crate::camera::stop).await;
                        if install_camera(&log, &*ui).await {
                            crate::camera::set_last_error(None);
                        }
                    });
                }
                Some(Cmd::RemoveCamera) => {
                    let (log, ui) = (log.clone(), ui.clone());
                    tokio::task::spawn_blocking(move || remove_camera(&log, &*ui));
                }
                Some(Cmd::ControlPhone) => {
                    // A second press while the phone is still asking cancels the request.
                    if let Some(h) = CONTROL_REQUEST.lock().unwrap_or_else(|p| p.into_inner()).take() {
                        if !h.is_finished() {
                            h.abort();
                            log.line("CONTROL request cancelled");
                            ui(UiEvent::Info("You cancelled the control request".into()));
                            continue;
                        }
                    }
                    let (node, log, ui) = (node.clone(), log.clone(), ui.clone());
                    let target = default_target(&peers, &settings);
                    let Some((id, name)) = target else {
                        ui(UiEvent::Info("Pair a phone first".into()));
                        continue;
                    };
                    set_session_phone(CONTROL_PHONE, id);
                    ui(UiEvent::Info(format!(
                        "Connecting to {name}\u{2026} Ctrl+Alt+P cancels"
                    )));
                    let task = tokio::spawn(async move {
                        let asked = {
                            let (ui, name) = (ui.clone(), name.clone());
                            move || {
                                ui(UiEvent::Info(format!(
                                    "Asking {name} to allow control\u{2026} Ctrl+Alt+P cancels"
                                )))
                            }
                        };
                        match dial(&node, &id, node.open_input_with(&id, asked)).await {
                            Ok(sender) => {
                                seen(&node, &id);
                                log.line(&format!("CONTROL phone \"{name}\" started"));
                                ui(UiEvent::ControlReady { name, sender });
                            }
                            Err(e) => {
                                log.line(&format!("CONTROL phone \"{name}\" refused: {e}"));
                                if matches!(e, pb_transport::Error::Declined) {
                                    note_declined(id, SessionKind::Control);
                                }
                                let why = match e {
                                    pb_transport::Error::Declined => format!(
                                        "{name} didn't allow control. If it didn't ask you, turn on Relay control on the phone"
                                    ),
                                    pb_transport::Error::Timeout => {
                                        format!("{name} didn't answer your control request")
                                    }
                                    e => crate::transfers::session_failure(&e, &name)
                                        .unwrap_or_else(|| {
                                            crate::transfers::reach_failed(&name, "control it", own_vpn_to(&id))
                                        }),
                                };
                                ui(UiEvent::Info(why));
                            }
                        }
                    });
                    *CONTROL_REQUEST.lock().unwrap_or_else(|p| p.into_inner()) = Some(task.abort_handle());
                }
                Some(Cmd::SendText { text, link, to }) => {
                    let (node, log, ui, settings) =
                        (node.clone(), log.clone(), ui.clone(), settings.clone());
                    let target = send_target(&peers, &settings, to.as_deref());
                    // Only a typed message goes back into the box, which writes to the default phone: a text
                    // sent again to a chosen phone stays in History.
                    let typed = !link && to.is_none();
                    tokio::spawn(async move {
                        let (id, name) = match target {
                            Ok(t) => t,
                            Err(why) => {
                                if typed {
                                    ui(UiEvent::TextNotSent(text));
                                }
                                ui(UiEvent::Info(why.into()));
                                return;
                            }
                        };
                        match dial(&node, &id, node.send_text(&id, &text, link)).await {
                            Ok(()) => {
                                seen(&node, &id);
                                if !link {
                                    record(
                                        &settings,
                                        &id,
                                        crate::timeline::clip_text_entry(&name, crate::timeline::Dir::ToPhone, &text, false).saying(&text),
                                    );
                                }
                                log.line(&format!("SHARE sent {} to \"{name}\"", if link { "link" } else { "text" }));
                                ui(UiEvent::Info(format!("Sent to {name}")));
                            }
                            Err(e) => {
                                log.line(&format!("SHARE failed: {e}"));
                                if typed {
                                    ui(UiEvent::TextNotSent(text));
                                }
                                ui(UiEvent::Info(format!("Couldn't send to {name}: {e}")));
                            }
                        }
                    });
                }
                Some(Cmd::SendClipboard(to, text)) => {
                    let (node, log, ui, settings) =
                        (node.clone(), log.clone(), ui.clone(), settings.clone());
                    let target = send_target(&peers, &settings, to.as_deref());
                    tokio::spawn(async move {
                        let (id, name) = match target {
                            Ok(t) => t,
                            Err(why) => {
                                ui(UiEvent::Info(why.into()));
                                return;
                            }
                        };
                        if !clipboard_allowed(&settings, &id.to_string(), true, false) {
                            ui(UiEvent::Info(not_shared_with(&name)));
                            return;
                        }
                        if text.len() > MAX_CLIPBOARD_TEXT {
                            ui(UiEvent::Info("Clipboard text is too large to send".into()));
                            return;
                        }
                        let result = match dial(&node, &id, node.connect(&id)).await {
                            Ok(s) => {
                                if !clipboard_allowed(&settings, &id.to_string(), true, false) {
                                    ui(UiEvent::Info(not_shared_with(&name)));
                                    return;
                                }
                                async {
                                    s.send(ControlMsg::ClipboardText(ClipboardText { text: text.clone(), sensitive: false })).await?;
                                    s.finish().await
                                }
                                .await
                            }
                            Err(e) => Err(e),
                        };
                        // A key press is always answered, also by a phone already reported.
                        if matches!(result, Err(pb_transport::Error::Declined)) {
                            refused().retain(|m| *m != (id, false));
                        }
                        copy_taken(&mut refused(), id, &name, false, &result, &*ui);
                        match result {
                            Ok(()) => {
                                seen(&node, &id);
                                record(
                                    &settings,
                                    &id,
                                    crate::timeline::clip_text_entry(&name, crate::timeline::Dir::ToPhone, &text, false).saying(&text),
                                );
                                log.line(&format!("SENT {} bytes to \"{name}\"", text.len()));
                                ui(UiEvent::Info(format!("Sent to {name}")));
                            }
                            Err(e) => {
                                log.line(&format!("SEND failed: {e}"));
                                // A refusal has been said already.
                                if !matches!(e, pb_transport::Error::Declined) {
                                    ui(UiEvent::Info(format!("Couldn't send to {name}: {e}")));
                                }
                            }
                        }
                    });
                }
            },
            Some(p) = ev.pairings.recv() => {
                // Someone joined with a valid code: stop issuing new ones.
                if let Some(r) = rotation.take() {
                    r.abort();
                }
                node.close_pairing();
                if settings.lock().map(|s| s.paused).unwrap_or(false) {
                    log.line("PAIRING refused: Relay is paused");
                    continue;
                }
                next_id += 1;
                log.line(&sas_log_line(&p.sas, &p.peer_name));
                ui(UiEvent::Sas { id: next_id, peer_name: p.peer_name.clone(), sas: p.sas.clone() });
                let (gone, id, tx) = (p.withdrawn(), next_id, gone_tx.clone());
                tokio::spawn(async move {
                    gone.await;
                    let _ = tx.send(id);
                });
                pending.insert(next_id, p);
            }
            Some(r) = ev.removals.recv() => {
                log.line(&format!("REMOVED by {} there, here too: {}", r.peer, r.removed));
                ui(UiEvent::RemovedByPhone { id: r.peer, name: r.name, removed: r.removed });
            }
            Some(id) = gone_rx.recv() => {
                // Only while the user has not decided: a decided prompt is already out of `pending`.
                if pending.remove(&id).is_some() {
                    log.line(&format!("PAIRING prompt {id} withdrawn by the phone"));
                    ui(UiEvent::SasWithdrawn { id, why: "The phone cancelled pairing" });
                }
            }
            Some(s) = ev.sessions.recv() => {
                if settings.lock().map(|x| x.paused).unwrap_or(false) {
                    s.closer().close_going_away(b"paused");
                    log.line("SESSION refused: Relay is paused");
                    continue;
                }
                // Their Relay version, remembered per device (empty from Relay 0.2.0: nothing stored).
                if !s.remote_hello.app_version.is_empty() {
                    if let Ok(mut d) = devices.lock() {
                        if d.set(&s.peer.to_string(), "app_version", &s.remote_hello.app_version) {
                            if let Err(e) = d.save(&devices_path) {
                                log.line(&format!("DEVICES app version not saved: {e}"));
                            }
                        }
                    }
                }
                follow_name(&node, &peers, &s, &*ui);
                tokio::spawn(pump(s, node.clone(), log.clone(), ui.clone(), settings.clone(), clip.clone(), images.clone()));
            }
        }
    }
    node.shutdown().await;
    Ok(())
}

fn start_rotation(
    node: &Node,
    log: &Log,
    ui: &Arc<impl Fn(UiEvent) + Send + Sync + 'static>,
) -> tokio::task::JoinHandle<()> {
    let (node, log, ui) = (node.clone(), log.clone(), ui.clone());
    tokio::spawn(async move {
        for round in 0..ROUNDS {
            match node.open_pairing_for(node.addrs(), CODE_TTL) {
                Ok(code) => {
                    log.line(&code_log_line(round + 1, &code.to_string()));
                    ui(UiEvent::Code {
                        code: code.to_string(),
                        refresh_in: ROTATE,
                        closes_in: ROTATE * (ROUNDS - round),
                    });
                }
                Err(e) => {
                    ui(UiEvent::Info(format!("Couldn't start pairing: {e}")));
                    return;
                }
            }
            tokio::time::sleep(ROTATE).await;
        }
        node.close_pairing();
        log.line("PAIRING window expired; code revoked");
        ui(UiEvent::PairingClosed);
    })
}

/// Sends `paths` one after the other as one batch ("2 of 5"). A cancel or
/// a pause stops the files that have not started.
async fn send_batch(
    node: &Node,
    id: &PeerId,
    name: &str,
    paths: Vec<PathBuf>,
    log: &Log,
    ui: &(impl Fn(UiEvent) + ?Sized),
    settings: &SharedSettings,
) {
    let key = id.to_string();
    // Folders are walked off the engine's threads and the UI's.
    let Ok(found) = tokio::task::spawn_blocking(move || crate::queue::expand(&paths)).await else {
        ui(UiEvent::Info("Relay couldn't read what you chose".into()));
        return;
    };
    for text in left_out_notices(&found) {
        ui(UiEvent::Info(text));
    }
    if found.files.is_empty() {
        return;
    }
    let what = match found.files.as_slice() {
        [one] => one.name.clone(),
        more => format!("{} files", more.len()),
    };
    let added = queues().lock().ok().map(|mut q| {
        let queue = q.of(&key);
        let added = queue.enqueue_set(
            found.files,
            new_set_id(),
            pb_transport::files::new_resume_token,
        );
        (added, queue.is_paused())
    });
    let (mut waiting, mut full) = (Vec::new(), Vec::new());
    match added {
        Some((Ok(()), true)) => waiting.push(what),
        Some((Ok(()), false)) => {}
        _ => full.push(what),
    }
    for text in queue_notices(name, &waiting, &full) {
        ui(UiEvent::Info(text));
    }
    save_queues();
    drain_queue(node, id, name, log, ui, settings).await;
}

/// Sends the waiting items of one phone, one after the other. Several callers may run this at
/// once: `next()` hands out an item only while none is sending, so the sends never overlap.
async fn drain_queue(
    node: &Node,
    id: &PeerId,
    name: &str,
    log: &Log,
    ui: &(impl Fn(UiEvent) + ?Sized),
    settings: &SharedSettings,
) {
    use crate::transfers as tr;
    let key = id.to_string();
    let batch = tr::new_batch_id();
    let mut index = 0;
    let mut saved_at = Instant::now();
    loop {
        if tr::batch_stopped(batch) {
            break;
        }
        let Some(item) = queues().lock().ok().and_then(|mut q| q.of(&key).next()) else {
            break;
        };
        index += 1;
        // What is left counts this file; the ones before it are done.
        let left = queues()
            .lock()
            .map(|q| q.get(&key).map_or(1, |s| s.pending().max(1)))
            .unwrap_or(1);
        let set = item.batch.clone();
        let (row, cancel, base) = match &set {
            Some(b) => {
                let Some(found) = send_set_row(&key, name, b, batch) else {
                    // Cancel on the set's row, pressed between two files.
                    if let Ok(mut q) = queues().lock() {
                        q.of(&key).drop_set(b.id);
                    }
                    save_queues();
                    continue;
                };
                found
            }
            None => {
                let (row, cancel) = tr::start(tr::NewTransfer {
                    dir: tr::Dir::Send,
                    peer_id: key.clone(),
                    peer: name.to_owned(),
                    name: item.name.clone(),
                    size: item.size,
                    path: Some(item.path.clone()),
                    batch: Some(tr::Batch {
                        id: batch,
                        index,
                        total: index - 1 + left,
                    }),
                });
                (row, cancel, 0)
            }
        };
        let part = set.clone().map(|place| Part { place, base });
        let token_key = (key.clone(), item.path.clone());
        if let Ok(mut t) = retry_tokens().lock() {
            t.insert(token_key.clone(), item.token);
        }
        let (outcome, why) = send_one_file(
            node,
            id,
            name,
            &item.path,
            row,
            cancel,
            item.token,
            item.modified,
            part.as_ref(),
            log,
            ui,
            settings,
        )
        .await;
        let mut stop = false;
        // A pause puts the file back in the queue: the stopped transfer's own row would list it twice.
        let mut drop_row = false;
        let mut held_one = false;
        if let Ok(mut q) = queues().lock() {
            match outcome {
                SendOutcome::Done => q.of(&key).finish(item.id),
                // Relay itself stopped it (Pause, Quit): the file keeps its place and token, and the
                // whole queue waits for the person to resume.
                SendOutcome::Cancelled("pause" | "quit") => {
                    // One file held by the person: it is parked and the queue goes on without it.
                    drop_row = outcome == SendOutcome::Cancelled("pause");
                    if q.of(&key).stopped_for_hold(item.id) {
                        held_one = true;
                    } else {
                        q.of(&key).retry(item.id);
                        q.set_all_paused(true);
                        stop = true;
                    }
                }
                // The person pressed Cancel on this file, or the other device cancelled it: only
                // that file goes, the rest is still wanted ("Cancel all" clears the queue first).
                SendOutcome::Cancelled(_) => match &set {
                    Some(b) => q.of(&key).drop_set(b.id),
                    None => {
                        q.of(&key).cancel(item.id);
                    }
                },
                SendOutcome::Failed => q.of(&key).fail(item.id),
                // A no, or no room, is about the whole set.
                SendOutcome::Refused => match &set {
                    Some(b) => q.of(&key).fail_set(b.id),
                    None => q.of(&key).fail(item.id),
                },
                // The phone is not there: this file and the rest wait for it, until Resume queue.
                SendOutcome::NotThere => {
                    // The queue lists the file: its failed row (and Retry) would list it twice.
                    drop_row = true;
                    q.of(&key).retry(item.id);
                    q.of(&key).pause();
                    stop = true;
                    ui(UiEvent::Info(format!(
                        "{name} can't be reached: its files wait. Choose Resume queue on the Transfers page when it is back"
                    )));
                }
            }
        }
        if outcome == SendOutcome::Done {
            if let Ok(mut t) = retry_tokens().lock() {
                t.remove(&token_key);
            }
        }
        if held_one {
            // Holding one file is not Relay pausing: the batch goes on with the next.
            tr::unstop_batch(batch);
        }
        if drop_row {
            match set {
                Some(_) => tr::forget(row),
                None => tr::dismiss(row),
            }
        }
        let mut ended = true;
        if let Some(b) = set.as_ref().filter(|_| !drop_row) {
            if !matches!(outcome, SendOutcome::Cancelled(_)) {
                ended = end_of_set(
                    &key, name, id, b, row, outcome, why, &item.path, ui, settings,
                );
            }
        }
        // Writing 5,000 waiting files after each of them would be most of the work: once a second inside a
        // set, and always when it stops or ends. A file saved twice over is answered "saved before".
        if set.is_none()
            || ended
            || stop
            || outcome != SendOutcome::Done
            || saved_at.elapsed() >= std::time::Duration::from_secs(1)
        {
            save_queues();
            saved_at = Instant::now();
        }
        if stop {
            break;
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SendOutcome {
    Done,
    /// Why: "user" (Cancel), "peer" (the other device), "pause" or "quit" (Relay itself stopped it).
    Cancelled(&'static str),
    Failed,
    /// The phone was not there ([`keeps_its_place`]): the file waits in the queue, which pauses.
    NotThere,
    /// The phone said no, or has no room.
    Refused,
}

/// One file of a set as it is sent: its place, and the bytes of the set already there.
struct Part {
    place: crate::queue::SetPlace,
    base: u64,
}

fn new_set_id() -> u64 {
    let t = pb_transport::files::new_resume_token();
    u64::from_le_bytes([t[0], t[1], t[2], t[3], t[4], t[5], t[6], t[7]])
}

/// The row of each set being sent.
fn send_sets() -> std::sync::MutexGuard<'static, std::collections::BTreeMap<u64, u64>> {
    static S: Mutex<std::collections::BTreeMap<u64, u64>> =
        Mutex::new(std::collections::BTreeMap::new());
    S.lock().unwrap_or_else(|p| p.into_inner())
}

/// The set's one row, at the file about to go: the row, its cancel handle and the bytes already there.
/// `None` when the person, or the phone, cancelled the set.
fn send_set_row(
    key: &str,
    name: &str,
    b: &crate::queue::SetPlace,
    stop_id: u64,
) -> Option<(u64, pb_transport::files::Cancel, u64)> {
    use crate::transfers as tr;
    let (left, label) = queues()
        .lock()
        .ok()
        .and_then(|q| q.get(key).map(|s| (s.set_left(b.id), s.set_label(b.id))))
        .unwrap_or_default();
    let index = (b.count as usize).saturating_sub(left.waiting + left.failed) + 1;
    let base = b.total.saturating_sub(left.bytes);
    let mut sets = send_sets();
    let known = sets
        .get(&b.id)
        .and_then(|row| Some((*row, tr::handle(*row)?)));
    let (row, cancel) = match known {
        Some((_, (tr::State::Cancelled(tr::CancelBy::User | tr::CancelBy::Peer), _))) => {
            return None;
        }
        Some((row, (tr::State::Waiting | tr::State::Active, cancel))) => (row, cancel),
        other => {
            if let Some((row, _)) = other {
                tr::forget(row);
            }
            let (row, cancel) = tr::start(tr::NewTransfer {
                dir: tr::Dir::Send,
                peer_id: key.to_owned(),
                peer: name.to_owned(),
                name: label.clone(),
                size: b.total,
                path: None,
                batch: Some(tr::Batch {
                    id: stop_id,
                    index,
                    total: b.count as usize,
                }),
            });
            sets.insert(b.id, row);
            (row, cancel)
        }
    };
    tr::step(row, &label, (index, b.count as usize), base, b.total);
    Some((row, cancel, base))
}

/// After a file of a set: ends the set's row when nothing more of it goes. False while it goes on.
#[allow(clippy::too_many_arguments)]
fn end_of_set(
    key: &str,
    name: &str,
    id: &PeerId,
    b: &crate::queue::SetPlace,
    row: u64,
    outcome: SendOutcome,
    why: Option<crate::transfers::Failure>,
    path: &std::path::Path,
    ui: &(impl Fn(UiEvent) + ?Sized),
    settings: &SharedSettings,
) -> bool {
    use crate::queue::QueueState;
    use crate::transfers as tr;
    let (left, goes_on, label) = queues().lock().ok().map_or_else(Default::default, |mut q| {
        let s = q.of(key);
        let goes_on = s.items().iter().any(|i| {
            i.set_id() == Some(b.id) && matches!(i.state, QueueState::Waiting | QueueState::Sending)
        });
        (s.set_left(b.id), goes_on, s.set_label(b.id))
    });
    if goes_on {
        return false;
    }
    if left.waiting > 0 {
        // Held, or a file is missing: the queue lists what waits.
        tr::forget(row);
    } else if left.failed == 0 {
        tr::finish(row, None);
        let depth = pb_transport::files::batch_path(&b.folder).iter().count();
        // Several folders or loose files: the folder the last of them came from, never one file of them.
        let depth = depth.max(1);
        let top = path.ancestors().nth(depth).unwrap_or(path);
        record(
            settings,
            id,
            crate::timeline::file_entry(
                name,
                crate::timeline::Dir::ToPhone,
                &label,
                b.total,
                Some(top),
            ),
        );
        ui(UiEvent::Info(format!("Sent {label} to {name}")));
    } else {
        let failure = tr::Failure {
            title: format!(
                "{} of {} files weren't sent to {name}",
                left.failed, b.count
            ),
            hint: why.map(|f| f.hint).unwrap_or_default(),
        };
        ui(UiEvent::Info(format!(
            "{}. {}",
            failure.title, failure.hint
        )));
        let retry = tr::SetRetry {
            set: b.id,
            files: left.failed,
            fresh: outcome == SendOutcome::Refused,
        };
        tr::fail_set(row, failure, retry);
    }
    true
}

/// Bytes this attempt moved, from the row's progress before and after it. Progress carries over from an
/// earlier attempt, so only a change means the other device accepted this time; a restart at zero also counts.
fn attempt_bytes(before: u64, after: u64) -> u64 {
    if after == before {
        0
    } else {
        after.max(1)
    }
}

/// The resume token of each file by phone and path, so the Retry button on a failed row continues the
/// transfer instead of sending the whole file again.
type RetryTokens = Mutex<std::collections::HashMap<(String, PathBuf), [u8; 16]>>;

fn retry_tokens() -> &'static RetryTokens {
    static T: std::sync::OnceLock<RetryTokens> = std::sync::OnceLock::new();
    T.get_or_init(Mutex::default)
}

/// The phone asked to lock this PC: `lock` runs only with the switch on. True when the PC is locked.
/// The command a phone's `StartHere` runs: the one the PC's own button sends, at the phone that asked. `None`
/// for an unknown kind, or when `running` says that share is already asking or on (the button would then stop it
/// or do nothing, and a phone only ever starts).
fn phone_start(
    kind: i32,
    peer: &str,
    running: impl Fn(pb_protocol::control::StartKind) -> bool,
) -> Option<Cmd> {
    use crate::audio_state::Dir;
    use pb_protocol::control::StartKind as K;
    let kind = K::try_from(kind).ok()?;
    let to = Some(peer.to_string());
    let cmd = match kind {
        K::Unspecified => return None,
        K::Screen => Cmd::ShowScreen(to),
        K::Camera => Cmd::StartCamera(to),
        K::PhoneAudio => Cmd::StartAudio(Dir::PhoneToPc, to),
        K::PcAudio => Cmd::StartAudio(Dir::PcToPhone, to),
    };
    (!running(kind)).then_some(cmd)
}

/// Whether the share `kind` asks for cannot be started now, read from what is really running.
fn start_running(kind: pb_protocol::control::StartKind) -> bool {
    use crate::audio_state::{Dir, Phase};
    use pb_protocol::control::StartKind as K;
    let audio = |d| crate::audio::phase(d) != Phase::Idle || crate::audio::busy_other(d).is_some();
    match kind {
        K::Unspecified => true,
        K::Screen => crate::screen_window::is_open() || screen_pending(),
        K::Camera => {
            crate::camera::is_running()
                || crate::camera::pending()
                || request_pending(&CAMERA_REQUEST)
        }
        K::PhoneAudio => audio(Dir::PhoneToPc),
        K::PcAudio => audio(Dir::PcToPhone),
    }
}

fn answer_lock(allowed: bool, lock: impl FnOnce() -> bool) -> bool {
    allowed && lock()
}

/// Sets of files arriving now (`Offer.batch`).
fn sets() -> std::sync::MutexGuard<'static, crate::receive_batch::Sets> {
    static S: Mutex<crate::receive_batch::Sets> = Mutex::new(crate::receive_batch::Sets::new());
    S.lock().unwrap_or_else(|p| p.into_inner())
}

/// The files of sets whose sessions run now.
fn receiving() -> &'static Arc<crate::receive_batch::Running> {
    static R: std::sync::OnceLock<Arc<crate::receive_batch::Running>> = std::sync::OnceLock::new();
    R.get_or_init(Default::default)
}

/// The question about a whole set: what it is called and how many files.
fn set_question(b: &pb_protocol::control::Batch) -> String {
    let label = crate::receive_batch::set_label(&b.folder, b.count);
    if label.ends_with(" files") {
        label
    } else {
        format!("{label} ({} files)", b.count)
    }
}

/// The set's one row, made or taken up again for the file now arriving: the row, its cancel handle and the
/// bytes of the set already saved.
fn set_row(
    key: &crate::receive_batch::SetKey,
    b: &pb_protocol::control::Batch,
    from: &str,
) -> (u64, pb_transport::files::Cancel, u64) {
    use crate::transfers as tr;
    let mut all = sets();
    let known = all.get(key);
    let live = known.as_ref().and_then(|set| {
        let (state, cancel) = tr::handle(set.row)?;
        matches!(state, tr::State::Waiting | tr::State::Active).then_some((set.row, cancel))
    });
    let (row, cancel) = live.unwrap_or_else(|| {
        if let Some(set) = &known {
            tr::dismiss(set.row);
        }
        let (row, cancel) = tr::start(tr::NewTransfer {
            dir: tr::Dir::Receive,
            peer_id: key.0.clone(),
            peer: from.to_owned(),
            name: crate::receive_batch::set_label(&b.folder, b.count),
            size: b.total,
            path: None,
            batch: Some(tr::Batch {
                id: tr::new_batch_id(),
                index: b.index as usize + 1,
                total: b.count as usize,
            }),
        });
        if known.is_none() {
            all.open(key.clone(), row, b.count, &b.folder);
        }
        all.resume(key, row, b.index);
        (row, cancel)
    });
    all.touch(key);
    let base = all.get(key).map_or(0, |set| set.bytes);
    (row, cancel, base)
}

/// Moves a set's row on to its next file.
fn step_set(key: &crate::receive_batch::SetKey, row: u64, total: u64) {
    if let Some(set) = sets().get(key) {
        let at = (set.index() as usize, set.count as usize);
        crate::transfers::step(row, &set.label(), at, set.bytes, total);
    }
}

/// Ends a set's row when nothing more of it arrives for a minute: the phone stopped sending it.
fn quiet_set(key: crate::receive_batch::SetKey, from: String) {
    use crate::transfers as tr;
    let seq = sets().touch(&key);
    tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_secs(60)).await;
        if let Some(set) = sets().stale(&key, seq) {
            tr::fail(
                set.row,
                tr::Failure {
                    title: format!(
                        "{} of {} files from {from} were saved",
                        set.saved_count(),
                        set.count
                    ),
                    hint: "Send the rest again from the phone.".into(),
                },
            );
        }
    });
}

/// Where a set called `label` was saved: its folder, else (several folders, loose files) the save folder.
fn set_top(dir: &std::path::Path, label: &str, folder: &str) -> PathBuf {
    match pb_transport::files::batch_path(folder).iter().next() {
        Some(top) if top == label => dir.join(top),
        _ => dir.to_path_buf(),
    }
}

fn queues() -> &'static Mutex<crate::queue::Queues> {
    static Q: std::sync::OnceLock<Mutex<crate::queue::Queues>> = std::sync::OnceLock::new();
    Q.get_or_init(|| Mutex::new(crate::queue::Queues::default()))
}

/// Pauses or resumes every phone's queue: the next file waits; the caller also pauses the one sending (Cmd::QueuePause).
pub fn queue_set_paused(paused: bool) {
    if let Ok(mut q) = queues().lock() {
        q.set_all_paused(paused);
    }
}

/// What the Transfers page lists for the queue: files that wait behind the one sending, are paused, or
/// lost their source. The file sending is in the transfer registry, not here.
pub fn queue_rows() -> Vec<crate::pages::transfers::QueuedRow> {
    use crate::queue::QueueState;
    let Ok(q) = queues().lock() else {
        return Vec::new();
    };
    let all = q.rows_all();
    // A set is one line: hidden while its row in the list runs, else its first waiting file stands for it.
    let mut listed: std::collections::HashSet<u64> = all
        .iter()
        .filter(|(_, i)| i.state == QueueState::Sending)
        .filter_map(|(_, i)| i.set_id())
        .collect();
    listed.extend(send_sets().iter().filter_map(|(set, row)| {
        matches!(
            crate::transfers::handle(*row)?.0,
            crate::transfers::State::Waiting | crate::transfers::State::Active
        )
        .then_some(*set)
    }));
    all.into_iter()
        .filter(|(_, i)| {
            !matches!(
                i.state,
                QueueState::Sending | QueueState::Done | QueueState::Failed
            )
        })
        .filter(|(_, i)| i.set_id().is_none_or(|set| listed.insert(set)))
        .map(|(peer, i)| crate::pages::transfers::QueuedRow {
            held: q.get(&peer).is_some_and(|s| {
                s.items()
                    .iter()
                    .any(|x| x.id == i.id && x.state == QueueState::Paused)
            }),
            needs_file: i.state == QueueState::NeedsFile,
            peer: peer.clone(),
            id: i.id,
            name: i.batch.as_ref().map_or_else(
                || i.name.clone(),
                |b| {
                    let (left, label) = q.get(&peer).map_or_else(Default::default, |s| {
                        (s.set_left(b.id).waiting, s.set_label(b.id))
                    });
                    format!("{label} \u{b7} {left} of {} files", b.count)
                },
            ),
            status: match i.state {
                QueueState::Paused => "Paused".to_owned(),
                QueueState::NeedsFile => "Needs the file again".to_owned(),
                _ => "Waiting".to_owned(),
            },
        })
        .collect()
}

/// True while any queue is paused (the Transfers page shows "Resume").
pub fn queue_paused() -> bool {
    queues().lock().map(|q| q.any_paused()).unwrap_or(false)
}

static QUEUE_FILE: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

/// An automatic pull skipped for a phone not in use was logged once since the last request went out.
static PULL_SKIP_LOGGED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Snapshot and write as one step: of two saves at once, the older one must not land last.
fn save_in_order<T>(snapshot: impl FnOnce() -> T, write: impl FnOnce(T)) {
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    let _held = ONE_AT_A_TIME.lock().unwrap_or_else(|p| p.into_inner());
    write(snapshot())
}

/// Writes `queue.txt` (unfinished items, tokens included) next to the other private state.
fn save_queues() {
    let Some(path) = QUEUE_FILE.get() else {
        return;
    };
    save_in_order(
        || queues().lock().ok().map(|q| q.save()),
        |text| {
            let Some(text) = text else {
                return;
            };
            // Written outside the queues' lock, swapped in whole: a crash or a full disk leaves the last good
            // queue.
            if let Err(e) = crate::timeline::write_atomic(path, text.as_bytes()) {
                if !QUEUE_SAVE_FAILED.swap(true, std::sync::atomic::Ordering::Relaxed) {
                    crate::applog::emit(crate::applog::error(
                        "queue",
                        &format!("the waiting files were not saved: {e}"),
                    ));
                }
            }
        },
    );
}

/// A failed queue.txt save was reported (once per run).
static QUEUE_SAVE_FAILED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// What the person is told when the queue will not be saved this run.
fn queue_notice(save_to: Option<&std::path::Path>) -> Option<&'static str> {
    save_to.is_none().then_some(
        "Files waiting to send won't be remembered after Relay closes: queue.txt can't be read",
    )
}

/// Reads queue.txt. One that exists but cannot be read is kept as queue.bad.txt (never overwritten by the next
/// save), with a line saying so; a missing one is simply an empty queue.
fn load_queue_file(
    path: &std::path::Path,
) -> (crate::queue::Queues, Option<String>, Option<PathBuf>) {
    let save_to = Some(path.to_path_buf());
    match std::fs::read_to_string(path) {
        Ok(text) => (
            crate::queue::Queues::load(&text, |p| p.exists()),
            None,
            save_to,
        ),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (Default::default(), None, save_to),
        Err(e) => {
            // The rename replaces an older copy by itself, and leaves it alone when it fails.
            let bad = path.with_file_name("queue.bad.txt");
            let kept = std::fs::rename(path, &bad).is_ok();
            let note = if kept {
                format!(
                    "QUEUE queue.txt can't be read ({e}): kept as queue.bad.txt, starting empty"
                )
            } else {
                format!("QUEUE queue.txt can't be read ({e}) or set aside as queue.bad.txt: nothing is saved over it")
            };
            // Still there and unread: saving would replace the waiting files with an empty list.
            (Default::default(), Some(note), save_to.filter(|_| kept))
        }
    }
}

fn file_name_of(path: &std::path::Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "file".into())
}

/// One tracked send: progress and cancel go through the transfer registry;
/// every outcome ends in the registry (the window) and a toast. A file whose phone is not there says nothing
/// here: the queue keeps it and says so ([`drain_queue`]).
#[allow(clippy::too_many_arguments)]
async fn send_one_file(
    node: &Node,
    id: &PeerId,
    name: &str,
    path: &std::path::Path,
    row: u64,
    cancel: pb_transport::files::Cancel,
    token: [u8; 16],
    modified: i64,
    part: Option<&Part>,
    log: &Log,
    ui: &(impl Fn(UiEvent) + ?Sized),
    settings: &SharedSettings,
) -> (SendOutcome, Option<crate::transfers::Failure>) {
    use crate::transfers as tr;
    let file_name = file_name_of(path);
    let started = Instant::now();
    let mut total = 0u64;
    let result = async {
        let f = tokio::fs::File::open(path)
            .await
            .map_err(|e| pb_transport::Error::Io(e.to_string()))?;
        let meta = f
            .metadata()
            .await
            .map_err(|e| pb_transport::Error::Io(e.to_string()))?;
        let size = meta.len();
        total = size;
        // The queue keeps the date; a file sent again from its row is read now.
        let modified = match modified {
            0 => meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_secs() as i64),
            kept => kept,
        };
        log.line(&format!(
            "FILE send start \"{file_name}\" {size} bytes to \"{name}\""
        ));
        crate::applog::emit(crate::applog::file_started("sent", &file_name, size));
        drop(f);
        // The queue item's token serves every attempt of this file: after a broken link the receiver
        // keeps what it got and the next attempt sends only the rest (it falls back to the whole file when the
        // receiver kept nothing or the file changed).
        let mut attempt = 0u32;
        loop {
            let progress = match part {
                Some(p) => tr::progress_from(row, p.base, p.place.total),
                None => tr::progress_cb(row),
            };
            let mut opts = TransferOpts::new(Some(progress), Some(cancel.clone()));
            opts.batch = part.map(|p| p.place.clone());
            opts.modified = modified;
            // Progress is for the whole file across attempts; whether THIS attempt moved is what says the
            // other device accepted. A prompt left unanswered ends in a timeout with nothing moved.
            let before = tr::progress_of(row).map_or(0, |(d, _)| d);
            let p = path.to_path_buf();
            let r = dial(
                node,
                id,
                node.send_file_resumable(
                    id,
                    &file_name,
                    size,
                    "",
                    move || std::fs::File::open(&p).map(tokio::fs::File::from_std),
                    token,
                    opts,
                ),
            )
            .await;
            match r {
                Ok(_) => break,
                Err(e)
                    if crate::queue::should_retry(
                        matches!(
                            e,
                            pb_transport::Error::Transport(_)
                                | pb_transport::Error::Closed
                                | pb_transport::Error::Timeout
                        ),
                        attempt,
                        cancel.is_cancelled(),
                        attempt_bytes(before, tr::progress_of(row).map_or(0, |(d, _)| d)),
                    ) =>
                {
                    attempt += 1;
                    log.line(&format!(
                        "FILE send \"{file_name}\" interrupted, retry {attempt} of {}",
                        crate::queue::MAX_RETRIES
                    ));
                    tokio::time::sleep(std::time::Duration::from_secs(2)).await;
                }
                Err(e) => return Err(e),
            }
        }
        Ok::<_, pb_transport::Error>(size)
    }
    .await;
    let took = started.elapsed();
    let mut outcome = SendOutcome::Done;
    let mut why = None;
    match result {
        Ok(size) => {
            seen(node, id);
            let mbps = size as f64 / 1e6 / took.as_secs_f64().max(1e-3);
            log.line(&format!(
                "FILE sent \"{file_name}\" {size} bytes to \"{name}\" in {:.2}s ({mbps:.1} MB/s)",
                took.as_secs_f64()
            ));
            // A set is one row, one entry and one notice, when its last file is there.
            if part.is_none() {
                tr::finish(row, None);
                record(
                    settings,
                    id,
                    crate::timeline::file_entry(
                        name,
                        crate::timeline::Dir::ToPhone,
                        &file_name,
                        size,
                        Some(path),
                    ),
                );
                ui(UiEvent::Info(format!("Sent {file_name} to {name}")));
            }
        }
        Err(e) => {
            let done = tr::progress_of(row).map_or(0, |(d, _)| d);
            let mbps = done as f64 / 1e6 / took.as_secs_f64().max(1e-3);
            match e {
                pb_transport::Error::Cancelled | pb_transport::Error::PeerCancelled => {
                    let by = if matches!(e, pb_transport::Error::PeerCancelled) {
                        tr::cancel(row, tr::CancelBy::Peer);
                        "peer"
                    } else {
                        tr::cancel_reason(row)
                    };
                    outcome = SendOutcome::Cancelled(by);
                    log.line(&format!(
                        "FILE send \"{file_name}\" cancelled by {by} after {done} of {total} bytes ({mbps:.1} MB/s)"
                    ));
                    crate::applog::emit(crate::applog::file_cancelled(
                        "sent",
                        &file_name,
                        done,
                        by,
                        took.as_secs_f64(),
                        mbps,
                    ));
                    if by == "peer" {
                        ui(UiEvent::Info(format!("{name} cancelled {file_name}")));
                    }
                }
                e => {
                    outcome = if keeps_its_place(&e) {
                        SendOutcome::NotThere
                    } else if matches!(
                        e,
                        pb_transport::Error::Declined | pb_transport::Error::NoSpace
                    ) {
                        SendOutcome::Refused
                    } else {
                        SendOutcome::Failed
                    };
                    log.line(&format!("FILE send \"{file_name}\" failed: {e}"));
                    let f = tr::describe(
                        tr::Dir::Send,
                        &e,
                        &tr::Ctx {
                            peer: name,
                            file: &file_name,
                            folder: "",
                            refusal: None,
                        },
                    );
                    if part.is_some() {
                        // The set says it once, at its end.
                        why = Some(f);
                    } else {
                        // A pause or cancel that raced the failure keeps its own wording.
                        let live = tr::fail(row, f.clone());
                        if live && outcome != SendOutcome::NotThere {
                            ui(UiEvent::Info(format!("{}. {}", f.title, f.hint)));
                        }
                    }
                }
            }
        }
    }
    (outcome, why)
}

/// Runs a session with the "reinstalled or reset" note following the
/// transport on open and close (`with_session_notes`).
/// One session in the log: a numbered start line, and on drop its end line. A guard, so that a time limit or an
/// abort that drops [`pump_session`] half way still ends the pair.
struct SessionLog {
    log: Log,
    head: String,
    why: String,
}

impl SessionLog {
    fn new(log: &Log, name: &str) -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let head = format!("SESSION \"{name}\" #{n}");
        log.line(&head);
        Self {
            log: log.clone(),
            head,
            why: "closed by this PC".into(),
        }
    }
}

impl Drop for SessionLog {
    fn drop(&mut self) {
        // No quote of its own: the name's cut runs from the line's first quote to its last.
        let why = self.why.replace('"', "'");
        self.log.line(&format!("{} ended: {why}", self.head));
    }
}

async fn pump(
    s: Session,
    node: Node,
    log: Log,
    ui: Arc<impl Fn(UiEvent) + Send + Sync + 'static>,
    settings: SharedSettings,
    clip: Arc<Mutex<ClipSync>>,
    images: Arc<ToastImages>,
) {
    let peer = s.peer;
    // A pause ends it from outside.
    let _registered = crate::pause::register(s.closer());
    with_session_notes(
        &node,
        &peer,
        pump_session(s, log, ui, settings, clip, images),
    )
    .await;
}

/// What a reconnect that came to nothing is called.
fn ended_words(name: &str, what: &str, e: &pb_transport::Error) -> String {
    match e {
        pb_transport::Error::Declined => format!("{name} stopped sharing its {what}"),
        _ => format!("Lost the connection to {name}"),
    }
}

/// What a batch of files says about those not started: `waiting` are behind a paused queue, `full` did not fit.
/// What is said once about a choice that was not all taken.
fn left_out_notices(found: &crate::queue::Expanded) -> Vec<String> {
    let mut said = Vec::new();
    if found.left_out > 0 {
        said.push(format!(
            "Relay sends at most 5,000 files at once: {} were left out, from {} on",
            found.left_out, found.first_left_out
        ));
    }
    if found.unreadable > 0 {
        said.push(format!(
            "Relay couldn't read {} of what you chose, so it is not sent",
            found.unreadable
        ));
    }
    if found.files.is_empty() && said.is_empty() {
        said.push("There are no files in what you chose".into());
    }
    said
}

fn queue_notices(name: &str, waiting: &[String], full: &[String]) -> Vec<String> {
    let max = crate::queue::MAX_PER_DEVICE;
    let some = |files: &[String]| match files {
        [one] => one.clone(),
        more => format!("{} files", more.len()),
    };
    let mut said = Vec::new();
    if !waiting.is_empty() {
        said.push(format!(
            "The queue is paused: {} will go to {name} when you choose Resume queue on the Transfers page",
            some(waiting)
        ));
    }
    if !full.is_empty() {
        let were = if full.len() == 1 { "was" } else { "were" };
        said.push(format!(
            "{name} already has {max} files waiting; {} {were} not added",
            some(full)
        ));
    }
    if said.is_empty() {
        return said;
    }
    vec![said.join(". ")]
}

/// The screen window's switches: Pin, Dim and Touch as they are set now, else as `before`.
fn window_switches(settings: &SharedSettings, before: (bool, bool, bool)) -> (bool, bool, bool) {
    settings
        .lock()
        .map(|s| (s.screen_pinned, s.screen_dim, s.screen_touch))
        .unwrap_or(before)
}

/// The log line for a pairing question.
fn sas_log_line(_sas: &str, peer_name: &str) -> String {
    format!("SAS shown to compare, peer=\"{peer_name}\"")
}

/// The log line for a new pairing code. The code holds a one-time secret, so only the round is written; a
/// `test-hooks` build (never shipped: CI checks release exes for test-hook strings) keeps the code for the
/// local harness that pairs its CLI from the log.
fn code_log_line(round: u32, code: &str) -> String {
    if cfg!(feature = "test-hooks") {
        format!("CODE round={round} {code}")
    } else {
        format!("CODE round={round}")
    }
}

/// The phone's answer to a clipboard request that sent nothing, from a connection of its own or on the PC's
/// request connection (a refusal there). Only the phone that was asked completes the request, once.
fn pull_result(
    peer_id: &str,
    peer_name: &str,
    r: pb_protocol::control::ClipboardPullResult,
    log: &Log,
    ui: &(impl Fn(UiEvent) + ?Sized),
) {
    let Some(was_auto) = PULL
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .answered_from_auto(peer_id)
    else {
        log.line("PULL ignored an unsolicited clipboard result");
        return;
    };
    let said = crate::clip_pull::shown_reason(&r.reason);
    log.line(&format!("PULL answer from \"{peer_name}\": {said}"));
    // A request the PC made by itself ends quietly: there was nothing new, or the phone could not read.
    if !was_auto || (!r.ok && crate::clip_pull::refusal_is_about_the_clip(&r.reason)) {
        let reason = if said.is_empty() {
            "The phone sent nothing".to_owned()
        } else {
            said
        };
        ui(UiEvent::Pill(reason, 6));
    }
}

async fn pump_session(
    mut s: Session,
    log: Log,
    ui: Arc<impl Fn(UiEvent) + Send + Sync + 'static>,
    settings: SharedSettings,
    clip: Arc<Mutex<ClipSync>>,
    images: Arc<ToastImages>,
) {
    let mut lines = SessionLog::new(&log, &s.peer_name);
    let _open = OpenSession::new(s.peer, s.remote_addr());
    let mut notify_rate =
        pb_transport::notify::RateWindow::new(pb_transport::notify::MAX_NOTIFY_PER_SEC);
    loop {
        let msg = s.recv().await;
        if matches!(
            msg,
            Ok(Some(
                ControlMsg::Notification(_)
                    | ControlMsg::NotifyIcon(_)
                    | ControlMsg::NotifyRemoved(_)
                    | ControlMsg::NotifySync(_)
            ))
        ) && !notify_rate.hit()
        {
            log.line(&format!(
                "NOTIFY flood from \"{}\": session closed",
                s.peer_name
            ));
            s.closer().close(b"notify flood");
            break;
        }
        match msg {
            Ok(Some(ControlMsg::NotifyIcon(i))) => {
                images.icon(&i.hash, &i.png);
            }
            Ok(Some(ControlMsg::Notification(n))) => {
                let tag = crate::notify::tag(&s.peer, &n.key);
                let logo = images.icon_path(&n.icon_hash);
                let picture = (!n.picture.is_empty())
                    .then(|| images.picture(&tag, &n.picture))
                    .flatten();
                log.line(&crate::notify::posted_log_line(&n.package, &n.key));
                ui(UiEvent::Notify {
                    peer: s.peer,
                    from: s.peer_name.clone(),
                    n: Box::new(n),
                    logo,
                    picture,
                });
            }
            Ok(Some(ControlMsg::NotifyRemoved(r))) => ui(UiEvent::NotifyRemoved {
                peer: s.peer,
                key: r.key,
            }),
            Ok(Some(ControlMsg::NotifySync(x))) => ui(UiEvent::NotifySync {
                peer: s.peer,
                keys: x.keys,
            }),
            Ok(Some(ControlMsg::ClipboardText(c))) => {
                if !clipboard_allowed(&settings, &s.peer.to_string(), true, false) {
                    log.line("CLIP ignored: this phone's clipboard permission is off");
                    s.close_declined();
                    break;
                }
                if c.sensitive {
                    log.line(&format!("CLIP from \"{}\" (sensitive)", s.peer_name));
                } else {
                    log.line(&format!(
                        "CLIP from \"{}\" ({} chars)",
                        s.peer_name,
                        c.text.chars().count()
                    ));
                }
                record(
                    &settings,
                    &s.peer,
                    crate::timeline::clip_text_entry(
                        &s.peer_name,
                        crate::timeline::Dir::ToPc,
                        &c.text,
                        c.sensitive,
                    ),
                );
                ui(UiEvent::Clipboard {
                    peer_id: s.peer.to_string(),
                    from: s.peer_name.clone(),
                    text: c.text,
                    sensitive: c.sensitive,
                });
            }
            Ok(Some(ControlMsg::ClipboardPullResult(r))) => {
                pull_result(&s.peer.to_string(), &s.peer_name, r, &log, &*ui);
            }
            Ok(Some(ControlMsg::ClipboardUpdate(u))) => {
                // A clip the PC asked for is wanted even with Universal Clipboard off.
                let (pulled, newer_here) = {
                    let mut g = PULL.lock().unwrap_or_else(|p| p.into_inner());
                    let wanted = g.pending_from(&s.peer.to_string(), std::time::Instant::now());
                    // A copy made on this PC after the automatic request went out is newer than this clip.
                    let newer_here = wanted
                        && g.is_auto()
                        && crate::clip_auto::superseded(
                            g.started_at(),
                            crate::clip_auto::last_local_change(),
                        );
                    g.answered_from(&s.peer.to_string());
                    (wanted, newer_here)
                };
                if newer_here {
                    log.line("CLIPSYNC dropped: this PC's clipboard changed after the request, so the phone's clip is older");
                    continue;
                }
                if !clipboard_allowed(&settings, &s.peer.to_string(), pulled, false) {
                    log.line(
                        "CLIPSYNC ignored: clipboard is off, paused, or not allowed for this phone",
                    );
                    s.close_declined();
                    break;
                }
                clip.lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .text
                    .received(clip_hash(&u.text), std::time::Instant::now());
                if u.sensitive {
                    log.line(&format!(
                        "CLIPSYNC received a sensitive clip from \"{}\"",
                        s.peer_name
                    ));
                } else {
                    log.line(&format!(
                        "CLIPSYNC received {} chars from \"{}\"",
                        u.text.chars().count(),
                        s.peer_name
                    ));
                }
                record(
                    &settings,
                    &s.peer,
                    crate::timeline::clip_text_entry(
                        &s.peer_name,
                        crate::timeline::Dir::ToPc,
                        &u.text,
                        u.sensitive,
                    ),
                );
                ui(UiEvent::RemoteClipboard {
                    peer_id: s.peer.to_string(),
                    pulled,
                    from: s.peer_name.clone(),
                    text: u.text,
                    sensitive: u.sensitive,
                });
            }
            Ok(Some(ControlMsg::InputStart(start))) => {
                let from = s.peer_name.clone();
                let peer_hex = s.peer.to_string();
                let perm = perms_of(&settings, &peer_hex).control;
                let mut allow = perm == crate::devices::Allow::Always;
                if perm == crate::devices::Allow::Never {
                    log.line(&format!("INPUT from \"{from}\" refused: set to Never"));
                } else if !allow {
                    // Ask. "Always allow" is stored by the dialog for this phone only; "Allow once" is not.
                    let (tx, rx) = oneshot::channel();
                    ui(UiEvent::AskControl {
                        from: from.clone(),
                        peer_id: s.peer.to_string(),
                        reply: tx,
                    });
                    allow = tokio::select! {
                        r = rx => r.unwrap_or(false),
                        _ = tokio::time::sleep(std::time::Duration::from_secs(60)) => false,
                        // Paused, or the phone went away: the question closes, as for a file.
                        _ = s.closed() => false,
                    };
                }
                log.line(&format!("INPUT from \"{from}\" allowed={allow}"));
                if allow {
                    ui(UiEvent::Info(format!("{from} is controlling this PC")));
                }
                // Only an allowed session is kept, and it removes only itself: another InputStart ending (a
                // refused one too) must not leave this one running after control is turned off.
                let mine = allow.then(|| phone_control().add(s.closer()));
                let mut injector = pb_platform_win::input::Injector::default();
                let started = Instant::now();
                let mut n = 0u64;
                let r = pb_transport::input::receive_input(&mut s, start, allow, |e| {
                    n += 1;
                    injector.inject(e);
                })
                .await;
                drop(injector); // releases anything still held
                if let Some(id) = mine {
                    phone_control().remove(id);
                }
                if allow {
                    log.line(&format!(
                        "INPUT from \"{from}\" ended after {:.1}s, {n} events: {r:?}",
                        started.elapsed().as_secs_f32()
                    ));
                    ui(UiEvent::Info(format!("{from} stopped controlling this PC")));
                }
                break;
            }
            Ok(Some(ControlMsg::Offer(offer))) => {
                let auto = perms_of(&settings, &s.peer.to_string()).auto_accept;
                let (dir, allow_shortcuts) = settings
                    .lock()
                    .map(|x| (x.save_dir.clone(), x.allow_shortcut_files))
                    .unwrap_or((std::env::temp_dir(), false));
                let is_image = offer.kind == pb_protocol::control::OfferKind::ClipboardImage as i32;
                let is_file = offer.kind == pb_protocol::control::OfferKind::File as i32;
                let file_label = pb_transport::files::sanitize_file_name(&offer.name);
                let action = if crate::shared_text::bypasses_file_prompt(offer.kind) {
                    crate::motw::OfferAction::Accept
                } else {
                    crate::motw::offer_action(
                        auto,
                        if is_file {
                            crate::motw::risk(&file_label)
                        } else {
                            pb_transport::files::FileRisk::Normal
                        },
                        allow_shortcuts,
                    )
                };
                let refusal = is_file
                    .then(|| pb_transport::files::refusal(&dir, offer.size, DEFAULT_MAX_FILE))
                    .flatten();
                // A file of a set (folders, many files): one question and one row for all of them.
                let set = offer.batch.clone().filter(|_| is_file);
                let key = set.as_ref().map(|b| (s.peer.to_string(), b.id));
                // The same file offered again (the phone's link died): the old session goes first.
                let running = match &set {
                    Some(b) => {
                        let file = (s.peer.to_string(), b.id, b.index);
                        receiving().end_stale(&file).await;
                        let closer = s.closer();
                        Some(receiving().start(file, move || closer.close(b"offered again")))
                    }
                    None => None,
                };
                // Cancel on the set's row, pressed between two files, is its answer from now on.
                let cancelled = key.as_ref().is_some_and(|k| {
                    let row = sets().get(k).and_then(|set| tr::handle(set.row));
                    matches!(
                        row,
                        Some((
                            tr::State::Cancelled(tr::CancelBy::User | tr::CancelBy::Peer),
                            _
                        ))
                    )
                });
                if let (Some(b), true) = (&set, cancelled) {
                    s.answer_batch(b.id, false);
                }
                // A phone over its quota is refused before anything asks the person; the reservation is held
                // until the file is done.
                let permit =
                    is_file.then(|| s.admit(&offer, pb_transport::files::free_bytes(&dir)));
                let over_quota = permit.as_ref().and_then(|r| r.as_ref().err().copied());
                let permit = permit.and_then(|r| r.ok());
                let verdict = permit.as_ref().map(|p| p.verdict(&file_label));
                let ask_set = set
                    .as_ref()
                    .filter(|_| verdict == Some(Verdict::Ask(Ask::Batch)));
                let mut expired = false;
                let known_kind = pb_protocol::control::OfferKind::try_from(offer.kind).is_ok();
                let accept = if !known_kind {
                    // The transport refuses it whatever is answered here: never ask the person about it.
                    log.line(&format!(
                        "FILE refused: an offer of unknown kind {} from \"{}\"",
                        offer.kind, s.peer_name
                    ));
                    false
                } else if let Some(why) = over_quota {
                    log.line(&format!(
                        "FILE refused: over quota ({why:?}) from \"{}\"",
                        s.peer_name
                    ));
                    ui(UiEvent::Info(match why {
                        pb_transport::quota::QuotaRefusal::NotEnoughSpace => format!(
                            "Relay refused a file from {}: its files would not fit on this disk",
                            s.peer_name
                        ),
                        _ => format!(
                            "Relay refused files from {}: too many requests",
                            s.peer_name
                        ),
                    }));
                    false
                } else if is_image {
                    // A clipboard picture is governed by the sharing switches, not
                    // the file prompt, and is never written to the save folder.
                    let on = clipboard_allowed(&settings, &s.peer.to_string(), false, true);
                    if !on {
                        log.line("CLIPSYNC image ignored: pictures, clipboard or this phone's clipboard grant are off, or Relay is paused");
                    }
                    on
                } else if refusal.is_some() {
                    // Too big or no room: say so now, never ask "Save it?".
                    false
                } else if action == crate::motw::OfferAction::Refuse {
                    log.line(&format!("FILE refused a shortcut file \"{file_label}\""));
                    ui(UiEvent::Info(format!(
                        "Relay refused a shortcut file from {}: {file_label}",
                        s.peer_name
                    )));
                    false
                } else if cancelled || verdict == Some(Verdict::Decline) {
                    false
                } else if verdict == Some(Verdict::Accept) {
                    true
                } else if action == crate::motw::OfferAction::Accept {
                    // "Always accept" is the answer for the whole set too.
                    if let Some(b) = ask_set {
                        s.answer_batch(b.id, true);
                    }
                    true
                } else {
                    let (tx, mut rx) = oneshot::channel();
                    ui(UiEvent::IncomingOffer {
                        from: s.peer_name.clone(),
                        peer_id: s.peer.to_string(),
                        can_always: is_file
                            && crate::motw::offers_always(crate::motw::risk(&file_label), auto),
                        name: ask_set.map_or_else(|| file_label.clone(), set_question),
                        size: ask_set.map_or(offer.size, |b| b.total),
                        folder: dir.clone(),
                        reply: OfferReply::new(tx),
                    });
                    // Leaving this block drops `rx`: the dialog sees the
                    // offer is dead and closes itself.
                    tokio::select! {
                        r = &mut rx => {
                            // Only the person's own answer is kept for the set.
                            if let (Ok(yes), Some(b)) = (&r, ask_set) {
                                s.answer_batch(b.id, *yes);
                            }
                            r.unwrap_or(false)
                        }
                        _ = tokio::time::sleep(pb_transport::files::OFFER_TIMEOUT) => {
                            expired = true;
                            false
                        }
                        // Paused, or the phone went away while we asked.
                        _ = s.closed() => false,
                    }
                };
                let from = s.peer_name.clone();
                let started = Instant::now();
                let set_row = match (&set, &key) {
                    (Some(b), Some(k)) if accept => Some(set_row(k, b, &from)),
                    _ => None,
                };
                let base = set_row.as_ref().map_or(0, |r| r.2);
                let set_row = set_row.map(|(row, cancel, _)| (row, cancel));
                let in_set = set_row.is_some();
                let tracked = set_row.or_else(|| {
                    (is_file && (accept || refusal.is_some())).then(|| {
                        tr::start(tr::NewTransfer {
                            dir: tr::Dir::Receive,
                            peer_id: s.peer.to_string(),
                            peer: from.clone(),
                            name: file_label.clone(),
                            size: offer.size,
                            path: None,
                            batch: None,
                        })
                    })
                });
                if let (Some((row, _)), true) = (&tracked, accept) {
                    log.line(&format!(
                        "FILE receive start \"{file_label}\" {} bytes from \"{from}\"",
                        offer.size
                    ));
                    crate::applog::emit(crate::applog::file_started(
                        "received",
                        &file_label,
                        offer.size,
                    ));
                    let _ = row;
                }
                let mut opts = TransferOpts::new(
                    tracked.as_ref().map(|(row, _)| match &set {
                        Some(b) if in_set => tr::progress_from(*row, base, b.total),
                        _ => tr::progress_cb(*row),
                    }),
                    tracked.as_ref().map(|(_, c)| c.clone()),
                );
                // Or the phone would read "no room" as a no.
                opts.no_space =
                    over_quota == Some(pb_transport::quota::QuotaRefusal::NotEnoughSpace);
                if let Some(r) = RESUME.get() {
                    opts = opts.with_resume(r.clone());
                }
                let offer_size = offer.size;
                let pulled_image = if is_image && accept {
                    let mut g = PULL.lock().unwrap_or_else(|p| p.into_inner());
                    let since = auto_since(&g);
                    g.image_started(std::time::Instant::now(), &s.peer.to_string())
                        .map(|generation| (generation, since))
                } else {
                    None
                };
                let outcome =
                    receive_offer_with(&mut s, offer, accept, &dir, DEFAULT_MAX_FILE, opts).await;
                match outcome {
                    Ok(Received::File { path, size }) => {
                        // Downloaded-file treatment (SmartScreen, Protected View).
                        if let Err(e) = crate::motw::mark(&path) {
                            log.line(&format!("FILE not marked as from the internet: {e}"));
                        }
                        let mbps = size as f64 / 1e6 / started.elapsed().as_secs_f64().max(1e-3);
                        log.line(&format!(
                            "FILE received \"{}\" ({size} bytes, {mbps:.1} MB/s) from \"{from}\"",
                            path.display()
                        ));
                        let name = path
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_else(|| "file".into());
                        // A set is one entry and one notice, when its last file is in.
                        let done = match (&set, &key, &tracked) {
                            (Some(b), Some(k), Some((row, _))) if in_set => {
                                let ended = sets().saved(k, b.index, size, &b.folder);
                                match ended {
                                    Some(set) => {
                                        let label = set.label();
                                        let top = set_top(&dir, &label, &b.folder);
                                        Some((Some(*row), top, label, b.total, true))
                                    }
                                    None => {
                                        step_set(k, *row, b.total);
                                        quiet_set(k.clone(), from.clone());
                                        None
                                    }
                                }
                            }
                            _ => {
                                let row = tracked.as_ref().map(|t| t.0);
                                Some((row, path.clone(), name, size, false))
                            }
                        };
                        if let Some((row, path, name, size, whole)) = done {
                            record(
                                &settings,
                                &s.peer,
                                crate::timeline::file_entry(
                                    &from,
                                    crate::timeline::Dir::ToPc,
                                    &name,
                                    size,
                                    Some(&path),
                                ),
                            );
                            if let Some(row) = row {
                                tr::finish(row, Some(path.clone()));
                            }
                            let set = whole.then(|| (name, dir.clone()));
                            ui(UiEvent::FileReceived {
                                from,
                                path,
                                size,
                                set,
                            });
                        }
                    }
                    Ok(Received::Again) => {
                        log.line(&format!(
                            "FILE \"{file_label}\" from \"{from}\" was saved before, not saved again"
                        ));
                        match (&tracked, &key) {
                            (Some((row, _)), Some(k)) if in_set => {
                                // Saved before, its answer lost: it counts, or the set would read as short.
                                let ended = set
                                    .as_ref()
                                    .map(|b| sets().saved(k, b.index, offer_size, &b.folder));
                                if matches!(ended, Some(Some(_))) {
                                    tr::finish(*row, None);
                                } else {
                                    quiet_set(k.clone(), from.clone());
                                }
                            }
                            (Some((row, _)), _) => tr::finish(*row, None),
                            _ => {}
                        }
                    }
                    Ok(Received::Text(t)) => {
                        record(
                            &settings,
                            &s.peer,
                            crate::timeline::clip_text_entry(
                                &from,
                                crate::timeline::Dir::ToPc,
                                &t,
                                false,
                            )
                            .saying(&t),
                        );
                        ui(UiEvent::SharedText { from, text: t })
                    }
                    Ok(Received::Link(l)) => {
                        log.line(&format!("LINK from \"{from}\""));
                        ui(UiEvent::Link { from, url: l });
                    }
                    Ok(Received::Image(png)) => {
                        // As for text: a copy made on this PC after the automatic request went out is newer.
                        let older = pulled_image.is_some_and(|(_, since)| {
                            crate::clip_auto::superseded(
                                since,
                                crate::clip_auto::last_local_change(),
                            )
                        });
                        if let Some((generation, _)) = pulled_image {
                            PULL.lock()
                                .unwrap_or_else(|p| p.into_inner())
                                .image_finished(generation);
                        }
                        if older {
                            log.line("CLIPSYNC dropped: this PC's clipboard changed after the request, so the phone's picture is older");
                        } else {
                            log.line(&format!(
                                "CLIPSYNC received an image ({} bytes) from \"{from}\"",
                                png.len()
                            ));
                            record(
                                &settings,
                                &s.peer,
                                crate::timeline::clip_image_entry(
                                    &from,
                                    crate::timeline::Dir::ToPc,
                                    &png,
                                ),
                            );
                            clip.lock()
                                .unwrap_or_else(|p| p.into_inner())
                                .image
                                .received(&png);
                            ui(UiEvent::RemoteImage {
                                peer_id: s.peer.to_string(),
                                from,
                                png,
                            });
                        }
                    }
                    Err(e) => {
                        if let Some((generation, _)) = pulled_image {
                            if PULL
                                .lock()
                                .unwrap_or_else(|p| p.into_inner())
                                .image_finished(generation)
                            {
                                ui(UiEvent::Pill(
                                    "The phone's picture couldn't be received. Try again".into(),
                                    6,
                                ));
                            }
                        }
                        log.line(&format!("OFFER from \"{from}\" not received: {e}"));
                        if running.as_ref().is_some_and(|r| r.replaced()) {
                            break;
                        }
                        let took = started.elapsed();
                        if let Some((row, _)) = &tracked {
                            let done = tr::progress_of(*row).map_or(0, |(d, _)| d);
                            let mbps = done as f64 / 1e6 / took.as_secs_f64().max(1e-3);
                            match e {
                                pb_transport::Error::Cancelled
                                | pb_transport::Error::PeerCancelled => {
                                    let by = if matches!(e, pb_transport::Error::PeerCancelled) {
                                        tr::cancel(*row, tr::CancelBy::Peer);
                                        ui(UiEvent::Info(format!("{from} cancelled {file_label}")));
                                        "peer"
                                    } else {
                                        tr::cancel_reason(*row)
                                    };
                                    log.line(&format!(
                                        "FILE receive \"{file_label}\" cancelled by {by} after {done} of {offer_size} bytes ({mbps:.1} MB/s)"
                                    ));
                                    crate::applog::emit(crate::applog::file_cancelled(
                                        "received",
                                        &file_label,
                                        done,
                                        by,
                                        took.as_secs_f64(),
                                        mbps,
                                    ));
                                }
                                // A file of a set the phone may send again: the row waits for it a minute.
                                pb_transport::Error::Transport(_)
                                | pb_transport::Error::Closed
                                | pb_transport::Error::Timeout
                                    if in_set =>
                                {
                                    if let Some(k) = &key {
                                        quiet_set(k.clone(), from.clone());
                                    }
                                }
                                e => {
                                    let f = tr::describe(
                                        tr::Dir::Receive,
                                        &e,
                                        &tr::Ctx {
                                            peer: &from,
                                            file: &file_label,
                                            folder: &dir.display().to_string(),
                                            refusal,
                                        },
                                    );
                                    // A pause that raced the failure keeps its wording.
                                    if tr::fail(*row, f.clone()) {
                                        ui(UiEvent::Info(format!("{}. {}", f.title, f.hint)));
                                    }
                                }
                            }
                        } else if expired && matches!(e, pb_transport::Error::Declined) {
                            ui(UiEvent::Info(format!(
                                "{from}'s file {file_label} wasn't saved: nobody answered in time. Send it again from the phone."
                            )));
                        }
                    }
                }
                break;
            }
            Ok(Some(ControlMsg::StartHere(m))) => {
                match phone_start(m.kind, &s.peer.to_string(), start_running) {
                    Some(cmd) => {
                        lines.why = "asked for a start, taken up".into();
                        if m.kind == pb_protocol::control::StartKind::PcAudio as i32 {
                            crate::audio::phone_asked(s.peer);
                        }
                        ui(UiEvent::PhoneAsks(cmd));
                        s.close_taken();
                    }
                    None => {
                        lines.why = "asked for a start, not possible now".into();
                        s.close_declined();
                    }
                }
                break;
            }
            Ok(Some(ControlMsg::LockPc(_))) => {
                let allowed = settings.lock().map(|x| x.allow_lock).unwrap_or(false);
                let from = s.peer_name.clone();
                if answer_lock(allowed, crate::diagnose::lock_this_pc) {
                    lines.why = "asked to lock, locked".into();
                    s.close_taken();
                } else {
                    // The phone must not read the close at the end of its stream as done.
                    lines.why = "asked to lock, not done".into();
                    s.close_declined();
                    ui(UiEvent::Info(if allowed {
                        format!("Windows didn't let {from} lock this PC")
                    } else {
                        format!("{from} asked to lock this PC. Turn on Let my phone lock this PC to allow it")
                    }));
                }
                break;
            }
            Ok(Some(_)) => {}
            Ok(None) => {
                lines.why = "the phone closed it".into();
                s.close_taken();
                break;
            }
            Err(e) => {
                // How the phone ended it (idle, going away...), not only the stream error it caused.
                lines.why = match s.end_word() {
                    Some(how) => format!("the phone {how}"),
                    None => e.to_string(),
                };
                break;
            }
        }
    }
}

use crate::toast_images::ToastImages;

/// Open the phone-screen window: ask the phone, then show its screen.
/// `again`: the link dropped a moment ago; retry quietly for 30 s (the
/// phone resumes without asking within its grace).
fn show_screen(
    node: Node,
    id: PeerId,
    name: String,
    log: Log,
    ui: Arc<dyn Fn(UiEvent) + Send + Sync>,
    settings: SharedSettings,
    again: bool,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>> {
    Box::pin(async move {
        let (pinned, dim, touch_on, sharp) = settings
            .lock()
            .map(|s| {
                (
                    s.screen_pinned,
                    s.screen_dim,
                    s.screen_touch,
                    s.screen_sharp,
                )
            })
            .unwrap_or_default();
        let codecs = crate::screen_decode::supported_codecs();
        let start = pb_protocol::control::ScreenStart {
            id: 0,
            max_long_side: if sharp { 0 } else { 1920 },
            fps: 60,
            codecs: codecs.iter().map(|c| *c as u32).collect(),
            dim,
            sharp,
        };
        let deadline = Instant::now() + std::time::Duration::from_secs(30);
        loop {
            let t0 = Instant::now();
            // A retry after a lost link is for the dimmed "Reconnecting"
            // window: closed by the user, nothing is brought back.
            if again && !crate::screen_window::is_open() {
                return;
            }
            if !again {
                ui(UiEvent::Info(format!("Waiting for {name}\u{2026}")));
            }
            let asked = {
                let (ui, name, log) = (ui.clone(), name.clone(), log.clone());
                move || {
                    log.line(&format!(
                        "SCREEN asked after {} ms (connected)",
                        t0.elapsed().as_millis()
                    ));
                    if !again {
                        ui(UiEvent::Info(format!(
                            "Asking {name} to share its screen\u{2026}"
                        )))
                    }
                }
            };
            match dial(&node, &id, node.open_screen(&id, start.clone(), asked)).await {
                Ok(view) => {
                    seen(&node, &id);
                    log.line(&format!(
                        "SCREEN \"{name}\" sharing ({}x{}) accepted after {} ms",
                        view.accept.width,
                        view.accept.height,
                        t0.elapsed().as_millis()
                    ));
                    if again && !crate::screen_window::is_open() {
                        view.close();
                        return;
                    }
                    if !again {
                        note_started(SCREEN_PHONE);
                    }
                    ui(UiEvent::ScreenShown);
                    let ended = {
                        let (node, log, ui, settings, name) = (
                            node.clone(),
                            log.clone(),
                            ui.clone(),
                            settings.clone(),
                            name.clone(),
                        );
                        let rt = tokio::runtime::Handle::current();
                        move |why: String| {
                            touch(&id);
                            log.line(&format!("SCREEN ended: {why}"));
                            let retry = || {
                                // Maybe only the link: try again for 30 s.
                                let h = rt.spawn(show_screen(
                                    node.clone(),
                                    id,
                                    name.clone(),
                                    log.clone(),
                                    ui.clone(),
                                    settings.clone(),
                                    true,
                                ));
                                keep_retry(&SCREEN_RETRY, id, h.abort_handle());
                            };
                            // Over for good (the phone locked, the user stopped it there): the window goes, so
                            // nothing reads "Reconnecting" for a share that will not come back (audit c4).
                            let retries = crate::screen_end::retries(&why);
                            share_ended(retries, why, &*ui, retry, crate::screen_window::close);
                        }
                    };
                    // Read now, not at the start: Pin, Dim or Touch changed while "Reconnecting…" wins (review I1).
                    let (pinned, dim, touch_on) =
                        window_switches(&settings, (pinned, dim, touch_on));
                    let opts = crate::screen_window::WindowOpts {
                        log: Box::new({
                            let log = log.clone();
                            move |m: &str| log.line(m)
                        }),
                        name: name.clone(),
                        pinned,
                        dim,
                        touch: touch_on,
                        codecs: codecs.clone(),
                        on_pin: Box::new({
                            let ui = ui.clone();
                            move |p| ui(UiEvent::ScreenPinned(p))
                        }),
                        on_dim: Box::new({
                            let ui = ui.clone();
                            move |d| ui(UiEvent::ScreenDim(d))
                        }),
                        on_touch: Box::new({
                            let ui = ui.clone();
                            move |t| ui(UiEvent::ScreenTouch(t))
                        }),
                        on_files: Box::new({
                            let ui = ui.clone();
                            move |f| ui(UiEvent::ScreenFiles(f))
                        }),
                        on_ended: Box::new(ended),
                        on_closed: Box::new(move || touch(&id)),
                    };
                    crate::screen_window::open(view, opts, &tokio::runtime::Handle::current());
                    return;
                }
                Err(e) if again && retry_after(&e) && Instant::now() < deadline => {
                    tokio::time::sleep(std::time::Duration::from_secs(3)).await;
                }
                Err(e) => {
                    log.line(&format!("SCREEN \"{name}\" not shown: {e}"));
                    if again {
                        crate::screen_window::close();
                    }
                    if !again && matches!(e, pb_transport::Error::Declined) {
                        note_declined(id, SessionKind::Screen);
                    }
                    ui(UiEvent::Info(match e {
                        e if again => ended_words(&name, "screen", &e),
                        pb_transport::Error::Declined => format!("{name} didn't share its screen"),
                        pb_transport::Error::Timeout => format!("{name} didn't answer"),
                        e => crate::transfers::session_failure(&e, &name).unwrap_or_else(|| {
                            crate::transfers::reach_failed(
                                &name,
                                "show its screen",
                                own_vpn_to(&id),
                            )
                        }),
                    }));
                    return;
                }
            }
        }
    })
}

/// Remove the camera from this PC: stop streaming, sweep leftovers, then
/// take the installed files and keys away (one UAC prompt).
fn remove_camera(log: &Log, ui: &(dyn Fn(UiEvent) + Send + Sync)) {
    use crate::camera_register::RegisterError;
    crate::camera::stop();
    crate::camera_device::sweep_leftovers(&|m| log.line(m));
    if !crate::camera_register::is_registered() {
        ui(UiEvent::Info("The phone camera is not installed".into()));
        return;
    }
    ui(UiEvent::Info(
        "Removing the phone camera: Windows will ask once for permission".into(),
    ));
    match crate::camera_register::request_unregister() {
        Ok(()) => {
            log.line("CAMERA removed from this PC");
            ui(UiEvent::Info("The phone camera was removed".into()));
        }
        Err(RegisterError::Declined) => {
            ui(UiEvent::Info("The phone camera was not removed".into()));
        }
        Err(RegisterError::Failed(c)) => {
            log.line(&format!("CAMERA remove failed: code {c}"));
            ui(UiEvent::Info(format!(
                "Couldn't remove the phone camera (code {c})"
            )));
        }
    }
}

/// Install the camera source (one UAC prompt). False when it did not work;
/// the reason is told to the user and kept for the camera window.
async fn install_camera(log: &Log, ui: &(dyn Fn(UiEvent) + Send + Sync)) -> bool {
    use crate::camera_register::RegisterError;
    let Some(installing) = crate::camera::InstallGuard::try_new() else {
        ui(UiEvent::Info(
            "The phone camera is already being set up: answer the Windows prompt".into(),
        ));
        return false;
    };
    log.line("CAMERA install asked: Windows shows its permission prompt");
    ui(UiEvent::Info(
        "Setting up the phone camera: Windows will ask once for permission".into(),
    ));
    let sid = crate::ipc::user_sid().unwrap_or_default();
    // The guard moves into the job: aborting this task does not stop the
    // elevated installer, so it must not free the guard either.
    let r = tokio::task::spawn_blocking(move || {
        crate::camera::holding(installing, || {
            crate::camera_register::request_register(&sid)
        })
    })
    .await;
    let why = match r {
        Ok(Ok(())) => {
            log.line("CAMERA source installed");
            return true;
        }
        Ok(Err(RegisterError::Declined)) => {
            log.line("CAMERA install not allowed: the Windows prompt was declined or timed out");
            "The camera needs a one-time permission to install".to_string()
        }
        Ok(Err(RegisterError::Failed(c))) if c == crate::camera_register::EXIT_UNSAFE_FOLDER => {
            log.line("CAMERA install refused: other accounts can change Relay's folder");
            "Other accounts on this PC can change Relay's folder, so the camera can't be \
             installed from it. Move the Relay folder into your own user folder (for \
             example Downloads) and try again"
                .to_string()
        }
        Ok(Err(RegisterError::Failed(c))) => {
            log.line(&format!("CAMERA install failed: code {c}"));
            format!("Couldn't set up the camera (code {c})")
        }
        Err(_) => return false,
    };
    crate::camera::set_last_error(Some(why.clone()));
    ui(UiEvent::Info(why));
    false
}

/// Use the phone's camera: install the source once (one UAC prompt), ask
/// the phone, then run the session. `again`: the link dropped a moment ago;
/// retry quietly for 30 s (the virtual camera stays, repeating the last frame).
fn show_camera(
    node: Node,
    id: PeerId,
    name: String,
    log: Log,
    ui: Arc<dyn Fn(UiEvent) + Send + Sync>,
    again: bool,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>> {
    Box::pin(async move {
        if !again
            && (!crate::camera_register::is_registered() || crate::camera_register::needs_install())
        {
            // Open during the install too, so the first start can be cancelled.
            let _pending = crate::camera::PendingGuard::new();
            if !install_camera(&log, &*ui).await {
                return;
            }
        }
        let codecs = crate::screen_decode::supported_codecs();
        let start = pb_protocol::control::CameraStart {
            id: 0,
            codecs: codecs.iter().map(|c| *c as u32).collect(),
            lens: crate::camera::lens(),
            width: 1920,
            height: 1080,
            fps: 30,
        };
        let deadline = Instant::now() + std::time::Duration::from_secs(30);
        loop {
            let t0 = Instant::now();
            if again && !crate::camera::is_running() {
                return; // stopped by the user meanwhile
            }
            if !again {
                ui(UiEvent::Info(format!("Waiting for {name}\u{2026}")));
            }
            let asked = {
                let (ui, name, log) = (ui.clone(), name.clone(), log.clone());
                move || {
                    log.line(&format!(
                        "CAMERA asked after {} ms (connected)",
                        t0.elapsed().as_millis()
                    ));
                    if !again {
                        ui(UiEvent::Info(format!(
                            "Asking {name} to share its camera\u{2026}"
                        )))
                    }
                }
            };
            // Open while the phone has not answered; any way out clears it.
            let pending = (!again).then(crate::camera::PendingGuard::new);
            let access = crate::camera_register::camera_access();
            if !again && crate::camera_status::blocked_before_asking(access) {
                drop(pending);
                log.line("CAMERA not started: Windows camera access is off (nothing was asked of the phone)");
                tokio::task::spawn_blocking(crate::camera::stop);
                ui(UiEvent::Info(crate::camera_status::start_failure_text(
                    "", access,
                )));
                return;
            }
            let stops = crate::camera::stops();
            let opened = dial(&node, &id, node.open_camera(&id, start.clone(), asked)).await;
            match opened {
                Ok(view) => {
                    seen(&node, &id);
                    log.line(&format!(
                        "CAMERA \"{name}\" streaming ({}x{}, rotation {}) accepted after {} ms",
                        view.accept.width,
                        view.accept.height,
                        view.accept.rotation,
                        t0.elapsed().as_millis()
                    ));
                    if again && !crate::camera::is_running() {
                        view.close();
                        return;
                    }
                    crate::camera::set_lens(view.accept.lens);
                    let codec = pb_video::Codec::from_u32(view.accept.codec)
                        .unwrap_or(pb_video::Codec::H264);
                    let ended = {
                        let (node, log, ui, name) =
                            (node.clone(), log.clone(), ui.clone(), name.clone());
                        let rt = tokio::runtime::Handle::current();
                        move |why: String| {
                            touch(&id);
                            log.line(&format!("CAMERA ended: {why}"));
                            let retry = || {
                                // Maybe only the link: try again for 30 s.
                                let h = rt.spawn(show_camera(
                                    node.clone(),
                                    id,
                                    name.clone(),
                                    log.clone(),
                                    ui.clone(),
                                    true,
                                ));
                                keep_retry(&CAMERA_RETRY, id, h.abort_handle());
                            };
                            let retries = why.starts_with("Phone camera stopped");
                            share_ended(retries, why, &*ui, retry, crate::camera::stop);
                        }
                    };
                    let opts = crate::camera::CameraOpts {
                        log: Box::new({
                            let log = log.clone();
                            move |m: &str| log.line(m)
                        }),
                        on_ended: Box::new(ended),
                    };
                    match crate::camera::start(
                        view,
                        codec,
                        opts,
                        &tokio::runtime::Handle::current(),
                        stops,
                    ) {
                        Ok(true) => {
                            drop(pending);
                            if !again {
                                note_started(CAMERA_PHONE);
                            }
                            ui(UiEvent::Info("Phone camera on".into()));
                        }
                        Ok(false) => log.line("CAMERA stopped while it was starting"),
                        Err(e) => {
                            log.line(&format!("CAMERA start failed: {e}"));
                            crate::camera::stop();
                            ui(UiEvent::Info(crate::camera_status::start_failure_text(
                                &e.to_string(),
                                crate::camera_register::camera_access(),
                            )));
                        }
                    }
                    return;
                }
                Err(e) if again && retry_after(&e) && Instant::now() < deadline => {
                    tokio::time::sleep(std::time::Duration::from_secs(3)).await;
                }
                Err(e) => {
                    log.line(&format!("CAMERA \"{name}\" not started: {e}"));
                    // Nothing keeps the camera alive without a session.
                    tokio::task::spawn_blocking(crate::camera::stop);
                    if !again && matches!(e, pb_transport::Error::Declined) {
                        note_declined(id, SessionKind::Camera);
                    }
                    ui(UiEvent::Info(match e {
                        e if again => ended_words(&name, "camera", &e),
                        pb_transport::Error::Declined => format!("{name} didn't share its camera"),
                        pb_transport::Error::Timeout => format!("{name} didn't answer"),
                        e => crate::transfers::session_failure(&e, &name).unwrap_or_else(|| {
                            crate::transfers::reach_failed(&name, "use its camera", own_vpn_to(&id))
                        }),
                    }));
                    return;
                }
            }
        }
    })
}

#[cfg(windows)]
fn pb_platform_win_wrapper() -> pb_platform_win::Dpapi {
    pb_platform_win::Dpapi
}

#[cfg(test)]
mod tests {
    /// The all-phones switches mirror "some phone has it" into settings.txt. A lost devices.txt must not turn that
    /// into "every phone has it".
    #[test]
    fn a_lost_device_file_does_not_hand_every_phone_the_mirrored_switches() {
        use crate::devices::{Allow, DeviceStore};
        let id = "aa".repeat(32);
        let paired = [id.clone()];
        // A real old install: its globals are its own.
        let mut s = crate::settings::Settings {
            allow_control: true,
            universal_clipboard: true,
            ..Default::default()
        };
        let mut d = DeviceStore::default();
        assert!(super::migrate_globals(&mut d, &paired, &mut s));
        assert_eq!(d.perms(&id).control, Allow::Always);
        assert!(d.perms(&id).clipboard);
        // The same settings after devices.txt went missing.
        let mut lost = DeviceStore::default();
        assert!(!super::migrate_globals(&mut lost, &paired, &mut s));
        assert_eq!(lost.perms(&id).control, Allow::Ask);
        assert!(!lost.perms(&id).clipboard);
    }

    /// The tray icon read "Sharing" until something else happened: a share that ended and is retried sends the UI
    /// an event at once.
    #[test]
    fn a_share_that_ends_by_itself_tells_the_ui_at_once() {
        for retries in [true, false] {
            let events = std::cell::RefCell::new(Vec::new());
            let (mut retried, mut closed) = (false, false);
            super::share_ended(
                retries,
                "Phone camera stopped".into(),
                &|e| events.borrow_mut().push(e),
                || retried = true,
                || closed = true,
            );
            assert_eq!((retried, closed), (retries, !retries));
            let events = events.borrow();
            assert_eq!(events.len(), 1, "{retries}");
            match &events[0] {
                super::UiEvent::PeersChecked => assert!(retries),
                super::UiEvent::Info(_) => assert!(!retries),
                _ => panic!("another event"),
            }
        }
    }

    /// The sweep runs beside the start, so a file being received by then must be left alone.
    #[test]
    fn the_sweep_of_half_received_files_spares_the_ones_written_since_the_start() {
        let dir = std::env::temp_dir().join(format!("pb-sweep-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for name in [".a.partial-1", "keep.txt", ".b.partial-2"] {
            std::fs::write(dir.join(name), b"x").unwrap();
        }
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(60);
        for name in [".a.partial-1", "keep.txt"] {
            let f = std::fs::File::options()
                .write(true)
                .open(dir.join(name))
                .unwrap();
            f.set_modified(old).unwrap();
        }
        super::sweep_partials(
            &dir,
            std::time::SystemTime::now() - std::time::Duration::from_secs(30),
        );
        assert!(!dir.join(".a.partial-1").exists());
        assert!(dir.join("keep.txt").exists());
        assert!(
            dir.join(".b.partial-2").exists(),
            "a transfer's own file was removed"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Both save tests share the one "not on disk" flag, so they run one after the other, each until it is clear.
    static SAVING: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn saved() {
        let until = std::time::Instant::now() + std::time::Duration::from_secs(3);
        while super::DEVICES_UNSAVED.load(std::sync::atomic::Ordering::SeqCst) {
            assert!(std::time::Instant::now() < until, "never tried again");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }

    /// A permission the person turned off must reach the disk, or it comes back at the next start.
    #[test]
    fn a_permission_that_failed_to_save_is_written_once_it_can_be() {
        let _one = SAVING.lock().unwrap_or_else(|p| p.into_inner());
        let d = std::env::temp_dir().join(format!("pb-devices-retry-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        // The folder is not there, so the write fails.
        let path = d.join("devices.txt");
        let store =
            std::sync::Arc::new(std::sync::Mutex::new(crate::devices::DeviceStore::default()));
        let wait = std::time::Duration::from_millis(20);
        let mut told = 0;
        assert!(
            !super::keep_saved(&store, &path, wait, |_| told += 1),
            "the first write fails"
        );
        assert_eq!(told, 1, "the person is told");
        std::fs::create_dir_all(&d).unwrap();
        let until = std::time::Instant::now() + std::time::Duration::from_secs(3);
        while !path.exists() {
            assert!(std::time::Instant::now() < until, "never tried again");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        saved();
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// Part 5 C2: the notice after pairing promised "Devices on this PC", which has no clipboard control; the only way
    /// to include a phone paired later is the Share clipboard switch itself (it grants every paired phone).
    #[test]
    fn the_pairing_notice_names_a_control_that_exists() {
        let on = super::paired_notice("Pixel", true);
        assert!(on.starts_with("Paired with Pixel."), "{on}");
        assert!(!on.contains("Devices"), "{on}");
        let off = super::paired_notice("Pixel", false);
        assert!(
            off.contains("Share clipboard") && !off.contains("Devices"),
            "{off}"
        );
    }

    /// The pairing code holds a one-time secret: whoever reads the log within its 30 s could pair. The log keeps
    /// the round (the app log maps it), never the code.
    #[test]
    #[cfg(not(feature = "test-hooks"))]
    fn the_pairing_code_line_names_the_round_only() {
        let code = "pb1:aaaa:SECRETTOKEN:10.0.0.2:47200";
        let line = super::code_log_line(2, code);
        assert_eq!(line, "CODE round=2");
        assert!(
            !line.contains("pb1:") && !line.contains("SECRETTOKEN"),
            "{line}"
        );
    }

    /// The six digits and the names of devices and files never reach tray.log, which *Keep logs* does not stop.
    #[test]
    fn a_failed_unpair_save_is_tried_again() {
        let _one = SAVING.lock().unwrap_or_else(|p| p.into_inner());
        let d = std::env::temp_dir().join(format!("pb-unpair-retry-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let path = d.join("devices.txt");
        let mut s = crate::devices::DeviceStore::default();
        let id = "ab".repeat(32);
        assert!(s.mark_new(&id));
        let store = std::sync::Arc::new(std::sync::Mutex::new(s));
        let wait = std::time::Duration::from_millis(20);
        let mut told = 0;
        // The folder is not there, so the first write fails.
        super::forget_device(&store, &path, &id, wait, |_| told += 1);
        assert_eq!(told, 1, "the person is told");
        std::fs::create_dir_all(&d).unwrap();
        let until = std::time::Instant::now() + std::time::Duration::from_secs(3);
        while !path.exists() {
            assert!(std::time::Instant::now() < until, "never tried again");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        saved();
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_lost_link_is_not_called_a_stop() {
        use pb_transport::Error;
        let said = |e: &Error| super::ended_words("Pixel 8", "screen", e);
        assert_eq!(said(&Error::Declined), "Pixel 8 stopped sharing its screen");
        assert_eq!(said(&Error::Timeout), "Lost the connection to Pixel 8");
    }

    #[test]
    fn thirty_files_to_a_paused_queue_give_one_message() {
        let files: Vec<String> = (0..30).map(|n| format!("{n}.jpg")).collect();
        let said = super::queue_notices("Pixel 8", &files, &[]);
        assert_eq!(said.len(), 1, "{said:?}");
        assert!(
            said[0].contains("30 files") && said[0].contains("Resume queue"),
            "{said:?}"
        );
        let both = super::queue_notices("Pixel 8", &files[..1], &files[1..]);
        assert_eq!(both.len(), 1, "{both:?}");
        assert!(
            both[0].contains("0.jpg") && both[0].contains("29 files were not added"),
            "{both:?}"
        );
        assert!(super::queue_notices("Pixel 8", &[], &[]).is_empty());
    }

    #[test]
    fn a_reconnect_keeps_dim() {
        let mut s = crate::settings::Settings::default();
        (s.screen_pinned, s.screen_dim, s.screen_touch) = (true, true, false);
        let shared = std::sync::Arc::new(std::sync::Mutex::new(s));
        assert_eq!(
            super::window_switches(&shared, (false, false, true)),
            (true, true, false)
        );
    }

    #[test]
    fn every_session_start_has_an_end_line() {
        let path = std::env::temp_dir().join(format!("pb-log-session-{}", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let log = super::Log::open(path.clone());
        let first = super::SessionLog::new(&log, "Pixel 8");
        let mut second = super::SessionLog::new(&log, "Galaxy");
        second.why = "the phone said \"bye\"".into();
        drop(second);
        drop(first);
        drop(log);
        let text = std::fs::read_to_string(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 4, "{text}");
        let number = |l: &str| {
            l.split('#')
                .nth(1)
                .map(|r| r.split(' ').next().unwrap().to_string())
        };
        assert_eq!(number(lines[0]), number(lines[3]), "{text}");
        assert_eq!(number(lines[1]), number(lines[2]), "{text}");
        assert_ne!(number(lines[0]), number(lines[1]), "{text}");
        assert!(lines[2].contains(" ended: the phone said 'bye'"), "{text}");
        assert!(lines[3].ends_with(" ended: closed by this PC"), "{text}");
        let close = crate::applog::map_line(lines[3].split("] ").nth(1).unwrap()).unwrap();
        assert_eq!(close.kind, "session_close");
        assert!(close.fields.iter().any(|(k, _)| *k == "n"), "{close:?}");
    }

    #[test]
    #[cfg(not(feature = "test-hooks"))]
    fn the_log_holds_no_pairing_code() {
        let path = std::env::temp_dir().join(format!("pb-log-code-{}", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let log = super::Log::open(path.clone());
        log.line(&super::sas_log_line("482913", "Pixel 8"));
        log.line("FILE send \"Q3 plan.pdf\" 4 bytes to \"Ann \"the\" Pixel\"");
        drop(log);
        let text = std::fs::read_to_string(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        for secret in ["482913", "Pixel", "Q3 plan", "Ann", "the"] {
            assert!(!text.contains(secret), "{secret}: {text}");
        }
        assert!(text.contains("\" 4 bytes to \""), "{text}");
    }

    /// Test builds keep the code: the local test harness pairs its CLI from it.
    #[test]
    #[cfg(feature = "test-hooks")]
    fn a_test_build_keeps_the_pairing_code_for_the_harness() {
        assert_eq!(super::code_log_line(2, "pb1:x"), "CODE round=2 pb1:x");
    }

    /// A send to a chosen phone never goes to another one, however long the file dialog was open.
    #[test]
    fn a_chosen_phone_is_the_only_one_a_send_goes_to() {
        let id = |n: u8| pb_identity::Identity::from_seed([n; 32]).peer_id();
        let peers: Peers = Arc::new(Mutex::new(vec![(id(1), "A".into()), (id(2), "B".into())]));
        let settings = SharedSettings::default();
        let to = |c: Option<&str>| send_target(&peers, &settings, c).map(|t| t.1);
        assert_eq!(to(Some(&id(2).to_string())), Ok("B".to_owned()));
        assert_eq!(to(None), Ok("A".to_owned()), "no choice: the default");
        assert_eq!(
            to(Some(&id(3).to_string())),
            Err(CHOSEN_GONE),
            "removed: nowhere"
        );
    }

    use super::*;

    #[test]
    fn a_prompt_left_unanswered_after_earlier_progress_is_not_a_broken_link() {
        // 500 bytes went before the link broke; the second attempt waits for a yes nobody gives.
        assert_eq!(
            attempt_bytes(500, 500),
            0,
            "nothing moved this attempt: no retry"
        );
        assert!(!crate::queue::should_retry(
            true,
            1,
            false,
            attempt_bytes(500, 500)
        ));
        // The yes came and bytes moved, then it broke again: that is retried.
        assert!(crate::queue::should_retry(
            true,
            1,
            false,
            attempt_bytes(500, 900)
        ));
        // The receiver kept nothing and the file restarted at zero, then broke: also retried.
        assert!(crate::queue::should_retry(
            true,
            1,
            false,
            attempt_bytes(500, 100)
        ));
    }

    #[tokio::test]
    async fn a_waiting_request_is_pending_until_cancelled() {
        let slot = Mutex::new(None);
        assert!(!request_pending(&slot));
        assert!(!cancel_request(&slot));
        let h = tokio::spawn(std::future::pending::<()>()).abort_handle();
        *slot.lock().unwrap() = Some(h);
        assert!(request_pending(&slot));
        assert!(cancel_request(&slot));
        assert!(!request_pending(&slot));
        assert!(!cancel_request(&slot));
    }

    /// Node calls that dial a peer (each one can set or clear the
    /// transport's "changed" flag). Split so this test does not match itself.
    const DIALS: [&str; 10] = [
        concat!("node.", "connect("),
        concat!("node.", "send_file("),
        concat!("node.", "send_text("),
        concat!("node.", "send_clipboard_image("),
        concat!("node.", "open_camera("),
        concat!("node.", "open_screen("),
        concat!("node.", "open_input("),
        concat!("node.", "open_input_with("),
        concat!("node.", "notify_action("),
        concat!("node.", "notify_sync_request("),
    ];

    /// Dialling calls in `body` that are not an argument of `dial(` (the
    /// text since the previous `;` must contain it).
    fn undialled(name: &str, body: &str) -> Vec<String> {
        let mut out = Vec::new();
        for needle in DIALS {
            for (at, _) in body.match_indices(needle) {
                let start = body[..at].rfind(';').map_or(0, |i| i + 1);
                if !body[start..at].contains(concat!("dial", "(")) {
                    let line = body[..at].lines().count();
                    out.push(format!("{name}:{line}: {needle}"));
                }
            }
        }
        out
    }

    /// Every tray-side dial goes through `dial`, so the "Reinstalled or
    /// reset" note follows each attempt (src/ scanned recursively).
    #[test]
    fn every_dial_notes_the_changed_flag() {
        fn walk(dir: &std::path::Path, out: &mut Vec<String>) {
            for e in std::fs::read_dir(dir).unwrap() {
                let path = e.unwrap().path();
                if path.is_dir() {
                    walk(&path, out);
                } else if path.extension().and_then(|x| x.to_str()) == Some("rs") {
                    let body = std::fs::read_to_string(&path).unwrap();
                    out.extend(undialled(&path.display().to_string(), &body));
                }
            }
        }
        let mut found = Vec::new();
        walk(
            &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
            &mut found,
        );
        assert!(found.is_empty(), "dial these through `dial`: {found:#?}");
        // The check itself catches a bare call and passes a wrapped one.
        let bare = concat!("let s = node.", "connect(&id).await?;");
        let wrapped = concat!("let s = dial(&node, &id, node.", "connect(&id)).await?;");
        assert_eq!(undialled("x.rs", bare).len(), 1);
        assert!(undialled("x.rs", wrapped).is_empty());
    }

    /// A stand-in for the node's "changed" flags.
    struct FakeFlags {
        changed: Mutex<Vec<PeerId>>,
        paired: Vec<PeerId>,
    }

    impl FakeFlags {
        fn set(&self, id: &PeerId, on: bool) {
            let mut g = self.changed.lock().unwrap();
            g.retain(|p| p != id);
            if on {
                g.push(*id);
            }
        }
    }

    impl ChangedFlags for FakeFlags {
        fn changed(&self, id: &PeerId) -> bool {
            self.changed.lock().unwrap().contains(id)
        }
        fn paired(&self) -> Vec<PeerId> {
            self.paired.clone()
        }
    }

    /// The real hooks copy the flag into the cache at each point the
    /// transport may change it: a session opening and closing, a dial
    /// (either way) and pairing. One test: `on_paired` rewrites the cache.
    #[test]
    fn every_hook_copies_the_transport_flag_into_the_cache() {
        let id = pb_identity::Identity::from_seed([0xC3; 32]).peer_id();
        let flags = FakeFlags {
            changed: Mutex::new(Vec::new()),
            paired: vec![id],
        };
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        rt.block_on(async {
            // Session open clears a stale note; its close notes a new flag.
            CHANGED.lock().unwrap().push(id);
            with_session_notes(&flags, &id, async {
                assert!(!is_changed(&id), "cleared when the session opened");
                flags.set(&id, true);
            })
            .await;
            assert!(is_changed(&id), "noted when the session closed");

            // A dial that cleared the flag (connect worked) clears the note...
            flags.set(&id, false);
            dial(&flags, &id, async {}).await;
            assert!(!is_changed(&id), "a working dial clears the note");
            // ...and one that set it (PeerChanged) notes it, Err or not.
            flags.set(&id, true);
            let r: Result<(), ()> = dial(&flags, &id, async { Err(()) }).await;
            assert!(r.is_err() && is_changed(&id), "a failed dial notes it");
        });
        // Pairing again cleared it in the transport.
        flags.set(&id, false);
        on_paired(&flags);
        assert!(!is_changed(&id), "pairing again clears the note");
    }

    /// A phone that reconnects proves its identity, and the transport clears
    /// its "changed" flag: the cached note must follow, or the UI keeps
    /// saying "Reinstalled or reset".
    #[test]
    fn a_cleared_transport_flag_clears_the_cached_note() {
        let a = pb_identity::Identity::from_seed([0xA1; 32]).peer_id();
        let b = pb_identity::Identity::from_seed([0xB2; 32]).peer_id();
        let mut cache = vec![a, b];
        assert!(
            set_changed(&mut cache, &a, false),
            "cleared: the UI must refresh"
        );
        assert_eq!(cache, [b]);
        assert!(
            !set_changed(&mut cache, &a, false),
            "already clear: no refresh"
        );
        assert!(!set_changed(&mut cache, &b, true), "already noted");
        assert!(set_changed(&mut cache, &a, true));
        assert_eq!(cache, [b, a]);
    }

    #[test]
    fn open_sessions_are_counted_and_stamp_the_last_contact() {
        let id = pb_identity::Identity::from_seed([77; 32]).peer_id();
        assert_eq!(contact(&id), Contact::default());
        let a = OpenSession::new(id, None);
        let b = OpenSession::new(id, None);
        assert_eq!(contact(&id).open, 2);
        drop(a);
        assert_eq!(contact(&id).open, 1);
        drop(b);
        let c = contact(&id);
        assert_eq!(c.open, 0);
        assert!(c
            .last_seen
            .is_some_and(|t| t + 5 >= crate::timeline::now_unix()));
    }

    /// A second InputStart (another phone, or a denied one) ending must not forget the first session's closer:
    /// turning control off has to end it.
    #[test]
    fn a_control_session_that_ends_forgets_only_itself() {
        let mut r = super::Running::new();
        r.add("first phone");
        let second = r.add("second phone");
        r.remove(second);
        let left: Vec<_> = r.all.iter().map(|(_, v)| *v).collect();
        assert_eq!(left, ["first phone"]);
    }

    /// Two saves at once: the older snapshot must not be the one left on disk.
    #[test]
    fn a_slow_older_save_cannot_overwrite_a_newer_one() {
        use std::sync::{mpsc, Arc, Mutex};
        let disk = Arc::new(Mutex::new(""));
        let (writing_tx, writing_rx) = mpsc::channel();
        let d = disk.clone();
        let older = std::thread::spawn(move || {
            super::save_in_order(
                || "older",
                |v| {
                    writing_tx.send(()).unwrap();
                    std::thread::sleep(std::time::Duration::from_millis(300));
                    *d.lock().unwrap() = v;
                },
            );
        });
        writing_rx.recv().unwrap();
        super::save_in_order(|| "newer", |v| *disk.lock().unwrap() = v);
        older.join().unwrap();
        assert_eq!(*disk.lock().unwrap(), "newer");
    }

    /// A copy from a phone whose clipboard is closed is refused out loud; anything read to the end is confirmed.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_session_is_closed_as_declined_or_taken() {
        use pb_protocol::control::{ClipboardText, ControlMsg, NotifyRemoved};
        let node = |seed: u8| async move {
            let store: pb_transport::SharedStore =
                Arc::new(Mutex::new(pb_identity::MemoryPeerStore::default()));
            let config = pb_transport::NodeConfig {
                device_name: format!("node {seed}"),
                port: None,
                discovery_port: None,
                tuning: Default::default(),
            };
            let identity = pb_identity::Identity::from_seed([seed; 32]);
            pb_transport::Node::bind(&identity, store, config)
                .await
                .unwrap()
        };
        let (pc, mut pc_ev) = node(93).await;
        let (phone, _phone_ev) = node(94).await;
        let code = pc
            .open_pairing(vec![format!("127.0.0.1:{}", pc.port())])
            .unwrap();
        let joining = phone.join(&code).await.unwrap();
        let pending = pc_ev.pairings.recv().await.unwrap();
        let (h, j) = tokio::join!(pending.decide(true), joining.decide(true));
        assert!(h.is_ok() && j.is_ok());
        let dir = std::env::temp_dir().join(format!("pb-pump-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let copy = ControlMsg::ClipboardText(ClipboardText {
            text: "not allowed".into(),
            sensitive: false,
        });
        let update = ControlMsg::ClipboardUpdate(pb_protocol::control::ClipboardUpdate {
            text: "not allowed".into(),
            hash: vec![],
            sensitive: false,
        });
        let other = ControlMsg::NotifyRemoved(NotifyRemoved { key: "a".into() });
        for (msg, refused) in [(copy, true), (update, true), (other, false)] {
            let s = phone.connect(&pc.peer_id()).await.unwrap();
            let inc = pc_ev.sessions.recv().await.unwrap();
            let reading = tokio::spawn(pump_session(
                inc,
                Log::open(dir.join("tray.log")),
                Arc::new(|_: UiEvent| {}),
                SharedSettings::default(),
                Arc::default(),
                Arc::new(ToastImages::new(dir.join("toasts"))),
            ));
            s.send(msg).await.unwrap();
            let done = s.finish().await;
            if refused {
                assert!(
                    matches!(done, Err(pb_transport::Error::Declined)),
                    "{done:?}"
                );
            } else {
                done.expect("read and taken");
            }
            reading.await.unwrap();
        }
        // A phone's start reaches the window as the command for that phone, and the phone hears it was taken.
        let asked: Arc<Mutex<Vec<String>>> = Arc::default();
        for (kind, taken) in [
            (pb_protocol::control::StartKind::Screen, true),
            (pb_protocol::control::StartKind::Unspecified, false),
        ] {
            let answer = async { phone.start_here(&pc.peer_id(), kind).await };
            let read = async {
                let inc = pc_ev.sessions.recv().await.unwrap();
                let asked = asked.clone();
                pump_session(
                    inc,
                    Log::open(dir.join("tray.log")),
                    Arc::new(move |e: UiEvent| {
                        if let UiEvent::PhoneAsks(Cmd::ShowScreen(Some(p))) = e {
                            asked.lock().unwrap().push(p);
                        }
                    }),
                    SharedSettings::default(),
                    Arc::default(),
                    Arc::new(ToastImages::new(dir.join("toasts"))),
                )
                .await;
            };
            let (answer, ()) = tokio::join!(answer, read);
            assert_eq!(answer.is_ok(), taken, "{kind:?}: {answer:?}");
        }
        assert_eq!(*asked.lock().unwrap(), [phone.peer_id().to_string()]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// What a phone's start runs: the command the PC's own button sends, at the phone that asked, and never a
    /// stop. Nothing for a share already asking or running, or for a kind this build does not know.
    #[test]
    fn a_phone_start_is_the_buttons_command_for_that_phone() {
        use crate::audio_state::Dir;
        use pb_protocol::control::StartKind as K;
        let idle = |_: K| false;
        let got = |kind: K| phone_start(kind as i32, "abc", idle);
        assert!(matches!(got(K::Screen), Some(Cmd::ShowScreen(Some(p))) if p == "abc"));
        assert!(matches!(got(K::Camera), Some(Cmd::StartCamera(Some(p))) if p == "abc"));
        assert!(matches!(
            got(K::PhoneAudio),
            Some(Cmd::StartAudio(Dir::PhoneToPc, Some(p))) if p == "abc"
        ));
        assert!(matches!(
            got(K::PcAudio),
            Some(Cmd::StartAudio(Dir::PcToPhone, Some(p))) if p == "abc"
        ));
        for kind in [0, 5, -1] {
            assert!(phone_start(kind, "abc", idle).is_none(), "{kind}");
        }
        for k in [K::Screen, K::Camera, K::PhoneAudio, K::PcAudio] {
            assert!(phone_start(k as i32, "abc", |r| r == k).is_none(), "{k:?}");
        }
    }

    #[test]
    fn a_local_copy_beats_an_automatic_picture() {
        use std::time::{Duration, Instant};
        let t0 = Instant::now();
        let copied = Some(t0 + Duration::from_secs(1));
        for (auto, older) in [(true, true), (false, false)] {
            let mut pull = crate::clip_pull::PullState::new();
            if auto {
                assert!(pull.start_auto(t0, "Pixel 8"));
            } else {
                assert!(pull.start(t0, "Pixel 8"));
            }
            assert!(pull.image_started(t0, "Pixel 8").is_some());
            // The copy lands while the picture is still arriving.
            let since = super::auto_since(&pull);
            assert_eq!(
                crate::clip_auto::superseded(since, copied),
                older,
                "auto={auto}"
            );
        }
    }

    #[test]
    fn a_late_network_name_is_dropped_after_the_address_changed() {
        use crate::netpath::Path;
        let old: std::net::SocketAddr = "192.0.2.7:47200".parse().unwrap();
        let new: std::net::SocketAddr = "192.0.2.9:47200".parse().unwrap();
        let mut c = super::Contact {
            addr: Some(new),
            ..Default::default()
        };
        assert!(!super::apply_path(
            &mut c,
            old,
            Path::Wifi("Campus WiFi".into())
        ));
        assert_eq!(c.path, Path::Unknown);
        assert!(super::apply_path(&mut c, new, Path::Usb));
        assert_eq!(c.path, Path::Usb);
    }

    #[test]
    fn only_a_shared_wifi_is_named_to_the_phone() {
        use crate::netpath::Path;
        let named = super::told_state(&Path::Wifi("Campus WiFi".into()), Some(80), true);
        assert_eq!(named.network.as_deref(), Some("Campus WiFi"));
        assert_eq!((named.battery, named.charging), (Some(80), true));
        for path in [
            Path::Wifi(String::new()),
            Path::PhoneHotspot,
            Path::PcHotspot,
            Path::Usb,
            Path::Network,
            Path::Unknown,
        ] {
            assert_eq!(
                super::told_state(&path, None, false).network,
                None,
                "{path:?}"
            );
        }
    }

    #[test]
    fn a_new_phone_is_asked_about_once_and_starts_closed() {
        use super::UiEvent;
        let id = pb_identity::Identity::from_seed([8; 32]).peer_id();
        let key = id.to_string();
        let mut devices = crate::devices::DeviceStore::default();
        devices.mark_new(&key);
        let included = |d: &crate::devices::DeviceStore| d.perms(&key).clipboard;
        assert!(!included(&devices), "a new phone starts closed");
        assert!(matches!(
            super::after_pairing(id, "Pixel 8", true, included(&devices)),
            UiEvent::AskShareClipboard { name, .. } if name == "Pixel 8"
        ));
        assert!(matches!(
            super::after_pairing(id, "Pixel 8", false, false),
            UiEvent::Info(t) if t.contains("Share clipboard is off")
        ));
        // Paired again with the answer kept: not asked a second time.
        let mut p = devices.perms(&key);
        p.clipboard = true;
        devices.set_perms(&key, &p);
        devices.mark_new(&key);
        assert!(matches!(
            super::after_pairing(id, "Pixel 8", true, included(&devices)),
            UiEvent::Info(t) if t == "Paired with Pixel 8."
        ));
    }

    #[test]
    fn a_refused_copy_is_not_in_history() {
        use super::UiEvent;
        let id = pb_identity::Identity::from_seed([8; 32]).peer_id();
        let pills = std::sync::Mutex::new(Vec::new());
        let ui = |e: UiEvent| {
            if let UiEvent::Pill(t, _) = e {
                pills.lock().unwrap().push(t);
            }
        };
        let mut said = Vec::new();
        let mut taken = |r| super::copy_taken(&mut said, id, "Pixel 8", false, &r, &ui);
        let refused = || Err(pb_transport::Error::Declined);
        assert!(!taken(refused()), "nothing for History");
        assert!(!taken(refused()));
        assert_eq!(
            *pills.lock().unwrap(),
            ["Pixel 8 didn't take the copy. Share clipboard is off for this PC on the phone"],
            "said once"
        );
        assert!(!taken(Err(pb_transport::Error::Timeout)));
        assert!(taken(Ok(())));
        assert!(!taken(refused()));
        assert_eq!(
            pills.lock().unwrap().len(),
            2,
            "said again after it changed"
        );
    }

    #[test]
    fn a_refused_picture_is_said_once_whatever_text_does() {
        use super::UiEvent;
        let id = pb_identity::Identity::from_seed([8; 32]).peer_id();
        let pills = std::sync::Mutex::new(0);
        let ui = |e: UiEvent| {
            if matches!(e, UiEvent::Pill(..)) {
                *pills.lock().unwrap() += 1;
            }
        };
        let mut said = Vec::new();
        let mut send = |picture, r| super::copy_taken(&mut said, id, "Pixel 8", picture, &r, &ui);
        let refused = || Err(pb_transport::Error::Declined);
        send(true, refused());
        send(false, Ok(()));
        send(true, refused());
        assert_eq!(
            *pills.lock().unwrap(),
            1,
            "text going through says nothing about pictures"
        );
        send(false, refused());
        assert_eq!(*pills.lock().unwrap(), 2, "text has its own notice");
    }
}

#[cfg(test)]
mod left_out_tests {
    /// PC3: what did not fit is said once, with the first name, not one notice per file.
    #[test]
    fn files_beyond_the_limit_are_named_once() {
        let found = crate::queue::Expanded {
            left_out: 37,
            first_left_out: "z.jpg".into(),
            ..Default::default()
        };
        let said = super::left_out_notices(&found);
        assert_eq!(said.len(), 1);
        assert!(
            said[0].contains("37") && said[0].contains("z.jpg"),
            "{said:?}"
        );
    }
}

#[cfg(test)]
mod lock_tests {
    /// The phone can lock this PC only with "Let my phone lock this PC" on. No test ever locks it.
    #[test]
    fn lock_needs_its_switch() {
        let mut locked = 0;
        assert!(!super::answer_lock(false, || {
            locked += 1;
            true
        }));
        assert_eq!(locked, 0);
        assert!(super::answer_lock(true, || {
            locked += 1;
            true
        }));
        assert!(
            !super::answer_lock(true, || false),
            "Windows said no: not done"
        );
        assert_eq!(locked, 1);
        let off = crate::settings::Settings::default();
        assert!(!off.allow_lock, "off until allowed");
        let mut on = crate::settings::Settings {
            allow_lock: true,
            ..Default::default()
        };
        assert!(crate::settings::always_allow_off(&mut on) && !on.allow_lock);
    }
}
