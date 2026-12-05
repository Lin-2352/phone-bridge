//! "Open links from my phone right away": the one place that decides whether a link a phone sent opens in the
//! browser by itself or only shows a toast (the default). Pure, so every rule is tested without a window.
//! The caller (the UI's link event) is the only way to a browser from a received link, so no other path can
//! skip these rules.

use std::time::Duration;

/// What to do with a received link.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LinkAction {
    /// Open this (normalised) web address now.
    Open(String),
    /// Show the toast and let the person decide.
    Toast,
}

/// What the PC looks like right now.
#[derive(Clone, Copy, Debug)]
pub struct Context {
    /// The switch in Settings.
    pub switch_on: bool,
    /// The session is locked.
    pub locked: bool,
    /// Time since the last keyboard or mouse input; `None` when it could not be read.
    pub idle: Option<Duration>,
    pub now_ms: u64,
}

/// At most one link opens by itself in this long: a phone that sends many cannot fill the browser with tabs.
pub const OPEN_EVERY_MS: u64 = 10_000;

/// Nobody is taken to be at the PC after this long without input.
pub const PRESENT_FOR: Duration = Duration::from_secs(5 * 60);

#[derive(Default)]
pub struct AutoOpen {
    last_open_ms: Option<u64>,
}

impl AutoOpen {
    pub const fn new() -> Self {
        Self { last_open_ms: None }
    }

    pub fn decide(&mut self, cx: Context, link: &str) -> LinkAction {
        if !cx.switch_on || cx.locked || !cx.idle.is_some_and(|i| i < PRESENT_FOR) {
            return LinkAction::Toast;
        }
        // The same check the browser launch makes: web links only, no whitespace or control characters.
        let Some(url) = pb_transport::files::normalize_web_link(link) else {
            return LinkAction::Toast;
        };
        if !public_web_host(&url) {
            return LinkAction::Toast;
        }
        if self
            .last_open_ms
            .is_some_and(|t| cx.now_ms.saturating_sub(t) < OPEN_EVERY_MS)
        {
            return LinkAction::Toast;
        }
        self.last_open_ms = Some(cx.now_ms);
        LinkAction::Open(url)
    }
}

/// What Windows says about the session: `SessionFlags` of `WTSINFOEX_LEVEL1` is 0 when locked and 1 when
/// unlocked; any other value (or no answer) is "unknown", which the caller treats as locked.
pub fn locked_from_flags(flags: Option<i32>) -> bool {
    flags != Some(1)
}

