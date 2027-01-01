//! User settings, persisted as `key=value` lines in `<data dir>/settings.txt`.
//! Unknown or malformed lines are ignored so old/new versions coexist.

use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    /// Share what is copied on either device automatically. Off by default:
    /// clipboard content is sensitive, so syncing is the user's choice.
    pub universal_clipboard: bool,
    /// Never sync content a password manager marked private. On by default;
    /// when off it is sent flagged sensitive (kept out of history on arrival).
    pub skip_private: bool,
    /// Keep received clipboard items in Win+V history / cloud clipboard.
    pub keep_in_history: bool,
    /// Put text shared from the phone's share sheet on the clipboard at
    /// once. Off by default: any app on the phone can share, so the user
    /// copies it from the toast instead.
    pub auto_copy_shared_text: bool,
    /// Toasts about text and links from the phone show their content (off: only who sent it).
    pub toast_show_text: bool,
    /// Announce received files with a toast, grouped with their count (ruling R10.3). Off: Home's activity line only.
    pub announce_received: bool,
    /// Remove a phone here when the person removed this PC on it.
    pub follow_removal: bool,
    /// Relay's own toasts leave the notification centre by themselves (off: they stay until dismissed).
    pub note_expire: bool,
    /// After how long, as an index into [`crate::toast_xml::OWN_TOAST_SECS`].
    pub note_expire_after: u8,
    /// Open a web link a phone sends in the browser at once, while someone is at an unlocked PC. Off by
    /// default: the toast is the question. Turning it on asks for Windows Hello.
    pub open_links_now: bool,
    /// Also share copied pictures and screenshots (needs `universal_clipboard`).
    /// Off by default: pictures are as sensitive as text.
    pub share_images: bool,
    /// Accept files from paired devices without asking.
    pub auto_accept: bool,
    /// Accept shortcut files (.lnk, .url, .library-ms, ...). Off: they are
    /// refused, because Explorer reads them by itself (settings.txt only).
    pub allow_shortcut_files: bool,
    pub save_dir: PathBuf,
    /// 0 = follow Windows, 1 = light, 2 = dark.
    pub theme: u8,
    /// The glass look: 0 = native (Mica and Acrylic), 1 = Relay glass.
    pub look: u8,
    /// Ask for Windows Hello before sensitive actions (M7.2). On in release builds by default.
    pub unlock_gate: bool,
    /// With the gate on: which areas ask. Off = that area goes ahead without Hello (turning one off needs an unlock).
    pub gate_files: bool,
    pub gate_audio: bool,
    pub gate_control: bool,
    /// The phone that sends go to when none is chosen: its id in hex, or empty when there is none.
    pub default_device: String,
    /// Let a paired phone drive this PC's pointer and keyboard.
    pub allow_control: bool,
    /// "Let my phone lock this PC". Off by default.
    pub allow_lock: bool,
    /// Show the phone's notifications as Windows toasts.
    pub notify_enabled: bool,
    /// 0 = full, 1 = full but hidden while the PC is locked, 2 = sender only.
    pub notify_content: u8,
    /// Toasts may appear on the Windows lock screen.
    pub notify_lock_screen: bool,
    /// 0 = follow the phone, 1 = always alert, 2 = always quiet.
    pub notify_sound: u8,
    /// Clearing a toast clears the notification on the phone.
    pub notify_clear_on_phone: bool,
    /// Clicking a toast opens the notification on the phone.
    pub notify_open_on_phone: bool,
    /// Copy one-time codes to the clipboard on arrival.
    pub notify_otp_autocopy: bool,
    /// No pop-ups while the phone-screen window is focused.
    pub notify_quiet_mirroring: bool,
    /// Phone apps seen so far: (package, name, muted).
    pub notify_apps: Vec<(String, String, bool)>,
    /// The phone-screen window stays on top.
    pub screen_pinned: bool,
    /// Dim the phone's backlight while its screen is shown here.
    pub screen_dim: bool,
    /// The phone-screen window drives the phone (Touch) rather than only showing it.
    pub screen_touch: bool,
    /// Native resolution instead of a 1920 long side.
    pub screen_sharp: bool,
    /// Record what moved in the PC timeline (metadata only).
    pub keep_history: bool,
    /// Show message text without asking.
    pub show_text: bool,
    /// "Keep message text for": 0 until Relay closes, 1 7 days, 2 30 days, 3 forever.
    pub keep_text: u8,
    /// Write the day-by-day structured logs (metadata only).
    pub keep_logs: bool,
    /// Do not ask on this PC before playing its audio on the phone. Off by
    /// default; the phone asks for its own audio, so there is no twin toggle.
    pub audio_skip_confirm_pc_to_phone: bool,
    /// Relay is paused from the tray menu: no sessions, nothing sent.
    /// Survives a restart, so a pause is never lost silently.
    pub paused: bool,
    /// When a timed pause ends (Unix seconds); 0 when the pause has no end. Saved with `paused`, so a
    /// restart keeps the time left.
    pub pause_until: u64,
    /// Where the day folders go.
    pub log_dir: PathBuf,
    /// Where the main window was last (x, y, width, height in screen
    /// pixels); None until it has been closed once.
    pub main_window_rect: Option<(i32, i32, i32, i32)>,
    /// The main window was maximised when last seen.
    pub window_maximized: bool,
    /// The page the main window showed last, and the Settings page with whether it was open (a narrow window).
    pub last_page: String,
    pub last_settings: String,
    pub settings_open: bool,
    /// The Timeline days the user opened or closed ("day:1,day:0").
    pub timeline_days: String,
    /// The main window's side bar is folded to icons.
    pub side_folded: bool,
    /// How wide the open side bar was dragged (logical px, [`SIDE_WIDTHS`]).
    pub side_width: u32,
    /// Hint cards on buttons ("Show hints").
    pub hints: bool,
    /// The settings file's format version (`version=` on its first line).
    pub version: u32,
    /// Keys this build doesn't know (from a newer or older build), written back unchanged.
    pub extra: Vec<(String, String)>,
    /// The file exists but could not be read (locked, access denied, damaged): this run uses defaults in memory and
    /// never writes them over the person's choices. Not saved.
    pub save_blocked: bool,
    /// The save that keeps a migration failed: the UI tries again and says so.
    pub unsaved: bool,
    /// The old global switches have been copied to the phones paired before per-phone permissions.
    pub perms_moved: bool,
}

