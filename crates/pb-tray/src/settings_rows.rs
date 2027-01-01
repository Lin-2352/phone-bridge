//! What the Settings page shows, as plain data (tested on every
//! platform); `pages::settings` draws it.

use crate::{camera_status::Summary, settings::Settings, unlock::Guarded};

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Key {
    Share,
    ShareImages,
    Passwords,
    Keep,
    /// Put text shared from the phone on the clipboard at once.
    AutoCopyText,
    /// Show the text or link itself in toasts.
    ToastShowText,
    /// Announce received files with a toast that carries their count.
    AnnounceReceived,
    /// Relay's own toasts leave the notification centre by themselves.
    NoteExpire,
    /// Open a link from the phone in the browser at once (Hello to turn on).
    OpenLinks,
    /// Remove a phone here when it removed this PC.
    FollowRemoval,
    /// Ask the phone for its screen at full resolution instead of at most 1920 px.
    ScreenSharp,
    Auto,
    SendTo,
    Startup,
    /// Nothing connects while on; the tray menu's "Pause Relay".
    Pause,
    Control,
    Notify,
    NotifyLock,
    NotifyClear,
    NotifyOpen,
    NotifyOtp,
    NotifyQuietMirror,
    /// Record the Timeline; off deletes it.
    KeepHistory,
    /// Write the day-by-day structured logs.
    KeepLogs,
    /// Do not ask on this PC before playing its audio on the phone.
    AudioSkipConfirm,
    /// Ask for Windows Hello before sensitive actions (M7.2).
    UnlockGate,
    /// "Let my phone lock this PC".
    Lock,
    /// Which areas ask for Hello while the gate is on.
    GateFiles,
    GateAudio,
    GateControl,
    /// Hint cards on buttons.
    Hints,
    /// "Show message text".
    ShowText,
}

impl Key {
    /// Every setting a switch shows.
    pub const SWITCHES: [Key; 32] = [
        Key::Share,
        Key::ShareImages,
        Key::Passwords,
        Key::Keep,
        Key::AutoCopyText,
        Key::ToastShowText,
        Key::AnnounceReceived,
        Key::NoteExpire,
        Key::OpenLinks,
        Key::FollowRemoval,
        Key::ScreenSharp,
        Key::Auto,
        Key::SendTo,
        Key::Startup,
        Key::Pause,
        Key::Control,
        Key::Lock,
        Key::Notify,
        Key::NotifyLock,
        Key::NotifyClear,
        Key::NotifyOpen,
        Key::NotifyOtp,
        Key::NotifyQuietMirror,
        Key::KeepHistory,
        Key::KeepLogs,
        Key::AudioSkipConfirm,
        Key::UnlockGate,
        Key::GateFiles,
        Key::GateAudio,
        Key::GateControl,
        Key::Hints,
        Key::ShowText,
    ];

    /// Flips a switch that is one stored value and returns what it is now. None: the switch does more than that
    /// (asks, reaches every paired phone, changes Windows), so the tray has its own way for it.
    pub fn flip(self, s: &mut Settings) -> Option<bool> {
        let on = match self {
            Key::ShareImages => &mut s.share_images,
            Key::Keep => &mut s.keep_in_history,
            Key::AutoCopyText => &mut s.auto_copy_shared_text,
            Key::ToastShowText => &mut s.toast_show_text,
            Key::AnnounceReceived => &mut s.announce_received,
            Key::NoteExpire => &mut s.note_expire,
            Key::OpenLinks => &mut s.open_links_now,
            Key::FollowRemoval => &mut s.follow_removal,
            Key::ScreenSharp => &mut s.screen_sharp,
            Key::Notify => &mut s.notify_enabled,
            Key::NotifyLock => &mut s.notify_lock_screen,
            Key::NotifyClear => &mut s.notify_clear_on_phone,
            Key::NotifyOpen => &mut s.notify_open_on_phone,
            Key::NotifyOtp => &mut s.notify_otp_autocopy,
            Key::NotifyQuietMirror => &mut s.notify_quiet_mirroring,
            Key::KeepLogs => &mut s.keep_logs,
            Key::Hints => &mut s.hints,
            Key::ShowText => &mut s.show_text,
            Key::AudioSkipConfirm => &mut s.audio_skip_confirm_pc_to_phone,
            Key::UnlockGate => &mut s.unlock_gate,
            Key::GateFiles => &mut s.gate_files,
            Key::GateAudio => &mut s.gate_audio,
            Key::GateControl => &mut s.gate_control,
            Key::Lock => &mut s.allow_lock,
            Key::Share
            | Key::Passwords
            | Key::Auto
            | Key::SendTo
            | Key::Startup
            | Key::Pause
            | Key::Control
            | Key::KeepHistory => return None,
        };
        *on = !*on;
        Some(*on)
    }
}

/// `Include` of this id lets every paired phone in.
pub const EVERY_PHONE: &str = "";

/// What a click on the tray window's Clipboard tile does.
pub fn clipboard_tile_action(lit: bool, some: bool) -> Action {
    if some && !lit {
        Action::Include(EVERY_PHONE.into())
    } else {
        Action::Toggle(Key::Share)
    }
}

