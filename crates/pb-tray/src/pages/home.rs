//! Home: the paired phone at a glance (hero card), quick actions that run
//! the flyout's commands (and Send clipboard), the live sessions with Stop,
//! the phone's recent notifications and the last few Timeline items.
//! `build` turns plain inputs into a [`HomeModel`] (pure); layout, draw and
//! click work on that model.

use pb_protocol::control::Notification;

pub use crate::netpath::Path;
use crate::{
    fluent::{self, rectf, round_rect, text, Align, Canvas, Font, RectF},
    flyout,
    main_window::Page,
    notify,
    pages::{
        transfers::{Kind, TransferRow},
        Action, Hit,
    },
    settings::Settings,
    settings_rows, timeline,
    tokens::SPACE,
    widgets::{self, InfoKind},
};

/// At most this many notifications and Timeline items are listed.
pub const RECENT: usize = 5;

/// How many entries of the shown phone Home's conversation holds.
pub const CONVERSATION: usize = 50;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PhoneCard {
    pub name: String,
    /// Short fingerprint, for the "Reinstalled or reset" note.
    pub fingerprint: String,
    pub connected: bool,
    /// Unix seconds of the last contact this run.
    pub last_seen: Option<u64>,
    /// How the PC reaches it; shown only while connected.
    pub path: Path,
    /// Answered as a different device: reinstalled or reset.
    pub changed: bool,
    /// What the transport knows about it (see pb-transport `presence`); `None` before it said anything.
    pub link: Option<pb_transport::presence::Link>,
    /// Found on this network by the last check although Relay on it did not answer (ruling P18).
    pub here: bool,
    /// This PC's route to it leaves through a VPN tunnel.
    pub own_vpn: bool,
    /// Which phone this is: two can have one name. Filled by [`super::Model::fill_home`].
    pub id: Option<pb_identity::PeerId>,
    /// Percent and whether it is charging, while the phone says.
    pub battery: Option<(u8, bool)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionKind {
    Screen,
    Camera,
    Control,
    /// The phone's audio plays on this PC.
    PhoneAudio,
    /// This PC's audio plays on the phone.
    PcAudio,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Session {
    pub kind: SessionKind,
    pub stop: Action,
    /// The picture is live; false while it waits for the phone again
    /// ("Reconnecting…").
    pub live: bool,
    /// Unix seconds when it started; a reconnect keeps it.
    pub since: u64,
}

/// A phone notification as the toast would show it right now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NoteRow {
    pub app: String,
    pub title: String,
    pub line: String,
}

/// Which way something passes: sending is this PC to the phone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Way {
    Sending,
    Receiving,
}

/// A file on its way; no percentage while it waits to be accepted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Moving {
    pub id: u64,
    pub name: String,
    pub way: Way,
    pub percent: Option<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failed {
    pub id: u64,
    pub name: String,
    pub reason: String,
    pub can_retry: bool,
}

/// The transfer registry's rows with the phone `peer_id` (hex) that are on their way, and those that failed.
pub fn transfers_of(rows: &[TransferRow], peer_id: &str) -> (Vec<Moving>, Vec<Failed>) {
    let (mut moving, mut failed) = (Vec::new(), Vec::new());
    for r in rows.iter().filter(|r| r.peer_id == peer_id) {
        match r.kind {
            Kind::Running | Kind::Waiting => moving.push(Moving {
                id: r.id,
                name: r.name.clone(),
                way: if r.outgoing {
                    Way::Sending
                } else {
                    Way::Receiving
                },
                percent: (r.kind == Kind::Running).then(|| r.percent.min(100) as u8),
            }),
            Kind::Failed => failed.push(Failed {
                id: r.id,
                name: r.name.clone(),
                reason: r.status.clone(),
                can_retry: r.can_retry,
            }),
            Kind::Done | Kind::Cancelled => {}
        }
    }
    (moving, failed)
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct HomeModel {
    /// The Relay look: Home draws the contact, and puts what passed beside the stage when wide.
    pub relay: bool,
    /// A file on its way, shown as the dot on the contact.
    pub passing: Option<crate::contact_line::Passing>,
    /// The shown phone's files on their way, for their percentage and Cancel.
    pub moving: Vec<Moving>,
    /// The shown phone's files that failed, for Retry (`Model::transfers` says which can).
    pub failed: Vec<Failed>,
    /// Files waiting in the shown phone's send queue: the queue's id, the name and why it waits.
    pub queued: Vec<(u64, String, String)>,
    /// The start the phone refused, and until when (Unix seconds) to say so.
    pub declined: Option<(SessionKind, u64)>,
    /// The shown phone says it does not pass its notifications on.
    pub notes_off: bool,
    /// Local time minus UTC in seconds, for the day labels.
    pub tz: i64,
    pub phone: Option<PhoneCard>,
    pub sessions: Vec<Session>,
    /// Sessions running with a phone other than the one shown, and its name.
    pub elsewhere: Vec<(SessionKind, String)>,
    pub notes: Vec<NoteRow>,
    /// Some notifications are held back because the PC is locked.
    pub notes_hidden: bool,
    pub recent: Vec<timeline::Entry>,
    /// Unix seconds when the model was built, for "5 min ago" (whole
    /// minutes, so the model only changes when a label can).
    pub now: u64,
    /// Relay is paused from the tray menu (from the settings).
    pub paused: bool,
    /// A camera request is waiting for the phone (not a session yet).
    pub camera_pending: bool,
    /// A phone-screen request is waiting for the phone (no window yet).
    pub screen_pending: bool,
    /// An audio question is open (not a session yet): phone audio on this
    /// PC, PC audio on the phone.
    pub audio_pending: [bool; 2],
    /// Why the core stopped (it never came up or died): nothing works until
    /// Relay restarts.
    pub error: Option<String>,
}

/// The paired phone as the tray knows it.
pub struct PhoneIn {
    pub name: String,
    pub fingerprint: String,
    pub changed: bool,
    /// A session with it is open now.
    pub open: bool,
    pub last_seen: Option<u64>,
    /// How it was last reached this run.
    pub path: Path,
    /// What the transport knows about it now.
    pub link: Option<pb_transport::presence::Link>,
    /// The last check found it on this network although Relay on it did not answer (ruling P18).
    pub here: bool,
    /// This PC's route to its last address leaves through a VPN tunnel.
    pub own_vpn: bool,
}

/// Everything `build` reads, gathered by the UI thread.
pub struct Inputs<'a> {
    pub phone: Option<PhoneIn>,
    /// The screen window is open, and its picture is live.
    pub screen: bool,
    pub screen_live: bool,
    /// The camera runs (or waits to reconnect), and is streaming.
    pub camera: bool,
    pub camera_live: bool,
    pub control: bool,
    /// A camera request still waits for the phone.
    pub camera_pending: bool,
    /// A screen request still waits for the phone.
    pub screen_pending: bool,
    /// What each audio direction is doing.
    pub audio: [crate::audio_state::Phase; 2],
    /// Sessions running with a phone other than `phone`, and its name.
    pub elsewhere: Vec<(SessionKind, String)>,
    /// Mirrored phone notifications, newest first.
    pub notes: &'a [Notification],
    pub settings: &'a Settings,
    pub locked: bool,
    /// Timeline, newest first.
    pub recent: &'a [timeline::Entry],
    pub now: u64,
}

/// The phone Home and the flyout describe: the default (where shares go) while paired, else the first.
pub fn shown_phone(
    peers: &[(pb_identity::PeerId, String)],
    saved_default: &str,
) -> Option<(pb_identity::PeerId, String)> {
    let ids: Vec<String> = peers.iter().map(|(id, _)| id.to_string()).collect();
    crate::devices::default_position(&ids, saved_default).and_then(|i| peers.get(i).cloned())
}

#[cfg(test)]
mod shown_phone_tests {
    use super::*;

    fn peer(n: u8) -> pb_identity::PeerId {
        pb_identity::Identity::from_seed([n; 32]).peer_id()
    }

    /// Review I4: Home and the flyout describe the phone shares go to (the default), not just the first paired.
    #[test]
    fn the_card_shows_the_default_phone() {
        let peers = vec![(peer(1), "A".to_string()), (peer(2), "B".to_string())];
        assert_eq!(shown_phone(&peers, &peer(2).to_string()).unwrap().1, "B");
        assert_eq!(shown_phone(&peers, "").unwrap().1, "A");
        assert_eq!(shown_phone(&peers, "gone").unwrap().1, "A");
        assert!(shown_phone(&[], "").is_none());
    }
}

/// Whether the sessions alone prove contact: a live screen, camera or
/// control session, or a running audio session, is an open connection too;
/// one that waits to reconnect is not.
pub fn sessions_live(
    screen: bool,
    screen_live: bool,
    camera: bool,
    camera_live: bool,
    control: bool,
    audio: [crate::audio_state::Phase; 2],
) -> bool {
    let audio_on = audio.contains(&crate::audio_state::Phase::Running);
    (screen && screen_live) || (camera && camera_live) || control || audio_on
}