/// Whether `url` (already `http(s)://…`) points at an ordinary public site: no address on this PC or its
/// network (a router's page, a printer, a local service with side effects), no user name before the host
/// (it hides the real host), and a name whose last part is letters, so numeric addresses in any spelling
/// (`2130706433`, `0x7f.1`) are out.
fn public_web_host(url: &str) -> bool {
    let Some((_, rest)) = url.split_once("://") else {
        return false;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    // A backslash is a slash to a browser and a percent sign can spell a dot or a digit: the text is not the host.
    if authority.contains(['@', '\\', '%']) || authority.starts_with('[') {
        return false;
    }
    let host = authority
        .split(':')
        .next()
        .unwrap_or("")
        .trim_end_matches('.');
    let host = host.to_ascii_lowercase();
    let labels: Vec<&str> = host.split('.').collect();
    // One word with no dot is a name on the local network.
    if labels.len() < 2 || labels.iter().any(|l| l.is_empty()) {
        return false;
    }
    let tld = labels[labels.len() - 1];
    let alphabetic =
        tld.len() >= 2 && (tld.starts_with("xn--") || tld.bytes().all(|b| b.is_ascii_lowercase()));
    const LOCAL: [&str; 11] = [
        "local",
        "localhost",
        "internal",
        "lan",
        "home",
        "localdomain",
        "arpa",
        "box",
        "router",
        "test",
        "invalid",
    ];
    // Public names whose job is to answer with an address on this PC or its network, and the well-known router
    // pages. A lookup would be the full answer; these are the ones in common use.
    const POINTS_LOCAL: [&str; 11] = [
        "nip.io",
        "sslip.io",
        "xip.io",
        "localtest.me",
        "lvh.me",
        "traefik.me",
        "routerlogin.net",
        "routerlogin.com",
        "router.asus.com",
        "tplinkwifi.net",
        "myrouter.local",
    ];
    let named_local = POINTS_LOCAL
        .iter()
        .any(|d| host == *d || host.ends_with(&format!(".{d}")));
    alphabetic && !LOCAL.contains(&tld) && !named_local
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: u64 = 1_000_000;

    fn cx() -> Context {
        Context {
            switch_on: true,
            locked: false,
            idle: Some(Duration::from_secs(5)),
            now_ms: NOW,
        }
    }

    fn open(url: &str) -> LinkAction {
        LinkAction::Open(url.into())
    }

    #[test]
    fn a_link_opens_only_when_the_switch_is_on() {
        let mut a = AutoOpen::default();
        assert_eq!(
            a.decide(cx(), "https://example.com/page?x=1#top"),
            open("https://example.com/page?x=1#top")
        );
        let off = Context {
            switch_on: false,
            ..cx()
        };
        assert_eq!(
            AutoOpen::default().decide(off, "https://example.com"),
            LinkAction::Toast
        );
    }

    #[test]
    fn a_non_web_link_never_opens_by_itself() {
        for bad in [
            "file:///C:/Windows/System32/calc.exe",
            "javascript:alert(1)",
            "ms-settings:network",
            "ftp://example.com/x",
            "steam://run/1",
            "https://exa mple.com",
            "not a link",
            "",
        ] {
            assert_eq!(
                AutoOpen::default().decide(cx(), bad),
                LinkAction::Toast,
                "{bad}"
            );
        }
    }

    #[test]
    fn a_locked_pc_shows_the_toast_instead() {
        let locked = Context {
            locked: true,
            ..cx()
        };
        assert_eq!(
            AutoOpen::default().decide(locked, "https://example.com"),
            LinkAction::Toast
        );
    }

    /// Nobody is taken to be there when input is old or could not be read (a restart while locked).
    #[test]
    fn a_pc_nobody_is_using_shows_the_toast() {
        for idle in [None, Some(PRESENT_FOR), Some(Duration::from_secs(3600))] {
            let c = Context { idle, ..cx() };
            assert_eq!(
                AutoOpen::default().decide(c, "https://example.com"),
                LinkAction::Toast,
                "{idle:?}"
            );
        }
    }

    #[test]
    fn a_burst_opens_one_and_toasts_the_rest() {
        let mut a = AutoOpen::default();
        assert!(matches!(
            a.decide(cx(), "https://example.com/1"),
            LinkAction::Open(_)
        ));
        let soon = Context {
            now_ms: NOW + OPEN_EVERY_MS - 1,
            ..cx()
        };
        assert_eq!(a.decide(soon, "https://example.com/2"), LinkAction::Toast);
        let later = Context {
            now_ms: NOW + OPEN_EVERY_MS,
            ..cx()
        };
        assert!(matches!(
            a.decide(later, "https://example.com/3"),
            LinkAction::Open(_)
        ));
    }

    /// A page on this PC or its network can act on a plain GET (a router, a printer, a dev server).
    #[test]
    fn a_local_or_loopback_host_shows_the_toast() {
        for bad in [
            "http://127.0.0.1/",
            "http://127.0.0.1:8080/admin",
            "http://192.168.1.1/reset",
            "http://10.0.0.5/",
            "http://169.254.169.254/latest",
            "http://[::1]/",
            "http://[fe80::1]/",
            "http://localhost/",
            "http://localhost:3000/x",
            "http://2130706433/",
            "http://0x7f.0.0.1/",
            "http://router/",
            "http://printer.local/",
            "http://nas.lan/",
            "https://user@example.com/",
            "https://example.com@127.0.0.1/",
            "http://intranet.corp.internal/",
        ] {
            assert_eq!(
                AutoOpen::default().decide(cx(), bad),
                LinkAction::Toast,
                "{bad}"
            );
        }
    }

    #[test]
    fn an_unknown_lock_state_counts_as_locked() {
        assert!(locked_from_flags(None));
        assert!(locked_from_flags(Some(0)));
        assert!(locked_from_flags(Some(7)));
        assert!(!locked_from_flags(Some(1)));
    }

    /// Browsers read a backslash in an address as a slash, and a percent sign can spell a dot or a digit, so
    /// the text of the host is not what the browser goes to.
    #[test]
    fn a_host_written_with_backslash_or_percent_shows_the_toast() {
        for bad in [
            r"http://127.0.0.1\.example.com/",
            r"http://192.168.0.1\a.com/../../reset",
            r"http://example.com\@127.0.0.1/",
            "http://127%2e0.0.1.example.com/",
            "http://exa%6dple.com/",
        ] {
            assert_eq!(
                AutoOpen::default().decide(cx(), bad),
                LinkAction::Toast,
                "{bad}"
            );
        }
    }

    /// Names whose whole job is to point at an address on this PC or its network: the text looks public but the
    /// browser goes local. Only a lookup could close this fully (THREAT_MODEL, known limits); these are the
    /// well-known ones.
    #[test]
    fn well_known_names_that_point_at_the_local_network_show_the_toast() {
        for bad in [
            "http://127.0.0.1.nip.io:8080/admin",
            "http://a.b.sslip.io/",
            "http://localtest.me:3000/x",
            "http://foo.lvh.me/",
            "http://fritz.box/",
            "http://routerlogin.net/",
            "http://router.asus.com/",
            "http://my.router/",
            "http://x.home.arpa/",
            "http://x.internal/",
        ] {
            assert_eq!(
                AutoOpen::default().decide(cx(), bad),
                LinkAction::Toast,
                "{bad}"
            );
        }
    }

    #[test]
    fn ordinary_sites_open() {
        for good in [
            "https://example.com",
            "http://news.example.co.uk/a/b",
            "https://xn--bcher-kva.example/",
            "https://example.com:8443/path",
            "HTTPS://Example.COM/x",
        ] {
            assert!(
                matches!(AutoOpen::default().decide(cx(), good), LinkAction::Open(_)),
                "{good}"
            );
        }
    }
}