impl Default for Settings {
    fn default() -> Self {
        let downloads = std::env::var_os("USERPROFILE")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir)
            .join("Downloads")
            .join("Relay");
        Self {
            universal_clipboard: false,
            skip_private: true,
            keep_in_history: false,
            auto_copy_shared_text: false,
            toast_show_text: false,
            announce_received: true,
            follow_removal: true,
            note_expire: true,
            note_expire_after: 1,
            open_links_now: false,
            share_images: false,
            auto_accept: true,
            allow_shortcut_files: false,
            save_dir: downloads,
            theme: 0,
            look: 0,
            unlock_gate: !cfg!(debug_assertions),
            gate_files: true,
            gate_audio: true,
            gate_control: true,
            default_device: String::new(),
            allow_control: false,
            allow_lock: false,
            notify_enabled: true,
            notify_content: 1,
            notify_lock_screen: false,
            notify_sound: 0,
            notify_clear_on_phone: true,
            notify_open_on_phone: true,
            notify_otp_autocopy: false,
            notify_quiet_mirroring: true,
            notify_apps: Vec::new(),
            screen_pinned: false,
            screen_dim: false,
            screen_touch: true,
            screen_sharp: false,
            keep_history: true,
            show_text: false,
            keep_text: 1,
            audio_skip_confirm_pc_to_phone: false,
            keep_logs: true,
            paused: false,
            pause_until: 0,
            log_dir: PathBuf::new(),
            main_window_rect: None,
            window_maximized: false,
            last_page: String::new(),
            last_settings: String::new(),
            settings_open: false,
            timeline_days: String::new(),
            side_folded: false,
            side_width: *SIDE_WIDTHS.start(),
            hints: true,
            version: SETTINGS_VERSION,
            extra: Vec::new(),
            save_blocked: false,
            unsaved: false,
            perms_moved: false,
        }
    }
}

/// Turns every PC-side "always allow" off (the "Disconnect everything" action): the phone may no longer control
/// this PC, and PC audio to the phone asks again. Returns whether anything changed. Nothing else is touched.
pub fn always_allow_off(s: &mut Settings) -> bool {
    let changed = s.allow_control || s.allow_lock || s.audio_skip_confirm_pc_to_phone;
    s.allow_control = false;
    s.allow_lock = false;
    s.audio_skip_confirm_pc_to_phone = false;
    changed
}

/// The settings file's format version. 1 introduced `version=` and pinned the save folder of
/// installs that existed before the default changed. 2 added `look=` (nothing to rewrite: an
/// install that never chose gets the native look, and the file is saved at version 2). 3 added `unlock_gate=` (the
/// same: nothing to rewrite, an install that never chose gets the default, and the file is saved at version 3).
pub const SETTINGS_VERSION: u32 = 3;

/// The folder name received files went to before "Relay" names (installs keep it).
const LEGACY_SAVE_FOLDER: &str = "Phone Bridge";

/// What a migration needs to know about the install.
pub struct MigrateCtx {
    /// `peers.txt` or `identity.sealed` exists: Relay ran here before.
    pub existing_install: bool,
    /// The user's profile folder (where `Downloads` lives).
    pub home: PathBuf,
}

/// Brings the file's `key=value` pairs from version `from` to [SETTINGS_VERSION], one step at a
/// time. A file from a newer build is returned as it is.
pub fn migrate(
    from: u32,
    mut pairs: Vec<(String, String)>,
    cx: &MigrateCtx,
) -> (u32, Vec<(String, String)>) {
    let mut v = from;
    while v < SETTINGS_VERSION {
        if v == 0 && cx.existing_install && !pairs.iter().any(|(k, _)| k == "save_dir") {
            // Before 1 the default folder was never written: pin it, so a new default for new installs can't move it.
            let old = cx.home.join("Downloads").join(LEGACY_SAVE_FOLDER);
            pairs.push(("save_dir".into(), old.display().to_string()));
        }
        v += 1;
    }
    (v.max(from), pairs)
}

/// `key=value` lines in order, repeats kept (`notify_app` repeats); lines without `=` are skipped.
fn parse_pairs(text: &str) -> Vec<(String, String)> {
    text.lines()
        .filter_map(|l| l.split_once('='))
        .map(|(k, v)| (k.trim().to_owned(), v.trim().to_owned()))
        .collect()
}

/// Logs live with the rest of the data, unless the user picks a folder.
fn default_log_dir(settings_file: &Path) -> PathBuf {
    settings_file
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join("logs")
}

/// The widths the open side bar can be dragged to (logical px); it starts at the narrowest.
pub const SIDE_WIDTHS: std::ops::RangeInclusive<u32> = 200..=320;

fn parse_bool(v: &str) -> Option<bool> {
    match v {
        "true" | "1" | "on" => Some(true),
        "false" | "0" | "off" => Some(false),
        _ => None,
    }
}