/// Whether an audio direction is a session Home lists: running, or waiting between retries (Asking is not yet one).
fn audio_listed(p: crate::audio_state::Phase) -> bool {
    use crate::audio_state::Phase;
    matches!(p, Phase::Running | Phase::Retrying)
}

/// The phone as the hero card (and the flyout header) shows it; `live`
/// from [`sessions_live`].
pub fn phone_card(p: PhoneIn, live: bool) -> PhoneCard {
    let link_up = p.link == Some(pb_transport::presence::Link::Connected);
    let connected = !p.changed && (p.open || live || link_up);
    PhoneCard {
        connected,
        // Shown only while not connected (it moves on every contact).
        last_seen: p.last_seen.filter(|_| !connected),
        path: p.path.clone(),
        changed: p.changed,
        name: p.name,
        fingerprint: p.fingerprint,
        link: p.link,
        here: p.here,
        own_vpn: p.own_vpn,
        id: None,
        battery: None,
    }
}

/// The newest entries Home's conversation holds: the phone `only`'s, or everyone's.
pub fn conversation(entries: &[timeline::Entry], only: Option<&str>) -> Vec<timeline::Entry> {
    entries
        .iter()
        .filter(|e| only.is_none_or(|n| e.peer == n))
        .take(CONVERSATION)
        .cloned()
        .collect()
}

pub fn build(i: Inputs) -> HomeModel {
    // Only this phone's sessions say anything about its connection.
    let ours = |kind| !i.elsewhere.iter().any(|(k, _)| *k == kind);
    let audio = |d: usize, kind| {
        if ours(kind) {
            i.audio[d]
        } else {
            Default::default()
        }
    };
    let live = sessions_live(
        i.screen && ours(SessionKind::Screen),
        i.screen_live,
        i.camera && ours(SessionKind::Camera),
        i.camera_live,
        i.control && ours(SessionKind::Control),
        [
            audio(0, SessionKind::PhoneAudio),
            audio(1, SessionKind::PcAudio),
        ],
    );
    let phone = i.phone.map(|p| phone_card(p, live));
    let sessions = [
        (i.screen, i.screen_live, SessionKind::Screen),
        (i.camera, i.camera_live, SessionKind::Camera),
        (i.control, true, SessionKind::Control),
        // A share between retries after a dead link is listed, not live ("Reconnecting…"), with its Stop.
        (
            audio_listed(i.audio[0]),
            i.audio[0] == crate::audio_state::Phase::Running,
            SessionKind::PhoneAudio,
        ),
        (
            audio_listed(i.audio[1]),
            i.audio[1] == crate::audio_state::Phase::Running,
            SessionKind::PcAudio,
        ),
    ]
    .into_iter()
    .filter(|(on, _, _)| *on)
    .map(|(_, live, kind)| Session {
        kind,
        stop: Action::Stop(kind),
        live,
        since: 0,
    })
    .collect();
    let ctx = notify::Ctx {
        locked: i.locked,
        mirroring_focused: false,
    };
    let mut notes_hidden = false;
    let notes = i
        .notes
        .iter()
        .filter_map(|n| {
            // Exactly what the toast shows now; nothing while content is
            // held back for the lock screen.
            let p = notify::present(n, i.settings, &ctx)?;
            if notify::hidden_now(&p) {
                notes_hidden = true;
                return None;
            }
            let app = if n.app_name.is_empty() {
                n.package.clone()
            } else {
                n.app_name.clone()
            };
            Some(NoteRow {
                title: if p.title.is_empty() {
                    app.clone()
                } else {
                    p.title
                },
                // Message styles list the newest line last.
                line: p.lines.last().cloned().unwrap_or_default(),
                app,
            })
        })
        .take(RECENT)
        .collect();
    HomeModel {
        relay: false,
        passing: None,
        moving: Vec::new(),
        failed: Vec::new(),
        queued: Vec::new(),
        declined: None,
        notes_off: false,
        tz: 0,
        phone,
        sessions,
        elsewhere: i.elsewhere,
        notes,
        notes_hidden,
        recent: i.recent.iter().take(RECENT).cloned().collect(),
        now: i.now,
        paused: i.settings.paused,
        camera_pending: i.camera_pending && !i.camera,
        screen_pending: i.screen_pending && !i.screen,
        audio_pending: [
            i.audio[0] == crate::audio_state::Phase::Asking,
            i.audio[1] == crate::audio_state::Phase::Asking,
        ],
        error: None,
    }
}

/// The warning under the phone's name, when it was reinstalled or reset.
pub fn warning(c: &PhoneCard) -> Option<String> {
    use pb_transport::presence::Link;
    if c.changed {
        return Some(settings_rows::device_note(&c.fingerprint, true));
    }
    // Ruling P18: what may stop Relay when the PC can't reach a phone it finds (or routes) as below.
    if c.connected || c.link != Some(Link::CantReach) {
        return None;
    }
    if c.own_vpn {
        Some("Allow LAN connections in the VPN app on this PC, or turn that VPN off".to_owned())
    } else if c.here {
        Some("Relay may be off on the phone, or a VPN on the phone may be blocking it".to_owned())
    } else {
        None
    }
}

/// "5 min ago", "3 h ago": how long before `now` the time `at` was.
fn ago(at: u64, now: u64) -> String {
    let d = now.saturating_sub(at);
    match d {
        0..60 => "just now".into(),
        60..3600 => format!("{} min ago", d / 60),
        3600..86_400 => format!("{} h ago", d / 3600),
        _ if d < 2 * 86_400 => "yesterday".into(),
        _ => format!("{} days ago", d / 86_400),
    }
}

/// The line under the phone's name: while Relay is paused it says so,
/// whatever the phone's last state was.
pub fn status_text(c: &PhoneCard, now: u64, paused: bool) -> String {
    if paused {
        "Relay is paused".to_owned()
    } else {
        status_line(c, now)
    }
}

/// "Connected · USB", "Last seen 5 min ago" and the like. The path is
/// only named while connected: an old one may no longer be true.
pub fn status_line(c: &PhoneCard, now: u64) -> String {
    use pb_transport::presence::Link;
    if !c.connected {
        if c.changed {
            return "Not connected".to_owned();
        }
        let seen = c.last_seen.map(|at| format!("last seen {}", ago(at, now)));
        return match c.link {
            Some(Link::Connecting) => "Connecting\u{2026}".to_owned(),
            // Ruling P2: connected or not, and why not.
            Some(Link::Away) => "Not connected \u{b7} Relay is off on the phone".to_owned(),
            Some(Link::CantReach) if c.own_vpn => {
                "Not connected \u{b7} a VPN on this PC routes the phone's address away".to_owned()
            }
            Some(Link::CantReach) if c.here => {
                "Not connected \u{b7} the phone is on this network, but Relay on it isn't answering"
                    .to_owned()
            }
            Some(Link::CantReach) => match &seen {
                Some(s) => format!("Not connected \u{b7} can't reach it, {s}"),
                None => "Not connected \u{b7} can't reach it".to_owned(),
            },
            _ => match c.last_seen {
                Some(at) => format!("Last seen {}", ago(at, now)),
                None => "Not seen since Relay started".to_owned(),
            },
        };
    }
    match c.path.words() {
        Some(words) => format!("Connected \u{b7} {words}"),
        None => "Connected".to_owned(),
    }
}

/// What the notifications card says when it lists nothing.
pub fn notes_empty_text(m: &HomeModel) -> &'static str {
    if m.notes_hidden {
        "Hidden while this PC is locked"
    } else if m.relay {
        // The Relay look puts this in a narrower column.
        "Nothing from your phone right now"
    } else {
        "No notifications from your phone right now"
    }
}

/// The quick actions, in order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Quick {
    SendFile,
    Clipboard,
    Screen,
    Camera,
    Control,
    PhoneAudio,
    PcAudio,
}

impl Quick {
    pub const ALL: [Quick; 7] = [
        Quick::SendFile,
        Quick::Clipboard,
        Quick::Screen,
        Quick::Camera,
        Quick::Control,
        Quick::PhoneAudio,
        Quick::PcAudio,
    ];

    /// What this runs: the flyout tile's command, or for Send clipboard the
    /// tray's one-off send.
    pub fn action(self) -> Action {
        match self {
            Quick::SendFile => Action::Flyout(flyout::Action::SendFiles),
            Quick::Clipboard => Action::SendClipboard,
            Quick::Screen => Action::Flyout(flyout::Action::ShowScreen),
            Quick::Camera => Action::Flyout(flyout::Action::ToggleCamera),
            Quick::Control => Action::Flyout(flyout::Action::ControlPhone),
            Quick::PhoneAudio => Action::Audio(crate::audio_state::Dir::PhoneToPc),
            Quick::PcAudio => Action::Audio(crate::audio_state::Dir::PcToPhone),
        }
    }

