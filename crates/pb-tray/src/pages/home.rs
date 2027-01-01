//! What Home says: the paired phone, the starts, what runs, the phone's notifications and what passed with it.
//! `build` turns plain inputs into a [`HomeModel`] (pure); `combined` lays it out, draws it and takes its clicks.

use pb_protocol::control::Notification;

pub use crate::netpath::Path;
use crate::{
    fluent, flyout, notify,
    pages::{
        transfers::{Kind, TransferRow},
        Action,
    },
    settings::Settings,
    settings_rows, timeline,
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
    /// Files a set's Retry would send again; 0 for a single file.
    pub retry_files: usize,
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
                retry_files: r.retry_files,
            }),
            Kind::Done | Kind::Cancelled => {}
        }
    }
    (moving, failed)
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct HomeModel {
    /// Why the phone shown is not connected.
    pub why: Option<crate::diagnose::Cause>,
    /// The Relay look is drawn (not in high contrast).
    pub relay: bool,
    /// The window is wide enough for the panel beside the page; the window says.
    pub beside: bool,
    /// The panel is open over the page; the window says.
    pub panel_open: bool,
    /// Ids of the messages unfolded with "Show more"; the window says.
    pub open_texts: Vec<u32>,
    /// The shown phone's index among the paired ones, for its Remove.
    pub slot: Option<usize>,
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

/// The newest entries Home's conversation holds: one phone's, or everyone's. `only` is its id (hex), and its name
/// when no other paired phone has it, for entries saved without an id.
pub fn conversation(
    entries: &[timeline::Entry],
    only: Option<(&str, Option<&str>)>,
) -> Vec<timeline::Entry> {
    entries
        .iter()
        .filter(|e| {
            only.is_none_or(|(id, name)| match &e.peer_id {
                Some(of) => of == id,
                None => name == Some(e.peer.as_str()),
            })
        })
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
        .take(CONVERSATION)
        .collect();
    // A question waiting with another phone is that phone's: this one must neither show nor cancel it.
    let camera_pending = i.camera_pending && !i.camera && ours(SessionKind::Camera);
    let screen_pending = i.screen_pending && !i.screen && ours(SessionKind::Screen);
    let audio_pending = [(0, SessionKind::PhoneAudio), (1, SessionKind::PcAudio)]
        .map(|(d, kind)| audio(d, kind) == crate::audio_state::Phase::Asking);
    HomeModel {
        why: None,
        relay: false,
        beside: false,
        panel_open: false,
        open_texts: Vec::new(),
        slot: None,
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
        camera_pending,
        screen_pending,
        audio_pending,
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
pub(super) fn ago(at: u64, now: u64) -> String {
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
    #[cfg(test)]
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
        } else if m.phone.as_ref().is_some_and(|p| p.changed) {
            Some("Pair this phone again")
        } else if self.waiting(m) {
            None
        } else if self.taken(m) {
            Some("Another phone is using this")
        } else if m.paused {
            Some("Resume Relay first")
        } else if self.on(m) {
            Some("Already running: stop it under Running")
        } else {
            None
        }
    }

    /// Busy with a phone other than the shown one: the commands are global, so the tile must not run.
    fn taken(self, m: &HomeModel) -> bool {
        m.elsewhere
            .iter()
            .any(|(k, _)| crate::pages::combined::quick_of(*k) == self)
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
        let running = |k| !self.taken(m) && m.sessions.iter().any(|x| x.kind == k);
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

impl Session {
    pub(super) fn text(&self) -> (char, &'static str, &'static str) {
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
    fn a_reset_phone_starts_nothing() {
        let s = Settings::default();
        let mut i = inputs(&s, &[]);
        i.phone = Some(phone(true, false));
        let m = build(i);
        for q in [Quick::Screen, Quick::Camera, Quick::Control] {
            assert_eq!(q.why_off(&m), Some("Pair this phone again"), "{q:?}");
        }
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
        assert_eq!(
            crate::pages::combined::share_meta(&m, &m.sessions[0]),
            "On Galaxy S9"
        );
    }

    /// A question waiting with another phone is not this phone's: no "Asking your phone", no Cancel for it.
    #[test]
    fn another_phones_waiting_question_is_not_this_phones() {
        use crate::audio_state::Phase;
        let s = Settings::default();
        let mut i = inputs(&s, &[]);
        (i.screen_pending, i.camera_pending) = (true, true);
        i.audio = [Phase::Asking, Phase::Idle];
        i.elsewhere = [
            SessionKind::Screen,
            SessionKind::Camera,
            SessionKind::PhoneAudio,
        ]
        .map(|k| (k, "Galaxy".to_owned()))
        .into();
        let m = build(i);
        assert!(!m.screen_pending && !m.camera_pending);
        assert_eq!(m.audio_pending, [false, false]);
        for q in [Quick::Screen, Quick::Camera, Quick::PhoneAudio] {
            assert!(!q.waiting(&m) && !q.enabled(&m), "{q:?}");
        }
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
            retry_files: 0,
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
        let pixel = conversation(&all, Some(("p", Some("Pixel 8"))));
        assert_eq!(pixel.len(), CONVERSATION);
        assert_eq!(pixel, all[100..100 + CONVERSATION]);
        assert_eq!(conversation(&all, None), all[..CONVERSATION]);
    }

    /// Two phones may share a name, and a removed phone's history must not show under another.
    #[test]
    fn the_conversation_is_matched_by_phone_id() {
        use timeline::{clip_text_entry, Dir};
        let entry = |id: Option<&str>, at| timeline::Entry {
            peer_id: id.map(str::to_owned),
            at,
            ..clip_text_entry("Pixel 8", Dir::ToPhone, "x", false)
        };
        let all = [entry(Some("a"), 3), entry(Some("gone"), 2), entry(None, 1)];
        let at = |only| -> Vec<u64> { conversation(&all, only).iter().map(|e| e.at).collect() };
        assert_eq!(at(Some(("a", Some("Pixel 8")))), [3, 1]);
        // Another paired phone has the name too: an entry without an id could be either's.
        assert_eq!(at(Some(("a", None))), [3]);
        assert_eq!(at(Some(("b", None))), [] as [u64; 0]);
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
        assert_eq!(
            crate::pages::combined::notes_text(&m),
            "Hidden while this PC is locked"
        );
        let none = build(inputs(&hide, &[]));
        assert_eq!(
            crate::pages::combined::notes_text(&none),
            "No notifications"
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
    fn every_quick_tile_has_its_own_glyph() {
        let g: Vec<char> = Quick::ALL.iter().map(|q| q.glyph()).collect();
        for (i, a) in g.iter().enumerate() {
            assert!(!g[i + 1..].contains(a), "{a:?} is used twice");
        }
    }
}