impl Settings {
    /// Reads the file, migrates it and saves it back if a migration changed it, so each step
    /// runs once. A missing file is written at once: with today's defaults on a new install (so its
    /// next start, which already has an identity, isn't taken for an old one), and migrated from
    /// version 0 on an old install that never saved its settings (Relay 0.2.0 wrote the file only
    /// when something changed).
    pub fn load_and_migrate(path: &Path, cx: &MigrateCtx) -> Self {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => Some(text),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            // There, but unreadable: never mistake it for a missing file and write defaults over it.
            Err(_) => {
                return Self {
                    log_dir: default_log_dir(path),
                    save_blocked: true,
                    ..Self::default()
                };
            }
        };
        let Some(text) = text else {
            if !cx.existing_install {
                // A new install starts in the Relay look; one that was there before and never chose keeps Native.
                let mut s = Self {
                    look: 1,
                    ..Self::load(path)
                };
                s.unsaved = s.save(path).is_err();
                return s;
            }
            let (to, migrated) = migrate(0, Vec::new(), cx);
            let mut s = Self::from_pairs(&migrated, path);
            s.version = to;
            s.unsaved = s.save(path).is_err();
            return s;
        };
        let pairs = parse_pairs(&text);
        let from = pairs
            .iter()
            .find(|(k, _)| k == "version")
            .and_then(|(_, v)| v.parse::<u32>().ok())
            .unwrap_or(0);
        let (to, migrated) = migrate(from, pairs.clone(), cx);
        if to == from {
            return Self::from_pairs(&pairs, path);
        }
        let mut s = Self::from_pairs(&migrated, path);
        s.version = to;
        s.unsaved = s.save(path).is_err();
        s
    }

    pub fn load(path: &Path) -> Self {
        match std::fs::read_to_string(path) {
            Ok(text) => Self::from_pairs(&parse_pairs(&text), path),
            Err(_) => Self {
                log_dir: default_log_dir(path),
                ..Self::default()
            },
        }
    }

    fn from_pairs(pairs: &[(String, String)], path: &Path) -> Self {
        let mut s = Self::default();
        // A file without a version is from before versions: not migrated yet until load_and_migrate says so.
        if !pairs.iter().any(|(k, _)| k == "version") {
            s.version = 0;
        }
        for (k, v) in pairs {
            let (k, v) = (k.as_str(), v.as_str());
            match k {
                "version" => s.version = v.parse().unwrap_or(s.version),
                "universal_clipboard" => {
                    s.universal_clipboard = parse_bool(v).unwrap_or(s.universal_clipboard)
                }
                "theme" => {
                    s.theme = match v {
                        "light" => 1,
                        "dark" => 2,
                        _ => 0,
                    }
                }
                "look" => s.look = u8::from(v == "relay"),
                "default_device" => {
                    s.default_device = if v.len() == 64 && v.bytes().all(|b| b.is_ascii_hexdigit())
                    {
                        v.to_ascii_lowercase()
                    } else {
                        String::new()
                    }
                }
                "unlock_gate" => s.unlock_gate = parse_bool(v).unwrap_or(s.unlock_gate),
                "gate_files" => s.gate_files = parse_bool(v).unwrap_or(s.gate_files),
                "gate_audio" => s.gate_audio = parse_bool(v).unwrap_or(s.gate_audio),
                "gate_control" => s.gate_control = parse_bool(v).unwrap_or(s.gate_control),
                "perms_moved" => s.perms_moved = parse_bool(v).unwrap_or(s.perms_moved),
                "allow_control" => s.allow_control = parse_bool(v).unwrap_or(s.allow_control),
                "allow_lock" => s.allow_lock = parse_bool(v).unwrap_or(s.allow_lock),
                "skip_private" => s.skip_private = parse_bool(v).unwrap_or(s.skip_private),
                "keep_in_history" => s.keep_in_history = parse_bool(v).unwrap_or(s.keep_in_history),
                "toast_show_text" => s.toast_show_text = parse_bool(v).unwrap_or(s.toast_show_text),
                "open_links_now" => s.open_links_now = parse_bool(v).unwrap_or(false),
                "note_expire" => s.note_expire = parse_bool(v).unwrap_or(s.note_expire),
                "note_expire_after" => {
                    s.note_expire_after = v
                        .parse()
                        .ok()
                        .filter(|n| *n <= 2)
                        .unwrap_or(s.note_expire_after)
                }
                "follow_removal" => s.follow_removal = parse_bool(v).unwrap_or(s.follow_removal),
                "announce_received" => {
                    s.announce_received = parse_bool(v).unwrap_or(s.announce_received)
                }
                "auto_copy_shared_text" => {
                    s.auto_copy_shared_text = parse_bool(v).unwrap_or(s.auto_copy_shared_text)
                }
                "share_images" => s.share_images = parse_bool(v).unwrap_or(s.share_images),
                "auto_accept" => s.auto_accept = parse_bool(v).unwrap_or(s.auto_accept),
                "allow_shortcut_files" => {
                    s.allow_shortcut_files = parse_bool(v).unwrap_or(s.allow_shortcut_files)
                }
                "save_dir" => {
                    if !v.is_empty() {
                        s.save_dir = PathBuf::from(v)
                    }
                }
                "notify_enabled" => s.notify_enabled = parse_bool(v).unwrap_or(s.notify_enabled),
                "notify_content" => {
                    s.notify_content = v
                        .parse()
                        .ok()
                        .filter(|n| *n <= 2)
                        .unwrap_or(s.notify_content)
                }
                "notify_lock_screen" => {
                    s.notify_lock_screen = parse_bool(v).unwrap_or(s.notify_lock_screen)
                }
                "notify_sound" => {
                    s.notify_sound = v.parse().ok().filter(|n| *n <= 2).unwrap_or(s.notify_sound)
                }
                "notify_clear_on_phone" => {
                    s.notify_clear_on_phone = parse_bool(v).unwrap_or(s.notify_clear_on_phone)
                }
                "notify_open_on_phone" => {
                    s.notify_open_on_phone = parse_bool(v).unwrap_or(s.notify_open_on_phone)
                }
                "notify_otp_autocopy" => {
                    s.notify_otp_autocopy = parse_bool(v).unwrap_or(s.notify_otp_autocopy)
                }
                "notify_quiet_mirroring" => {
                    s.notify_quiet_mirroring = parse_bool(v).unwrap_or(s.notify_quiet_mirroring)
                }
                "screen_pinned" => s.screen_pinned = parse_bool(v).unwrap_or(s.screen_pinned),
                "screen_dim" => s.screen_dim = parse_bool(v).unwrap_or(s.screen_dim),
                "screen_touch" => s.screen_touch = parse_bool(v).unwrap_or(s.screen_touch),
                "screen_sharp" => s.screen_sharp = parse_bool(v).unwrap_or(s.screen_sharp),
                "keep_history" => s.keep_history = parse_bool(v).unwrap_or(s.keep_history),
                "show_text" => s.show_text = parse_bool(v).unwrap_or(s.show_text),
                "keep_text" => {
                    s.keep_text = v.parse().ok().filter(|k| *k <= 3).unwrap_or(s.keep_text)
                }
                "keep_logs" => s.keep_logs = parse_bool(v).unwrap_or(s.keep_logs),
                "audio_skip_confirm_pc_to_phone" => {
                    s.audio_skip_confirm_pc_to_phone =
                        parse_bool(v).unwrap_or(s.audio_skip_confirm_pc_to_phone)
                }
                "paused" => s.paused = parse_bool(v).unwrap_or(s.paused),
                "pause_until" => s.pause_until = v.trim().parse().unwrap_or(0),
                "side_folded" => s.side_folded = v == "on",
                "side_width" => {
                    if let Ok(w) = v.parse::<u32>() {
                        s.side_width = w.clamp(*SIDE_WIDTHS.start(), *SIDE_WIDTHS.end());
                    }
                }
                "hints" => s.hints = parse_bool(v).unwrap_or(s.hints),
                "window_maximized" => s.window_maximized = v == "on",
                "last_page" => s.last_page = v.chars().take(32).collect(),
                "last_settings" => s.last_settings = v.chars().take(32).collect(),
                "settings_open" => s.settings_open = v == "on",
                "timeline_days" => s.timeline_days = v.chars().take(4096).collect(),
                "log_dir" => {
                    if !v.is_empty() {
                        s.log_dir = PathBuf::from(v)
                    }
                }
                "main_window_rect" => {
                    let n: Vec<i32> = v.split(',').filter_map(|f| f.trim().parse().ok()).collect();
                    if let [x, y, w, h] = n[..] {
                        s.main_window_rect = Some((x, y, w, h));
                    }
                }
                "notify_app" => {
                    let mut f = v.splitn(3, '\t');
                    if let (Some(m), Some(pkg), Some(name)) = (f.next(), f.next(), f.next()) {
                        if !pkg.is_empty() {
                            s.notify_apps.push((pkg.into(), name.into(), m == "1"));
                        }
                    }
                }
                _ => s.extra.push((k.to_owned(), v.to_owned())),
            }
        }
        if s.log_dir.as_os_str().is_empty() {
            s.log_dir = default_log_dir(path);
        }
        s
    }

    /// Whether this action asks for Hello now: the gate is on and, for an area, its own switch is on.
    pub fn gate_on(&self, g: crate::unlock::Guarded) -> bool {
        use crate::unlock::Guarded as G;
        // Showing message text asks with the gate off too.
        g == G::ShowText
            || self.unlock_gate
                && match g {
                    G::AllowFile => self.gate_files,
                    G::AllowAudio => self.gate_audio,
                    G::AllowControl => self.gate_control,
                    _ => true,
                }
    }

    pub fn text_keep(&self) -> crate::timeline::Keep {
        // A file that couldn't be read says nothing about what to delete.
        if self.save_blocked {
            crate::timeline::Keep::Forever
        } else {
            crate::timeline::Keep::from_index(self.keep_text)
        }
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        crate::timeline::write_atomic(path, self.text(path)?.as_bytes())
    }

    /// The content of the file at `path`.
    fn text(&self, path: &Path) -> std::io::Result<String> {
        if self.save_blocked {
            return Err(std::io::Error::other(
                "settings.txt couldn't be read at start, so it is not overwritten",
            ));
        }
        let mut text = format!("version={}\n", self.version);
        text += &format!(
            "universal_clipboard={}\nskip_private={}\nkeep_in_history={}\nshare_images={}\nauto_accept={}\ntheme={}\nlook={}\nunlock_gate={}\ndefault_device={}\nallow_control={}\nsave_dir={}\nallow_lock={}\n",
            self.universal_clipboard,
            self.skip_private,
            self.keep_in_history,
            self.share_images,
            self.auto_accept,
            ["system", "light", "dark"][self.theme.min(2) as usize],
            ["native", "relay"][self.look.min(1) as usize],
            self.unlock_gate,
            self.default_device,
            self.allow_control,
            self.save_dir.display(),
            self.allow_lock
        );
        text += &format!("perms_moved={}\n", self.perms_moved);
        text += &format!(
            "gate_files={}
gate_audio={}
gate_control={}
",
            self.gate_files, self.gate_audio, self.gate_control
        );
        text += &format!(
            "notify_enabled={}\nnotify_content={}\nnotify_lock_screen={}\nnotify_sound={}\nnotify_clear_on_phone={}\nnotify_open_on_phone={}\nnotify_otp_autocopy={}\nnotify_quiet_mirroring={}\n",
            self.notify_enabled,
            self.notify_content,
            self.notify_lock_screen,
            self.notify_sound,
            self.notify_clear_on_phone,
            self.notify_open_on_phone,
            self.notify_otp_autocopy,
            self.notify_quiet_mirroring
        );
        text += &format!(
            "note_expire={}\nnote_expire_after={}\n",
            self.note_expire, self.note_expire_after
        );
        text += &format!(
            "screen_pinned={}\nscreen_dim={}\nscreen_touch={}\nscreen_sharp={}\nkeep_history={}\n",
            self.screen_pinned,
            self.screen_dim,
            self.screen_touch,
            self.screen_sharp,
            self.keep_history
        );
        text += &format!(
            "show_text={}\nkeep_text={}\n",
            self.show_text, self.keep_text
        );
        text += &format!(
            "keep_logs={}\naudio_skip_confirm_pc_to_phone={}\npaused={}\npause_until={}\nauto_copy_shared_text={}\ntoast_show_text={}\nannounce_received={}\nfollow_removal={}\nopen_links_now={}\nallow_shortcut_files={}\nlog_dir={}\n",
            self.keep_logs,
            self.audio_skip_confirm_pc_to_phone,
            self.paused,
            self.pause_until,
            self.auto_copy_shared_text,
            self.toast_show_text,
            self.announce_received,
            self.follow_removal,
            self.open_links_now,
            self.allow_shortcut_files,
            // Not written when it is the default, so a moved folder keeps its logs with it.
            if self.log_dir == default_log_dir(path) {
                PathBuf::new()
            } else {
                self.log_dir.clone()
            }
            .display()
        );
        if self.side_folded {
            text += "side_folded=on\n";
        }
        if self.side_width != *SIDE_WIDTHS.start() {
            text += &format!("side_width={}\n", self.side_width);
        }
        if !self.hints {
            text += "hints=off\n";
        }
        if self.window_maximized {
            text += "window_maximized=on\n";
        }
        if !self.last_page.is_empty() {
            text += &format!("last_page={}\n", self.last_page);
        }
        if !self.last_settings.is_empty() {
            text += &format!("last_settings={}\n", self.last_settings);
        }
        if self.settings_open {
            text += "settings_open=on\n";
        }
        if !self.timeline_days.is_empty() {
            text += &format!("timeline_days={}\n", self.timeline_days);
        }
        if let Some((x, y, w, h)) = self.main_window_rect {
            text += &format!("main_window_rect={x},{y},{w},{h}\n");
        }
        let clean = |s: &str| s.replace(['\t', '\n', '\r'], " ");
        for (pkg, name, muted) in &self.notify_apps {
            text += &format!(
                "notify_app={}\t{}\t{}\n",
                u8::from(*muted),
                clean(pkg),
                clean(name)
            );
        }
        for (k, v) in &self.extra {
            text += &format!("{}={}\n", clean(k), clean(v));
        }
        Ok(text)
    }
}