    /// The tile's label; a camera request that waits for the phone offers
    /// an explicit Cancel so a second click is a decision, not an accident.
    pub(super) fn label_for(self, m: &HomeModel) -> &'static str {
        if self.waiting(m) {
            return "Cancel start";
        }
        self.label()
    }

    /// Whether the tile takes clicks. Everything needs a phone, and while
    /// Relay is paused only the stop of a running session works.
    ///
    /// A running session's tile is not a second Stop: "Live now" has the
    /// one Stop button (a request still waiting for the phone is not listed
    /// there, so the Camera tile alone cancels it).
    pub fn enabled(self, m: &HomeModel) -> bool {
        self.why_off(m).is_none()
    }

    /// Why the tile takes no click; none when it does.
    pub(super) fn why_off(self, m: &HomeModel) -> Option<&'static str> {
        if m.phone.is_none() {
            Some("Pair a phone first")
        } else if m.error.is_some() {
            Some("Restart Relay first")
        } else if self.waiting(m) {
            None
        } else if m.paused {
            Some("Resume Relay first")
        } else if self.on(m) {
            Some("Already running: stop it under Live now")
        } else {
            None
        }
    }

    /// A request for this tile still waits for the phone: the tile cancels it.
    pub(super) fn waiting(self, m: &HomeModel) -> bool {
        match self {
            Quick::Camera => m.camera_pending,
            Quick::Screen => m.screen_pending,
            _ => self.audio_pending(m),
        }
    }

    /// An audio question for this tile is open.
    fn audio_pending(self, m: &HomeModel) -> bool {
        match self {
            Quick::PhoneAudio => m.audio_pending[0],
            Quick::PcAudio => m.audio_pending[1],
            _ => false,
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match crate::starts::of(self) {
            Some(start) => start.name,
            None if self == Quick::Clipboard => "Send clipboard",
            None => "Send files",
        }
    }

    pub(crate) fn glyph(self) -> char {
        match crate::starts::of(self) {
            Some(start) => start.icon,
            None if self == Quick::Clipboard => fluent::glyph::CLIPBOARD,
            None => fluent::glyph::SEND,
        }
    }

    /// Drawn in the accent fill: its session runs.
    pub(super) fn on(self, m: &HomeModel) -> bool {
        let running = |k| m.sessions.iter().any(|x| x.kind == k);
        match self {
            _ if self.waiting(m) => true,
            Quick::Screen => running(SessionKind::Screen),
            Quick::Camera => running(SessionKind::Camera),
            Quick::Control => running(SessionKind::Control),
            Quick::PhoneAudio => running(SessionKind::PhoneAudio),
            Quick::PcAudio => running(SessionKind::PcAudio),
            Quick::SendFile | Quick::Clipboard => false,
        }
    }
}

impl HomeModel {
    /// A session row's second line: whose it is when it is not the shown phone's.
    fn meta(&self, s: &Session) -> String {
        match self.elsewhere.iter().find(|(k, _)| *k == s.kind) {
            Some((_, name)) => format!("On {name}"),
            None => s.text().2.to_owned(),
        }
    }
}

impl Session {
    fn text(&self) -> (char, &'static str, &'static str) {
        let (glyph, title, meta) = match self.kind {
            SessionKind::Screen => (fluent::glyph::PHONE, "Phone screen", "Showing in a window"),
            SessionKind::Camera => ('\u{E714}', "Phone camera", "In use as this PC's webcam"),
            SessionKind::Control => (
                fluent::glyph::KEYBOARD,
                "Control phone",
                "This PC's mouse and keyboard drive the phone",
            ),
            SessionKind::PhoneAudio => (
                '\u{E767}',
                crate::audio_state::Dir::PhoneToPc.title(),
                crate::audio_state::Dir::PhoneToPc.running_meta(),
            ),
            SessionKind::PcAudio => (
                '\u{E7F4}',
                crate::audio_state::Dir::PcToPhone.title(),
                crate::audio_state::Dir::PcToPhone.running_meta(),
            ),
        };
        (
            glyph,
            title,
            if self.live {
                meta
            } else {
                "Reconnecting\u{2026}"
            },
        )
    }
}

/// The button that replaces Pair when Relay cannot work: Restart when its
/// core stopped, Resume while paused.
pub(super) fn resume_label(m: &HomeModel) -> &'static str {
    if m.error.is_some() {
        "Restart"
    } else {
        "Resume"
    }
}

/// Hit ids.
const PAIR: u32 = 1;
const RESUME: u32 = 2;
const QUICK: u32 = 10;
const STOP: u32 = 20;
const SEE_ALL: u32 = 30;

/// Sizes in logical px.
const PAD: f32 = 24.0;
const TITLE_H: f32 = 40.0;
/// A section heading: a 16 px gap above, its 20 px line, 8 px below.
const HEAD_H: f32 = 44.0;
const HERO_H: f32 = 88.0;
const WARN_H: f32 = 40.0;
const EMPTY_H: f32 = 184.0;
const TILE_H: f32 = 76.0;
const ROW_H: f32 = 56.0;
const NONE_H: f32 = 48.0;
const BUTTON_W: f32 = 88.0;
const BUTTON_H: f32 = 32.0;
const SEE_ALL_W: f32 = 64.0;
/// The contact's row, and the narrowest Home that holds two columns (logical px).
const SCENE_H: f32 = 64.0;
const TWO_COLUMNS_FROM: f32 = 660.0;

/// How many quick tiles share a row: all of them while each keeps room for
/// its label, otherwise two rows.
fn quick_columns(avail: f32, n: usize, s: f32) -> usize {
    const MIN_TILE_W: f32 = 104.0;
    let gap = SPACE[1] * s;
    let one_row = (avail - gap * (n as f32 - 1.0)) / n as f32;
    if one_row >= MIN_TILE_W * s {
        n
    } else {
        n.div_ceil(2)
    }
}

/// Where everything goes, in pixels.
struct Parts {
    title: RectF,
    hero: RectF,
    warn: Option<RectF>,
    /// The contact between this PC and the phone (Relay look).
    scene: Option<RectF>,
    pair: Option<RectF>,
    /// Resume, while Relay is paused (replaces Pair on an empty Home).
    resume: Option<RectF>,
    quick_head: Option<RectF>,
    quick: Vec<RectF>,
    live_head: Option<RectF>,
    live: Option<RectF>,
    /// Row and its Stop button, per session.
    stops: Vec<(RectF, RectF)>,
    notes_head: RectF,
    notes: RectF,
    activity_head: RectF,
    see_all: RectF,
    activity: RectF,
    bottom: f32,
}

fn rows(n: usize) -> f32 {
    if n == 0 {
        NONE_H
    } else {
        n as f32 * ROW_H
    }
}

