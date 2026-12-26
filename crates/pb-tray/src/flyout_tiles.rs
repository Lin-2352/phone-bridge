//! What the tray flyout's Quick Settings tiles show, kept free of Win32 so it
//! can be tested: one tile per feature and the status line under the grid.

use crate::flyout::Model;
use crate::pages::{home::Quick, Desc, Role};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TileKind {
    Screen,
    Control,
    Camera,
    Audio,
    PcAudio,
    Clipboard,
}

impl TileKind {
    /// The start the tile runs; `None` for Clipboard.
    pub fn quick(self) -> Option<Quick> {
        match self {
            TileKind::Screen => Some(Quick::Screen),
            TileKind::Control => Some(Quick::Control),
            TileKind::Camera => Some(Quick::Camera),
            TileKind::Audio => Some(Quick::PhoneAudio),
            TileKind::PcAudio => Some(Quick::PcAudio),
            TileKind::Clipboard => None,
        }
    }
}

pub struct Tile {
    pub kind: TileKind,
    pub label: String,
    /// Drawn with the accent fill.
    pub on: bool,
    /// Drawn dimmed and ignores clicks when false.
    pub enabled: bool,
    /// Why a dimmed tile takes no click.
    pub off: Option<&'static str>,
}

/// What a screen reader and the hint card say about a tile.
pub fn desc(t: &Tile) -> Desc {
    let hint = match t.kind {
        TileKind::Screen => "Shows or closes the phone screen",
        TileKind::Control => "Drives the phone with this PC's mouse and keyboard",
        TileKind::Camera => "Starts or stops the phone webcam",
        TileKind::Audio => "Starts or stops phone sound on this PC",
        TileKind::PcAudio => "Starts or stops this PC's sound on the phone",
        TileKind::Clipboard if t.label == "No phone" => {
            "Shares the clipboard with your phones again"
        }
        TileKind::Clipboard => "Turns automatic clipboard sharing on or off",
    };
    let keys = if t.kind == TileKind::Control {
        "Ctrl+Alt+P"
    } else {
        ""
    };
    Desc::new(t.label.clone(), Role::Toggle)
        .title(t.kind.quick().map_or("Share clipboard", Quick::label))
        .hint(hint)
        .keys(keys)
        .off(t.off)
}

/// Whether the Clipboard tile is lit: only while copies really go somewhere.
pub fn clipboard_lit(r: &crate::clip_access::Reach, phones: usize) -> bool {
    use crate::clip_access::Reach;
    match r {
        Reach::On => true,
        Reach::OnExcept(out) => out.len() < phones,
        Reach::Off | Reach::Paused => false,
    }
}

/// Whether the tile says a phone is left out.
pub fn clipboard_some(r: &crate::clip_access::Reach) -> bool {
    matches!(r, crate::clip_access::Reach::OnExcept(_))
}

/// The six tiles, in grid order: the five starts and Clipboard. A start needs a paired phone, except that
/// a running one stays clickable so it can be stopped.
pub fn tiles(m: &Model) -> Vec<Tile> {
    use crate::audio_state::{Dir, Phase};
    // Paused: the core refuses everything that needs the phone, so say so up
    // front instead of after the click (a live session may still be stopped).
    // A reset phone no longer knows this PC: nothing can start until it is paired again.
    let reset = m.phone.as_ref().is_some_and(|p| p.changed);
    let phone = m.peer.is_some() && !m.paused && !m.stopped && !reset;
    let why = if m.stopped {
        "Restart Relay first"
    } else if m.paused {
        "Resume Relay first"
    } else if reset {
        "Pair this phone again"
    } else {
        "Pair a phone first"
    };
    // `waiting`: a request the phone has not answered, so the tile says Cancel and a second click is a
    // decision; it works while paused (cancelling needs no network).
    let start = |kind: TileKind, waiting: bool, on: bool, running: String| {
        let q = kind.quick().unwrap_or(Quick::Screen);
        let label = if waiting {
            "Cancel start".to_owned()
        } else if on {
            running
        } else {
            q.label().to_owned()
        };
        Tile {
            kind,
            label,
            on: on || waiting,
            enabled: phone || on || waiting,
            off: None,
        }
    };
    let stop = |q: Quick| {
        crate::starts::of(q)
            .map_or(q.label(), |s| s.stop)
            .to_owned()
    };
    let audio = |kind: TileKind, dir: Dir| {
        let q = kind.quick().unwrap_or(Quick::PhoneAudio);
        let phase = m.audio[dir.index()];
        let stalled = m.audio_stalled && dir == Dir::PhoneToPc;
        let running = match phase {
            Phase::Running if !stalled => stop(q),
            _ => "Reconnecting…".to_owned(),
        };
        start(
            kind,
            phase == Phase::Asking,
            matches!(phase, Phase::Running | Phase::Retrying),
            running,
        )
    };
    let camera = if m.camera_fps > 0 {
        format!("Camera, {} fps", m.camera_fps)
    } else {
        "Camera on".to_owned()
    };
    let mut all = vec![
        start(
            TileKind::Screen,
            m.screen_pending && !m.screen_on,
            m.screen_on,
            Quick::Screen.label().to_owned(),
        ),
        start(TileKind::Control, false, m.control_on, stop(Quick::Control)),
        start(
            TileKind::Camera,
            m.camera_pending && !m.camera_on,
            m.camera_on,
            camera,
        ),
        audio(TileKind::Audio, Dir::PhoneToPc),
        audio(TileKind::PcAudio, Dir::PcToPhone),
        Tile {
            kind: TileKind::Clipboard,
            label: match (m.clipboard_some, m.clipboard_on) {
                (true, true) => "Some phones",
                (true, false) => "No phone",
                (false, _) => "Clipboard",
            }
            .to_owned(),
            on: m.clipboard_on,
            enabled: !m.paused && !m.stopped,
            off: None,
        },
    ];
    for t in &mut all {
        t.off = (!t.enabled).then_some(why);
        // Busy with another phone: the flags above are its, and a click would end its share.
        let taken = t.kind.quick().filter(|q| {
            m.elsewhere
                .iter()
                .any(|k| crate::pages::combined::quick_of(*k) == *q)
        });
        if let Some(q) = taken {
            t.label = q.label().to_owned();
            (t.on, t.enabled) = (false, false);
            t.off = Some("Another phone is using this");
        }
    }
    all
}