/// Saves the shared settings without holding them while the file is written, so no other thread waits for
/// the disk. One save at a time, and each takes its copy inside its turn, so an older one never lands last.
pub fn save_shared(shared: &std::sync::Mutex<Settings>, path: &Path) -> std::io::Result<()> {
    save_shared_with(shared, path, |text| {
        crate::timeline::write_atomic(path, text)
    })
}

fn save_shared_with(
    shared: &std::sync::Mutex<Settings>,
    path: &Path,
    write: impl FnOnce(&[u8]) -> std::io::Result<()>,
) -> std::io::Result<()> {
    static TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _turn = TURN.lock().unwrap_or_else(|p| p.into_inner());
    let text = shared
        .lock()
        .map_err(|_| std::io::Error::other("the settings are unusable"))?
        .text(path)?;
    write(text.as_bytes())
}

#[cfg(test)]
mod tests {
    // Elsewhere a file in the path reads as an error of its own, which takes the "never write over it" way out.
    #[cfg(windows)]
    #[test]
    fn a_migration_that_cannot_be_saved_says_so() {
        let d = std::env::temp_dir().join(format!("pb-unsaved-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let file = d.join("in-the-way");
        std::fs::write(&file, b"x").unwrap();
        // A file where the folder should be: nothing can be written under it.
        let s = super::Settings::load_and_migrate(&file.join("settings.txt"), &cx(false));
        assert!(s.unsaved);
        assert!(!super::Settings::load_and_migrate(&d.join("settings.txt"), &cx(false)).unsaved);
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn the_settings_are_free_while_they_are_written() {
        let shared = std::sync::Mutex::new(Settings::default());
        super::save_shared_with(&shared, Path::new("settings.txt"), |text| {
            assert!(shared.try_lock().is_ok(), "held during the write");
            assert!(text.starts_with(b"version="));
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn always_allow_off_clears_every_switch() {
        let mut s = Settings {
            allow_control: true,
            allow_lock: true,
            audio_skip_confirm_pc_to_phone: true,
            ..Settings::default()
        };
        assert!(
            always_allow_off(&mut s),
            "something was on, so something changed"
        );
        assert!(!s.allow_control && !s.audio_skip_confirm_pc_to_phone);
        assert!(!always_allow_off(&mut s), "already off: nothing to change");
        // The other settings are left alone.
        let before = Settings {
            auto_accept: true,
            ..Settings::default()
        };
        let mut s = before.clone();
        always_allow_off(&mut s);
        assert_eq!(s.auto_accept, before.auto_accept);
    }

    use super::*;

    #[test]
    fn no_state_file_is_written_and_renamed_without_a_flush() {
        // settings.txt was written to a .tmp and renamed, never flushed: a power cut could bring it back empty.
        fn walk(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
            for e in std::fs::read_dir(dir).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    walk(&p, out);
                } else if p.extension().is_some_and(|x| x == "rs")
                    && !p.to_string_lossy().ends_with("tests.rs")
                {
                    out.push(p);
                }
            }
        }
        let mut files = Vec::new();
        walk(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
            &mut files,
        );
        assert!(files.len() > 50, "the scan reads the whole crate");
        let bad: Vec<_> = files
            .iter()
            .filter(|p| {
                // The whole file: a test-only item near the top must not hide what follows it.
                let src = std::fs::read_to_string(p).unwrap();
                src.contains(concat!("fs::write", "(&tmp"))
            })
            .collect();
        assert!(bad.is_empty(), "use timeline::write_atomic in {bad:?}");
    }

    fn mig_dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("relay-mig-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn cx(existing_install: bool) -> MigrateCtx {
        MigrateCtx {
            existing_install,
            home: PathBuf::from("/home/u"),
        }
    }

    fn phone_bridge_dir() -> PathBuf {
        PathBuf::from("/home/u")
            .join("Downloads")
            .join("Phone Bridge")
    }

    #[test]
    fn old_install_without_save_dir_keeps_phone_bridge() {
        let d = mig_dir("old");
        let f = d.join("settings.txt");
        std::fs::write(&f, "theme=dark\n").unwrap();
        let s = Settings::load_and_migrate(&f, &cx(true));
        assert_eq!(s.save_dir, phone_bridge_dir());
        assert_eq!(s.version, SETTINGS_VERSION);
    }

    #[test]
    fn old_install_with_save_dir_is_unchanged() {
        let d = mig_dir("pinned");
        let f = d.join("settings.txt");
        std::fs::write(&f, "save_dir=D:\\Inbox\n").unwrap();
        let s = Settings::load_and_migrate(&f, &cx(true));
        assert_eq!(s.save_dir, PathBuf::from("D:\\Inbox"));
    }

    #[test]
    fn new_install_has_no_pin() {
        let d = mig_dir("new");
        let f = d.join("settings.txt");
        // No file at all, and a file on a install that has no identity yet.
        let none = Settings::load_and_migrate(&f, &cx(false));
        assert_ne!(none.save_dir, phone_bridge_dir());
        let text =
            std::fs::read_to_string(&f).expect("a new install's first start writes the file");
        assert!(
            text.starts_with(&format!("version={SETTINGS_VERSION}\n")),
            "{text}"
        );
        std::fs::remove_file(&f).unwrap();
        std::fs::write(&f, "theme=dark\n").unwrap();
        let s = Settings::load_and_migrate(&f, &cx(false));
        assert_ne!(s.save_dir, phone_bridge_dir());
    }

    #[test]
    fn a_new_install_starts_in_the_relay_look() {
        let d = mig_dir("newlook");
        let f = d.join("settings.txt");
        assert_eq!(Settings::load_and_migrate(&f, &cx(false)).look, 1);
        assert_eq!(Settings::load_and_migrate(&f, &cx(true)).look, 1);
    }

    #[test]
    fn the_side_bar_width_is_remembered_within_its_bounds() {
        let d = mig_dir("sidewidth");
        let f = d.join("settings.txt");
        let s = Settings {
            side_width: 260,
            ..Settings::default()
        };
        s.save(&f).unwrap();
        assert_eq!(Settings::load(&f).side_width, 260);
        for (kept, read) in [("40", 200), ("900", 320), ("wide", 200)] {
            std::fs::write(
                &f,
                format!("version={SETTINGS_VERSION}\nside_width={kept}\n"),
            )
            .unwrap();
            assert_eq!(Settings::load(&f).side_width, read, "{kept}");
        }
    }

    #[test]
    fn new_install_keeps_relay_on_the_second_start() {
        let d = mig_dir("new2");
        let f = d.join("settings.txt");
        let first = Settings::load_and_migrate(&f, &cx(false));
        // By the second start the first one made an identity, so the install looks existing.
        let second = Settings::load_and_migrate(&f, &cx(true));
        assert_ne!(second.save_dir, phone_bridge_dir());
        assert_eq!(first.save_dir, second.save_dir);
    }

    /// A settings file that exists but cannot be read (locked, denied, damaged) is not a missing file: writing
    /// defaults over it loses every choice the person made. Seen 2026-11-15: a start with unreadable data files
    /// switched clipboard and pictures off and two Windows Hello gates on.
    #[test]
    fn an_unreadable_settings_file_is_never_overwritten() {
        let d = mig_dir("unreadable");
        let f = d.join("settings.txt");
        let bytes = b"version=1\nuniversal_clipboard=true\n\xFF\n".to_vec();
        std::fs::write(&f, &bytes).unwrap();
        let s = Settings::load_and_migrate(&f, &cx(true));
        assert_eq!(
            std::fs::read(&f).unwrap(),
            bytes,
            "loading rewrote the file"
        );
        assert!(
            s.save(&f).is_err(),
            "a later save must not overwrite what couldn't be read"
        );
        assert_eq!(std::fs::read(&f).unwrap(), bytes, "saving rewrote the file");
    }

    #[test]
    fn old_install_that_never_saved_keeps_phone_bridge() {
        // Relay 0.2.0 wrote settings.txt only on a settings change or when the main window moved.
        let d = mig_dir("never");
        let f = d.join("settings.txt");
        let first = Settings::load_and_migrate(&f, &cx(true));
        assert_eq!(first.save_dir, phone_bridge_dir());
        let text = std::fs::read_to_string(&f).expect("the pin is saved");
        assert!(
            text.starts_with(&format!("version={SETTINGS_VERSION}\n")),
            "{text}"
        );
        let second = Settings::load_and_migrate(&f, &cx(true));
        assert_eq!(second.save_dir, phone_bridge_dir());
    }

    #[test]
    fn v2_settings_gain_the_unlock_gate_default() {
        let d = mig_dir("v2gate");
        let f = d.join("settings.txt");
        std::fs::write(
            &f,
            "version=2
look=relay
theme=dark
",
        )
        .unwrap();
        let s = Settings::load_and_migrate(&f, &cx(true));
        assert_eq!(s.version, 3);
        assert_eq!(
            s.unlock_gate,
            !cfg!(debug_assertions),
            "on in release builds, off in debug builds"
        );
        assert_eq!(
            (s.look, s.theme),
            (1, 2),
            "the other settings are untouched"
        );
        let text = std::fs::read_to_string(&f).unwrap();
        assert!(
            text.starts_with(
                "version=3
"
            ),
            "{text}"
        );
    }

    #[test]
    fn the_default_device_round_trips_and_bad_values_are_dropped() {
        let d = mig_dir("defdev");
        let f = d.join("settings.txt");
        let id = "ab".repeat(32);
        let s = Settings {
            default_device: id.clone(),
            ..Settings::default()
        };
        s.save(&f).unwrap();
        assert_eq!(Settings::load(&f).default_device, id);
        std::fs::write(&f, "version=3\ndefault_device=not-an-id\n").unwrap();
        assert_eq!(Settings::load(&f).default_device, "");
    }

    #[test]
    fn each_area_asks_for_hello_only_while_the_gate_and_its_switch_are_on() {
        use crate::unlock::Guarded as G;
        let mut s = Settings {
            unlock_gate: true,
            ..Settings::default()
        };
        assert!(s.gate_on(G::AllowFile) && s.gate_on(G::AllowAudio) && s.gate_on(G::AllowControl));
        s.gate_files = false;
        assert!(!s.gate_on(G::AllowFile), "files switch off: no ask");
        assert!(s.gate_on(G::AllowAudio), "other areas still ask");
        assert!(
            s.gate_on(G::ConfirmPairing) && s.gate_on(G::Unpair),
            "pairing and unpair always ask"
        );
        s.unlock_gate = false;
        assert!(!s.gate_on(G::AllowAudio), "gate off: nothing asks");
    }

    #[test]
    fn view_only_is_remembered_for_the_next_screen_window() {
        let dir = std::env::temp_dir().join(format!("pb-touch-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("settings.txt");
        assert!(
            Settings::default().screen_touch,
            "a first window drives the phone"
        );
        let s = Settings {
            screen_touch: false,
            ..Settings::default()
        };
        s.save(&f).unwrap();
        assert!(
            !Settings::load(&f).screen_touch,
            "a reconnect must not re-enable touch"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_received_files_announcement_is_on_by_default_and_round_trips() {
        assert!(Settings::default().announce_received);
        let dir = std::env::temp_dir().join(format!("pb-announce-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.txt");
        let off = Settings {
            announce_received: false,
            ..Settings::default()
        };
        off.save(&path).unwrap();
        assert!(!Settings::load(&path).announce_received);
        std::fs::write(
            &path,
            "keep_logs=true
",
        )
        .unwrap();
        assert!(
            Settings::load(&path).announce_received,
            "a missing key keeps the default"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// "Pause for an hour" is saved as its end time, so a restart keeps the time left; a file from an older
    /// build has none and reads as 0 (no end).
    #[test]
    fn a_timed_pause_round_trips_and_old_files_have_none() {
        let dir = std::env::temp_dir().join(format!("pb-pause-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("settings.txt");
        let s = Settings {
            paused: true,
            pause_until: 1_800_003_600,
            ..Settings::default()
        };
        s.save(&f).unwrap();
        assert_eq!(Settings::load(&f).pause_until, 1_800_003_600);
        std::fs::write(
            &f,
            "paused=true
",
        )
        .unwrap();
        let old = Settings::load(&f);
        assert!(old.paused && old.pause_until == 0);
        std::fs::write(
            &f,
            "paused=true
pause_until=soon
",
        )
        .unwrap();
        assert_eq!(Settings::load(&f).pause_until, 0);
        assert_eq!(Settings::default().pause_until, 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// "Open links right away" removes a click, so it is off unless the file says on; an old file has none.
    #[test]
    fn open_links_is_off_by_default_and_round_trips() {
        let dir = std::env::temp_dir().join(format!("pb-links-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("settings.txt");
        assert!(!Settings::default().open_links_now);
        std::fs::write(
            &f,
            "paused=false
",
        )
        .unwrap();
        assert!(!Settings::load(&f).open_links_now);
        let on = Settings {
            open_links_now: true,
            ..Settings::default()
        };
        on.save(&f).unwrap();
        assert!(Settings::load(&f).open_links_now);
        std::fs::write(
            &f,
            "open_links_now=maybe
",
        )
        .unwrap();
        assert!(!Settings::load(&f).open_links_now);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_area_switches_round_trip() {
        let dir = std::env::temp_dir().join(format!("pb-gate-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("settings.txt");
        let s = Settings {
            gate_files: false,
            gate_audio: true,
            gate_control: false,
            ..Settings::default()
        };
        s.save(&f).unwrap();
        let l = Settings::load(&f);
        assert!(!l.gate_files && l.gate_audio && !l.gate_control);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_unlock_gate_round_trips() {
        let d = mig_dir("gaterw");
        let f = d.join("settings.txt");
        for on in [true, false] {
            let s = Settings {
                unlock_gate: on,
                ..Settings::default()
            };
            s.save(&f).unwrap();
            assert_eq!(Settings::load(&f).unlock_gate, on);
        }
    }

    #[test]
    fn v1_settings_gain_native_look() {
        let d = mig_dir("v1look");
        let f = d.join("settings.txt");
        std::fs::write(&f, "version=1\ntheme=dark\n").unwrap();
        let s = Settings::load_and_migrate(&f, &cx(true));
        assert_eq!(
            s.look, 0,
            "an install that never chose keeps the native look"
        );
        assert_eq!(
            s.version, SETTINGS_VERSION,
            "a v1 file migrates all the way to the current version"
        );
        assert_eq!(s.theme, 2, "the other settings are untouched");
        let text = std::fs::read_to_string(&f).unwrap();
        assert!(
            text.starts_with(&format!("version={SETTINGS_VERSION}\n")),
            "{text}"
        );
        assert!(text.contains("look=native\n"), "{text}");
    }

    #[test]
    fn look_round_trips_and_unknown_values_read_as_native() {
        let d = mig_dir("look");
        let f = d.join("settings.txt");
        let s = Settings {
            look: 1,
            ..Settings::default()
        };
        s.save(&f).unwrap();
        let text = std::fs::read_to_string(&f).unwrap();
        assert!(text.contains("look=relay\n"), "{text}");
        assert_eq!(Settings::load(&f).look, 1);
        std::fs::write(&f, format!("version={SETTINGS_VERSION}\nlook=sparkly\n")).unwrap();
        assert_eq!(Settings::load(&f).look, 0);
    }

    #[test]
    fn current_version_is_unchanged() {
        let d = mig_dir("cur");
        let f = d.join("settings.txt");
        std::fs::write(&f, format!("version={SETTINGS_VERSION}\ntheme=dark\n")).unwrap();
        let before = std::fs::read_to_string(&f).unwrap();
        let s = Settings::load_and_migrate(&f, &cx(true));
        assert_ne!(
            s.save_dir,
            phone_bridge_dir(),
            "no pin once at the current version"
        );
        assert_eq!(
            std::fs::read_to_string(&f).unwrap(),
            before,
            "nothing rewritten"
        );
    }

    #[test]
    fn newer_file_is_left_alone() {
        let d = mig_dir("newer");
        let f = d.join("settings.txt");
        std::fs::write(&f, "version=9\nfuture_key=1\n").unwrap();
        let before = std::fs::read_to_string(&f).unwrap();
        let s = Settings::load_and_migrate(&f, &cx(true));
        assert_eq!(s.version, 9);
        assert_eq!(std::fs::read_to_string(&f).unwrap(), before);
        // A later save keeps the newer version and its keys.
        s.save(&f).unwrap();
        let after = std::fs::read_to_string(&f).unwrap();
        assert!(after.starts_with("version=9\n"), "{after}");
        assert!(after.contains("future_key=1"), "{after}");
    }

    #[test]
    fn migration_is_saved_so_it_runs_once() {
        let d = mig_dir("once");
        let f = d.join("settings.txt");
        std::fs::write(&f, "theme=dark\n").unwrap();
        let first = Settings::load_and_migrate(&f, &cx(true));
        let text = std::fs::read_to_string(&f).unwrap();
        assert!(
            text.starts_with(&format!("version={SETTINGS_VERSION}\n")),
            "{text}"
        );
        assert!(text.contains(LEGACY_SAVE_FOLDER), "{text}");
        // Later, with the default folder changed for new installs, this install keeps its pin.
        let second = Settings::load_and_migrate(&f, &cx(true));
        assert_eq!(first.save_dir, second.save_dir);
    }

    #[test]
    fn unknown_keys_survive_a_save() {
        let d = mig_dir("extra");
        let f = d.join("settings.txt");
        std::fs::write(&f, "version=1\nfuture_key=abc\ntheme=light\n").unwrap();
        let s = Settings::load(&f);
        s.save(&f).unwrap();
        let text = std::fs::read_to_string(&f).unwrap();
        assert!(text.contains("future_key=abc"), "{text}");
    }

    #[test]
    fn settings_load_survives_random_files() {
        // Pseudo-random settings files (keys Relay knows, garbage values,
        // stray characters, lines without "="): loading never panics, and
        // after one save what loads is stable.
        let keys = [
            "universal_clipboard",
            "auto_accept",
            "theme",
            "look",
            "unlock_gate",
            "save_dir",
            "notify_content",
            "notify_app",
            "version",
            "main_window_rect",
            "timeline_days",
            "window_maximized",
            "last_page",
            "last_settings",
            "settings_open",
            "side_folded",
            "log_dir",
            "paused",
            "pause_until",
            "x",
            "",
        ];
        let alphabet: Vec<char> = "=,:;019- truefalsx\\/\r\t\u{0}\u{e9}\u{202e}"
            .chars()
            .collect();
        let dir =
            std::env::temp_dir().join(format!("relay settings random {}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.txt");
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        let mut next = || {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (seed >> 33) as usize
        };
        for _ in 0..2000 {
            let mut text = String::new();
            for _ in 0..next() % 12 {
                text.push_str(keys[next() % keys.len()]);
                if next() % 4 != 0 {
                    text.push('=');
                }
                for _ in 0..next() % 20 {
                    text.push(alphabet[next() % alphabet.len()]);
                }
                text.push('\n');
            }
            std::fs::write(&path, &text).unwrap();
            Settings::load(&path).save(&path).unwrap();
            let once = Settings::load(&path);
            once.save(&path).unwrap();
            let twice = Settings::load(&path);
            assert_eq!(format!("{once:?}"), format!("{twice:?}"), "{text:?}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn new_installs_save_to_relay() {
        let s = Settings::default();
        assert!(s.save_dir.ends_with("Relay"), "{:?}", s.save_dir);
    }

    #[test]
    fn defaults_are_private_by_default() {
        let s = Settings::default();
        assert!(!s.universal_clipboard, "clipboard sync must be opt-in");
        assert!(!s.share_images, "image sync must be opt-in");
        assert!(s.skip_private);
        assert!(!s.keep_in_history);
        assert!(!s.auto_copy_shared_text, "shared text waits for Copy");
        assert!(
            !s.toast_show_text,
            "toasts never show shared text by default"
        );
        assert!(!s.allow_shortcut_files, "shortcut files are refused");
        assert!(s.keep_history, "the timeline records by default");
        assert_eq!(s.main_window_rect, None);
        assert!(s.keep_logs, "logs are kept by default");
        assert!(!s.paused, "Relay starts unpaused");
        assert_eq!(s.log_dir, PathBuf::new(), "logs follow the data folder");
    }

    #[test]
    fn logs_live_beside_the_settings_unless_the_user_chose_a_folder() {
        let dir = std::env::temp_dir().join(format!("relay logs {}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.txt");
        let _ = std::fs::remove_file(&path);
        assert_eq!(Settings::load(&path).log_dir, dir.join("logs"));
        Settings::load(&path).save(&path).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(
            text.contains(
                "log_dir=
"
            ),
            "a moved folder must not keep the old path"
        );
        let mut chosen = Settings::load(&path);
        chosen.log_dir = PathBuf::from(r"E:\Logs");
        chosen.save(&path).unwrap();
        assert_eq!(Settings::load(&path).log_dir, PathBuf::from(r"E:\Logs"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn round_trip_and_tolerant_parsing() {
        let dir = std::env::temp_dir().join(format!("pb-settings-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.txt");
        let s = Settings {
            side_folded: true,
            side_width: 240,
            hints: false,
            universal_clipboard: true,
            skip_private: false,
            keep_in_history: true,
            auto_copy_shared_text: true,
            toast_show_text: true,
            announce_received: false,
            follow_removal: false,
            note_expire: false,
            note_expire_after: 2,
            open_links_now: true,
            allow_shortcut_files: true,
            share_images: true,
            auto_accept: false,
            save_dir: PathBuf::from(r"D:\Inbox"),
            theme: 2,
            look: 1,
            unlock_gate: false,
            gate_files: false,
            gate_audio: false,
            gate_control: false,
            default_device: "cd".repeat(32),
            allow_control: false,
            allow_lock: false,
            notify_enabled: false,
            notify_content: 2,
            notify_lock_screen: true,
            notify_sound: 1,
            notify_clear_on_phone: false,
            notify_open_on_phone: false,
            notify_otp_autocopy: true,
            notify_quiet_mirroring: false,
            notify_apps: vec![
                ("com.whatsapp".into(), "WhatsApp".into(), false),
                ("com.noisy".into(), "Noisy Game".into(), true),
            ],
            screen_pinned: true,
            screen_dim: true,
            screen_touch: false,
            screen_sharp: true,
            keep_history: false,
            show_text: true,
            keep_text: 3,
            keep_logs: false,
            audio_skip_confirm_pc_to_phone: true,
            paused: true,
            pause_until: 1_800_003_600,
            log_dir: PathBuf::from(r"E:\Logs"),
            main_window_rect: Some((-1200, 40, 1000, 700)),
            window_maximized: true,
            last_page: "Timeline".into(),
            last_settings: "Camera".into(),
            settings_open: true,
            timeline_days: "20000:1,19999:0".into(),
            version: SETTINGS_VERSION,
            extra: vec![("future_key".into(), "7".into())],
            save_blocked: false,
            unsaved: false,
            perms_moved: false,
        };
        s.save(&path).unwrap();
        assert_eq!(Settings::load(&path), s);
        // Separators inside an app name do not break the file.
        let odd = Settings {
            notify_apps: vec![(
                "com.x".into(),
                "Tab	here
new"
                .into(),
                true,
            )],
            ..Settings::default()
        };
        odd.save(&path).unwrap();
        assert_eq!(
            Settings::load(&path).notify_apps,
            [("com.x".to_owned(), "Tab here new".to_owned(), true)]
        );
        std::fs::write(
            &path,
            "garbage\nuniversal_clipboard=maybe\nauto_accept=off\nfuture_key=1\nmain_window_rect=1,2,x,4\n",
        )
        .unwrap();
        let t = Settings::load(&path);
        assert_eq!(t.main_window_rect, None, "a malformed rect is ignored");
        assert!(!t.universal_clipboard);
        assert!(!t.auto_accept);
        assert_eq!(
            Settings::load(&dir.join("missing.txt")),
            Settings {
                log_dir: dir.join("logs"),
                ..Settings::default()
            }
        );
    }

    #[test]
    fn own_toast_time_round_trips_and_old_files_keep_two_minutes() {
        let d = Settings::default();
        assert!(d.note_expire);
        assert_eq!(d.note_expire_after, 1);
        let dir = mig_dir("note-expire");
        let path = dir.join("settings.txt");
        let s = Settings {
            note_expire: false,
            note_expire_after: 2,
            ..Settings::default()
        };
        s.save(&path).unwrap();
        let back = Settings::load(&path);
        assert!(!back.note_expire);
        assert_eq!(back.note_expire_after, 2);
        std::fs::write(&path, "note_expire_after=7\n").unwrap();
        assert_eq!(Settings::load(&path).note_expire_after, 1);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
