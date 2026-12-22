//! Toast XML and toast button arguments. Pure (no WinRT), so it is tested on
//! every platform. All notification text is untrusted and escaped here.

use std::path::PathBuf;

/// One toast. Each button is (label, arguments).
#[derive(Clone, Debug, Default)]
pub struct ToastSpec {
    pub tag: String,
    pub group: String,
    pub attribution: String,
    pub title: String,
    pub lines: Vec<String>,
    pub logo: Option<PathBuf>,
    pub picture: Option<PathBuf>,
    pub when_ms: i64,
    pub launch: String,
    pub buttons: Vec<(String, String)>,
    /// (placeholder, arguments of the Send button)
    pub reply: Option<(String, String)>,
    pub menu: Vec<(String, String)>,
    pub popup: bool,
    pub silent: bool,
    pub call: bool,
}

/// A toast whose text is longer than this is cut short by Windows, so it gets a "Read in full" button.
pub const LONG_TEXT: usize = 120;

/// Whether the lines add up to more than Windows shows of a toast.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn is_long(lines: &[String]) -> bool {
    lines.iter().map(|l| l.chars().count()).sum::<usize>() > LONG_TEXT
}

/// The full text of recent toasts whose text Windows cuts short, by tag: what clicking such a toast (or its "Read in
/// full" button) opens (ruling R10.2). A short text is never kept, and a tag shown again forgets its old text.
#[cfg_attr(not(windows), allow(dead_code))]
pub struct FullTexts {
    cap: usize,
    items: std::collections::VecDeque<(String, String, String)>,
}

#[cfg_attr(not(windows), allow(dead_code))]
impl FullTexts {
    pub const fn new(cap: usize) -> Self {
        Self {
            cap,
            items: std::collections::VecDeque::new(),
        }
    }

    pub fn remember(&mut self, tag: &str, title: &str, lines: &[String]) {
        self.items.retain(|(t, _, _)| t != tag);
        if !is_long(lines) {
            return;
        }
        self.items
            .push_back((tag.to_owned(), title.to_owned(), lines.join("\n")));
        while self.items.len() > self.cap {
            self.items.pop_front();
        }
    }

    /// The title and full text kept for `tag`.
    pub fn get(&self, tag: &str) -> Option<(&str, &str)> {
        self.items
            .iter()
            .find(|(t, _, _)| t == tag)
            .map(|(_, title, text)| (title.as_str(), text.as_str()))
    }
}

/// Windows shows at most this many buttons, including Send.
const MAX_BUTTONS: usize = 5;

/// How long a toast stays in the notification centre before Windows removes it. Relay's own toasts (files,
/// pairing, shared text) go after 2 minutes, a phone notification mirrored here after 10, a call after 1.
/// `own` is the person's choice for Relay's own toasts (see [`own_toast_secs`]); None: it stays until dismissed.
pub fn expiry_secs(s: &ToastSpec, own: Option<u64>) -> Option<u64> {
    if s.call {
        Some(60)
    } else if s.group == "pb" {
        own
    } else {
        Some(600)
    }
}

/// The times offered in Settings for Relay's own toasts.
pub const OWN_TOAST_SECS: [u64; 3] = [30, 120, 600];

/// Relay's own toasts: how long they stay with the switch `on` and the picked time. A time that is not offered is
/// the usual 2 minutes.
pub fn own_toast_secs(on: bool, choice: u8) -> Option<u64> {
    on.then(|| *OWN_TOAST_SECS.get(usize::from(choice)).unwrap_or(&120))
}

