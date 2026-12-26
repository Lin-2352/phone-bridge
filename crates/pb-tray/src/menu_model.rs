//! What the tray's right-click menu lists: only what is urgent. Whatever is
//! running comes first so stopping it is one click, then the two senders, the
//! off switches (Pause and phone control), then Settings and Quit. Starting
//! the screen, camera or audio is on Home; other toggles are in Settings.
//! Pure: the caller reads the real state each time the menu opens.

use crate::{fluent::glyph, menu::Item, pages::home::Quick, settings::Settings};

pub const ID_PAUSE: usize = 26;
/// "Pause for an hour": pauses, and resumes by itself.
pub const ID_PAUSE_HOUR: usize = 27;
pub const ID_TOGGLE_ALLOW_CONTROL: usize = 28;
pub const ID_AUDIO_PHONE: usize = 30;
pub const ID_AUDIO_PC: usize = 31;
/// "Disconnect everything": close every session, stop every share, turn every "always allow" off, and pause.
pub const ID_DISCONNECT: usize = 32;
/// Bring back the file-transfer window the person hid while transfers run.
pub const ID_SHOW_TRANSFERS: usize = 33;

/// The line that says where copies go; opens Settings.
pub const ID_CLIPBOARD_STATE: usize = 35;
/// Opens Home, which says why the phone is not connected.
pub const ID_WHY: usize = 36;

/// Menu-only icons: no two rows of the menu share one.
const OPEN: char = '\u{E8A7}';
const INFO: char = '\u{E946}';
const PAUSE: char = '\u{E769}';
const MOUSE: char = '\u{E962}';
const DISCONNECT: char = '\u{E8CD}';
const WHY: char = '\u{E783}';

/// Opens Home, which says why and has the button that helps.
pub const NOT_CONNECTED: &str = "Why is the phone not connected?";

/// The ids the actions already had in the tray's command table.
pub struct Ids {
    pub open: usize,
    pub send_files: usize,
    pub send_clipboard: usize,
    /// "Pair a phone": the pairing window.
    pub pair: usize,
    /// "Open received files": the save folder.
    pub open_folder: usize,
    pub screen: usize,
    pub camera: usize,
    pub control_stop: usize,
    pub settings: usize,
    pub quit: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Camera {
    Idle,
    /// Asked, the phone has not answered.
    Pending,
    Running,
}

pub struct Inputs<'a> {
    pub settings: &'a Settings,
    pub has_peer: bool,
    /// The phone shown on Home is not connected.
    pub offline: bool,
    pub screen_open: bool,
    /// This PC is driving the phone.
    pub control_on: bool,
    pub camera: Camera,
    /// What each audio direction is doing (phone audio on this PC, PC audio
    /// on the phone).
    pub audio: [crate::audio_state::Phase; 2],
    /// File transfers still running whose window the person hid (0 when the window is up or nothing runs).
    pub hidden_transfers: usize,
    /// Where this PC's copies go.
    pub clipboard: &'a crate::clip_access::Reach,
}

use crate::strings::{NO_PEER, PAUSED};

/// The menu's line about Share clipboard; a click opens Settings, where it is changed.
pub fn clipboard_entry(r: &crate::clip_access::Reach) -> String {
    use crate::clip_access::Reach;
    let state = match r {
        Reach::Off => "off".to_owned(),
        Reach::Paused => "paused".to_owned(),
        Reach::On => "on".to_owned(),
        Reach::OnExcept(_) => {
            let words = crate::settings_rows::share_words(r).unwrap_or_default();
            words.replacen("On,", "on,", 1)
        }
    };
    format!("Clipboard: {state}")
}

/// The entry that ends what `q` started.
fn stop(q: Quick, id: usize) -> Item {
    // Every caller passes one of the five starts; the two sends have nothing to stop.
    let start = crate::starts::of(q).expect("a start");
    Item::new(start.icon, start.stop, id)
}