fn parts(r: RectF, s: f32, m: &HomeModel) -> Parts {
    let (left, edge) = (r.left + PAD * s, (r.right - PAD * s).max(r.left + PAD * s));
    // Two columns: the stage on the left, what passed on the right.
    let two = m.relay && m.phone.is_some() && edge - left >= TWO_COLUMNS_FROM * s;
    let side = if two {
        ((edge - left) * 0.40).clamp(260.0 * s, 360.0 * s)
    } else {
        0.0
    };
    let right = if two {
        edge - side - SPACE[3] * s
    } else {
        edge
    };
    let mut y = r.top + PAD * s;
    let mut take = |h: f32| {
        let b = rectf(left, y, right, y + h * s);
        y += h * s;
        b
    };
    let title = take(TITLE_H);
    let (hero, warn, pair) = match &m.phone {
        None => {
            let hero = take(EMPTY_H);
            let cx = (hero.left + hero.right) / 2.0;
            let pair = rectf(
                cx - BUTTON_W * s / 2.0,
                hero.bottom - (SPACE[4] + BUTTON_H) * s,
                cx + BUTTON_W * s / 2.0,
                hero.bottom - SPACE[4] * s,
            );
            if m.paused || m.error.is_some() {
                (hero, None, None)
            } else {
                (hero, None, Some(pair))
            }
        }
        Some(p) => {
            let warned = warning(p).is_some();
            let h = HERO_H + if warned { WARN_H + SPACE[3] } else { 0.0 };
            let hero = take(h);
            let warn = warned.then(|| {
                rectf(
                    hero.left + SPACE[3] * s,
                    hero.bottom - (SPACE[3] + WARN_H) * s,
                    hero.right - SPACE[3] * s,
                    hero.bottom - SPACE[3] * s,
                )
            });
            (hero, warn, None)
        }
    };
    let resume = (m.paused || m.error.is_some()).then(|| match &m.phone {
        None => {
            let cx = (hero.left + hero.right) / 2.0;
            rectf(
                cx - BUTTON_W * s / 2.0,
                hero.bottom - (SPACE[4] + BUTTON_H) * s,
                cx + BUTTON_W * s / 2.0,
                hero.bottom - SPACE[4] * s,
            )
        }
        Some(_) => {
            let cy = hero.top + HERO_H * s / 2.0;
            rectf(
                hero.right - (SPACE[3] + BUTTON_W) * s,
                cy - BUTTON_H * s / 2.0,
                hero.right - SPACE[3] * s,
                cy + BUTTON_H * s / 2.0,
            )
        }
    });
    let scene = m.relay.then(|| take(SCENE_H));
    let (mut quick_head, mut quick) = (None, Vec::new());
    if m.phone.is_some() {
        quick_head = Some(take(HEAD_H));
        let gap = SPACE[1] * s;
        let total = Quick::ALL.len();
        let cols = quick_columns(right - left, total, s);
        let rows = total.div_ceil(cols);
        let row_rects: Vec<RectF> = (0..rows)
            .map(|k| {
                if k > 0 {
                    take(SPACE[1]);
                }
                take(TILE_H)
            })
            .collect();
        quick = (0..total)
            .map(|k| {
                let row = &row_rects[k / cols];
                let first = k - k % cols;
                // Relay: a short last row shares the whole width, so no empty slot is left beside it.
                let n = if m.relay {
                    (total - first).min(cols)
                } else {
                    cols
                };
                let w = ((right - left - gap * (n as f32 - 1.0)) / n as f32).max(0.0);
                let l = row.left + (k - first) as f32 * (w + gap);
                rectf(l, row.top, l + w, row.bottom)
            })
            .collect();
    }
    let (mut live_head, mut live, mut stops) = (None, None, Vec::new());
    if !m.sessions.is_empty() {
        live_head = Some(take(HEAD_H));
        let card = take(rows(m.sessions.len()));
        stops = (0..m.sessions.len())
            .map(|k| {
                let top = card.top + k as f32 * ROW_H * s;
                let row = rectf(card.left, top, card.right, top + ROW_H * s);
                let cy = top + ROW_H * s / 2.0;
                let pad = SPACE[3] * s;
                let b = rectf(
                    (row.right - pad - BUTTON_W * s).max(row.left),
                    cy - BUTTON_H * s / 2.0,
                    row.right - pad,
                    cy + BUTTON_H * s / 2.0,
                );
                (row, b)
            })
            .collect();
        live = Some(card);
    }
    // The second column's first card starts level with the phone card (its heading on the title's line);
    // one column goes on downwards.
    let (nl, nr, mut ny) = if two {
        (edge - side, edge, hero.top - HEAD_H * s)
    } else {
        (left, edge, y)
    };
    let mut line = |h: f32| {
        let b = rectf(nl, ny, nr, ny + h * s);
        ny += h * s;
        b
    };
    let notes_head = line(HEAD_H);
    let notes = line(rows(m.notes.len()));
    let activity_head = line(HEAD_H);
    let see_all = rectf(
        (activity_head.right - SEE_ALL_W * s).max(activity_head.left),
        activity_head.top + SPACE[3] * s,
        activity_head.right,
        activity_head.bottom - SPACE[1] * s,
    );
    let activity = line(rows(m.recent.len().min(RECENT)));
    let bottom = if two { y.max(ny) } else { ny };
    Parts {
        title,
        hero,
        warn,
        scene,
        pair,
        resume,
        quick_head,
        quick,
        live_head,
        live,
        stops,
        notes_head,
        notes,
        activity_head,
        see_all,
        activity,
        bottom: bottom + PAD * s,
    }
}

pub fn layout(r: RectF, s: f32, m: &HomeModel) -> Vec<Hit> {
    if super::combined::applies(m) {
        return super::combined::layout(r, s, m);
    }
    let p = parts(r, s, m);
    let mut hits = Vec::new();
    if let Some(r) = p.pair {
        hits.push(Hit { id: PAIR, r });
    }
    if let Some(r) = p.resume {
        hits.push(Hit { id: RESUME, r });
    }
    for (k, r) in p.quick.iter().enumerate() {
        hits.push(Hit {
            id: QUICK + k as u32,
            r: *r,
        });
    }
    for (k, (_, b)) in p.stops.iter().enumerate() {
        hits.push(Hit {
            id: STOP + k as u32,
            r: *b,
        });
    }
    hits.push(Hit {
        id: SEE_ALL,
        r: p.see_all,
    });
    hits
}

/// The wire between this PC and the phone, from what Home already knows.
pub(super) fn contact(m: &HomeModel) -> crate::contact_line::ContactDraw {
    use pb_transport::presence::Link;
    let link = m.phone.as_ref().and_then(|p| {
        if p.connected {
            Some(Link::Connected)
        } else {
            p.link.filter(|l| *l != Link::Connected)
        }
    });
    let wire = crate::contact_line::wire_for(m.phone.is_some(), m.error.is_some(), m.paused, link);
    crate::contact_line::model(wire, m.passing)
}

/// `width` in pixels; the height in logical px.
pub fn content_height(width: f32, s: f32, m: &HomeModel) -> f32 {
    // The combined Home fits its window and never scrolls.
    if super::combined::applies(m) {
        return 0.0;
    }
    parts(rectf(0.0, 0.0, width, 0.0), s, m).bottom / s
}