pub fn toast_xml(s: &ToastSpec) -> String {
    let mut x = format!(
        "<toast launch=\"{}\" displayTimestamp=\"{}\"",
        esc(&s.launch),
        iso8601(s.when_ms)
    );
    if s.call {
        x += " scenario=\"incomingCall\"";
    }
    x += "><visual><binding template=\"ToastGeneric\">";
    x += &format!("<text>{}</text>", esc(&s.title));
    if !s.lines.is_empty() {
        x += &format!("<text>{}</text>", esc(&s.lines.join("\n")));
    }
    if !s.attribution.is_empty() {
        x += &format!(
            "<text placement=\"attribution\">{}</text>",
            esc(&s.attribution)
        );
    }
    if let Some(logo) = &s.logo {
        x += &format!(
            "<image placement=\"appLogoOverride\" hint-crop=\"circle\" src=\"{}\"/>",
            esc(&file_uri(logo))
        );
    }
    if let Some(pic) = &s.picture {
        x += &format!("<image src=\"{}\"/>", esc(&file_uri(pic)));
    }
    x += "</binding></visual>";
    let mut actions = String::new();
    let mut room = MAX_BUTTONS;
    if let Some((placeholder, send)) = &s.reply {
        actions += &format!(
            "<input id=\"reply\" type=\"text\" placeHolderContent=\"{}\"/>",
            esc(placeholder)
        );
        actions += &format!(
            "<action content=\"Send\" arguments=\"{}\" hint-inputId=\"reply\"/>",
            esc(send)
        );
        room -= 1;
    }
    for (label, a) in s.buttons.iter().take(room) {
        actions += &format!(
            "<action content=\"{}\" arguments=\"{}\"/>",
            esc(label),
            esc(a)
        );
    }
    for (label, a) in &s.menu {
        actions += &format!(
            "<action content=\"{}\" arguments=\"{}\" placement=\"contextMenu\"/>",
            esc(label),
            esc(a)
        );
    }
    if !actions.is_empty() {
        x += &format!("<actions>{actions}</actions>");
    }
    if s.silent {
        x += "<audio silent=\"true\"/>";
    }
    x += "</toast>";
    x
}

/// Escape text for an XML attribute or element.
fn esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out += "&amp;",
            '<' => out += "&lt;",
            '>' => out += "&gt;",
            '"' => out += "&quot;",
            '\'' => out += "&apos;",
            // Characters XML 1.0 cannot carry at all.
            c if (c as u32) < 0x20 && !matches!(c, '\n' | '\r' | '\t') => {}
            '\u{FFFE}' | '\u{FFFF}' => {}
            c => out.push(c),
        }
    }
    out
}

/// `C:\a b\c.png` -> `file:///C:/a%20b/c.png`
fn file_uri(p: &std::path::Path) -> String {
    let path = p.to_string_lossy().replace('\\', "/");
    let mut out = String::from("file:///");
    for b in path.trim_start_matches('/').bytes() {
        if b.is_ascii_alphanumeric() || b"-._~/:".contains(&b) {
            out.push(b as char);
        } else {
            out += &format!("%{b:02X}");
        }
    }
    out
}

/// Unix milliseconds as `YYYY-MM-DDTHH:MM:SSZ`.
fn iso8601(ms: i64) -> String {
    let secs = ms.div_euclid(1000);
    let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ToastArgs {
    Open {
        tag: String,
    },
    Button {
        tag: String,
        index: u32,
    },
    Reply {
        tag: String,
    },
    CopyOtp {
        tag: String,
    },
    /// Copy text shared from the phone (kept in memory by the tray).
    CopyText {
        tag: String,
    },
    Mute {
        tag: String,
    },
    Silence {
        tag: String,
    },
    /// Open the full text of a long notification (a window shows it in full).
    Full {
        tag: String,
    },
}

/// `a=<open|btn|reply|otp|txt|mute|silence>&t=<tag>[&i=<n>]`, tag percent-encoded.
pub fn args(a: &ToastArgs) -> String {
    let (kind, tag, index) = match a {
        ToastArgs::Open { tag } => ("open", tag, None),
        ToastArgs::Button { tag, index } => ("btn", tag, Some(*index)),
        ToastArgs::Reply { tag } => ("reply", tag, None),
        ToastArgs::CopyOtp { tag } => ("otp", tag, None),
        ToastArgs::CopyText { tag } => ("txt", tag, None),
        ToastArgs::Mute { tag } => ("mute", tag, None),
        ToastArgs::Silence { tag } => ("silence", tag, None),
        ToastArgs::Full { tag } => ("full", tag, None),
    };
    let mut out = format!("a={kind}&t={}", pct(tag));
    if let Some(i) = index {
        out += &format!("&i={i}");
    }
    out
}

pub fn parse_args(s: &str) -> Option<ToastArgs> {
    let (mut kind, mut tag, mut index) = (None, None, None);
    for part in s.split('&') {
        let (k, v) = part.split_once('=')?;
        match k {
            "a" => kind = Some(v),
            "t" => tag = Some(unpct(v)?),
            "i" => index = Some(v.parse::<u32>().ok()?),
            "c" => {}
            _ => return None,
        }
    }
    let tag = tag.filter(|t| !t.is_empty())?;
    Some(match (kind?, index) {
        ("open", None) => ToastArgs::Open { tag },
        ("btn", Some(index)) => ToastArgs::Button { tag, index },
        ("reply", None) => ToastArgs::Reply { tag },
        ("otp", None) => ToastArgs::CopyOtp { tag },
        ("txt", None) => ToastArgs::CopyText { tag },
        ("mute", None) => ToastArgs::Mute { tag },
        ("silence", None) => ToastArgs::Silence { tag },
        ("full", None) => ToastArgs::Full { tag },
        _ => return None,
    })
}

/// What a toast's buttons need after a tray restart, when the in-memory
/// list of toasts is gone: which phone and notification it belongs to.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ToastCtx {
    /// The phone's id (hex).
    pub peer: String,
    pub key: String,
    pub package: String,
    /// Index of the app's reply action, if it has one.
    pub reply: Option<u32>,
}