/// What Windows Hello must confirm before this change is made, and the words it asks with: every change that lets a
/// phone do more, or that makes Relay ask less.
pub fn asks_hello(s: &Settings, a: &Action) -> Option<(Guarded, &'static str)> {
    match a {
        Action::Toggle(Key::Share) if !s.universal_clipboard => {
            Some((Guarded::AlwaysAllow, "Share the clipboard with my phones"))
        }
        Action::Include(id) if id == EVERY_PHONE => {
            Some((Guarded::AlwaysAllow, "Share the clipboard with my phones"))
        }
        Action::Include(_) | Action::PhoneClipboard(_, true) => {
            Some((Guarded::AlwaysAllow, "Share the clipboard with this phone"))
        }
        Action::Toggle(Key::Control) if !s.allow_control => {
            Some((Guarded::AlwaysAllow, "Let my phone control this PC"))
        }
        Action::Toggle(Key::Lock) if !s.allow_lock => {
            Some((Guarded::AlwaysAllow, "Let my phone lock this PC"))
        }
        Action::Toggle(Key::OpenLinks) if !s.open_links_now => {
            Some((Guarded::AlwaysAllow, "Open links from my phone right away"))
        }
        Action::Toggle(Key::Auto) if !s.auto_accept => {
            Some((Guarded::AutoAccept, "Accept files automatically"))
        }
        Action::Toggle(Key::AudioSkipConfirm) if !s.audio_skip_confirm_pc_to_phone => {
            Some((Guarded::AlwaysAllow, "Play PC audio without asking"))
        }
        Action::Toggle(Key::ShowText) if !s.show_text => {
            Some((Guarded::ShowText, "Show message text"))
        }
        Action::Toggle(Key::UnlockGate) if s.unlock_gate => {
            Some((Guarded::GateOff, "Turn off the unlock gate"))
        }
        // Loosening one area is as sensitive as turning the gate off.
        Action::Toggle(Key::GateFiles) if s.gate_files => {
            Some((Guarded::GateOff, "Stop asking for Hello on files"))
        }
        Action::Toggle(Key::GateAudio) if s.gate_audio => {
            Some((Guarded::GateOff, "Stop asking for Hello on audio"))
        }
        Action::Toggle(Key::GateControl) if s.gate_control => {
            Some((Guarded::GateOff, "Stop asking for Hello on phone control"))
        }
        _ => None,
    }
}

/// Three-way choices, painted as segmented buttons.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum ChoiceKey {
    /// Full / hidden while locked / sender only.
    Content,
    /// Follow the phone / always alert / always quiet.
    Sound,
    /// How long Relay's own toasts stay.
    NoteTime,
    /// How long a message's text is kept.
    KeepText,
}

#[derive(Clone, Default, Debug, PartialEq)]
pub struct Model {
    /// 0 system, 1 light, 2 dark.
    pub theme: u8,
    /// 0 native glass, 1 Relay glass.
    pub look: u8,
    /// Another app holds Ctrl+Alt+P, or Ctrl+Alt+V.
    pub control_taken: bool,
    pub pull_taken: bool,
    /// The Relay look is on.
    pub relay: bool,
    pub share: bool,
    pub share_images: bool,
    pub passwords: bool,
    pub keep: bool,
    pub auto_copy_text: bool,
    pub toast_show_text: bool,
    pub announce_received: bool,
    pub note_expire: bool,
    pub note_expire_after: u8,
    pub open_links: bool,
    pub follow_removal: bool,
    pub screen_sharp: bool,
    pub auto: bool,
    pub save_dir: String,
    pub sendto: bool,
    pub startup: bool,
    pub paused: bool,
    pub control: bool,
    pub lock: bool,
    pub keep_history: bool,
    pub keep_logs: bool,
    pub hints: bool,
    pub audio_skip_confirm: bool,
    /// The unlock gate switch, whether Windows Hello can run now, and the line under the switch.
    pub unlock_gate: bool,
    pub gate_files: bool,
    pub gate_audio: bool,
    pub gate_control: bool,
    pub unlock_available: bool,
    pub unlock_reason: &'static str,
    /// Where the logs go, and how big they are now (bytes).
    pub log_dir: String,
    pub log_bytes: u64,
    /// The log writer could not open: Keep logs may read On but nothing is recorded.
    pub logs_failed: bool,
    /// What [`share_words`] says now.
    pub share_line: Option<String>,
    /// By the same index as `devices`.
    pub phones: Vec<PhoneShare>,
    /// (name, fingerprint, answers as a different device now)
    pub devices: Vec<(String, String, bool)>,
    pub my_fingerprint: String,
    pub notify: bool,
    pub notify_lock: bool,
    pub notify_clear: bool,
    pub notify_open: bool,
    pub notify_otp: bool,
    pub notify_quiet_mirror: bool,
    pub content: u8,
    pub sound: u8,
    /// Phone apps seen so far: (name, shown). Off = muted.
    pub apps: Vec<(String, bool)>,
    /// What the camera is doing now (`None` before the first reading).
    pub camera: Option<Summary>,
    /// The Updates row's second line, and whether its button now opens the release page.
    pub update_note: String,
    pub update_open: bool,
    pub show_text: bool,
    /// "Keep message text for", as saved.
    pub keep_text: u8,
    /// This PC has no lock, so message text is never saved.
    pub no_lock: bool,
}