/// The line under the send buttons: the last transfer, verb first. Too long for its place, the file's
/// name is shortened in the middle, so the verb and the file's type stay readable.
pub fn status_line(m: &Model, fits: impl Fn(&str) -> bool) -> String {
    if m.stopped {
        return "Relay stopped. Nothing works.".to_owned();
    }
    if m.paused {
        return "Paused. Resume in the tray menu.".to_owned();
    }
    if m.last.is_empty() {
        return "Nothing sent or received yet".to_owned();
    }
    if fits(&m.last) {
        return m.last.clone();
    }
    if let Some(file) = m.last_file.as_deref().filter(|f| m.last.contains(*f)) {
        let chars: Vec<char> = file.chars().collect();
        for keep in (8..chars.len()).rev() {
            let head: String = chars[..keep.div_ceil(2)].iter().collect();
            let tail: String = chars[chars.len() - keep / 2..].iter().collect();
            let line = m.last.replacen(file, &format!("{head}…{tail}"), 1);
            if fits(&line) {
                return line;
            }
        }
    }
    let mut out = m.last.clone();
    while out.pop().is_some() {
        let line = format!("{}…", out.trim_end());
        if fits(&line) {
            return line;
        }
    }
    String::new()
}

/// What a left-button release should act on: the thing under the cursor, but
/// only when the press started on that same thing.
pub fn release_target<T: PartialEq>(pressed: Option<T>, under: Option<T>) -> Option<T> {
    match (pressed, under) {
        (Some(p), Some(u)) if p == u => Some(u),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paired() -> Model {
        Model {
            peer: Some("Pixel 8".to_owned()),
            ..Default::default()
        }
    }

    #[test]
    fn six_tiles_in_order() {
        let kinds: Vec<TileKind> = tiles(&paired()).iter().map(|t| t.kind).collect();
        assert_eq!(
            kinds,
            [
                TileKind::Screen,
                TileKind::Control,
                TileKind::Camera,
                TileKind::Audio,
                TileKind::PcAudio,
                TileKind::Clipboard,
            ]
        );
    }

    fn tile(m: &Model, kind: TileKind) -> Tile {
        tiles(m)
            .into_iter()
            .find(|t| t.kind == kind)
            .expect("the tile")
    }

    #[test]
    fn a_reset_phone_greys_the_tiles_that_would_start_something() {
        let mut m = paired();
        m.phone = Some(crate::pages::home::PhoneCard {
            name: "Pixel 8".into(),
            fingerprint: String::new(),
            connected: false,
            last_seen: None,
            path: Default::default(),
            changed: true,
            link: None,
            here: false,
            own_vpn: false,
            id: None,
            battery: None,
        });
        for t in tiles(&m).iter().filter(|t| t.kind != TileKind::Clipboard) {
            assert!(!t.enabled, "{:?}", t.kind);
        }
    }

    #[test]
    fn with_every_phone_left_out_the_clipboard_tile_is_unlit_and_says_no_phone() {
        use crate::clip_access::Reach;
        let tile = |out: &[&str]| {
            let r = Reach::OnExcept(out.iter().map(|n| (*n).to_owned()).collect());
            let t = tiles(&Model {
                clipboard_on: clipboard_lit(&r, 2),
                clipboard_some: clipboard_some(&r),
                ..paired()
            })
            .into_iter()
            .find(|t| t.kind == TileKind::Clipboard)
            .expect("the clipboard tile");
            (t.label, t.on, t.enabled)
        };
        assert_eq!(
            tile(&["Pixel 8", "Galaxy"]),
            ("No phone".into(), false, true)
        );
        assert_eq!(tile(&["Galaxy"]), ("Some phones".into(), true, true));
    }

    fn audio_tile(m: &Model) -> Tile {
        tile(m, TileKind::Audio)
    }

    #[test]
    fn the_audio_tile_follows_the_phone_to_pc_session() {
        use crate::audio_state::{Dir, Phase};
        let mut m = paired();
        let idle = audio_tile(&m);
        assert_eq!(idle.label, "Phone audio");
        assert!(!idle.on && idle.enabled);
        m.audio[Dir::PhoneToPc.index()] = Phase::Asking;
        let asking = audio_tile(&m);
        assert_eq!(asking.label, "Cancel start");
        assert!(asking.on && asking.enabled);
        m.audio[Dir::PhoneToPc.index()] = Phase::Running;
        let running = audio_tile(&m);
        assert_eq!(running.label, "Stop phone audio");
        assert!(running.on && running.enabled);
    }

    /// Fable review I2: between retries the tile must offer Stop, never a new share that would drop what the
    /// phone kept and ask it again.
    #[test]
    fn retrying_shows_stop_not_start() {
        use crate::audio_state::{Dir, Phase};
        let mut m = paired();
        m.audio[Dir::PhoneToPc.index()] = Phase::Retrying;
        let t = audio_tile(&m);
        assert_eq!(t.label, "Reconnecting…");
        assert!(t.on && t.enabled);
    }

    #[test]
    fn a_stalled_share_says_reconnecting_but_stays_stoppable() {
        use crate::audio_state::{Dir, Phase};
        let mut m = paired();
        m.audio[Dir::PhoneToPc.index()] = Phase::Running;
        m.audio_stalled = true;
        let t = audio_tile(&m);
        assert_eq!(t.label, "Reconnecting…");
        assert!(t.on && t.enabled);
        // Only a running share can be stalled; a stale flag on an idle tile says nothing.
        m.audio[Dir::PhoneToPc.index()] = Phase::Idle;
        assert_eq!(audio_tile(&m).label, "Phone audio");
    }

    #[test]
    fn pc_audio_has_its_own_tile_and_leaves_phone_audio_alone() {
        use crate::audio_state::{Dir, Phase};
        let mut m = paired();
        m.audio[Dir::PcToPhone.index()] = Phase::Running;
        let t = audio_tile(&m);
        assert_eq!(t.label, "Phone audio");
        assert!(!t.on);
        let pc = tile(&m, TileKind::PcAudio);
        assert_eq!(pc.label, "Stop PC audio");
        assert!(pc.on && pc.enabled);
    }

    /// Part 5: `audio_stalled` describes the phone's audio only, and each direction waiting to reconnect
    /// says so on its own tile.
    #[test]
    fn each_direction_says_reconnecting_only_for_itself() {
        use crate::audio_state::{Dir, Phase};
        let mut m = paired();
        m.audio = [Phase::Running; 2];
        m.audio_stalled = true;
        assert_eq!(audio_tile(&m).label, "Reconnecting…");
        assert_eq!(tile(&m, TileKind::PcAudio).label, "Stop PC audio");
        m.audio[Dir::PcToPhone.index()] = Phase::Retrying;
        assert_eq!(tile(&m, TileKind::PcAudio).label, "Reconnecting…");
    }

    #[test]
    fn control_is_lit_and_stoppable_while_it_runs() {
        let mut m = paired();
        assert_eq!(tile(&m, TileKind::Control).label, "Control");
        m.control_on = true;
        m.paused = true;
        let t = tile(&m, TileKind::Control);
        assert_eq!(t.label, "Stop control");
        assert!(t.on && t.enabled);
    }

    #[test]
    fn a_running_share_can_be_stopped_while_paused_but_not_started() {
        use crate::audio_state::{Dir, Phase};
        let mut m = Model {
            paused: true,
            ..paired()
        };
        assert!(!audio_tile(&m).enabled);
        m.audio[Dir::PhoneToPc.index()] = Phase::Running;
        assert!(audio_tile(&m).enabled);
    }

    #[test]
    fn a_waiting_request_says_cancel_and_stays_clickable_when_paused() {
        let m = Model {
            paused: true,
            camera_pending: true,
            screen_pending: true,
            ..paired()
        };
        for k in [TileKind::Screen, TileKind::Camera] {
            let t = tile(&m, k);
            assert_eq!(t.label, "Cancel start");
            assert!(t.on && t.enabled);
        }
        assert_eq!(tile(&paired(), TileKind::Camera).label, "Camera");
        assert_eq!(tile(&paired(), TileKind::Screen).label, "Screen");
    }

    /// The flags are global, so another phone's share must not read as this phone's Stop.
    #[test]
    fn another_phones_share_leaves_the_tile_off() {
        use crate::{audio_state::Phase, pages::home::SessionKind};
        let m = Model {
            screen_on: true,
            control_on: true,
            audio: [Phase::Running, Phase::Idle],
            elsewhere: vec![
                SessionKind::Screen,
                SessionKind::Control,
                SessionKind::PhoneAudio,
            ],
            ..paired()
        };
        for k in [TileKind::Screen, TileKind::Control, TileKind::Audio] {
            let t = tile(&m, k);
            assert_eq!(t.label, k.quick().unwrap().label());
            assert!(!t.on && !t.enabled);
            assert_eq!(t.off, Some("Another phone is using this"));
        }
    }

    #[test]
    fn camera_tile_is_on_while_streaming() {
        let mut m = paired();
        assert!(!tile(&m, TileKind::Camera).on);
        m.camera_on = true;
        m.camera_fps = 30;
        let cam = tile(&m, TileKind::Camera);
        assert_eq!(cam.label, "Camera, 30 fps");
        assert!(cam.on && cam.enabled);
    }

    #[test]
    fn tiles_that_need_a_phone_are_disabled_without_one() {
        for t in tiles(&Model::default()) {
            assert_eq!(t.enabled, t.kind == TileKind::Clipboard, "{:?}", t.kind);
        }
    }

    #[test]
    fn paused_disables_every_tile_that_needs_the_network() {
        let m = Model {
            paused: true,
            ..paired()
        };
        for t in tiles(&m) {
            assert!(!t.enabled, "{:?} must be disabled while paused", t.kind);
        }
        assert_eq!(
            status_line(&m, |_| true),
            "Paused. Resume in the tray menu."
        );
    }

    #[test]
    fn a_stopped_core_disables_every_tile() {
        let m = Model {
            stopped: true,
            ..paired()
        };
        assert!(tiles(&m).iter().all(|t| !t.enabled));
        assert!(status_line(&m, |_| true).contains("stopped"));
    }

    #[test]
    fn a_running_session_can_still_be_stopped_while_paused() {
        let m = Model {
            paused: true,
            camera_on: true,
            screen_on: true,
            ..paired()
        };
        assert!(tile(&m, TileKind::Camera).enabled && tile(&m, TileKind::Screen).enabled);
    }

    #[test]
    fn the_last_transfer_reads_verb_first_or_says_there_is_none() {
        assert_eq!(
            status_line(&paired(), |_| true),
            "Nothing sent or received yet"
        );
        let mut m = paired();
        m.last = "Received photo.jpg".to_owned();
        assert_eq!(status_line(&m, |_| true), "Received photo.jpg");
    }

    #[test]
    fn a_long_name_is_shortened_in_its_middle() {
        let file = "holiday-in-the-mountains-second-day-0042.jpeg";
        let m = Model {
            last: format!("Sent {file} to Pixel 8"),
            last_file: Some(file.to_owned()),
            ..paired()
        };
        let line = status_line(&m, |l| l.chars().count() <= 40);
        assert!(line.chars().count() <= 40, "{line}");
        assert!(line.starts_with("Sent holiday"), "{line}");
        assert!(line.ends_with(".jpeg to Pixel 8"), "{line}");
        assert!(line.contains('…'), "{line}");
        // With no name known, the end is cut.
        let m = Model {
            last: "x".repeat(200),
            ..paired()
        };
        let line = status_line(&m, |l| l.chars().count() <= 40);
        assert!(line.ends_with('…') && line.chars().count() <= 40);
    }

    #[test]
    fn release_on_the_pressed_tile_acts() {
        assert_eq!(release_target(Some(2), Some(2)), Some(2));
    }

    #[test]
    fn release_on_another_tile_does_nothing() {
        assert_eq!(release_target(Some(2), Some(3)), None);
        assert_eq!(release_target(Some(2), None), None);
    }

    #[test]
    fn release_without_a_press_does_nothing() {
        assert_eq!(release_target(None, Some(2)), None);
        assert_eq!(release_target::<usize>(None, None), None);
    }
}