pub fn build(i: &Inputs, ids: &Ids) -> Vec<Item> {
    use crate::audio_state::{Dir, Phase};
    let s = i.settings;
    // Sending needs a phone and an unpaused Relay.
    let start_block = if s.paused {
        Some(PAUSED)
    } else if !i.has_peer {
        Some(NO_PEER)
    } else {
        None
    };
    let toggle = |g, label: &str, id, on: bool| Item::new(g, label, id).checked(on);
    let send = |g, label: &str, id| {
        let it = Item::new(g, label, id);
        match start_block {
            Some(r) => it.disabled(r),
            None => it,
        }
    };
    // What is running, so it can be stopped in one click even when paused.
    let mut items = Vec::new();
    if i.hidden_transfers > 0 {
        items.push(Item::new(
            glyph::TRANSFERS,
            &format!("Show file transfers ({} running)", i.hidden_transfers),
            ID_SHOW_TRANSFERS,
        ));
    }
    if i.screen_open {
        items.push(stop(Quick::Screen, ids.screen));
    }
    if i.control_on {
        items.push(stop(Quick::Control, ids.control_stop));
    }
    match i.camera {
        Camera::Pending => items.push(Item::new(
            Quick::Camera.glyph(),
            "Cancel phone camera request",
            ids.camera,
        )),
        Camera::Running => items.push(stop(Quick::Camera, ids.camera)),
        Camera::Idle => {}
    }
    for (d, q, id, asking) in [
        (
            Dir::PhoneToPc,
            Quick::PhoneAudio,
            ID_AUDIO_PHONE,
            "Cancel phone audio request",
        ),
        (
            Dir::PcToPhone,
            Quick::PcAudio,
            ID_AUDIO_PC,
            "Cancel PC audio request",
        ),
    ] {
        match i.audio[d.index()] {
            Phase::Asking => items.push(Item::new(q.glyph(), asking, id)),
            Phase::Running | Phase::Retrying => items.push(stop(q, id)),
            Phase::Idle => {}
        }
    }
    if !items.is_empty() {
        items.push(Item::separator());
    }
    if i.has_peer && i.offline && !s.paused {
        items.push(Item::new(WHY, NOT_CONNECTED, ID_WHY));
    }
    items.extend([
        Item::new(OPEN, "Open Relay", ids.open),
        send(glyph::SEND, "Send files\u{2026}", ids.send_files),
        send(glyph::CLIPBOARD, "Send clipboard now", ids.send_clipboard),
        Item::new(INFO, &clipboard_entry(i.clipboard), ID_CLIPBOARD_STATE),
        Item::new(glyph::FOLDER, "Open received files", ids.open_folder),
        Item::separator(),
        toggle(PAUSE, "Pause Relay", ID_PAUSE, s.paused),
    ]);
    if !s.paused {
        items.push(Item::new(glyph::CLOCK, "Pause for an hour", ID_PAUSE_HOUR));
    }
    items.extend([
        toggle(
            MOUSE,
            crate::strings::PHONE_CONTROL,
            ID_TOGGLE_ALLOW_CONTROL,
            s.allow_control,
        ),
        Item::new(DISCONNECT, "Disconnect everything", ID_DISCONNECT),
        Item::separator(),
        Item::new(glyph::ADD, "Pair a phone", ids.pair),
        Item::new(glyph::SETTINGS, "Settings", ids.settings),
        Item::new(glyph::POWER, "Quit Relay", ids.quit),
    ]);
    items
}

