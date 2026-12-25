//! What the tray flyout's Quick Settings tiles show, kept free of Win32 so it
//! can be tested: one tile per feature and the status line under the grid.

use crate::flyout::Model;
use crate::pages::{home::Quick, Desc, Role};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TileKind {
    Camera,
    Screen,
    Audio,
    Clipboard,
    SendFile,
    Pair,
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
    let (title, hint, keys) = match t.kind {
        TileKind::Camera => (
            Quick::Camera.label(),
            "Starts or stops the phone webcam",
            "",
        ),
        TileKind::Screen => (
            Quick::Screen.label(),
            "Shows or closes the phone screen",
            "",
        ),
        TileKind::Audio => (
            Quick::PhoneAudio.label(),
            "Starts or stops phone sound on this PC",
            "",
        ),
        TileKind::Clipboard => (
            "Share clipboard",
            if t.label == "No phone" {
                "Shares the clipboard with your phones again"
            } else {
                "Turns automatic clipboard sharing on or off"
            },
            "",
        ),
        TileKind::SendFile => ("Send files", "Pick files to send to the phone", ""),
        TileKind::Pair => {
            let hint = "Drive the phone from this PC, or pair one";
            if t.label == Quick::Control.label() {
                (Quick::Control.label(), hint, "Ctrl+Alt+P")
            } else {
                ("Pair a phone", hint, "")
            }
        }
    };
    Desc::new(t.label.clone(), Role::Toggle)
        .title(title)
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

/// The six tiles, in grid order: Camera, Screen, Audio, Clipboard, SendFile,
/// Pair. All but Clipboard and Pair need a paired phone, except that a running
/// camera, screen window or audio share stays clickable so it can be stopped.
pub fn tiles(m: &Model) -> Vec<Tile> {
    // Paused: the core refuses everything that needs the phone, so say so up
    // front instead of after the click (a live session may still be stopped).
    let phone = m.peer.is_some() && !m.paused && !m.stopped;
    let free = !m.paused && !m.stopped;
    let why = if m.stopped {
        "Restart Relay first"
    } else if m.paused {
        "Resume Relay first"
    } else {
        "Pair a phone first"
    };
    // A request the phone has not answered: the tile says Cancel, so a second
    // click is a decision, and it works while paused (cancelling needs no network).
    let camera_wait = m.camera_pending && !m.camera_on;
    let screen_wait = m.screen_pending && !m.screen_on;
    let camera = if camera_wait {
        "Cancel start".to_owned()
    } else if !m.camera_on {
        Quick::Camera.label().to_owned()
    } else if m.camera_fps > 0 {
        format!("Camera, {} fps", m.camera_fps)
    } else {
        "Camera on".to_owned()
    };
    let audio = m.audio[crate::audio_state::Dir::PhoneToPc.index()];
    let audio_live = audio != crate::audio_state::Phase::Idle;
    let mut all = vec![
        Tile {
            kind: TileKind::Camera,
            label: camera,
            on: m.camera_on || camera_wait,
            enabled: phone || m.camera_on || camera_wait,
            off: None,
        },
        Tile {
            kind: TileKind::Screen,
            label: if screen_wait {
                "Cancel start"
            } else {
                Quick::Screen.label()
            }
            .to_owned(),
            on: m.screen_on || screen_wait,
            enabled: phone || m.screen_on || screen_wait,
            off: None,
        },
        Tile {
            kind: TileKind::Audio,
            label: match audio {
                crate::audio_state::Phase::Idle => Quick::PhoneAudio.label(),
                crate::audio_state::Phase::Asking => "Cancel start",
                crate::audio_state::Phase::Running if m.audio_stalled => "Reconnecting…",
                crate::audio_state::Phase::Retrying => "Reconnecting…",
                crate::audio_state::Phase::Running => "Stop audio",
            }
            .to_owned(),
            on: audio_live,
            enabled: phone || audio_live,
            off: None,
        },
        Tile {
            kind: TileKind::Clipboard,
            label: match (m.clipboard_some, m.clipboard_on) {
                (true, true) => "Some phones",
                (true, false) => "No phone",
                (false, _) => "Clipboard",
            }
            .to_owned(),
            on: m.clipboard_on,
            enabled: free,
            off: None,
        },
        Tile {
            kind: TileKind::SendFile,
            label: "Send files".to_owned(),
            on: false,
            enabled: phone,
            off: None,
        },
        Tile {
            kind: TileKind::Pair,
            label: if phone {
                Quick::Control.label()
            } else {
                "Pair a phone"
            }
            .to_owned(),
            on: false,
            enabled: free,
            off: None,
        },
    ];
    for t in &mut all {
        t.off = (!t.enabled).then_some(why);
    }
    all
}

/// One line under the grid: the paired phone and the last activity, clipped
/// to at most `max_chars` characters with a trailing ellipsis.
pub fn status_line(m: &Model, max_chars: usize) -> String {
    if m.stopped {
        return "Relay stopped. Restart it from Home.".to_owned();
    }
    if m.paused {
        return "Paused. Resume in the tray menu.".to_owned();
    }
    if let Some(a) = audio_line(m) {
        return clip(a, max_chars);
    }
    let line = match (&m.peer, m.last.is_empty()) {
        (Some(n), true) => format!("Paired with {n}"),
        (Some(n), false) => format!("{n} \u{b7} {}", m.last),
        (None, true) => "No phone paired".to_owned(),
        (None, false) => m.last.clone(),
    };
    clip(line, max_chars)
}

/// Running audio is the most sensitive thing Relay does, so the flyout names it
/// instead of the last activity (the Stop is on Home and in the tray menu).
fn audio_line(m: &Model) -> Option<String> {
    use crate::audio_state::{Dir, Phase};
    let on: Vec<String> = Dir::ALL
        .iter()
        .filter_map(|d| match m.audio[d.index()] {
            // Reads like the tile above it: stalled, or between retries after a dead link.
            Phase::Retrying => Some(format!("{}: Reconnecting…", d.title())),
            Phase::Running if m.audio_stalled && *d == Dir::PhoneToPc => {
                Some(format!("{}: Reconnecting…", d.title()))
            }
            Phase::Running => Some(d.title().to_owned()),
            Phase::Idle | Phase::Asking => None,
        })
        .collect();
    (!on.is_empty()).then(|| format!("{} · Stop in the tray menu", on.join(" and ")))
}

fn clip(line: String, max_chars: usize) -> String {
    if line.chars().count() <= max_chars {
        return line;
    }
    if max_chars == 0 {
        return String::new();
    }
    let mut out: String = line.chars().take(max_chars - 1).collect();
    out.truncate(out.trim_end().len());
    out.push('…');
    out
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
                TileKind::Camera,
                TileKind::Screen,
                TileKind::Audio,
                TileKind::Clipboard,
                TileKind::SendFile,
                TileKind::Pair,
            ]
        );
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
        tiles(m)
            .into_iter()
            .find(|t| t.kind == TileKind::Audio)
            .expect("the audio tile")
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
        assert_eq!(running.label, "Stop audio");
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
    fn pc_audio_on_the_phone_does_not_light_the_phone_audio_tile() {
        use crate::audio_state::{Dir, Phase};
        let mut m = paired();
        m.audio[Dir::PcToPhone.index()] = Phase::Running;
        let t = audio_tile(&m);
        assert_eq!(t.label, "Phone audio");
        assert!(!t.on);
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
        let t = tiles(&m);
        for i in [0, 1] {
            assert_eq!(t[i].label, "Cancel start");
            assert!(t[i].on && t[i].enabled);
        }
        let plain = tiles(&paired());
        assert_eq!(plain[0].label, "Camera");
        assert_eq!(plain[1].label, "Screen");
    }

    #[test]
    fn running_audio_is_named_under_the_tiles() {
        use crate::audio_state::Phase;
        let mut m = paired();
        m.audio[1] = Phase::Asking;
        assert!(status_line(&m, 80).contains("Pixel 8"));
        m.audio[1] = Phase::Running;
        let line = status_line(&m, 80);
        assert!(line.contains("PC audio on the phone"), "{line}");
    }

    /// Part 5 C1: a share waiting to reconnect is named under the tiles too (the tile above says "Reconnecting…"), and
    /// Asking still is not an audio session.
    #[test]
    fn a_share_waiting_to_reconnect_is_named_under_the_tiles() {
        use crate::audio_state::{Dir, Phase};
        let mut m = paired();
        m.audio[Dir::PhoneToPc.index()] = Phase::Retrying;
        let line = status_line(&m, 80);
        assert!(
            line.contains("Phone audio on this PC") && line.contains("Reconnecting"),
            "{line}"
        );
        m.audio[Dir::PhoneToPc.index()] = Phase::Running;
        m.audio_stalled = true;
        let line = status_line(&m, 80);
        assert!(
            line.contains("Reconnecting"),
            "a stalled running share reads the same as the tile: {line}"
        );
    }

    /// Review of Part 5: `audio_stalled` describes the phone's audio only; PC audio that plays fine must not read
    /// "Reconnecting…" because the other direction stalled.
    #[test]
    fn a_stalled_phone_share_does_not_make_pc_audio_read_reconnecting() {
        use crate::audio_state::{Dir, Phase};
        let mut m = paired();
        m.audio[Dir::PhoneToPc.index()] = Phase::Running;
        m.audio[Dir::PcToPhone.index()] = Phase::Running;
        m.audio_stalled = true;
        let line = status_line(&m, 120);
        assert!(
            line.contains("Phone audio on this PC: Reconnecting"),
            "{line}"
        );
        assert!(
            !line.contains("PC audio on the phone: Reconnecting"),
            "{line}"
        );
    }

    #[test]
    fn camera_tile_is_on_while_streaming() {
        let mut m = paired();
        assert!(!tiles(&m)[0].on);
        m.camera_on = true;
        m.camera_fps = 30;
        let cam = &tiles(&m)[0];
        assert_eq!(cam.kind, TileKind::Camera);
        assert!(cam.on);
        assert!(cam.enabled);
    }

    #[test]
    fn tiles_that_need_a_phone_are_disabled_without_one() {
        for t in tiles(&Model::default()) {
            let needs_phone = matches!(
                t.kind,
                TileKind::Camera | TileKind::Screen | TileKind::Audio | TileKind::SendFile
            );
            assert_eq!(t.enabled, !needs_phone, "{:?}", t.kind);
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
        assert_eq!(status_line(&m, 80), "Paused. Resume in the tray menu.");
    }

    #[test]
    fn a_stopped_core_disables_every_tile() {
        let m = Model {
            stopped: true,
            ..paired()
        };
        assert!(tiles(&m).iter().all(|t| !t.enabled));
        assert!(status_line(&m, 80).contains("stopped"));
    }

    #[test]
    fn a_running_session_can_still_be_stopped_while_paused() {
        let m = Model {
            paused: true,
            camera_on: true,
            screen_on: true,
            ..paired()
        };
        let t = tiles(&m);
        assert!(t[0].enabled && t[1].enabled);
    }

    #[test]
    fn status_line_names_the_phone() {
        assert!(status_line(&paired(), 60).contains("Pixel 8"));
        let mut m = paired();
        m.last = "Sent photo.jpg".to_owned();
        let line = status_line(&m, 60);
        assert!(line.contains("Pixel 8") && line.contains("Sent photo.jpg"));
    }

    #[test]
    fn long_text_is_clipped() {
        let m = Model {
            last: "x".repeat(200),
            ..Default::default()
        };
        let line = status_line(&m, 40);
        assert!(line.chars().count() <= 40);
        assert!(line.ends_with('…'));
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