impl ToastCtx {
    pub fn of(peer: String, n: &pb_protocol::control::Notification, reply: Option<u32>) -> Self {
        Self {
            peer,
            key: n.key.clone(),
            package: n.package.clone(),
            reply,
        }
    }
}

impl ToastArgs {
    pub fn tag(&self) -> &str {
        match self {
            Self::Open { tag }
            | Self::Button { tag, .. }
            | Self::Reply { tag }
            | Self::CopyOtp { tag }
            | Self::CopyText { tag }
            | Self::Mute { tag }
            | Self::Silence { tag }
            | Self::Full { tag } => tag,
        }
    }
}

/// [`args`] plus the context: `&c=<peer>.<key>.<package>..<reply>`, each part percent-encoded. The fourth part stays
/// empty: it held a one-time code, which Windows would keep in its notification history.
pub fn args_with(a: &ToastArgs, ctx: &ToastCtx) -> String {
    format!(
        "{}&c={}.{}.{}..{}",
        args(a),
        pct(&ctx.peer),
        pct(&ctx.key),
        pct(&ctx.package),
        ctx.reply.map(|r| r.to_string()).unwrap_or_default()
    )
}

pub fn parse_ctx(s: &str) -> Option<ToastCtx> {
    let c = s.split('&').find_map(|p| p.strip_prefix("c="))?;
    let parts: Vec<&str> = c.split('.').collect();
    let [peer, key, package, _, reply] = parts[..] else {
        return None;
    };
    Some(ToastCtx {
        peer: unpct(peer)?,
        key: unpct(key)?,
        package: unpct(package)?,
        reply: if reply.is_empty() {
            None
        } else {
            Some(reply.parse().ok()?)
        },
    })
}

