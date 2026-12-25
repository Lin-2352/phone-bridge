//! Phone notifications as toasts: what to show for a notification under the
//! user's settings, and which toasts belong to which phone notification.
//! Pure (no Win32), so it is tested on every platform.

use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
};

use pb_identity::PeerId;
use pb_protocol::control::{Notification, NotifyActionKind};
use pb_transport::notify::key_hash;

use crate::{
    settings::Settings,
    toast_xml::{args_with, is_long, ToastArgs, ToastCtx, ToastSpec},
};

pub struct Ctx {
    pub locked: bool,
    pub mirroring_focused: bool,
}

#[derive(Debug, PartialEq)]
pub struct Presentation {
    pub title: String,
    pub lines: Vec<String>,
    pub popup: bool,
    pub silent: bool,
    pub otp_label: Option<String>,
    pub show_picture: bool,
    /// Content held back because the PC is locked: shown in full once it is
    /// unlocked.
    pub hidden: bool,
}

/// Whether this toast hides content only because the PC is locked.
pub fn hidden_now(p: &Presentation) -> bool {
    p.hidden
}

/// What a toast shows for `n`, or `None` when it must not appear at all.
pub fn present(n: &Notification, s: &Settings, ctx: &Ctx) -> Option<Presentation> {
    let muted = s
        .notify_apps
        .iter()
        .any(|(pkg, _, muted)| *muted && *pkg == n.package);
    if !s.notify_enabled || muted {
        return None;
    }
    let code_digits = (!n.otp.is_empty()).then(|| format!("Copy {}", n.otp));
    let code_hidden = (!n.otp.is_empty()).then(|| "Copy code".to_owned());
    // Locked: hidden in "hide when locked" mode, and always for notifications
    // the app marks private (lock-screen privacy), whatever the mode.
    let hidden = ctx.locked && (s.notify_content == 1 || n.private);
    let (title, lines, otp_label, show_picture) = if hidden {
        let app = if n.app_name.is_empty() {
            &n.package
        } else {
            &n.app_name
        };
        (
            app.clone(),
            vec!["New notification".to_owned()],
            code_hidden,
            false,
        )
    } else if s.notify_content == 2 {
        (n.title.clone(), Vec::new(), code_hidden, false)
    } else {
        let lines = if n.lines.is_empty() {
            vec![n.text.clone()]
        } else {
            n.lines.clone()
        };
        (n.title.clone(), lines, code_digits, true)
    };
    let (mut popup, mut silent) = match s.notify_sound {
        1 => (true, false),
        2 => (false, true),
        _ => (!n.quiet, n.quiet),
    };
    popup &= !(ctx.locked && !s.notify_lock_screen);
    popup &= !(ctx.mirroring_focused && s.notify_quiet_mirroring);
    if n.call && popup {
        silent = false;
    }
    Some(Presentation {
        title,
        lines,
        popup,
        silent,
        otp_label,
        show_picture,
        hidden,
    })
}

/// The toast tag for one phone notification (Windows allows 64 characters).
/// The `tray.log` line for a mirrored notification: the key's hash only, never the app's package.
pub fn posted_log_line(_package: &str, key: &str) -> String {
    format!("NOTIFY posted key={}", key_hash(key))
}

/// The log line for a toast cleared on this PC: the key's hash only, like [`posted_log_line`].
pub fn cleared_log_line(key: &str) -> String {
    format!(
        "NOTIFY cleared on this PC key={} (listed, then gone before its expiry): dismissing it on the phone",
        key_hash(key)
    )
}

/// Apps kept for the per-app switches in Settings.
pub const MAX_APPS: usize = 200;

/// Remembers an app that posted, for the per-app switches. True when the list changed (so it is saved).
/// Nothing is kept while mirroring is off. Over [`MAX_APPS`] the oldest app that is not muted goes.
pub fn remember_app(
    apps: &mut Vec<(String, String, bool)>,
    mirroring: bool,
    package: &str,
    name: &str,
) -> bool {
    if !mirroring || package.is_empty() || apps.iter().any(|(p, _, _)| p == package) {
        return false;
    }
    if apps.len() >= MAX_APPS {
        let Some(i) = apps.iter().position(|(_, _, muted)| !muted) else {
            return false;
        };
        apps.remove(i);
    }
    apps.push((package.to_owned(), name.to_owned(), false));
    true
}

pub fn tag(peer: &PeerId, key: &str) -> String {
    key_hash(&format!("{peer}|{key}"))
}

/// The toast group: stable for a key, so an update whose title or
/// conversation changed still replaces the same toast (Windows identifies a
/// toast by tag and group together).
pub fn group(peer: &PeerId, n: &Notification) -> String {
    key_hash(&format!("{peer}|group|{}", n.key))
}

/// Which of the app's buttons takes a typed reply.
pub fn reply_index(n: &Notification) -> Option<u32> {
    n.actions.iter().position(|a| a.reply).map(|i| i as u32)
}