pub fn draw(c: &mut Canvas, r: RectF, m: &HomeModel, hits: &[Hit]) {
    let _ = hits;
    if super::combined::applies(m) {
        return super::combined::draw(c, r, m);
    }
    let (s, pal) = (c.s, c.p);
    let p = parts(r, s, m);
    text(c, Font::Title, "Home", p.title, pal.text, Align::Left);
    let heading = |c: &Canvas, r: RectF, label: &str| {
        let t = rectf(
            r.left,
            r.top + SPACE[3] * s,
            r.right,
            r.bottom - SPACE[1] * s,
        );
        text(c, Font::BodyStrong, label, t, pal.text, Align::Left);
    };

    if let Some(r) = p.scene {
        let inset = SPACE[4] * s;
        let wire = rectf(
            r.left + inset,
            r.top,
            (r.right - inset).max(r.left + inset),
            r.bottom,
        );
        crate::contact_line::draw::paint(c, wire, &contact(m));
    }

    // The phone hero card, or the empty state with Pair.
    widgets::card(c, p.hero);
    match &m.phone {
        None => {
            let top = rectf(
                p.hero.left,
                p.hero.top,
                p.hero.right,
                p.hero.bottom - (SPACE[4] + BUTTON_H) * s,
            );
            widgets::empty_state(
                c,
                top,
                fluent::glyph::PHONE,
                "No phone paired",
                "Pair your phone to send files, share the clipboard and more.",
            );
            if let Some(b) = p.pair {
                fluent::button(c, b, crate::strings::PAIR_DEVICE, true);
            }
            if let Some(b) = p.resume {
                fluent::button(c, b, resume_label(m), true);
            }
        }
        Some(card) => {
            let pad = SPACE[3] * s;
            let body = rectf(
                p.hero.left + pad,
                p.hero.top,
                p.hero.right - pad,
                p.hero.top + HERO_H * s,
            );
            let cy = (body.top + body.bottom) / 2.0;
            let disc = rectf(
                body.left,
                cy - 24.0 * s,
                body.left + 48.0 * s,
                cy + 24.0 * s,
            );
            let tint = if card.connected {
                pal.primary
            } else {
                pal.text2
            };
            round_rect(
                c,
                &disc,
                Some((tint, 0.14)),
                None,
                fluent::pill(&disc),
                false,
            );
            fluent::icon_sized(c, Font::IconLarge, fluent::glyph::PHONE, disc, tint);
            let tx = disc.right + SPACE[3] * s;
            let badge_w = if card.connected && !m.paused {
                96.0 * s
            } else {
                0.0
            };
            let resume_w = if m.paused || m.error.is_some() {
                (BUTTON_W + SPACE[2]) * s
            } else {
                0.0
            };
            let tr = (body.right - badge_w - resume_w - SPACE[2] * s).max(tx);
            let name = rectf(tx, cy - 24.0 * s, tr, cy);
            text(c, Font::Subtitle, &card.name, name, pal.text, Align::Left);
            let line = rectf(tx, cy, tr, cy + 22.0 * s);
            let status = match &m.error {
                Some(e) => format!("Relay stopped: {e}"),
                None => status_text(card, m.now, m.paused),
            };
            text(c, Font::Body, &status, line, pal.text2, Align::Left);
            if card.connected && !m.paused {
                let b = rectf(
                    body.right - badge_w,
                    cy - 12.0 * s,
                    body.right,
                    cy + 12.0 * s,
                );
                widgets::badge(c, b, "Connected", pal.success);
            }
            if let Some(b) = p.resume {
                fluent::button(c, b, resume_label(m), true);
            }
            if let (Some(w), Some(msg)) = (p.warn, warning(card)) {
                widgets::info_bar(c, w, InfoKind::Warning, &msg);
            }
        }
    }

    // Quick actions: the flyout's commands.
    if let Some(h) = p.quick_head {
        heading(c, h, "Quick actions");
    }
    for (q, t) in Quick::ALL.iter().zip(&p.quick) {
        let on = q.on(m);
        let radius = fluent::row_radius(c);
        let (fill, fg) = if on {
            ((pal.primary, 1.0), pal.on_primary)
        } else if !q.enabled(m) {
            ((pal.card, 1.0), pal.text2)
        } else {
            ((pal.card, 1.0), pal.text)
        };
        round_rect(c, t, Some(fill), Some(pal.stroke), radius, false);
        let g = rectf(t.left, t.top + SPACE[3] * s, t.right, t.top + 40.0 * s);
        fluent::icon_sized(c, Font::IconLarge, q.glyph(), g, fg);
        let l = rectf(
            t.left + SPACE[0] * s,
            g.bottom + SPACE[0] * s,
            t.right - SPACE[0] * s,
            t.bottom - SPACE[2] * s,
        );
        text(c, Font::Caption, q.label_for(m), l, fg, Align::Center);
    }

    // Live sessions, each with Stop.
    if let (Some(h), Some(card)) = (p.live_head, p.live) {
        heading(c, h, "Live now");
        widgets::card(c, card);
        for (x, (row, b)) in m.sessions.iter().zip(&p.stops) {
            let (glyph, title, _) = x.text();
            let meta = m.meta(x);
            let text_row = rectf(row.left, row.top, b.left, row.bottom);
            widgets::row(c, text_row, glyph, title, &meta, "", false);
            fluent::button(c, *b, "Stop", false);
        }
    }

    // Recent notifications, as the toasts show them now.
    heading(c, p.notes_head, "Recent notifications");
    widgets::card(c, p.notes);
    if m.notes.is_empty() {
        let t = rectf(
            p.notes.left + SPACE[3] * s,
            p.notes.top,
            p.notes.right,
            p.notes.bottom,
        );
        text(
            c,
            Font::Body,
            notes_empty_text(m),
            t,
            pal.text2,
            Align::Left,
        );
    }
    for (k, n) in m.notes.iter().enumerate() {
        let top = p.notes.top + k as f32 * ROW_H * s;
        let row = rectf(p.notes.left, top, p.notes.right, top + ROW_H * s);
        let meta = if n.line.is_empty() {
            n.app.clone()
        } else {
            format!("{} \u{b7} {}", n.app, n.line)
        };
        widgets::row(c, row, '\u{EA8F}', &n.title, &meta, "", false);
    }

    // Recent activity: the last Timeline items, "See all" opens it.
    heading(c, p.activity_head, "Recent activity");
    text(
        c,
        Font::Body,
        "See all",
        p.see_all,
        pal.primary,
        Align::Right,
    );
    widgets::card(c, p.activity);
    if m.recent.is_empty() {
        let a = p.activity;
        let t = rectf(a.left + SPACE[3] * s, a.top, a.right, a.bottom);
        text(
            c,
            Font::Body,
            "Nothing has moved yet",
            t,
            pal.text2,
            Align::Left,
        );
    }
    for (k, e) in m.recent.iter().take(RECENT).enumerate() {
        let top = p.activity.top + k as f32 * ROW_H * s;
        let row = rectf(p.activity.left, top, p.activity.right, top + ROW_H * s);
        let glyph = match e.kind {
            timeline::Kind::File => '\u{E8A5}',
            timeline::Kind::ClipText => fluent::glyph::CLIPBOARD,
            timeline::Kind::ClipImage => '\u{EB9F}',
            timeline::Kind::Notification => '\u{EA8F}',
            timeline::Kind::Audio => '\u{E767}',
        };
        let meta = match e.dir {
            timeline::Dir::ToPhone => format!("To {}", e.peer),
            timeline::Dir::ToPc => format!("From {}", e.peer),
        };
        widgets::row(
            c,
            row,
            glyph,
            &timeline::summary(e),
            &meta,
            &ago(e.at, m.now),
            false,
        );
    }
}

fn control(id: u32, m: &HomeModel) -> Option<(super::Desc, Action)> {
    let d = |name: &str| super::Desc::new(name, super::Role::Button);
    let (desc, action) = match id {
        PAIR => (
            d(crate::strings::PAIR_DEVICE).hint("Shows a code to scan with the phone"),
            Action::Flyout(flyout::Action::Pair),
        ),
        RESUME => {
            let (title, action) = if m.error.is_some() {
                ("Restart", Action::Restart)
            } else {
                ("Resume", Action::Resume)
            };
            (
                d(&format!("{} Relay", resume_label(m)))
                    .title(title)
                    .hint("Turns connections back on, or restarts Relay after an error"),
                action,
            )
        }
        SEE_ALL => (
            d("See all activity").title("See all").hint("Opens History"),
            Action::Go(Page::Timeline),
        ),
        QUICK..STOP => {
            let q = Quick::ALL.get((id - QUICK) as usize)?;
            let (hint, keys) = match q {
                Quick::SendFile => ("Pick files to send to the phone", ""),
                Quick::Clipboard => ("Sends this PC's copied text or picture once", "Ctrl+V"),
                Quick::Screen => ("Opens the phone screen in a window", ""),
                Quick::Camera => ("Uses the phone as this PC's webcam", ""),
                Quick::Control => ("Drive the phone with this mouse and keyboard", "Ctrl+Alt+P"),
                Quick::PhoneAudio => ("Plays the phone's sound on this PC", ""),
                Quick::PcAudio => ("Plays this PC's sound on the phone", ""),
            };
            (
                d(q.label_for(m)).hint(hint).keys(keys).off(q.why_off(m)),
                q.action(),
            )
        }
        _ => {
            let s = m.sessions.get(id.checked_sub(STOP)? as usize)?;
            (
                d(&format!("Stop {}", s.text().1))
                    .title("Stop")
                    .hint("Ends this session"),
                s.stop.clone(),
            )
        }
    };
    Some((desc, action))
}

pub fn describe(hit: &Hit, m: &HomeModel) -> Option<super::Desc> {
    if super::combined::applies(m) {
        return super::combined::describe(hit, m);
    }
    control(hit.id, m).map(|c| c.0)
}