fn pct(s: &str) -> String {
    s.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b == b'-' || b == b'_' {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

fn unpct(s: &str) -> Option<String> {
    let mut out = Vec::new();
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let hex = std::str::from_utf8(b.get(i + 1..i + 3)?).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copy_text_args_round_trip() {
        let a = ToastArgs::CopyText {
            tag: "txt-1".into(),
        };
        assert_eq!(args(&a), "a=txt&t=txt-1");
        assert_eq!(parse_args(&args(&a)), Some(a));
    }

    fn spec() -> ToastSpec {
        ToastSpec {
            tag: "0123456789abcdef".into(),
            group: "fedcba9876543210".into(),
            attribution: "WhatsApp".into(),
            title: "Mom".into(),
            lines: vec!["Dinner at 8?".into()],
            when_ms: 1_792_000_000_000,
            launch: args(&ToastArgs::Open {
                tag: "0123456789abcdef".into(),
            }),
            popup: true,
            ..Default::default()
        }
    }

    fn count(hay: &str, needle: &str) -> usize {
        hay.matches(needle).count()
    }

    #[test]
    fn toast_xml_escapes_untrusted_text() {
        let s = ToastSpec {
            title: "<b>&\"Mom\"</b>".into(),
            lines: vec!["]]><action content='x'/>".into()],
            buttons: vec![("Mark as read".into(), "a=btn&t=x&i=0".into())],
            ..spec()
        };
        let x = toast_xml(&s);
        assert!(x.contains("&lt;b&gt;&amp;&quot;Mom&quot;&lt;/b&gt;"), "{x}");
        assert!(!x.contains("<action content='x'"), "{x}");
        assert!(!x.contains("<b>"), "{x}");
        assert_eq!(count(&x, "<action "), 1, "{x}");
        assert!(x.contains("arguments=\"a=btn&amp;t=x&amp;i=0\""), "{x}");
    }

    #[test]
    fn basic_toast_has_title_lines_attribution_and_timestamp() {
        let x = toast_xml(&spec());
        assert!(x.starts_with("<toast "));
        assert!(x.contains("<text>Mom</text>"));
        assert!(x.contains("<text>Dinner at 8?</text>"));
        assert!(x.contains("<text placement=\"attribution\">WhatsApp</text>"));
        assert!(x.contains("displayTimestamp=\"2026-10-14T"), "{x}");
        assert!(!x.contains("<audio"));
    }

    #[test]
    fn images_use_file_uris() {
        let s = ToastSpec {
            logo: Some(PathBuf::from(r"C:\Users\A B\toast-images\icon-ab.png")),
            picture: Some(PathBuf::from(r"C:\data\toast-images\t.jpg")),
            ..spec()
        };
        let x = toast_xml(&s);
        assert!(x.contains("placement=\"appLogoOverride\""));
        assert!(
            x.contains("src=\"file:///C:/Users/A%20B/toast-images/icon-ab.png\""),
            "{x}"
        );
        assert!(
            x.contains("src=\"file:///C:/data/toast-images/t.jpg\""),
            "{x}"
        );
    }

    #[test]
    fn call_toast_has_scenario_and_three_buttons() {
        let s = ToastSpec {
            call: true,
            buttons: vec![
                ("Answer".into(), "a=btn&t=x&i=0".into()),
                ("Decline".into(), "a=btn&t=x&i=1".into()),
                ("Silence".into(), "a=silence&t=x".into()),
            ],
            ..spec()
        };
        let x = toast_xml(&s);
        assert!(x.contains("scenario=\"incomingCall\""));
        assert_eq!(count(&x, "<action "), 3);
    }

    #[test]
    fn quiet_toast_is_silent() {
        let s = ToastSpec {
            silent: true,
            popup: false,
            ..spec()
        };
        assert!(toast_xml(&s).contains("<audio silent=\"true\"/>"));
    }

    #[test]
    fn reply_box_has_input_and_send() {
        let s = ToastSpec {
            reply: Some(("Reply to Mom".into(), "a=reply&t=x".into())),
            ..spec()
        };
        let x = toast_xml(&s);
        assert!(
            x.contains("<input id=\"reply\" type=\"text\" placeHolderContent=\"Reply to Mom\"/>"),
            "{x}"
        );
        assert!(x.contains("hint-inputId=\"reply\""), "{x}");
    }

    #[test]
    fn buttons_are_capped_at_five_including_send() {
        let s = ToastSpec {
            reply: Some(("Reply".into(), "a=reply&t=x".into())),
            buttons: (0..6)
                .map(|i| (format!("B{i}"), format!("a=btn&t=x&i={i}")))
                .collect(),
            menu: vec![("Stop showing from Chat".into(), "a=mute&t=x".into())],
            ..spec()
        };
        let x = toast_xml(&s);
        let buttons = x
            .split("<action ")
            .skip(1)
            .filter(|a| !a.contains("placement=\"contextMenu\""))
            .count();
        assert_eq!(buttons, 5, "{x}");
        assert_eq!(count(&x, "placement=\"contextMenu\""), 1);
    }

    #[test]
    fn args_round_trip() {
        let tag = "t&=x y".to_owned();
        for a in [
            ToastArgs::Open { tag: tag.clone() },
            ToastArgs::Button {
                tag: tag.clone(),
                index: 4,
            },
            ToastArgs::Reply { tag: tag.clone() },
            ToastArgs::CopyOtp { tag: tag.clone() },
            ToastArgs::Mute { tag: tag.clone() },
            ToastArgs::Silence { tag: tag.clone() },
        ] {
            assert_eq!(parse_args(&args(&a)), Some(a.clone()), "{}", args(&a));
        }
    }

    #[test]
    fn context_round_trips() {
        let ctx = ToastCtx {
            peer: "ab".repeat(32),
            key: "0|com.x|1|a&b=c d|10123".into(),
            package: "com.x".into(),
            reply: Some(2),
        };
        let a = ToastArgs::Button {
            tag: "0123456789abcdef".into(),
            index: 1,
        };
        let s = args_with(&a, &ctx);
        assert_eq!(parse_args(&s), Some(a));
        assert_eq!(parse_ctx(&s), Some(ctx.clone()));
        let none = ToastCtx { reply: None, ..ctx };
        assert_eq!(
            parse_ctx(&args_with(&ToastArgs::Open { tag: "t".into() }, &none)),
            Some(none)
        );
        assert_eq!(parse_ctx("a=open&t=x"), None);
    }

    #[test]
    fn toast_xml_strips_noncharacters() {
        let s = ToastSpec {
            title: "a\u{FFFE}b\u{FFFF}c".into(),
            ..spec()
        };
        assert!(toast_xml(&s).contains("<text>abc</text>"));
    }

    #[test]
    fn every_toast_expires_and_relays_own_go_first() {
        let own = ToastSpec {
            group: "pb".into(),
            ..spec()
        };
        let mirrored = ToastSpec {
            group: "abc".into(),
            ..spec()
        };
        let call = ToastSpec {
            call: true,
            group: "abc".into(),
            ..spec()
        };
        let usual = own_toast_secs(true, 1);
        assert_eq!(expiry_secs(&own, usual), Some(120));
        assert_eq!(expiry_secs(&mirrored, usual), Some(600));
        assert_eq!(expiry_secs(&call, usual), Some(60));
        for t in [&own, &mirrored, &call] {
            assert!(expiry_secs(t, usual).is_some_and(|secs| secs > 0));
        }
    }

    #[test]
    fn the_read_in_full_action_round_trips() {
        let a = ToastArgs::Full { tag: "t 1".into() };
        assert_eq!(parse_args(&args(&a)), Some(a));
    }

    #[test]
    fn parse_args_rejects_garbage() {
        for s in [
            "",
            "a=btn&t=x&i=-1",
            "a=nope&t=x",
            "a=btn&t=x",
            "t=x",
            "a=open",
        ] {
            assert_eq!(parse_args(s), None, "{s}");
        }
    }

    // Part 10 ruling R10.2: clicking a toast opens what it is about; a long text opens in full.
    #[test]
    fn a_long_text_is_remembered_under_its_toast_and_a_short_one_is_not() {
        let mut f = FullTexts::new(3);
        f.remember("pb-1", "Title", &["x".repeat(LONG_TEXT + 1)]);
        assert_eq!(f.get("pb-1").unwrap().1.len(), LONG_TEXT + 1);
        f.remember("pb-2", "Short", &["hello".to_string()]);
        assert!(f.get("pb-2").is_none());
    }

    #[test]
    fn a_toast_shown_again_with_short_text_forgets_the_old_long_one() {
        let mut f = FullTexts::new(3);
        f.remember("pb-1", "T", &["x".repeat(LONG_TEXT + 5)]);
        f.remember("pb-1", "T", &["ok".to_string()]);
        assert!(f.get("pb-1").is_none());
    }

    #[test]
    fn the_oldest_text_goes_when_the_store_is_full() {
        let mut f = FullTexts::new(2);
        let long = || vec!["y".repeat(LONG_TEXT + 1)];
        f.remember("a", "T", &long());
        f.remember("b", "T", &long());
        f.remember("c", "T", &long());
        assert!(f.get("a").is_none());
        assert!(f.get("b").is_some() && f.get("c").is_some());
    }

    #[test]
    fn the_lines_are_joined_for_reading() {
        let mut f = FullTexts::new(2);
        f.remember("a", "Chat", &["first line".repeat(10), "second".repeat(10)]);
        let (title, text) = f.get("a").unwrap();
        assert_eq!(title, "Chat");
        assert!(
            text.contains('\n') && text.starts_with("first line"),
            "{text}"
        );
    }

    /// Windows keeps a toast's arguments in its notification history, so a one-time code never goes into them.
    #[test]
    fn the_arguments_carry_no_one_time_code() {
        let n = pb_protocol::control::Notification {
            key: "k".into(),
            package: "com.x".into(),
            otp: "482913".into(),
            ..Default::default()
        };
        let ctx = ToastCtx::of("ab".into(), &n, Some(2));
        let s = args_with(&ToastArgs::CopyOtp { tag: "t".into() }, &ctx);
        assert!(!s.contains("482913"), "{s}");
        assert_eq!(parse_ctx(&s).map(|c| c.reply), Some(Some(2)));
    }

    #[test]
    fn relays_own_toasts_go_after_the_chosen_time_or_stay() {
        assert_eq!(own_toast_secs(true, 0), Some(30));
        assert_eq!(own_toast_secs(true, 1), Some(120));
        assert_eq!(own_toast_secs(true, 2), Some(600));
        assert_eq!(own_toast_secs(true, 9), Some(120));
        assert_eq!(own_toast_secs(false, 2), None);
        let own = ToastSpec {
            group: "pb".into(),
            ..Default::default()
        };
        let mirrored = ToastSpec {
            group: "phone".into(),
            ..Default::default()
        };
        let call = ToastSpec {
            call: true,
            ..mirrored.clone()
        };
        assert_eq!(expiry_secs(&own, Some(30)), Some(30));
        assert_eq!(expiry_secs(&own, None), None);
        // The switch is about Relay's own toasts: the phone's notifications and calls keep their times.
        assert_eq!(expiry_secs(&mirrored, None), Some(600));
        assert_eq!(expiry_secs(&call, Some(30)), Some(60));
    }
}