impl Model {
    /// The Log folder row's second line: the folder, or why nothing is recorded.
    pub fn log_folder_text(&self) -> String {
        if self.logs_failed {
            "Can't write logs, so nothing is recorded".to_owned()
        } else {
            self.log_dir.clone()
        }
    }

    /// What the settings file says; the rest (Windows' own state, phones, the camera) is the caller's.
    pub fn of(s: &Settings) -> Self {
        Self {
            theme: s.theme,
            look: s.look,
            paused: s.paused,
            unlock_gate: s.unlock_gate,
            gate_files: s.gate_files,
            gate_audio: s.gate_audio,
            gate_control: s.gate_control,
            share: s.universal_clipboard,
            share_images: s.share_images,
            passwords: !s.skip_private,
            keep: s.keep_in_history,
            auto_copy_text: s.auto_copy_shared_text,
            toast_show_text: s.toast_show_text,
            announce_received: s.announce_received,
            note_expire: s.note_expire,
            note_expire_after: s.note_expire_after,
            open_links: s.open_links_now,
            follow_removal: s.follow_removal,
            screen_sharp: s.screen_sharp,
            auto: s.auto_accept,
            save_dir: s.save_dir.display().to_string(),
            control: s.allow_control,
            lock: s.allow_lock,
            keep_history: s.keep_history,
            keep_logs: s.keep_logs,
            hints: s.hints,
            show_text: s.show_text,
            keep_text: s.keep_text,
            audio_skip_confirm: s.audio_skip_confirm_pc_to_phone,
            notify: s.notify_enabled,
            notify_lock: s.notify_lock_screen,
            notify_clear: s.notify_clear_on_phone,
            notify_open: s.notify_open_on_phone,
            notify_otp: s.notify_otp_autocopy,
            notify_quiet_mirror: s.notify_quiet_mirroring,
            content: s.notify_content,
            sound: s.notify_sound,
            apps: s
                .notify_apps
                .iter()
                .map(|(_, name, muted)| (name.clone(), !muted))
                .collect(),
            ..Self::default()
        }
    }

    pub fn get(&self, k: Key) -> bool {
        match k {
            Key::Share => self.share,
            Key::ShareImages => self.share_images,
            Key::Passwords => self.passwords,
            Key::Keep => self.keep,
            Key::AutoCopyText => self.auto_copy_text,
            Key::ToastShowText => self.toast_show_text,
            Key::AnnounceReceived => self.announce_received,
            Key::NoteExpire => self.note_expire,
            Key::OpenLinks => self.open_links,
            Key::FollowRemoval => self.follow_removal,
            Key::ScreenSharp => self.screen_sharp,
            Key::Auto => self.auto,
            Key::SendTo => self.sendto,
            Key::Startup => self.startup,
            Key::Pause => self.paused,
            Key::Control => self.control,
            Key::Lock => self.lock,
            Key::Notify => self.notify,
            Key::NotifyLock => self.notify_lock,
            Key::NotifyClear => self.notify_clear,
            Key::NotifyOpen => self.notify_open,
            Key::NotifyOtp => self.notify_otp,
            Key::NotifyQuietMirror => self.notify_quiet_mirror,
            Key::KeepHistory => self.keep_history,
            Key::KeepLogs => self.keep_logs,
            Key::Hints => self.hints,
            Key::ShowText => self.show_text,
            Key::AudioSkipConfirm => self.audio_skip_confirm,
            Key::UnlockGate => self.unlock_gate,
            Key::GateFiles => self.gate_files,
            Key::GateAudio => self.gate_audio,
            Key::GateControl => self.gate_control,
        }
    }

    /// The phone the Include button lets in: the only one left out while sharing runs.
    pub fn include_target(&self) -> Option<&str> {
        let mut out = self.phones.iter().filter(|p| !p.on);
        let one = out.next().filter(|_| out.next().is_none())?;
        (self.share && !self.paused).then_some(one.id.as_str())
    }

    pub fn choice(&self, k: ChoiceKey) -> u8 {
        match k {
            ChoiceKey::Content => self.content,
            ChoiceKey::Sound => self.sound,
            ChoiceKey::NoteTime => self.note_expire_after,
            // No lock: it stays in memory, whatever was chosen.
            ChoiceKey::KeepText if self.no_lock => 0,
            ChoiceKey::KeepText => self.keep_text,
        }
    }

    /// Whether a choice row can be changed: each follows the switch it belongs to.
    pub fn choice_on(&self, k: ChoiceKey) -> bool {
        match k {
            ChoiceKey::Content | ChoiceKey::Sound => self.notify,
            ChoiceKey::NoteTime => self.note_expire,
            ChoiceKey::KeepText => !self.no_lock,
        }
    }
}