/// The labels of the menu's setting toggles other than Pause (the ones
/// Settings also shows); for the wording test.
#[cfg(test)]
pub fn toggle_labels() -> Vec<String> {
    let ids = Ids {
        open: 0,
        send_files: 0,
        send_clipboard: 0,
        pair: 0,
        open_folder: 0,
        screen: 0,
        camera: 0,
        control_stop: 0,
        settings: 0,
        quit: 0,
    };
    let settings = Settings::default();
    let inputs = Inputs {
        settings: &settings,
        has_peer: true,
        offline: false,
        screen_open: false,
        control_on: false,
        camera: Camera::Idle,
        audio: Default::default(),
        hidden_transfers: 0,
        clipboard: &crate::clip_access::Reach::On,
    };
    build(&inputs, &ids)
        .into_iter()
        .filter(|i| i.checked.is_some() && i.label != "Pause Relay")
        .map(|i| i.label)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio_state::Phase;

    const IDS: Ids = Ids {
        open: 24,
        send_files: 4,
        send_clipboard: 2,
        pair: 1,
        open_folder: 7,
        screen: 14,
        camera: 17,
        control_stop: 25,
        settings: 11,
        quit: 3,
    };

    fn inputs(s: &Settings) -> Inputs<'_> {
        Inputs {
            settings: s,
            has_peer: true,
            offline: false,
            screen_open: false,
            control_on: false,
            camera: Camera::Idle,
            audio: Default::default(),
            hidden_transfers: 0,
            clipboard: &crate::clip_access::Reach::On,
        }
    }

    #[test]
    fn a_hidden_running_transfer_has_a_show_entry_at_the_top() {
        let s = Settings::default();
        let mut i = inputs(&s);
        i.hidden_transfers = 2;
        let items = build(&i, &IDS);
        assert_eq!(items[0].label, "Show file transfers (2 running)");
        assert_eq!(items[0].id, ID_SHOW_TRANSFERS);
        i.hidden_transfers = 1;
        assert_eq!(build(&i, &IDS)[0].label, "Show file transfers (1 running)");
    }

    #[test]
    fn without_a_hidden_transfer_the_menu_has_no_transfers_entry() {
        let s = Settings::default();
        let items = build(&inputs(&s), &IDS);
        assert!(items.iter().all(|i| !i.label.contains("transfers")));
    }

    /// The paper plane says "send": nothing that receives or only shows wears it.
    #[test]
    fn only_sending_wears_the_send_icon() {
        let s = Settings::default();
        let mut i = inputs(&s);
        i.hidden_transfers = 2;
        let planes: Vec<String> = build(&i, &IDS)
            .into_iter()
            .filter(|i| i.glyph == glyph::SEND)
            .map(|i| i.label)
            .collect();
        assert_eq!(planes, ["Send files\u{2026}"]);
    }

    fn labels(items: &[Item]) -> Vec<&str> {
        items
            .iter()
            .filter(|i| i.id != 0 || i.heading)
            .map(|i| i.label.as_str())
            .collect()
    }

    fn find<'a>(items: &'a [Item], label: &str) -> &'a Item {
        items.iter().find(|i| i.label == label).expect(label)
    }

    const IDLE: [&str; 12] = [
        "Open Relay",
        "Send files\u{2026}",
        "Send clipboard now",
        "Clipboard: on",
        "Open received files",
        "Pause Relay",
        "Pause for an hour",
        "Let my phone control this PC",
        "Disconnect everything",
        "Pair a phone",
        "Settings",
        "Quit Relay",
    ];

    #[test]
    fn idle_lists_only_the_urgent_rows() {
        let s = Settings::default();
        assert_eq!(labels(&build(&inputs(&s), &IDS)), IDLE);
    }

    #[test]
    fn settings_only_items_are_not_in_the_menu() {
        let s = Settings::default();
        let items = build(&inputs(&s), &IDS);
        for l in labels(&items) {
            let l = l.to_lowercase();
            for banned in [
                "accept",
                "folder",
                "theme",
                "history",
                "remove",
                "unpair",
                "permission",
                "retention",
                "clipboard sync",
                "share clipboard",
                "notifications",
                "logs",
            ] {
                assert!(!l.contains(banned), "{l} must stay in Settings");
            }
        }
    }

    #[test]
    fn a_share_waiting_to_reconnect_can_be_stopped_from_the_menu() {
        let s = Settings::default();
        let mut i = inputs(&s);
        i.audio = [Phase::Retrying, Phase::Idle];
        let items = build(&i, &IDS);
        assert!(labels(&items).contains(&"Stop phone audio"));
    }

    #[test]
    fn whatever_is_running_comes_first_with_its_stop() {
        let s = Settings::default();
        let mut i = inputs(&s);
        i.screen_open = true;
        i.camera = Camera::Running;
        i.audio = [Phase::Running, Phase::Asking];
        let items = build(&i, &IDS);
        assert_eq!(
            labels(&items)[..4],
            [
                "Stop the screen",
                "Stop the camera",
                "Stop phone audio",
                "Cancel PC audio request",
            ]
        );
        assert_eq!(find(&items, "Stop phone audio").id, ID_AUDIO_PHONE);
        assert_eq!(find(&items, "Cancel PC audio request").id, ID_AUDIO_PC);
        assert_eq!(labels(&items)[4..], IDLE);
        assert!(items[4].label.is_empty(), "a separator ends the live rows");
    }

    /// A paused Relay offers Resume (the Pause toggle), not a second pause.
    #[test]
    fn a_paused_menu_has_no_timed_pause() {
        let on = Settings::default();
        assert!(build(&inputs(&on), &IDS)
            .iter()
            .any(|i| i.label == "Pause for an hour" && i.id == ID_PAUSE_HOUR));
        let paused = Settings {
            paused: true,
            ..Settings::default()
        };
        assert!(build(&inputs(&paused), &IDS)
            .iter()
            .all(|i| i.label != "Pause for an hour"));
    }

    #[test]
    fn toggle_checks_follow_the_settings() {
        for on in [false, true] {
            let s = Settings {
                paused: on,
                allow_control: on,
                ..Settings::default()
            };
            let items = build(&inputs(&s), &IDS);
            for t in ["Pause Relay", "Let my phone control this PC"] {
                assert_eq!(find(&items, t).checked, Some(on), "{t}");
            }
            assert_eq!(find(&items, "Open Relay").checked, None);
        }
    }

    #[test]
    fn every_menu_entry_has_its_own_icon_and_says_what_it_does() {
        for paused in [false, true] {
            let s = Settings {
                paused,
                allow_control: true,
                ..Settings::default()
            };
            let mut i = inputs(&s);
            i.screen_open = true;
            i.control_on = true;
            i.camera = Camera::Running;
            i.audio = [Phase::Running, Phase::Running];
            i.hidden_transfers = 1;
            let items = build(&i, &IDS);
            let mut seen = std::collections::HashMap::new();
            for it in items.iter().filter(|i| i.id != 0) {
                assert_ne!(it.glyph, ' ', "{} has no icon", it.label);
                if let Some(other) = seen.insert(it.glyph, it.label.clone()) {
                    panic!("{other} and {} wear one icon", it.label);
                }
            }
            for start in &crate::starts::STARTS {
                assert_eq!(find(&items, start.stop).glyph, start.icon);
            }
            assert_eq!(find(&items, "Stop control").id, IDS.control_stop);
        }
    }

    #[test]
    fn ids_are_unique() {
        let s = Settings::default();
        let mut i = inputs(&s);
        i.screen_open = true;
        i.camera = Camera::Running;
        i.audio = [Phase::Running, Phase::Running];
        let ids: Vec<usize> = build(&i, &IDS)
            .iter()
            .filter(|i| i.id != 0)
            .map(|i| i.id)
            .collect();
        let mut uniq = ids.clone();
        uniq.sort_unstable();
        uniq.dedup();
        assert_eq!(uniq.len(), ids.len());
    }

    #[test]
    fn without_a_phone_the_senders_are_disabled_with_a_reason() {
        let s = Settings::default();
        let mut i = inputs(&s);
        i.has_peer = false;
        let items = build(&i, &IDS);
        for l in ["Send files\u{2026}", "Send clipboard now"] {
            assert_eq!(
                find(&items, l).disabled.as_deref(),
                Some("Pair a phone first")
            );
        }
        assert_eq!(find(&items, "Open Relay").disabled, None);
        assert_eq!(find(&items, "Pause Relay").disabled, None);
    }

    #[test]
    fn paused_disables_sending_but_not_stopping() {
        let s = Settings {
            paused: true,
            ..Settings::default()
        };
        let mut i = inputs(&s);
        i.screen_open = true;
        i.camera = Camera::Running;
        let items = build(&i, &IDS);
        assert_eq!(find(&items, "Stop the screen").disabled, None);
        assert_eq!(find(&items, "Stop the camera").disabled, None);
        assert_eq!(
            find(&items, "Send files\u{2026}").disabled.as_deref(),
            Some("Relay is paused")
        );
        // Pause itself stays clickable: it is how to resume.
        assert_eq!(find(&items, "Pause Relay").disabled, None);
    }

    #[test]
    fn disabled_rows_and_separators_are_not_clickable() {
        let s = Settings::default();
        let mut i = inputs(&s);
        i.has_peer = false;
        let items = build(&i, &IDS);
        assert!(!find(&items, "Send files\u{2026}").clickable());
        assert!(find(&items, "Open Relay").clickable());
        assert!(!Item::separator().clickable());
    }
}

#[cfg(test)]
mod offline_tests {
    use super::*;

    /// basics: the tray menu, offline.
    #[test]
    fn the_menu_says_when_the_phone_is_not_connected() {
        let s = Settings::default();
        let reach = crate::clip_access::Reach::On;
        let mut i = Inputs {
            settings: &s,
            has_peer: true,
            offline: true,
            screen_open: false,
            control_on: false,
            camera: Camera::Idle,
            audio: Default::default(),
            hidden_transfers: 0,
            clipboard: &reach,
        };
        let ids = Ids {
            open: 1,
            send_files: 2,
            send_clipboard: 3,
            pair: 4,
            open_folder: 5,
            screen: 6,
            camera: 7,
            control_stop: 8,
            settings: 9,
            quit: 10,
        };
        let said = build(&i, &ids);
        assert!(said
            .iter()
            .any(|x| x.label == NOT_CONNECTED && x.id == ID_WHY));
        i.offline = false;
        assert!(!build(&i, &ids).iter().any(|x| x.label == NOT_CONNECTED));
    }
}