pub fn click(hit: &Hit, m: &HomeModel) -> Option<Action> {
    if super::combined::applies(m) {
        return super::combined::click(hit, m);
    }
    control(hit.id, m)
        .filter(|c| c.0.off.is_none())
        .map(|c| c.1)
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: u64 = 1_800_000_000;

    fn phone(changed: bool, open: bool) -> PhoneIn {
        PhoneIn {
            name: "Pixel 8".into(),
            fingerprint: "18CF-F6D8".into(),
            changed,
            open,
            last_seen: Some(NOW - 300),
            path: Path::Wifi(String::new()),
            link: None,
            here: false,
            own_vpn: false,
        }
    }

    fn inputs<'a>(settings: &'a Settings, notes: &'a [Notification]) -> Inputs<'a> {
        Inputs {
            phone: Some(phone(false, true)),
            screen: false,
            screen_live: false,
            camera: false,
            camera_live: false,
            control: false,
            camera_pending: false,
            screen_pending: false,
            audio: Default::default(),
            elsewhere: Vec::new(),
            notes,
            settings,
            locked: false,
            recent: &[],
            now: NOW,
        }
    }

    fn note(key: &str) -> Notification {
        Notification {
            key: key.into(),
            package: "com.whatsapp".into(),
            app_name: "WhatsApp".into(),
            title: "Mom".into(),
            text: "See you at 6".into(),
            ..Default::default()
        }
    }

    fn page() -> RectF {
        rectf(0.0, 0.0, 800.0, 2000.0)
    }

    fn hit(m: &HomeModel, id: u32) -> Option<Hit> {
        layout(page(), 1.0, m).into_iter().find(|h| h.id == id)
    }

    #[test]
    fn nothing_paired_shows_empty_state_with_pair() {
        let s = Settings::default();
        let mut i = inputs(&s, &[]);
        i.phone = None;
        let m = build(i);
        assert!(m.phone.is_none());
        let pair = hit(&m, PAIR).expect("a Pair button");
        assert_eq!(click(&pair, &m), Some(Action::Flyout(flyout::Action::Pair)));
        // No quick actions without a phone.
        assert!(hit(&m, QUICK).is_none());
    }

    #[test]
    fn reinstalled_phone_shows_the_warning_not_connected() {
        let s = Settings::default();
        let mut i = inputs(&s, &[]);
        i.phone = Some(phone(true, true));
        let m = build(i);
        let card = m.phone.clone().unwrap();
        assert!(card.changed);
        assert!(!card.connected, "a reinstalled phone is not the paired one");
        assert_eq!(
            warning(&card),
            Some(settings_rows::device_note("18CF-F6D8", true))
        );
        assert!(!status_line(&card, NOW).contains("Connected"));
        // The healthy phone: connected, no warning.
        let m = build(inputs(&s, &[]));
        let card = m.phone.unwrap();
        assert!(card.connected);
        assert_eq!(warning(&card), None);
        assert_eq!(status_line(&card, NOW), "Connected \u{b7} Wi-Fi");
    }

    #[test]
    fn paused_status_text_overrides_the_phone_state() {
        let card = PhoneCard {
            connected: true,
            last_seen: None,
            path: Path::Usb,
            changed: false,
            name: "P".into(),
            fingerprint: String::new(),
            link: None,
            here: false,
            own_vpn: false,
            id: None,
            battery: None,
        };
        assert_eq!(status_text(&card, 0, true), "Relay is paused");
        assert_eq!(status_text(&card, 0, false), "Connected \u{b7} USB");
    }

    /// Part 6: the PC says what the transport knows about the phone, not only "last seen".
    #[test]
    fn the_status_line_says_connecting_away_and_cant_reach() {
        use pb_transport::presence::Link;
        let card = |link| {
            phone_card(
                PhoneIn {
                    link: Some(link),
                    ..phone(false, false)
                },
                false,
            )
        };
        assert_eq!(
            status_line(&card(Link::Connecting), NOW),
            "Connecting\u{2026}"
        );
        assert_eq!(
            status_line(&card(Link::Away), NOW),
            "Not connected \u{b7} Relay is off on the phone"
        );
        assert_eq!(
            status_line(&card(Link::CantReach), NOW),
            "Not connected \u{b7} can't reach it, last seen 5 min ago"
        );
        assert_eq!(status_line(&card(Link::Ready), NOW), "Last seen 5 min ago");
        // An open link reads Connected, with the path.
        let up = phone_card(
            PhoneIn {
                link: Some(Link::Connected),
                ..phone(false, false)
            },
            false,
        );
        assert!(up.connected);
        assert_eq!(status_line(&up, NOW), "Connected \u{b7} Wi-Fi");
    }

    /// Part 9 (ruling P18): a phone the PC can't reach but finds on this network says so, and what may stop Relay.
    #[test]
    fn a_phone_on_this_network_that_relay_cannot_reach_says_so() {
        use pb_transport::presence::Link;
        let card = |link, here, own_vpn| {
            phone_card(
                PhoneIn {
                    link: Some(link),
                    here,
                    own_vpn,
                    ..phone(false, false)
                },
                false,
            )
        };
        let here = card(Link::CantReach, true, false);
        assert_eq!(
            status_line(&here, NOW),
            "Not connected \u{b7} the phone is on this network, but Relay on it isn't answering"
        );
        assert_eq!(
            warning(&here).as_deref(),
            Some("Relay may be off on the phone, or a VPN on the phone may be blocking it")
        );
        let gone = card(Link::CantReach, false, false);
        assert_eq!(
            status_line(&gone, NOW),
            "Not connected \u{b7} can't reach it, last seen 5 min ago"
        );
        assert_eq!(warning(&gone), None);
        // The PC's own VPN first: its route to the phone leaves through a tunnel.
        for here in [false, true] {
            let vpn = card(Link::CantReach, here, true);
            assert_eq!(
                status_line(&vpn, NOW),
                "Not connected \u{b7} a VPN on this PC routes the phone's address away"
            );
            assert_eq!(
                warning(&vpn).as_deref(),
                Some("Allow LAN connections in the VPN app on this PC, or turn that VPN off")
            );
        }
        // Connected says none of it.
        let up = card(Link::Connected, true, true);
        assert_eq!(status_line(&up, NOW), "Connected \u{b7} Wi-Fi");
        assert_eq!(warning(&up), None);
    }

    #[test]
    fn not_connected_shows_last_seen() {
        let s = Settings::default();
        let mut i = inputs(&s, &[]);
        i.phone = Some(phone(false, false));
        let card = build(i).phone.unwrap();
        assert!(!card.connected);
        // The path is named only while connected.
        assert_eq!(status_line(&card, NOW), "Last seen 5 min ago");
        let never = PhoneCard {
            last_seen: None,
            path: Path::Unknown,
            ..card
        };
        assert_eq!(status_line(&never, NOW), "Not seen since Relay started");
    }

    #[test]
    fn connected_names_the_path_of_the_adapter() {
        let s = Settings::default();
        for (path, want) in [
            (Path::Usb, "Connected \u{b7} USB"),
            (Path::Wifi(String::new()), "Connected \u{b7} Wi-Fi"),
            (Path::Network, "Connected \u{b7} Local network"),
            (Path::Unknown, "Connected"),
        ] {
            let mut i = inputs(&s, &[]);
            i.phone = Some(PhoneIn {
                path,
                ..phone(false, true)
            });
            assert_eq!(status_line(&build(i).phone.unwrap(), NOW), want);
        }
    }

    #[test]
    fn a_running_session_counts_as_connected() {
        let s = Settings::default();
        let mut i = inputs(&s, &[]);
        i.phone = Some(phone(false, false));
        i.screen = true;
        i.screen_live = true;
        let card = build(i).phone.unwrap();
        assert!(card.connected);
        // "Last seen" is not kept while connected, so contact stamps made
        // during a session do not change the model.
        assert_eq!(card.last_seen, None);
    }

    #[test]
    fn a_reconnecting_session_is_not_connected() {
        let s = Settings::default();
        for camera in [false, true] {
            let mut i = inputs(&s, &[]);
            i.phone = Some(phone(false, false));
            // Open, but the phone stopped sending: waiting to reconnect.
            if camera {
                i.camera = true;
            } else {
                i.screen = true;
            }
            let m = build(i);
            let card = m.phone.clone().unwrap();
            assert!(!card.connected);
            assert_eq!(status_line(&card, NOW), "Last seen 5 min ago");
            assert_eq!(m.sessions.len(), 1);
            assert!(!m.sessions[0].live);
            assert_eq!(m.sessions[0].text().2, "Reconnecting\u{2026}");
        }
    }

    #[test]
    fn a_session_with_another_phone_is_not_this_phones() {
        let s = Settings::default();
        let mut i = inputs(&s, &[]);
        i.phone = Some(phone(false, false));
        (i.screen, i.screen_live) = (true, true);
        i.elsewhere = vec![(SessionKind::Screen, "Galaxy S9".into())];
        let m = build(i);
        assert!(!m.phone.as_ref().unwrap().connected);
        assert_eq!(m.sessions.len(), 1, "it can still be stopped");
        assert_eq!(m.meta(&m.sessions[0]), "On Galaxy S9");
    }

    #[test]
    fn only_running_sessions_get_a_stop_button() {
        let s = Settings::default();
        let m = build(inputs(&s, &[]));
        assert!(m.sessions.is_empty());
        assert!(hit(&m, STOP).is_none());
        let mut i = inputs(&s, &[]);
        i.camera = true;
        i.control = true;
        let m = build(i);
        let kinds: Vec<SessionKind> = m.sessions.iter().map(|x| x.kind).collect();
        assert_eq!(kinds, vec![SessionKind::Camera, SessionKind::Control]);
        let stops: Vec<Hit> = layout(page(), 1.0, &m)
            .into_iter()
            .filter(|h| (STOP..SEE_ALL).contains(&h.id))
            .collect();
        assert_eq!(stops.len(), 2);
        assert_eq!(
            click(&stops[0], &m),
            Some(Action::Stop(SessionKind::Camera))
        );
        assert_eq!(
            click(&stops[1], &m),
            Some(Action::Stop(SessionKind::Control))
        );
    }

    #[test]
    fn only_the_shown_phones_files_move_or_fail() {
        let row = |id, peer: &str, kind| TransferRow {
            id,
            name: "photo.jpg".into(),
            peer_id: peer.into(),
            peer: "Pixel 8".into(),
            outgoing: id == 1,
            kind,
            done: 0,
            total: 10,
            percent: 40,
            status: "The phone is away".into(),
            can_cancel: true,
            can_retry: true,
            path: None,
        };
        let rows = [
            row(1, "a", Kind::Running),
            row(2, "a", Kind::Waiting),
            row(3, "a", Kind::Failed),
            row(4, "a", Kind::Done),
            row(5, "b", Kind::Running),
        ];
        let (moving, failed) = transfers_of(&rows, "a");
        let got: Vec<_> = moving.iter().map(|m| (m.id, m.way, m.percent)).collect();
        assert_eq!(
            got,
            [(1, Way::Sending, Some(40)), (2, Way::Receiving, None)]
        );
        assert_eq!(failed.len(), 1);
        assert_eq!((failed[0].id, &*failed[0].reason), (3, "The phone is away"));
    }

    #[test]
    fn the_conversation_holds_the_shown_phones_newest() {
        use timeline::{clip_text_entry, Dir};
        let all: Vec<_> = (0..200u32)
            .map(|k| {
                let peer = if k < 100 { "Galaxy" } else { "Pixel 8" };
                let mut e = clip_text_entry(peer, Dir::ToPhone, "x", false);
                e.at = 1000 - u64::from(k);
                e
            })
            .collect();
        let pixel = conversation(&all, Some("Pixel 8"));
        assert_eq!(pixel.len(), CONVERSATION);
        assert_eq!(pixel, all[100..100 + CONVERSATION]);
        assert_eq!(conversation(&all, None), all[..CONVERSATION]);
    }

    #[test]
    fn recent_lists_at_most_five_of_each() {
        let s = Settings::default();
        let notes: Vec<Notification> = (0..8).map(|k| note(&k.to_string())).collect();
        let entries: Vec<timeline::Entry> = (0..9)
            .map(|k| {
                timeline::clip_text_entry("Pixel 8", timeline::Dir::ToPc, &"x".repeat(k + 1), false)
            })
            .collect();
        let mut i = inputs(&s, &notes);
        i.recent = &entries;
        let m = build(i);
        assert_eq!(m.notes.len(), RECENT);
        assert_eq!(m.recent.len(), RECENT);
        // Newest first, as given.
        assert_eq!(m.recent[0], entries[0]);
        assert_eq!(m.notes[0].title, "Mom");
        assert_eq!(m.notes[0].line, "See you at 6");
        // "See all" opens the Timeline.
        let all = hit(&m, SEE_ALL).expect("See all");
        assert_eq!(click(&all, &m), Some(Action::Go(Page::Timeline)));
    }

    #[test]
    fn quick_actions_map_to_the_flyout_actions() {
        let s = Settings::default();
        let m = build(inputs(&s, &[]));
        let want = [
            Action::Flyout(flyout::Action::SendFiles),
            // A one-off send (the tray's Send clipboard), not the switch.
            Action::SendClipboard,
            Action::Flyout(flyout::Action::ShowScreen),
            Action::Flyout(flyout::Action::ToggleCamera),
            Action::Flyout(flyout::Action::ControlPhone),
        ];
        for (k, (q, a)) in Quick::ALL.iter().zip(want).enumerate() {
            assert_eq!(q.action(), a);
            let h = hit(&m, QUICK + k as u32).expect("a quick action");
            assert_eq!(click(&h, &m), Some(a));
        }
        assert_eq!(Quick::Clipboard.label(), "Send clipboard");
        assert!(!Quick::Clipboard.on(&m));
    }

    #[test]
    fn hidden_notifications_are_not_listed() {
        let notes = [note("a")];
        // Notifications off, or the app muted: nothing.
        let off = Settings {
            notify_enabled: false,
            ..Default::default()
        };
        assert!(build(inputs(&off, &notes)).notes.is_empty());
        let muted = Settings {
            notify_apps: vec![("com.whatsapp".into(), "WhatsApp".into(), true)],
            ..Default::default()
        };
        assert!(build(inputs(&muted, &notes)).notes.is_empty());
        // Locked with "hide when locked": not listed at all.
        let hide = Settings {
            notify_content: 1,
            ..Default::default()
        };
        let mut i = inputs(&hide, &notes);
        i.locked = true;
        let m = build(i);
        assert!(m.notes.is_empty());
        // The card says why it is empty.
        assert!(m.notes_hidden);
        assert_eq!(notes_empty_text(&m), "Hidden while this PC is locked");
        let none = build(inputs(&hide, &[]));
        assert_eq!(
            notes_empty_text(&none),
            "No notifications from your phone right now"
        );
        // Sender only: the title, never the text.
        let sender = Settings {
            notify_content: 2,
            ..Default::default()
        };
        let m = build(inputs(&sender, &notes));
        assert_eq!(m.notes.len(), 1);
        assert_eq!(m.notes[0].title, "Mom");
        assert!(m.notes[0].line.is_empty());
        assert!(!format!("{:?}", m).contains("See you"));
    }

    fn relay_model() -> HomeModel {
        HomeModel {
            relay: true,
            ..paired_model(false)
        }
    }

    /// REDESIGN-COMBINED: wide, the stage (the phone, the contact, what you can start) sits left of what passed.
    #[test]
    fn the_wide_relay_home_puts_what_passed_beside_the_stage() {
        for s in [1.0, 1.5] {
            let r = rectf(0.0, 0.0, 752.0 * s, 600.0 * s);
            let p = parts(r, s, &relay_model());
            let scene = p.scene.expect("the contact");
            assert!(scene.top >= p.hero.bottom && p.quick[0].top >= scene.bottom);
            for q in &p.quick {
                assert!(
                    q.right <= p.notes.left && q.right - q.left >= 88.0 * s,
                    "scale {s}"
                );
            }
            assert!(p.notes_head.top <= p.hero.top + 1.0 && p.activity.right <= r.right);
            assert!(p.activity.right - p.activity.left >= 260.0 * s);
            assert!(p.see_all.left >= p.notes.left);
            assert!(p.bottom >= p.activity.bottom && p.bottom >= p.quick.last().unwrap().bottom);
        }
    }

    /// Symmetry: the second column's first card starts where the phone card starts, so its heading sits
    /// on the page title's line instead of floating below the card's top.
    #[test]
    fn the_second_columns_cards_start_level_with_the_phone_card() {
        for s in [1.0, 1.25, 1.5] {
            let r = rectf(0.0, 0.0, 752.0 * s, 600.0 * s);
            let p = parts(r, s, &relay_model());
            assert!((p.notes.top - p.hero.top).abs() <= 1.0, "scale {s}");
            assert!(p.notes_head.top >= r.top, "scale {s}");
        }
    }

    /// No empty slot beside the last quick tiles: every row spans the whole width with equal gaps.
    #[test]
    fn every_row_of_relay_quick_tiles_fills_the_width() {
        for s in [1.0, 1.25] {
            let r = rectf(0.0, 0.0, 752.0 * s, 600.0 * s);
            let p = parts(r, s, &relay_model());
            let mut rows: Vec<Vec<RectF>> = Vec::new();
            for q in &p.quick {
                match rows.last_mut() {
                    Some(row) if (row[0].top - q.top).abs() < 1.0 => row.push(*q),
                    _ => rows.push(vec![*q]),
                }
            }
            assert!(rows.len() >= 2, "the test needs two rows");
            for row in &rows {
                assert!((row[0].left - p.hero.left).abs() <= 1.0, "scale {s}");
                assert!(
                    (row.last().unwrap().right - p.hero.right).abs() <= 1.0,
                    "scale {s}"
                );
                for w in row.windows(2) {
                    assert!(
                        (w[1].left - w[0].right - SPACE[1] * s).abs() <= 1.0,
                        "scale {s}"
                    );
                }
            }
        }
    }

    /// Native keeps its grid, empty slot included (the Native look does not change).
    #[test]
    fn native_quick_tiles_keep_one_tile_width_per_grid() {
        let p = parts(rectf(0.0, 0.0, 752.0, 600.0), 1.0, &paired_model(false));
        let w0 = p.quick[0].right - p.quick[0].left;
        assert!(p
            .quick
            .iter()
            .all(|q| ((q.right - q.left) - w0).abs() < 0.5));
    }

    #[test]
    fn the_narrow_relay_home_is_one_column_and_native_has_no_contact() {
        let r = rectf(0.0, 0.0, 560.0, 600.0);
        let p = parts(r, 1.0, &relay_model());
        assert!(p.scene.is_some());
        assert!(p.notes_head.top >= p.quick.last().unwrap().bottom);
        let n = parts(rectf(0.0, 0.0, 752.0, 600.0), 1.0, &paired_model(false));
        assert!(n.scene.is_none());
        assert!(n.notes_head.top >= n.quick.last().unwrap().bottom);
    }

    /// The contact says what the link is, and carries a file only over a closed line.
    #[test]
    fn the_contact_follows_the_link() {
        use crate::contact_line::{PassState, Passing, Way, Wire};
        let mut m = relay_model();
        m.passing = Some(Passing {
            way: Way::Sending,
            progress: 0.5,
            state: PassState::Moving,
        });
        m.phone.as_mut().unwrap().connected = true;
        assert_eq!(notes_empty_text(&m), "Nothing from your phone right now");
        let d = contact(&m);
        assert_eq!(d.wire, Wire::Closed);
        assert_eq!(d.dot.map(|d| d.at), Some(0.5));
        m.paused = true;
        assert_eq!(contact(&m).wire, Wire::Paused);
        assert_eq!(contact(&m).dot, None);
        m.paused = false;
        m.error = Some("x".into());
        assert_eq!(contact(&m).wire, Wire::Open);
        m.error = None;
        let card = m.phone.as_mut().unwrap();
        card.connected = false;
        card.link = Some(pb_transport::presence::Link::Connecting);
        assert_eq!(contact(&m).wire, Wire::Half);
    }

    fn paired_model(paused: bool) -> HomeModel {
        let s = Settings {
            paused,
            ..Settings::default()
        };
        build(inputs(&s, &[]))
    }

    /// Every tile is there to say why, and none does anything.
    fn assert_tiles_off(hits: &[Hit], m: &HomeModel, why: &str) {
        let tiles: Vec<&Hit> = hits
            .iter()
            .filter(|h| (QUICK..QUICK + Quick::ALL.len() as u32).contains(&h.id))
            .collect();
        assert_eq!(tiles.len(), Quick::ALL.len());
        for h in tiles {
            assert_eq!(describe(h, m).and_then(|d| d.off), Some(why));
            assert_eq!(click(h, m), None);
        }
    }

    #[test]
    fn paused_disables_tiles_and_offers_resume() {
        let m = paired_model(true);
        for q in Quick::ALL {
            assert!(!q.enabled(&m), "{q:?}");
        }
        let hits = layout(rectf(0.0, 0.0, 900.0, 900.0), 1.0, &m);
        assert!(hits.iter().any(|h| h.id == RESUME));
        assert_tiles_off(&hits, &m, "Resume Relay first");
        let r = hits.iter().find(|h| h.id == RESUME).unwrap();
        assert_eq!(click(r, &m), Some(Action::Resume));
    }

    #[test]
    fn a_running_session_has_one_stop_even_while_paused() {
        let mut m = paired_model(true);
        m.sessions.push(Session {
            kind: SessionKind::Screen,
            stop: Action::Stop(SessionKind::Screen),
            live: true,
            since: 0,
        });
        assert!(!Quick::Screen.enabled(&m), "the tile is not a second Stop");
        let hits = layout(rectf(0.0, 0.0, 900.0, 1200.0), 1.0, &m);
        assert!(hits.iter().any(|h| (STOP..SEE_ALL).contains(&h.id)));
    }

    #[test]
    fn no_two_controls_on_home_do_the_same_thing() {
        let mut variants = Vec::new();
        for paused in [false, true] {
            let mut m = paired_model(paused);
            variants.push(m.clone());
            for kind in [
                SessionKind::Screen,
                SessionKind::Camera,
                SessionKind::Control,
            ] {
                m.sessions.push(Session {
                    kind,
                    stop: Action::Stop(kind),
                    live: true,
                    since: 0,
                });
            }
            variants.push(m.clone());
            m.sessions.clear();
            m.camera_pending = true;
            variants.push(m);
            let s = Settings {
                paused,
                ..Settings::default()
            };
            let mut i = inputs(&s, &[]);
            i.phone = None;
            variants.push(build(i));
        }
        for m in variants {
            let hits = layout(rectf(0.0, 0.0, 900.0, 1400.0), 1.0, &m);
            let actions: Vec<Action> = hits.iter().filter_map(|h| click(h, &m)).collect();
            for (i, a) in actions.iter().enumerate() {
                assert!(!actions[i + 1..].contains(a), "duplicate control for {a:?}");
            }
        }
    }

    #[test]
    fn unpaused_has_no_resume_and_enabled_tiles() {
        let m = paired_model(false);
        assert!(Quick::ALL.iter().all(|q| q.enabled(&m)));
        let hits = layout(rectf(0.0, 0.0, 900.0, 900.0), 1.0, &m);
        assert!(!hits.iter().any(|h| h.id == RESUME));
    }

    #[test]
    fn a_running_audio_session_means_connected_not_last_seen() {
        use crate::audio_state::Phase;
        let s = Settings::default();
        let mut i = inputs(&s, &[]);
        i.phone = Some(phone(false, false));
        i.audio = [Phase::Idle, Phase::Asking];
        assert!(!build(i).phone.unwrap().connected);
        let mut i = inputs(&s, &[]);
        i.phone = Some(phone(false, false));
        i.audio = [Phase::Idle, Phase::Running];
        let p = build(i).phone.unwrap();
        assert!(p.connected);
        assert_eq!(p.last_seen, None);
    }

    /// Part 5 C1: a share between retries is listed with its Stop (it is the only way to end it from Home), shown as
    /// not live, and does not make the phone read "Connected".
    #[test]
    fn a_share_waiting_to_reconnect_is_listed_with_stop_and_is_not_live() {
        use crate::audio_state::Phase;
        let s = Settings::default();
        let mut i = inputs(&s, &[]);
        i.phone = Some(phone(false, false));
        i.audio = [Phase::Retrying, Phase::Idle];
        let m = build(i);
        assert!(!m.phone.unwrap().connected);
        let row = m
            .sessions
            .iter()
            .find(|r| r.kind == SessionKind::PhoneAudio)
            .expect("the waiting share is listed");
        assert!(!row.live);
        assert_eq!(row.stop, Action::Stop(SessionKind::PhoneAudio));
    }

    #[test]
    fn a_pending_screen_request_shows_cancel_and_stays_clickable_when_paused() {
        let mut m = paired_model(false);
        m.screen_pending = true;
        assert!(Quick::Screen.on(&m));
        assert_eq!(Quick::Screen.label_for(&m), "Cancel start");
        m.paused = true;
        assert!(Quick::Screen.enabled(&m));
        m.screen_pending = false;
        assert_eq!(Quick::Screen.label_for(&m), "Screen");
    }

    #[test]
    fn every_quick_tile_has_its_own_glyph() {
        let g: Vec<char> = Quick::ALL.iter().map(|q| q.glyph()).collect();
        for (i, a) in g.iter().enumerate() {
            assert!(!g[i + 1..].contains(a), "{a:?} is used twice");
        }
    }

    #[test]
    fn a_pending_camera_shows_a_cancel_label_and_the_accent() {
        let mut m = paired_model(false);
        m.camera_pending = true;
        assert!(Quick::Camera.on(&m));
        assert_eq!(Quick::Camera.label_for(&m), "Cancel start");
        m.camera_pending = false;
        assert_eq!(Quick::Camera.label_for(&m), "Camera");
    }

    #[test]
    fn every_home_hit_has_a_name() {
        for paused in [false, true] {
            let mut m = paired_model(paused);
            m.sessions.push(Session {
                kind: SessionKind::Camera,
                stop: Action::Stop(SessionKind::Camera),
                live: true,
                since: 0,
            });
            for h in layout(rectf(0.0, 0.0, 900.0, 1400.0), 1.0, &m) {
                assert!(
                    !describe(&h, &m).expect("described").name.is_empty(),
                    "{h:?}"
                );
            }
        }
    }

    #[test]
    fn a_stopped_core_disables_everything_and_offers_restart() {
        let mut m = paired_model(false);
        m.error = Some("address already in use".into());
        assert!(Quick::ALL.iter().all(|q| !q.enabled(&m)));
        let hits = layout(rectf(0.0, 0.0, 900.0, 900.0), 1.0, &m);
        let r = hits.iter().find(|h| h.id == RESUME).expect("restart");
        assert_eq!(click(r, &m), Some(Action::Restart));
        assert_eq!(describe(r, &m).unwrap().name, "Restart Relay");
        assert_tiles_off(&hits, &m, "Restart Relay first");
        // Paired or not, Pair is not offered while it cannot work.
        m.phone = None;
        let hits = layout(rectf(0.0, 0.0, 900.0, 900.0), 1.0, &m);
        assert!(!hits.iter().any(|h| h.id == PAIR));
        assert!(hits.iter().any(|h| h.id == RESUME));
    }

    #[test]
    fn paused_empty_home_swaps_pair_for_resume() {
        let s = Settings {
            paused: true,
            ..Settings::default()
        };
        let mut i = inputs(&s, &[]);
        i.phone = None;
        let m = build(i);
        let hits = layout(rectf(0.0, 0.0, 900.0, 900.0), 1.0, &m);
        assert!(hits.iter().any(|h| h.id == RESUME));
        assert!(!hits.iter().any(|h| h.id == PAIR));
    }

    #[test]
    fn layout_fits_its_height_and_ids_are_unique() {
        let s = Settings::default();
        let notes: Vec<Notification> = (0..3).map(|k| note(&k.to_string())).collect();
        let mut i = inputs(&s, &notes);
        i.screen = true;
        let m = build(i);
        let hits = layout(rectf(0.0, 0.0, 560.0, 100.0), 1.5, &m);
        let mut ids: Vec<u32> = hits.iter().map(|h| h.id).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), hits.len());
        let h = content_height(560.0, 1.5, &m);
        assert!(h > 0.0);
        for x in &hits {
            assert!(x.r.bottom <= h * 1.5 + 0.5, "{x:?} past {h}");
            assert!(x.r.left >= 0.0 && x.r.right <= 560.0);
        }
    }
}