/// What the Camera page asks for; each is what the camera window and the
/// tray entry already do.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum CameraAct {
    /// Start, Cancel or Stop, whichever the status card offers.
    Toggle,
    Repair,
    OpenWindow,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Action {
    Camera(CameraAct),
    Theme(u8),
    /// 0 native glass, 1 Relay glass.
    Look(u8),
    Toggle(Key),
    ChangeFolder,
    OpenFolder,
    Include(String),
    PhoneClipboard(String, bool),
    Choice(ChoiceKey, u8),
    /// Flip the phone app at this index between shown and muted.
    Mute(usize),
    /// Delete the Timeline (the tray asks first).
    ClearHistory,
    /// Show the log folder in Explorer.
    OpenLogs,
    /// Delete every log (the tray asks first).
    ClearLogs,
    /// Ask GitHub for the release list, or open the release page once one was found.
    CheckUpdates,
    /// One of the About rows' buttons.
    About(crate::about::Item),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Row {
    Header(&'static str),
    Theme,
    /// Native glass or Relay glass.
    Look,
    Toggle(Key, &'static str, &'static str),
    /// Words with no control: a title and a line under it.
    Note(&'static str, &'static str),
    Choice(ChoiceKey, &'static str, &'static [&'static str]),
    /// A phone app, by index into `Model::apps`.
    App(usize),
    Folder,
    About,
    /// The camera status card with its buttons.
    CameraStatus,
    /// Opens the camera window (preview and the full checklist).
    CameraWindow,
    /// Deletes the Timeline.
    ClearHistory,
    /// The log folder, with an Open button.
    LogFolder,
    /// Deletes every log, showing their size.
    ClearLogs,
    /// Check for a newer release (a button; asks GitHub only when pressed).
    Updates,
    /// What's new, help, a problem report, the details for one, and the licences.
    Extra(crate::about::Item),
}

pub fn rows(m: &Model) -> Vec<Row> {
    let mut v = vec![
        Row::Header("Appearance"),
        Row::Theme,
        Row::Look,
        Row::Toggle(
            Key::Hints,
            "Show hints",
            "A name and a short explanation when you point at a button",
        ),
        Row::Header("Clipboard"),
        Row::Toggle(
            Key::Share,
            crate::strings::SHARE_CLIPBOARD,
            if m.pull_taken {
                "Ctrl+Alt+V is used by another app"
            } else {
                "Copy on one device, paste on the other"
            },
        ),
        Row::Toggle(
            Key::ShareImages,
            "Share images",
            "Copied pictures and screenshots; never saved as files",
        ),
        Row::Toggle(
            Key::Passwords,
            "Passwords and codes",
            "Also share text a password manager marks private",
        ),
        Row::Toggle(
            Key::Keep,
            "Keep received text in clipboard history",
            "Show it in Win+V history (never for passwords)",
        ),
        Row::Toggle(
            Key::AutoCopyText,
            "Copy shared text automatically",
            "Text you share from the phone goes straight to the clipboard",
        ),
        Row::Toggle(
            Key::OpenLinks,
            "Open links from the phone right away",
            "Only web links, only while you are at an unlocked PC; asks for Windows Hello to turn on",
        ),
        Row::Toggle(
            Key::ToastShowText,
            "Show shared text in notifications",
            "Windows keeps notifications on disk; off shows only who sent it",
        ),
        Row::Toggle(
            Key::ShowText,
            "Show message text",
            "Off shows the length, with an eye to read it",
        ),
        Row::Choice(
            ChoiceKey::KeepText,
            "Keep message text for",
            &["Until closed", "7 days", "30 days", "Forever"],
        ),
        Row::Header("Phone notifications"),
        Row::Toggle(
            Key::Notify,
            "Show phone notifications",
            "Notifications from your phone appear here",
        ),
        Row::Choice(
            ChoiceKey::Content,
            "Content",
            &["Full", "Hide when locked", "Sender only"],
        ),
        Row::Toggle(
            Key::NotifyLock,
            "Show on the lock screen",
            "Otherwise they go straight to the notification centre",
        ),
        Row::Choice(
            ChoiceKey::Sound,
            "Sound and pop-ups",
            &["Follow phone", "Always alert", "Always quiet"],
        ),
        Row::Toggle(
            Key::NotifyClear,
            "Clearing here clears on the phone",
            "A notification you clear here is cleared on the phone too",
        ),
        Row::Toggle(
            Key::NotifyOpen,
            "Clicking opens it on the phone",
            "Also shows the phone screen when available",
        ),
        Row::Toggle(
            Key::NotifyOtp,
            "Copy one-time codes automatically",
            "Cleared after 60 s if unchanged; never while locked",
        ),
        Row::Toggle(
            Key::NotifyQuietMirror,
            "Quiet while the phone screen is open",
            "Toasts still go to the notification centre",
        ),
        Row::Header("Relay\u{2019}s notifications"),
        Row::Toggle(
            Key::NoteExpire,
            "Remove Relay\u{2019}s notifications automatically",
            "They leave the notification centre by themselves",
        ),
        Row::Choice(
            ChoiceKey::NoteTime,
            "Remove them after",
            &["30 seconds", "2 minutes", "10 minutes"],
        ),
    ];
    v.extend([
        Row::Header("Phone screen"),
        Row::Toggle(
            Key::ScreenSharp,
            "Sharp phone screen",
            "Full resolution; uses more Wi-Fi and the phone's battery",
        ),
    ]);
    if m.control_taken {
        v.push(Row::Note(
            "Control shortcut",
            "Ctrl+Alt+P is used by another app",
        ));
    }
    v.extend([Row::Header("Camera"), Row::CameraStatus, Row::CameraWindow]);
    if !m.apps.is_empty() {
        v.push(Row::Header("Apps"));
        v.extend((0..m.apps.len()).map(Row::App));
    }
    v.extend([
        Row::Header("Files"),
        Row::Toggle(
            Key::Auto,
            "Accept files automatically",
            "From your paired devices only",
        ),
        Row::Toggle(
            Key::AnnounceReceived,
            "Announce received files",
            "A notification with how many files arrived; off shows nothing",
        ),
        Row::Folder,
        Row::Toggle(
            Key::SendTo,
            "Show in Explorer \u{201c}Send to\u{201d}",
            "Right-click files, Send to, Relay",
        ),
        Row::Header("General"),
        Row::Toggle(
            Key::Startup,
            "Start with Windows",
            "Relay waits quietly in the tray",
        ),
        Row::Toggle(
            Key::Control,
            "Let my phone control this PC",
            "Use the phone as a touchpad and keyboard",
        ),
        Row::Toggle(
            Key::Lock,
            "Let my phone lock this PC",
            "Lock PC on the phone locks this PC\u{2019}s screen",
        ),
        Row::Toggle(
            Key::UnlockGate,
            "Ask for Windows Hello before sensitive actions",
            m.unlock_reason,
        ),
        Row::Toggle(
            Key::GateFiles,
            "Hello before saving files",
            "Windows Hello asks before files from a phone are saved",
        ),
        Row::Toggle(
            Key::GateAudio,
            "Hello before sharing sound",
            "Windows Hello asks before this PC's sound goes to a phone",
        ),
        Row::Toggle(
            Key::GateControl,
            "Hello before a phone controls this PC",
            "Windows Hello asks before a phone may move the pointer and type here",
        ),
        Row::Header("Audio"),
        Row::Toggle(
            Key::AudioSkipConfirm,
            "Play PC audio without asking",
            "Skips this PC's question; the phone still asks before sharing its own audio",
        ),
        Row::Header("History"),
        Row::Toggle(
            Key::KeepHistory,
            "Keep history",
            "Remember what moved in History; off deletes it",
        ),
        Row::ClearHistory,
        Row::Header("Logs"),
        Row::Toggle(
            Key::KeepLogs,
            "Keep logs",
            "Day-by-day records of what Relay did; never your content",
        ),
        Row::LogFolder,
        Row::ClearLogs,
    ]);
    v.push(Row::Toggle(
        Key::Pause,
        "Pause Relay",
        "Nothing connects until you turn this off. Your phone stays paired",
    ));
    v.push(Row::Toggle(
        Key::FollowRemoval,
        "When a phone removes this PC",
        "Remove the phone here too",
    ));
    v.push(Row::Header("About"));
    v.push(Row::About);
    v.push(Row::Updates);
    v.extend(crate::about::ITEMS.map(Row::Extra));
    if m.no_lock {
        // Under the choice it explains.
        if let Some(i) = v
            .iter()
            .position(|r| matches!(r, Row::Choice(ChoiceKey::KeepText, ..)))
        {
            v.insert(
                i + 1,
                Row::Note(
                    "Message text stays in memory",
                    "Without Windows Hello it is never saved",
                ),
            );
        }
    }
    v
}

/// The line under Share clipboard when the switch alone doesn't say what happens; none keeps the row's own.
pub fn share_words(r: &crate::clip_access::Reach) -> Option<String> {
    use crate::clip_access::Reach;
    Some(match r {
        Reach::Off | Reach::On => return None,
        Reach::Paused => "Paused: nothing is shared until you resume".to_owned(),
        Reach::OnExcept(out) => match out.as_slice() {
            [one] => format!("On, but not for {one}"),
            _ => format!("On, but not for {} phones", out.len()),
        },
    })
}

/// Sets one phone's own clipboard permission; the others keep theirs. True when something changed.
pub fn share_with(d: &mut crate::devices::DeviceStore, id: &str, on: bool) -> bool {
    let new = d.mark_new(id);
    let mut p = d.perms(id);
    p.clipboard = on;
    d.set_perms(id, &p) | new
}

/// One paired phone's own clipboard permission.
#[derive(Clone, Default, Debug, PartialEq, Eq)]
pub struct PhoneShare {
    pub id: String,
    pub on: bool,
}

/// The logs' size, in the one size format ("12 MB", "820 KB").
pub fn log_size_text(bytes: u64) -> String {
    crate::transfers::fmt_bytes(bytes)
}

/// The small line under a paired device: its fingerprint, or why it is no
/// longer reachable when it answers with a new identity.
pub fn device_note(fingerprint: &str, changed: bool) -> String {
    if changed {
        // One line even in the narrowest window (about 57 characters fit).
        "This phone was reset. Remove it and pair again.".into()
    } else {
        format!("Fingerprint {fingerprint}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::clip_access::Reach;

    fn phone(id: &str, on: bool) -> PhoneShare {
        PhoneShare { id: id.into(), on }
    }

    fn except(names: &[&str]) -> Reach {
        Reach::OnExcept(names.iter().map(|n| (*n).to_owned()).collect())
    }

    #[test]
    fn the_row_names_who_is_left_out() {
        assert_eq!(share_words(&Reach::Off), None);
        assert_eq!(share_words(&Reach::On), None);
        assert_eq!(
            share_words(&except(&["Galaxy"])).as_deref(),
            Some("On, but not for Galaxy")
        );
        assert_eq!(
            share_words(&except(&["Galaxy", "Pixel 8"])).as_deref(),
            Some("On, but not for 2 phones")
        );
        assert_eq!(
            share_words(&Reach::Paused).as_deref(),
            Some("Paused: nothing is shared until you resume")
        );
        let mut m = Model {
            share: true,
            share_line: share_words(&except(&["Galaxy"])),
            phones: vec![phone("a", true), phone("b", false)],
            ..Default::default()
        };
        assert_eq!(m.include_target(), Some("b"));
        m.phones[0].on = false;
        assert_eq!(m.include_target(), None, "several: no one button for them");
        m.phones[0].on = true;
        m.paused = true;
        assert_eq!(m.include_target(), None);
        m.paused = false;
        m.share = false;
        assert_eq!(m.include_target(), None);
    }

    #[test]
    fn one_phones_switch_leaves_the_others_alone() {
        // The store takes only real device ids.
        let (a, b) = (&"a".repeat(64), &"b".repeat(64));
        let mut d = crate::devices::DeviceStore::default();
        share_with(&mut d, a, false);
        share_with(&mut d, b, false);
        assert!(share_with(&mut d, a, true));
        assert!(d.perms(a).clipboard);
        assert!(!d.perms(b).clipboard);
        share_with(&mut d, b, true);
        share_with(&mut d, a, false);
        assert!(!d.perms(a).clipboard);
        assert!(d.perms(b).clipboard);
    }

    #[test]
    fn a_click_on_the_no_phone_tile_lets_the_phones_in_behind_hello() {
        let on = Settings {
            universal_clipboard: true,
            unlock_gate: true,
            ..Default::default()
        };
        // Unlit with a phone left out is "No phone": the switch stays on and the phones are let in.
        let click = clipboard_tile_action(false, true);
        assert_eq!(click, Action::Include(EVERY_PHONE.into()));
        assert_eq!(
            asks_hello(&on, &click).map(|a| a.0),
            Some(Guarded::AlwaysAllow)
        );
        // Every other tile state is the global switch, as before.
        for (lit, some) in [(true, false), (true, true), (false, false)] {
            assert_eq!(clipboard_tile_action(lit, some), Action::Toggle(Key::Share));
        }
    }

    #[test]
    fn turning_clipboard_sharing_on_asks_hello_and_off_does_not() {
        let off = Settings {
            universal_clipboard: false,
            ..Settings::default()
        };
        let on = Settings {
            universal_clipboard: true,
            ..Settings::default()
        };
        let area = |s: &Settings, a: Action| asks_hello(s, &a).map(|x| x.0);
        for s in [&off, &on] {
            for a in [
                Action::Include("a".into()),
                Action::PhoneClipboard("a".into(), true),
            ] {
                assert_eq!(area(s, a), Some(Guarded::AlwaysAllow));
            }
            assert_eq!(area(s, Action::PhoneClipboard("a".into(), false)), None);
        }
        assert_eq!(
            area(&off, Action::Toggle(Key::Share)),
            Some(Guarded::AlwaysAllow)
        );
        assert_eq!(area(&on, Action::Toggle(Key::Share)), None);
    }

    // The tray window and its menu exist on Windows only.
    #[cfg(windows)]
    #[test]
    fn settings_tray_and_menu_agree() {
        let cases = [
            (Reach::Off, None, false, "Clipboard: off"),
            (
                Reach::Paused,
                Some("Paused: nothing is shared until you resume"),
                false,
                "Clipboard: paused",
            ),
            (Reach::On, None, true, "Clipboard: on"),
            (
                except(&["Galaxy"]),
                Some("On, but not for Galaxy"),
                true,
                "Clipboard: on, but not for Galaxy",
            ),
        ];
        for (reach, line, lit, entry) in cases {
            assert_eq!(share_words(&reach).as_deref(), line, "{reach:?}");
            let words = match &reach {
                Reach::OnExcept(_) => "Some phones",
                _ => "Clipboard",
            };
            let tiles = crate::flyout_tiles::tiles(&crate::flyout::Model {
                clipboard_some: crate::flyout_tiles::clipboard_some(&reach),
                clipboard_on: crate::flyout_tiles::clipboard_lit(&reach, 2),
                paused: reach == Reach::Paused,
                ..Default::default()
            });
            let tile = tiles
                .iter()
                .find(|t| t.kind == crate::flyout_tiles::TileKind::Clipboard)
                .unwrap();
            assert_eq!(tile.on, lit, "{reach:?}");
            assert_eq!(tile.label, words, "{reach:?}");
            assert_eq!(crate::menu_model::clipboard_entry(&reach), entry);
        }
    }

    fn switches() -> Vec<Key> {
        let all = rows(&Model::default());
        all.iter()
            .filter_map(|r| match r {
                Row::Toggle(k, ..) => Some(*k),
                _ => None,
            })
            .collect()
    }

    /// A switch wired to another switch's setting would show one thing and do another.
    #[test]
    fn a_switch_changes_what_it_shows_and_nothing_else() {
        let mut flipped = 0;
        for k in switches() {
            let mut s = Settings::default();
            let before = Model::of(&s);
            let Some(now) = k.flip(&mut s) else { continue };
            flipped += 1;
            let after = Model::of(&s);
            assert_eq!(now, after.get(k), "{k:?}");
            for other in switches() {
                assert_eq!(
                    before.get(other) != after.get(other),
                    other == k,
                    "{k:?} moved {other:?}"
                );
            }
        }
        assert_eq!(flipped, 24);
    }

    /// Each of these lets a phone do more, or makes Relay ask less. The way back never asks.
    #[test]
    fn hello_is_asked_for_what_loosens_and_never_for_what_tightens() {
        let tight = Settings {
            universal_clipboard: false,
            allow_control: false,
            allow_lock: false,
            open_links_now: false,
            auto_accept: false,
            audio_skip_confirm_pc_to_phone: false,
            unlock_gate: true,
            gate_files: true,
            gate_audio: true,
            gate_control: true,
            ..Settings::default()
        };
        let loose = Settings {
            universal_clipboard: true,
            allow_control: true,
            allow_lock: true,
            open_links_now: true,
            auto_accept: true,
            audio_skip_confirm_pc_to_phone: true,
            unlock_gate: false,
            gate_files: false,
            gate_audio: false,
            gate_control: false,
            show_text: true,
            ..Settings::default()
        };
        let asking = |s: &Settings| {
            let mut v: Vec<(Key, Guarded)> = switches()
                .into_iter()
                .filter_map(|k| Some((k, asks_hello(s, &Action::Toggle(k))?.0)))
                .collect();
            v.sort_by_key(|(k, _)| format!("{k:?}"));
            v
        };
        assert_eq!(
            asking(&tight),
            [
                (Key::AudioSkipConfirm, Guarded::AlwaysAllow),
                (Key::Auto, Guarded::AutoAccept),
                (Key::Control, Guarded::AlwaysAllow),
                (Key::GateAudio, Guarded::GateOff),
                (Key::GateControl, Guarded::GateOff),
                (Key::GateFiles, Guarded::GateOff),
                (Key::Lock, Guarded::AlwaysAllow),
                (Key::OpenLinks, Guarded::AlwaysAllow),
                (Key::Share, Guarded::AlwaysAllow),
                (Key::ShowText, Guarded::ShowText),
                (Key::UnlockGate, Guarded::GateOff),
            ]
        );
        assert_eq!(asking(&loose), []);
    }

    #[test]
    fn a_device_that_was_reinstalled_says_so_instead_of_showing_a_fingerprint() {
        assert_eq!(device_note("18CF-F6D8", false), "Fingerprint 18CF-F6D8");
        let n = device_note("18CF-F6D8", true);
        assert_eq!(n, "This phone was reset. Remove it and pair again.");
        // Fits one line in the narrowest window (about 57 characters).
        assert!(n.chars().count() <= 55, "{} chars", n.chars().count());
        assert!(n.contains("reset"));
        assert!(!n.contains("18CF"));
    }

    #[test]
    fn the_words_say_what_each_switch_does() {
        let all = rows(&Model {
            devices: vec![("Pixel 8".into(), "18CF".into(), false)],
            ..Default::default()
        });
        let said = |key| {
            all.iter()
                .find_map(|r| match r {
                    Row::Toggle(k, t, l) if *k == key => Some((*t, *l)),
                    _ => None,
                })
                .expect("a row")
        };
        assert_eq!(
            said(Key::GateAudio),
            (
                "Hello before sharing sound",
                "Windows Hello asks before this PC's sound goes to a phone"
            )
        );
        assert_eq!(
            said(Key::GateControl),
            (
                "Hello before a phone controls this PC",
                "Windows Hello asks before a phone may move the pointer and type here"
            )
        );
        assert_eq!(
            said(Key::GateFiles),
            (
                "Hello before saving files",
                "Windows Hello asks before files from a phone are saved"
            )
        );
        assert_eq!(
            said(Key::NotifyClear),
            (
                "Clearing here clears on the phone",
                "A notification you clear here is cleared on the phone too"
            )
        );
        assert_eq!(
            said(Key::NoteExpire),
            (
                "Remove Relay\u{2019}s notifications automatically",
                "They leave the notification centre by themselves"
            )
        );
        assert_eq!(
            said(Key::FollowRemoval),
            ("When a phone removes this PC", "Remove the phone here too")
        );
        assert_eq!(
            device_note("18CF", true),
            "This phone was reset. Remove it and pair again."
        );
    }

    fn title(r: &Row) -> String {
        match r {
            Row::Header(t) => format!("# {t}"),
            Row::Toggle(_, t, _) => (*t).to_owned(),
            Row::Choice(_, t, _) => (*t).to_owned(),
            Row::App(i) => format!("app {i}"),
            _ => "?".into(),
        }
    }

    /// `screen_sharp` (full resolution instead of 1920 px) was saved and sent to the phone, but no row could change
    /// it (Part 12, 2.4).
    #[test]
    fn the_phone_screen_section_has_the_sharp_switch() {
        let m = Model {
            screen_sharp: true,
            ..Model::default()
        };
        let r = rows(&m);
        let at = r
            .iter()
            .position(|x| matches!(x, Row::Toggle(Key::ScreenSharp, _, _)))
            .expect("a Sharp row");
        assert_eq!(r[at - 1], Row::Header("Phone screen"));
        assert!(m.get(Key::ScreenSharp));
        assert!(!Model::default().get(Key::ScreenSharp));
        assert_eq!(
            crate::settings_groups::page_title_of(&r[at]),
            "Camera",
            "beside the other phone video setting"
        );
    }

    #[test]
    fn rows_include_notification_section_in_order() {
        let m = Model {
            apps: vec![("WhatsApp".into(), true)],
            ..Default::default()
        };
        let all: Vec<String> = rows(&m).iter().map(title).collect();
        let from = all
            .iter()
            .position(|t| t == "# Phone notifications")
            .unwrap();
        let to = all.iter().position(|t| t == "# Files").unwrap();
        assert_eq!(
            all[from + 1..to],
            [
                "Show phone notifications",
                "Content",
                "Show on the lock screen",
                "Sound and pop-ups",
                "Clearing here clears on the phone",
                "Clicking opens it on the phone",
                "Copy one-time codes automatically",
                "Quiet while the phone screen is open",
                "# Relay\u{2019}s notifications",
                "Remove Relay\u{2019}s notifications automatically",
                "Remove them after",
                "# Phone screen",
                "Sharp phone screen",
                "# Camera",
                "?",
                "?",
                "# Apps",
                "app 0",
            ]
        );
    }

    #[test]
    fn the_image_switch_sits_under_share_clipboard_and_mirrors_its_setting() {
        let m = Model {
            share_images: true,
            ..Default::default()
        };
        assert!(m.get(Key::ShareImages));
        assert!(!Model::default().get(Key::ShareImages));
        let t: Vec<String> = rows(&Model::default()).iter().map(title).collect();
        let at = t.iter().position(|x| x == "Share clipboard").unwrap();
        assert_eq!(t[at + 1], "Share images");
    }

    #[test]
    fn a_taken_shortcut_is_named() {
        let said = |m: &Model| {
            rows(m)
                .iter()
                .filter_map(|r| match r {
                    Row::Toggle(_, _, about) | Row::Note(_, about) => Some(*about),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join("\n")
        };
        let free = said(&Model::default());
        assert!(!free.contains("used by another app"), "{free}");
        let taken = said(&Model {
            control_taken: true,
            pull_taken: true,
            ..Model::default()
        });
        assert!(
            taken.contains("Ctrl+Alt+P is used by another app"),
            "{taken}"
        );
        assert!(
            taken.contains("Ctrl+Alt+V is used by another app"),
            "{taken}"
        );
        // Ctrl+Alt+P drives the phone from this PC; "Let my phone control this PC" is the other way round.
        let control_row = rows(&Model {
            control_taken: true,
            ..Model::default()
        })
        .into_iter()
        .find_map(|r| match r {
            Row::Toggle(Key::Control, _, about) => Some(about),
            _ => None,
        });
        assert_eq!(
            control_row,
            Some("Use the phone as a touchpad and keyboard")
        );
    }
}

#[cfg(test)]
mod log_rows_tests {
    use super::*;

    #[test]
    fn log_rows_sit_after_history_on_the_general_page() {
        let r = rows(&Model::default());
        let at = |f: &dyn Fn(&Row) -> bool| r.iter().position(f).unwrap();
        let clear = at(&|x| *x == Row::ClearHistory);
        let keep = at(&|x| matches!(x, Row::Toggle(Key::KeepLogs, ..)));
        let bad = Model {
            logs_failed: true,
            log_dir: "D:/logs".into(),
            ..Default::default()
        };
        assert!(bad.log_folder_text().contains("nothing is recorded"));
        let ok = Model {
            log_dir: "D:/logs".into(),
            ..Default::default()
        };
        assert_eq!(ok.log_folder_text(), "D:/logs");
        let folder = at(&|x| *x == Row::LogFolder);
        let wipe = at(&|x| *x == Row::ClearLogs);
        assert!(clear < keep && keep < folder && folder < wipe);
        assert_eq!(r[keep - 1], Row::Header("Logs"));
        let m = Model {
            keep_logs: true,
            ..Default::default()
        };
        assert!(m.get(Key::KeepLogs));
        assert!(!Model::default().get(Key::KeepLogs));
    }

    #[test]
    fn log_size_reads_in_megabytes() {
        assert_eq!(log_size_text(0), "0 B");
        assert_eq!(log_size_text(1_572_864), "1.6 MB");
        assert_eq!(log_size_text(200), "200 B");
    }
}