/// The toast for `n`. A `refresh` (at unlock) replaces the one shown, without a pop-up or a sound.
pub fn toast(
    n: &Notification,
    p: &Presentation,
    peer: &PeerId,
    app: &str,
    logo: Option<PathBuf>,
    picture: Option<PathBuf>,
    refresh: bool,
) -> ToastSpec {
    let tag = tag(peer, &n.key);
    let reply = reply_index(n);
    let ctx = ToastCtx::of(peer.to_string(), n, reply);
    let a = |args: ToastArgs| args_with(&args, &ctx);
    let mut buttons = Vec::new();
    if let Some(label) = &p.otp_label {
        buttons.push((label.clone(), a(ToastArgs::CopyOtp { tag: tag.clone() })));
    }
    for (i, act) in n.actions.iter().enumerate() {
        if !act.reply && !act.label.is_empty() {
            let (tag, index) = (tag.clone(), i as u32);
            buttons.push((act.label.clone(), a(ToastArgs::Button { tag, index })));
        }
    }
    if is_long(&p.lines) {
        buttons.push((
            "Read in full".into(),
            a(ToastArgs::Full { tag: tag.clone() }),
        ));
    }
    if n.call {
        // Answer and Decline are the dialer's own buttons, above.
        buttons.push(("Silence".into(), a(ToastArgs::Silence { tag: tag.clone() })));
    }
    ToastSpec {
        group: group(peer, n),
        attribution: app.to_owned(),
        title: p.title.clone(),
        lines: p.lines.clone(),
        logo,
        picture: picture.filter(|_| p.show_picture),
        when_ms: n.when_ms,
        launch: a(ToastArgs::Open { tag: tag.clone() }),
        buttons,
        reply: reply.map(|_| {
            (
                format!("Reply to {}", p.title),
                a(ToastArgs::Reply { tag: tag.clone() }),
            )
        }),
        menu: vec![(
            format!("Stop showing from {app}"),
            a(ToastArgs::Mute { tag: tag.clone() }),
        )],
        popup: p.popup && !refresh,
        silent: p.silent || refresh,
        call: n.call,
        tag,
    }
}

/// What a click on a phone notification's toast does.
#[derive(Debug, PartialEq)]
pub enum Click {
    Nothing,
    /// To the phone: what to do, which of the app's buttons, the typed reply.
    Send(NotifyActionKind, u32, String),
    CopyCode,
    /// Codes are kept in memory only: gone after a restart until the phone sends the notification again.
    CodeGone,
    Mute,
}

pub fn click(
    a: &ToastArgs,
    e: &Entry,
    reply_index: Option<u32>,
    typed: Option<String>,
    open_on_phone: bool,
) -> Click {
    use NotifyActionKind as K;
    let plain = |kind| Click::Send(kind, 0, String::new());
    match a {
        ToastArgs::Open { .. } if open_on_phone => plain(K::Open),
        ToastArgs::Button { index, .. } => Click::Send(K::Button, *index, String::new()),
        ToastArgs::Reply { .. } => match (reply_index, typed.filter(|t| !t.trim().is_empty())) {
            (Some(i), Some(text)) => Click::Send(K::Reply, i, text),
            _ => Click::Nothing,
        },
        ToastArgs::Silence { .. } => plain(K::Silence),
        ToastArgs::CopyOtp { .. } if e.otp.is_empty() => Click::CodeGone,
        ToastArgs::CopyOtp { .. } => Click::CopyCode,
        ToastArgs::Mute { .. } => Click::Mute,
        // Nothing here goes to the phone.
        ToastArgs::Open { .. } | ToastArgs::CopyText { .. } | ToastArgs::Full { .. } => {
            Click::Nothing
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub peer: PeerId,
    pub key: String,
    pub package: String,
    pub otp: String,
}

/// Checks a toast may be missing from Windows' history before it is given
/// up as never kept (notifications off for the app, or not kept in the
/// notification centre).
const MAX_MISSES: u8 = 3;

const HISTORY_CAP: usize = 20;

/// Absence this close to a toast's expiry is the expiry: Windows read its clock for the deadline before we did.
const EXPIRY_MARGIN: std::time::Duration = std::time::Duration::from_secs(10);

struct Shown {
    entry: Entry,
    /// Seen in Windows' history: only then does its absence mean the user
    /// cleared it.
    seen: bool,
    misses: u8,
    /// Insertion order: higher is newer.
    seq: u64,
    /// Windows no longer holds the toast and nobody cleared it (it expired, or was pushed out): kept for Home and
    /// for the phone's own removal, and never reported.
    lapsed: bool,
    /// When Windows removes it by itself (the toast's expiry): missing after this is not a clear.
    expires_at: Option<std::time::Instant>,
    /// The notification's content (in memory only), so Home can present it
    /// again under the current settings. Dropped with the entry.
    note: Option<Box<Notification>>,
}

/// A notification for `tag` is a new Timeline event: not a refresh at
/// unlock, and not an update or re-send of a toast already shown.
/// A notification posted before the newest one History already had for this phone at start: the sync at every start
/// sends those again. `when_ms` is the phone's time of posting (0: unknown), `newest` is Unix seconds.
pub fn from_before(when_ms: i64, newest: Option<u64>) -> bool {
    newest.is_some_and(|at| {
        u64::try_from(when_ms).is_ok_and(|w| w > 0 && w < at.saturating_mul(1000))
    })
}

pub fn is_new_event(m: &Mirror, tag: &str, refresh: bool) -> bool {
    !refresh && m.get(tag).is_none()
}

/// Toasts currently shown for phone notifications, by tag.
#[derive(Default)]
pub struct Mirror {
    by_tag: HashMap<String, Shown>,
    next_seq: u64,
}

impl Mirror {
    fn bump(&mut self) -> u64 {
        self.next_seq += 1;
        self.next_seq
    }

    pub fn insert(&mut self, tag: String, e: Entry) {
        let seq = self.bump();
        self.by_tag.insert(
            tag,
            Shown {
                entry: e,
                // A toast shown again must be listed by Windows again before its absence means a clear (seen on
                // the device: one shown again was dismissed on the phone 30 ms later).
                seen: false,
                misses: 0,
                seq,
                note: None,
                expires_at: None,
                lapsed: false,
            },
        );
    }

    /// When the toast for `tag` expires (Windows then removes it by itself).
    pub fn set_expiry(&mut self, tag: &str, at: std::time::Instant) {
        if let Some(s) = self.by_tag.get_mut(tag) {
            s.expires_at = Some(at);
        }
    }

    /// An entry rebuilt from the notification centre at start.
    /// `expires_at`: when Windows removes it by itself; unknown means its absence is never reported as a clear.
    pub fn restore(&mut self, tag: String, e: Entry, expires_at: Option<std::time::Instant>) {
        let seq = self.bump();
        self.by_tag.insert(
            tag,
            Shown {
                entry: e,
                seen: true,
                misses: 0,
                seq,
                note: None,
                lapsed: false,
                expires_at: Some(expires_at.unwrap_or_else(std::time::Instant::now)),
            },
        );
    }

    pub fn get(&self, tag: &str) -> Option<&Entry> {
        self.by_tag.get(tag).map(|s| &s.entry)
    }

    /// The toast was clicked: Windows removes it, which is not a clear.
    pub fn unsee(&mut self, tag: &str) {
        if let Some(s) = self.by_tag.get_mut(tag) {
            s.seen = false;
            s.misses = 0;
        }
    }

    pub fn remove_key(&mut self, peer: &PeerId, key: &str) -> Option<String> {
        let t = tag(peer, key);
        self.by_tag.remove(&t).map(|_| t)
    }

    /// Keep `peer`'s toasts whose keys are in `live`; returns the tags removed.
    pub fn retain_live(&mut self, peer: &PeerId, live: &[String]) -> Vec<String> {
        let live: HashSet<&str> = live.iter().map(String::as_str).collect();
        self.take(|e| e.peer == *peer && !live.contains(e.key.as_str()))
    }

    pub fn remove_peer(&mut self, peer: &PeerId) -> Vec<String> {
        self.take(|e| e.peer == *peer)
    }

    pub fn remove_package(&mut self, package: &str) -> Vec<String> {
        self.take(|e| e.package == package)
    }

    /// Entries the user cleared from the notification centre: seen in
    /// Windows' history before and missing now. Each is reported once.
    /// Entries never seen there are dropped quietly after a few checks.
    pub fn vanished(&mut self, history: &HashSet<String>) -> Vec<Entry> {
        let mut gone = Vec::new();
        let mut drop = Vec::new();
        let now = std::time::Instant::now();
        // Windows keeps at most 20 toasts per app: at the cap, a missing one was pushed out.
        let at_cap = history.len() >= HISTORY_CAP;
        for (t, s) in &mut self.by_tag {
            if history.contains(t) {
                s.seen = true;
                s.lapsed = false;
            } else if s.lapsed {
            } else if s.expires_at.is_some_and(|at| now + EXPIRY_MARGIN >= at) {
                // Windows removed it when it expired: nobody cleared it.
                s.lapsed = true;
            } else if at_cap {
                s.lapsed = true;
            } else if s.seen {
                gone.push(t.clone());
            } else {
                s.misses += 1;
                if s.misses >= MAX_MISSES {
                    drop.push(t.clone());
                }
            }
        }
        for t in drop {
            self.by_tag.remove(&t);
        }
        gone.iter()
            .filter_map(|t| self.by_tag.remove(t).map(|s| s.entry))
            .collect()
    }

    /// Whether any toast is still in Windows' hands, so that looking at its history can tell something.
    pub fn watching(&self) -> bool {
        self.by_tag.values().any(|s| !s.lapsed)
    }

    /// Keeps the notification's content beside its entry (in memory only),
    /// so Home can present it again under the current settings.
    pub fn set_note(&mut self, tag: &str, n: Notification) {
        if let Some(s) = self.by_tag.get_mut(tag) {
            s.note = Some(Box::new(n));
        }
    }

    /// The `n` most recently mirrored entries, newest first.
    pub fn recent(&self, n: usize) -> Vec<&Entry> {
        let mut v: Vec<&Shown> = self.by_tag.values().collect();
        v.sort_by_key(|s| std::cmp::Reverse(s.seq));
        v.into_iter().take(n).map(|s| &s.entry).collect()
    }

    /// The content kept for `e` by `set_note` (none for restored toasts).
    pub fn note(&self, e: &Entry) -> Option<&Notification> {
        self.by_tag.get(&tag(&e.peer, &e.key))?.note.as_deref()
    }

    /// The kept content of `peer`'s notifications, newest first; none while no phone is shown.
    pub fn notes_of(&self, peer: Option<PeerId>) -> Vec<Notification> {
        self.recent(usize::MAX)
            .into_iter()
            .filter(|e| Some(e.peer) == peer)
            .filter_map(|e| self.note(e).cloned())
            .collect()
    }

    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        self.by_tag.is_empty()
    }

    /// Each phone that has toasts here, once.
    pub fn peers(&self) -> Vec<PeerId> {
        let set: HashSet<PeerId> = self.by_tag.values().map(|s| s.entry.peer).collect();
        set.into_iter().collect()
    }

    fn take(&mut self, drop: impl Fn(&Entry) -> bool) -> Vec<String> {
        let tags: Vec<String> = self
            .by_tag
            .iter()
            .filter(|(_, s)| drop(&s.entry))
            .map(|(t, _)| t.clone())
            .collect();
        for t in &tags {
            self.by_tag.remove(t);
        }
        tags
    }
}

/// Clear a copied one-time code only if the clipboard still holds exactly
/// it (nothing was copied since), so newer text is never wiped.
pub fn otp_should_clear(set_seq: u32, now_seq: u32, now_text: Option<&str>, code: &str) -> bool {
    set_seq == now_seq && now_text == Some(code)
}

/// What the 60 s timer of a copied one-time code does now.
#[derive(Debug, PartialEq, Eq)]
pub enum Otp {
    Clear,
    /// The clipboard could not be read: the code stays pending.
    Retry,
    /// Something else is on the clipboard: there is nothing of ours to clear.
    Drop,
}

/// `now_text` is `Err` when the clipboard could not be read.
pub fn otp_step(set_seq: u32, now_seq: u32, now_text: Result<Option<&str>, ()>, code: &str) -> Otp {
    match now_text {
        Err(()) if set_seq == now_seq => Otp::Retry,
        Ok(t) if otp_should_clear(set_seq, now_seq, t, code) => Otp::Clear,
        _ => Otp::Drop,
    }
}

/// What brings a one-time code that could not be cleared back to be tried.
#[derive(Debug, PartialEq, Eq)]
pub enum OtpWait {
    Timer,
    Unlock,
}

/// A locked PC's clipboard can't be opened.
pub fn otp_wait(locked: bool) -> OtpWait {
    if locked {
        OtpWait::Unlock
    } else {
        OtpWait::Timer
    }
}

#[cfg(test)]
mod tests {

    /// A notification key names its app and often its conversation (Part 12, C4): tray.log gets its hash only.
    /// Every app that ever posted was kept, and settings.txt was saved for each new one, also with mirroring off
    /// (Part 12, S3). The list is capped; a muted app (a choice the person made) is never the one let go.
    #[test]
    fn the_app_list_is_bounded_and_keeps_muted_apps() {
        let mut apps: Vec<(String, String, bool)> = Vec::new();
        assert!(
            !remember_app(&mut apps, false, "a.off", "Off"),
            "mirroring off: nothing kept"
        );
        assert!(remember_app(&mut apps, true, "a.muted", "Muted"));
        apps[0].2 = true;
        for i in 0..MAX_APPS + 5 {
            remember_app(&mut apps, true, &format!("p{i}"), "x");
        }
        assert_eq!(apps.len(), MAX_APPS);
        assert!(apps.iter().any(|(p, _, m)| p == "a.muted" && *m));
        assert!(
            !remember_app(&mut apps, true, "a.muted", "Muted"),
            "known: nothing to save"
        );
        assert!(!remember_app(&mut apps, true, "", "No package"));
    }

    #[test]
    fn cleared_log_line_has_no_raw_key() {
        let line = cleared_log_line("0|com.example.chat|7|alice|10123");
        assert!(
            !line.contains("com.example") && !line.contains("alice"),
            "{line}"
        );
        assert!(line.starts_with("NOTIFY cleared on this PC key="));
    }

    #[test]
    fn posted_log_line_has_no_package() {
        let line = posted_log_line("com.example.bank", "key-1");
        assert!(!line.contains("com.example"), "{line}");
        assert!(line.starts_with("NOTIFY posted key="));
    }

    use pb_identity::Identity;

    use super::*;

    fn action(label: &str, reply: bool) -> pb_protocol::control::NotifyActionDesc {
        pb_protocol::control::NotifyActionDesc {
            label: label.into(),
            reply,
        }
    }

    #[test]
    fn a_calls_toast_has_the_dialers_buttons_then_relays_and_a_refresh_is_quiet() {
        let n = Notification {
            key: "k".into(),
            package: "com.dialer".into(),
            title: "Ana".into(),
            call: true,
            actions: vec![
                action("Answer", false),
                action("Write", true),
                action("", false),
            ],
            ..Default::default()
        };
        let p = Presentation {
            title: "Ana".into(),
            lines: vec!["x".repeat(200)],
            popup: true,
            silent: false,
            otp_label: Some("Copy 123456".into()),
            show_picture: false,
            hidden: false,
        };
        let make = |refresh| {
            toast(
                &n,
                &p,
                &peer(1),
                "Phone",
                None,
                Some("a.jpg".into()),
                refresh,
            )
        };
        let t = make(false);
        let labels: Vec<_> = t.buttons.iter().map(|(l, _)| l.as_str()).collect();
        assert_eq!(labels, ["Copy 123456", "Answer", "Read in full", "Silence"]);
        assert_eq!(t.reply.as_ref().unwrap().0, "Reply to Ana");
        assert_eq!(t.picture, None, "held back by the settings");
        assert!(t.popup && !t.silent && t.call);
        // Every button names this toast, and the reply goes to the app's own reply action.
        for (_, args) in t.buttons.iter().chain(&t.reply).chain(&t.menu) {
            assert_eq!(crate::toast_xml::parse_args(args).unwrap().tag(), t.tag);
            assert_eq!(crate::toast_xml::parse_ctx(args).unwrap().reply, Some(1));
            assert!(
                !args.contains("123456"),
                "a code never reaches Windows' history"
            );
        }
        let again = make(true);
        assert!(!again.popup && again.silent);
        assert_eq!(again.tag, t.tag, "replaces the one shown");
    }

    #[test]
    fn a_click_sends_the_phone_only_what_was_asked() {
        use NotifyActionKind as K;
        let e = entry(peer(1), "k", "p");
        let tag = String::from("t");
        let go = |a: ToastArgs, reply: Option<&str>, open| {
            click(&a, &e, Some(2), reply.map(str::to_owned), open)
        };
        let open = ToastArgs::Open { tag: tag.clone() };
        assert_eq!(
            go(open.clone(), None, true),
            Click::Send(K::Open, 0, String::new())
        );
        assert_eq!(go(open, None, false), Click::Nothing);
        let button = ToastArgs::Button {
            tag: tag.clone(),
            index: 3,
        };
        assert_eq!(
            go(button, None, false),
            Click::Send(K::Button, 3, String::new())
        );
        let reply = ToastArgs::Reply { tag: tag.clone() };
        assert_eq!(
            go(reply.clone(), Some("hi"), false),
            Click::Send(K::Reply, 2, "hi".into())
        );
        assert_eq!(go(reply.clone(), Some("  "), false), Click::Nothing);
        assert_eq!(
            click(&reply, &e, None, Some("hi".into()), false),
            Click::Nothing
        );
        assert_eq!(
            go(ToastArgs::Mute { tag: tag.clone() }, None, false),
            Click::Mute
        );
        let copy = ToastArgs::CopyOtp { tag };
        let with = |otp: &str| Entry {
            otp: otp.into(),
            ..e.clone()
        };
        assert_eq!(
            click(&copy, &with("123456"), None, None, false),
            Click::CopyCode
        );
        assert_eq!(click(&copy, &with(""), None, None, false), Click::CodeGone);
    }

    fn peer(seed: u8) -> PeerId {
        Identity::from_seed([seed; 32]).peer_id()
    }

    fn note() -> Notification {
        Notification {
            key: "k1".into(),
            package: "com.whatsapp".into(),
            app_name: "WhatsApp".into(),
            title: "Mom".into(),
            text: "Your code is 482913".into(),
            conversation: "Mom".into(),
            lines: vec!["Mom: hi".into(), "Mom: Your code is 482913".into()],
            otp: "482913".into(),
            picture: vec![1],
            ..Default::default()
        }
    }

    const OPEN: Ctx = Ctx {
        locked: false,
        mirroring_focused: false,
    };
    const LOCKED: Ctx = Ctx {
        locked: true,
        mirroring_focused: false,
    };

    #[test]
    fn private_is_hidden_while_locked_even_in_full_mode() {
        let n = Notification {
            private: true,
            ..note()
        };
        let s = Settings {
            notify_content: 0,
            notify_lock_screen: true,
            ..Default::default()
        };
        let p = present(&n, &s, &LOCKED).unwrap();
        assert_eq!(p.title, "WhatsApp");
        assert_eq!(p.lines, ["New notification"]);
        assert!(hidden_now(&p));
    }

    #[test]
    fn private_shows_content_when_unlocked() {
        let n = Notification {
            private: true,
            ..note()
        };
        let p = present(&n, &Settings::default(), &OPEN).unwrap();
        assert_eq!(p.title, "Mom");
        assert!(!hidden_now(&p));
    }

    #[test]
    fn hidden_presentation_is_flagged() {
        assert!(hidden_now(
            &present(&note(), &Settings::default(), &LOCKED).unwrap()
        ));
        assert!(!hidden_now(
            &present(&note(), &Settings::default(), &OPEN).unwrap()
        ));
        let sender_only = Settings {
            notify_content: 2,
            ..Default::default()
        };
        // Sender-only is the user's choice, not a lock: nothing to refresh.
        assert!(!hidden_now(&present(&note(), &sender_only, &OPEN).unwrap()));
    }

    #[test]
    fn muted_app_is_not_shown() {
        let s = Settings {
            notify_apps: vec![("com.whatsapp".into(), "WhatsApp".into(), true)],
            ..Default::default()
        };
        assert_eq!(present(&note(), &s, &OPEN), None);
    }

    #[test]
    fn disabled_shows_nothing() {
        let s = Settings {
            notify_enabled: false,
            ..Default::default()
        };
        assert_eq!(present(&note(), &s, &OPEN), None);
    }

    #[test]
    fn default_unlocked_shows_content() {
        let p = present(&note(), &Settings::default(), &OPEN).unwrap();
        assert_eq!(p.title, "Mom");
        assert_eq!(p.lines, ["Mom: hi", "Mom: Your code is 482913"]);
        assert_eq!(p.otp_label.as_deref(), Some("Copy 482913"));
        assert!(p.show_picture && p.popup && !p.silent);
    }

    #[test]
    fn locked_hides_content_in_default_mode() {
        let p = present(&note(), &Settings::default(), &LOCKED).unwrap();
        assert_eq!(p.title, "WhatsApp");
        assert_eq!(p.lines, ["New notification"]);
        assert_eq!(p.otp_label.as_deref(), Some("Copy code"));
        assert!(!p.show_picture);
    }

    #[test]
    fn full_mode_shows_content_even_when_locked() {
        let s = Settings {
            notify_content: 0,
            notify_lock_screen: true,
            ..Default::default()
        };
        let p = present(&note(), &s, &LOCKED).unwrap();
        assert_eq!(p.title, "Mom");
        assert!(p.show_picture && p.popup);
    }

    #[test]
    fn sender_only_never_shows_text_or_code_digits() {
        let s = Settings {
            notify_content: 2,
            ..Default::default()
        };
        let p = present(&note(), &s, &OPEN).unwrap();
        assert_eq!(p.title, "Mom");
        assert!(p.lines.is_empty());
        assert!(!p.show_picture);
        assert_eq!(p.otp_label.as_deref(), Some("Copy code"));
    }

    #[test]
    fn text_is_used_when_there_are_no_lines() {
        let n = Notification {
            lines: vec![],
            ..note()
        };
        let p = present(&n, &Settings::default(), &OPEN).unwrap();
        assert_eq!(p.lines, ["Your code is 482913"]);
    }

    #[test]
    fn follow_phone_keeps_quiet_ones_quiet() {
        let n = Notification {
            quiet: true,
            ..note()
        };
        let p = present(&n, &Settings::default(), &OPEN).unwrap();
        assert!(!p.popup && p.silent);
    }

    #[test]
    fn always_alert_overrides_phone_quiet() {
        let n = Notification {
            quiet: true,
            ..note()
        };
        let s = Settings {
            notify_sound: 1,
            ..Default::default()
        };
        let p = present(&n, &s, &OPEN).unwrap();
        assert!(p.popup && !p.silent);
    }

    #[test]
    fn always_quiet_never_pops_up() {
        let s = Settings {
            notify_sound: 2,
            ..Default::default()
        };
        let p = present(&note(), &s, &OPEN).unwrap();
        assert!(!p.popup && p.silent);
    }

    #[test]
    fn lock_screen_off_suppresses_popup_while_locked() {
        let p = present(&note(), &Settings::default(), &LOCKED).unwrap();
        assert!(!p.popup);
        let s = Settings {
            notify_lock_screen: true,
            ..Default::default()
        };
        assert!(present(&note(), &s, &LOCKED).unwrap().popup);
    }

    #[test]
    fn mirroring_focus_suppresses_popup() {
        let ctx = Ctx {
            locked: false,
            mirroring_focused: true,
        };
        assert!(!present(&note(), &Settings::default(), &ctx).unwrap().popup);
        let s = Settings {
            notify_quiet_mirroring: false,
            ..Default::default()
        };
        assert!(present(&note(), &s, &ctx).unwrap().popup);
    }

    #[test]
    fn a_popping_call_is_never_silent() {
        let n = Notification {
            call: true,
            quiet: false,
            ..note()
        };
        let p = present(&n, &Settings::default(), &OPEN).unwrap();
        assert!(p.popup && !p.silent);
    }

    #[test]
    fn tags_are_stable_and_16_hex() {
        let t = tag(&peer(1), "k1");
        assert_eq!(t, tag(&peer(1), "k1"));
        assert_eq!(t.len(), 16);
        assert!(t.bytes().all(|b| b.is_ascii_hexdigit()));
        assert_ne!(t, tag(&peer(2), "k1"));
        assert_ne!(t, tag(&peer(1), "k2"));
    }

    #[test]
    fn group_is_stable_for_a_key() {
        // Windows identifies a toast by tag and group: an update whose title
        // or conversation changed must still replace the same toast.
        let a = note();
        let b = Notification {
            title: "Family (2 messages)".into(),
            conversation: "Family (2 messages)".into(),
            ..note()
        };
        assert_eq!(group(&peer(1), &a), group(&peer(1), &b));
        let other = Notification {
            key: "k2".into(),
            ..note()
        };
        assert_ne!(group(&peer(1), &a), group(&peer(1), &other));
        assert_eq!(group(&peer(1), &a).len(), 16);
    }

    fn entry(p: PeerId, key: &str, package: &str) -> Entry {
        Entry {
            peer: p,
            key: key.into(),
            package: package.into(),
            otp: String::new(),
        }
    }

    #[test]
    fn only_a_notification_not_shown_yet_is_a_new_event() {
        let mut m = Mirror::default();
        let a = tag(&peer(1), "a");
        assert!(is_new_event(&m, &a, false));
        assert!(!is_new_event(&m, &a, true), "a refresh at unlock is old");
        m.insert(a.clone(), entry(peer(1), "a", "p"));
        // An update or quiet re-send with the same key: not new.
        assert!(!is_new_event(&m, &a, false));
        // Restored from the notification centre at start: not new.
        let b = tag(&peer(1), "b");
        m.restore(b.clone(), entry(peer(1), "b", "p"), None);
        assert!(!is_new_event(&m, &b, false));
        // Removed, then posted again: new.
        m.remove_key(&peer(1), "a");
        assert!(is_new_event(&m, &a, false));
    }

    /// Home lists the shown phone's notifications only.
    #[test]
    fn notifications_are_the_shown_phones_only() {
        let mut m = Mirror::default();
        for (p, k) in [(1, "a"), (2, "b")] {
            m.insert(tag(&peer(p), k), entry(peer(p), k, "p"));
            let mut n = note();
            n.key = k.into();
            m.set_note(&tag(&peer(p), k), n);
        }
        let keys = |p| -> Vec<String> { m.notes_of(p).into_iter().map(|n| n.key).collect() };
        assert_eq!(keys(Some(peer(1))), ["a"]);
        assert_eq!(keys(Some(peer(2))), ["b"]);
        assert!(keys(None).is_empty());
    }

    #[test]
    fn recent_is_newest_first_and_drops_content_with_the_entry() {
        let mut m = Mirror::default();
        for k in ["a", "b", "c"] {
            m.insert(tag(&peer(1), k), entry(peer(1), k, "p"));
            m.set_note(&tag(&peer(1), k), note());
        }
        // An update moves it to the top.
        m.insert(tag(&peer(1), "a"), entry(peer(1), "a", "p"));
        let keys: Vec<&str> = m.recent(10).iter().map(|e| e.key.as_str()).collect();
        assert_eq!(keys, ["a", "c", "b"]);
        assert_eq!(m.recent(2).len(), 2);
        // The update came without content: none is kept from before.
        assert!(m.note(m.recent(1)[0]).is_none());
        assert_eq!(m.note(m.recent(2)[1]), Some(&note()));
        m.remove_key(&peer(1), "c");
        assert!(m.recent(10).iter().all(|e| e.key != "c"));
        // A note for a tag that is not mirrored is ignored.
        m.set_note(&tag(&peer(1), "zz"), note());
        assert_eq!(m.recent(10).len(), 2);
    }

    #[test]
    fn retain_live_returns_stale_tags() {
        let mut m = Mirror::default();
        for k in ["a", "b", "c"] {
            m.insert(tag(&peer(1), k), entry(peer(1), k, "p"));
        }
        m.insert(tag(&peer(2), "a"), entry(peer(2), "a", "p"));
        let mut gone = m.retain_live(&peer(1), &["b".into()]);
        gone.sort();
        let mut want = vec![tag(&peer(1), "a"), tag(&peer(1), "c")];
        want.sort();
        assert_eq!(gone, want);
        assert!(m.get(&tag(&peer(1), "b")).is_some());
        assert!(
            m.get(&tag(&peer(2), "a")).is_some(),
            "other phones untouched"
        );
    }

    #[test]
    fn remove_key_returns_its_tag() {
        let mut m = Mirror::default();
        m.insert(tag(&peer(1), "a"), entry(peer(1), "a", "p"));
        assert_eq!(m.remove_key(&peer(1), "a"), Some(tag(&peer(1), "a")));
        assert_eq!(m.remove_key(&peer(1), "a"), None);
        assert!(m.is_empty());
    }

    #[test]
    fn unpair_removes_that_peers_toasts() {
        let mut m = Mirror::default();
        m.insert(tag(&peer(1), "a"), entry(peer(1), "a", "p"));
        m.insert(tag(&peer(2), "b"), entry(peer(2), "b", "p"));
        assert_eq!(m.remove_peer(&peer(1)), vec![tag(&peer(1), "a")]);
        assert!(m.get(&tag(&peer(1), "a")).is_none());
        assert!(m.get(&tag(&peer(2), "b")).is_some());
    }

    #[test]
    fn remove_package_removes_only_that_app() {
        let mut m = Mirror::default();
        m.insert(tag(&peer(1), "a"), entry(peer(1), "a", "com.noisy"));
        m.insert(tag(&peer(1), "b"), entry(peer(1), "b", "com.quiet"));
        assert_eq!(m.remove_package("com.noisy"), vec![tag(&peer(1), "a")]);
        assert!(m.get(&tag(&peer(1), "b")).is_some());
    }

    fn hist(tags: &[String]) -> HashSet<String> {
        tags.iter().cloned().collect()
    }

    /// Audit b1 (2026-12-01): Windows removes a mirrored toast when it expires (10 min, a call after 1). That is
    /// not the person clearing it, so the phone's notification must not be dismissed.
    #[test]
    fn an_expired_toast_is_not_a_clear() {
        let mut m = Mirror::default();
        let a = tag(&peer(1), "a");
        m.insert(a.clone(), entry(peer(1), "a", "p"));
        m.set_expiry(
            &a,
            std::time::Instant::now() - std::time::Duration::from_secs(1),
        );
        assert!(m.vanished(&hist(std::slice::from_ref(&a))).is_empty());
        // Gone from the notification centre after its expiry: dropped quietly, never reported.
        assert!(m.vanished(&HashSet::new()).is_empty());
        assert!(m.get(&a).is_some(), "kept for the phone's removal");
    }

    #[test]
    fn vanished_reports_cleared_toasts_once() {
        let mut m = Mirror::default();
        let (a, b) = (tag(&peer(1), "a"), tag(&peer(1), "b"));
        m.insert(a.clone(), entry(peer(1), "a", "p"));
        m.insert(b.clone(), entry(peer(1), "b", "p"));
        // Both were in the notification centre...
        assert!(m.vanished(&hist(&[a.clone(), b.clone()])).is_empty());
        // ...then the user cleared one.
        assert_eq!(
            m.vanished(&hist(std::slice::from_ref(&b))),
            vec![entry(peer(1), "a", "p")]
        );
        assert!(m.vanished(&hist(&[b])).is_empty());
    }

    #[test]
    fn never_seen_toasts_are_dropped_without_dismissing() {
        // Windows never kept it (notifications off for the app, or not in
        // the notification centre): never clear it on the phone.
        let mut m = Mirror::default();
        m.insert(tag(&peer(1), "a"), entry(peer(1), "a", "p"));
        for _ in 0..3 {
            assert!(m.vanished(&HashSet::new()).is_empty());
        }
        assert!(m.is_empty(), "given up after a few checks");
    }

    #[test]
    fn an_activated_toast_is_not_reported_as_cleared() {
        // Windows removes a toast when it is clicked; that is not a clear.
        let mut m = Mirror::default();
        let a = tag(&peer(1), "a");
        m.insert(a.clone(), entry(peer(1), "a", "p"));
        assert!(m.vanished(&hist(std::slice::from_ref(&a))).is_empty());
        m.unsee(&a);
        assert!(m.vanished(&HashSet::new()).is_empty());
        assert!(
            m.get(&a).is_some(),
            "still known, so the phone can remove it"
        );
    }

    #[test]
    fn a_key_is_found_after_its_toast_expired() {
        let mut m = Mirror::default();
        let a = tag(&peer(1), "a");
        m.insert(a.clone(), entry(peer(1), "a", "p"));
        assert!(m.vanished(&hist(std::slice::from_ref(&a))).is_empty());
        m.set_expiry(&a, std::time::Instant::now());
        assert!(m.vanished(&HashSet::new()).is_empty());
        assert_eq!(m.recent(5).len(), 1, "Home still lists it");
        assert!(!m.watching(), "nothing left to look for: the timer rests");
        assert!(
            m.vanished(&HashSet::new()).is_empty(),
            "and never reports it"
        );
        assert_eq!(
            m.remove_key(&peer(1), "a"),
            Some(a),
            "the phone's removal finds it"
        );
    }

    #[test]
    fn the_twenty_first_toast_clears_nothing() {
        let mut m = Mirror::default();
        let tags: Vec<String> = (0..21).map(|i| tag(&peer(1), &i.to_string())).collect();
        for (i, t) in tags.iter().enumerate().take(20) {
            m.insert(t.clone(), entry(peer(1), &i.to_string(), "p"));
        }
        assert!(m.vanished(&hist(&tags[..20])).is_empty());
        m.insert(tags[20].clone(), entry(peer(1), "20", "p"));
        // Windows pushed the oldest out to keep twenty.
        assert!(m.vanished(&hist(&tags[1..])).is_empty());
        assert!(m.get(&tags[0]).is_some());
        // One cleared later makes room; the pushed-out one still was not cleared by anyone.
        assert_eq!(
            m.vanished(&hist(&tags[2..])),
            vec![entry(peer(1), "1", "p")]
        );
    }

    /// A burst: the oldest is pushed out before Windows' history was ever looked at.
    #[test]
    fn one_pushed_out_before_the_first_look_is_kept() {
        let mut m = Mirror::default();
        let tags: Vec<String> = (0..21).map(|i| tag(&peer(1), &i.to_string())).collect();
        for (i, t) in tags.iter().enumerate() {
            m.insert(t.clone(), entry(peer(1), &i.to_string(), "p"));
        }
        for _ in 0..5 {
            assert!(m.vanished(&hist(&tags[1..])).is_empty());
        }
        assert!(m.get(&tags[0]).is_some());
    }

    #[test]
    fn one_from_before_the_last_run_is_not_new() {
        let newest = Some(1_000);
        assert!(from_before(999_000, newest));
        assert!(
            !from_before(1_001_000, newest),
            "one that came while Relay was closed gets in"
        );
        assert!(!from_before(0, newest), "no time: taken as new");
        assert!(!from_before(999_000, None), "nothing in History yet");
    }

    #[test]
    fn peers_lists_each_phone_once() {
        let mut m = Mirror::default();
        m.insert(tag(&peer(1), "a"), entry(peer(1), "a", "p"));
        m.insert(tag(&peer(1), "b"), entry(peer(1), "b", "p"));
        m.insert(tag(&peer(2), "a"), entry(peer(2), "a", "p"));
        let mut ps = m.peers();
        ps.sort();
        let mut want = vec![peer(1), peer(2)];
        want.sort();
        assert_eq!(ps, want);
    }

    #[test]
    fn restored_entries_count_as_seen() {
        // Rebuilt from the notification centre at start: already there.
        let mut m = Mirror::default();
        let a = tag(&peer(1), "a");
        let later = std::time::Instant::now() + std::time::Duration::from_secs(300);
        m.restore(a.clone(), entry(peer(1), "a", "p"), Some(later));
        assert_eq!(m.vanished(&HashSet::new()), vec![entry(peer(1), "a", "p")]);
    }

    /// Seen on the device 2026-12-01 (tray.log t=1396.46): a notification shown again 600 s later was dismissed on
    /// the phone 30 ms after, because the new toast inherited "seen" before Windows listed it.
    #[test]
    fn a_toast_shown_again_must_be_seen_again_before_absence_is_a_clear() {
        let mut m = Mirror::default();
        let a = tag(&peer(1), "a");
        m.insert(a.clone(), entry(peer(1), "a", "p"));
        assert!(m.vanished(&hist(std::slice::from_ref(&a))).is_empty());
        m.insert(a.clone(), entry(peer(1), "a", "p"));
        assert!(
            m.vanished(&HashSet::new()).is_empty(),
            "a fresh toast not listed yet is not a clear"
        );
        assert!(m.vanished(&hist(std::slice::from_ref(&a))).is_empty());
        assert_eq!(m.vanished(&HashSet::new()), vec![entry(peer(1), "a", "p")]);
    }

    /// Windows' own clock for the expiry was read before ours: absence just before our deadline is the expiry too.
    #[test]
    fn absence_just_before_the_expiry_is_not_a_clear() {
        let mut m = Mirror::default();
        let a = tag(&peer(1), "a");
        m.insert(a.clone(), entry(peer(1), "a", "p"));
        assert!(m.vanished(&hist(std::slice::from_ref(&a))).is_empty());
        m.set_expiry(
            &a,
            std::time::Instant::now() + std::time::Duration::from_secs(3),
        );
        assert!(m.vanished(&HashSet::new()).is_empty());
        assert!(m.get(&a).is_some(), "kept for the phone's removal");
    }

    /// A toast restored at start whose expiry cannot be read is never reported as cleared.
    #[test]
    fn an_entry_restored_with_an_unknown_expiry_is_never_reported() {
        let mut m = Mirror::default();
        let a = tag(&peer(1), "a");
        m.restore(a.clone(), entry(peer(1), "a", "p"), None);
        assert!(m.vanished(&hist(std::slice::from_ref(&a))).is_empty());
        assert!(m.vanished(&HashSet::new()).is_empty());
    }

    #[test]
    fn otp_clear_only_if_unchanged() {
        assert!(otp_should_clear(7, 7, Some("482913"), "482913"));
        assert!(!otp_should_clear(7, 8, Some("482913"), "482913"));
        assert!(!otp_should_clear(7, 7, Some("other"), "482913"));
        assert!(!otp_should_clear(7, 7, None, "482913"));
    }

    #[test]
    fn an_unreadable_clipboard_is_tried_again() {
        assert_eq!(otp_step(7, 7, Err(()), "123456"), Otp::Retry);
        // It changed since: whatever is there is not the code, readable or not.
        assert_eq!(otp_step(7, 8, Err(()), "123456"), Otp::Drop);
        assert_eq!(otp_step(7, 7, Ok(Some("123456")), "123456"), Otp::Clear);
        assert_eq!(otp_step(7, 7, Ok(None), "123456"), Otp::Drop);
    }

    /// A locked PC's clipboard can't be opened: retrying every 5 s would only wake it.
    #[test]
    fn a_locked_pc_waits_for_the_unlock() {
        assert_eq!(otp_wait(true), OtpWait::Unlock);
        assert_eq!(otp_wait(false), OtpWait::Timer);
    }
}
