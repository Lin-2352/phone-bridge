//! The About rows of Settings: what's new, help, a problem report and the licences. Pure, so that what a
//! report holds is tested: versions and settings, never a name, a folder or anything that was shared.

use crate::settings::Settings;

/// This version's part of the changelog (build.rs cuts it out).
const WHATS_NEW: &str = include_str!(concat!(env!("OUT_DIR"), "/whats_new.md"));
/// The project's web page.
const HOME: &str = "https://github.com/Lin-2352/phone-bridge";
/// The list of third-party licences on the web, for a copy of Relay without the file beside it.
pub const LICENCES_URL: &str =
    "https://github.com/Lin-2352/phone-bridge/blob/main/docs/THIRD_PARTY_RUST.md";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Item {
    WhatsNew,
    Help,
    Report,
    Details,
    Licences,
}

pub const ITEMS: [Item; 5] = [
    Item::WhatsNew,
    Item::Help,
    Item::Report,
    Item::Details,
    Item::Licences,
];

impl Item {
    /// The row's title, the line under it, its button, and what a screen reader calls the button.
    pub fn words(self) -> (&'static str, &'static str, &'static str, &'static str) {
        match self {
            Item::WhatsNew => (
                "What's new",
                "What changed in this version",
                "Read",
                "Read what's new",
            ),
            Item::Help => (
                "Help",
                "Opens the web page in your browser",
                "Open",
                "Open help",
            ),
            Item::Report => (
                "Report a problem",
                "Opens the web page with only the version filled in",
                "Open",
                "Open a problem report",
            ),
            Item::Details => (
                "Copy details for a report",
                "Versions and settings, no names",
                "Copy",
                "Copy details for a report",
            ),
            Item::Licences => (
                "Licences",
                "Relay and the code it is built from",
                "Open",
                "Open licences",
            ),
        }
    }
}

pub fn help_url() -> String {
    format!("{HOME}#readme")
}

/// A new report with only the version filled in.
pub fn report_url(version: &str) -> String {
    format!("{HOME}/issues/new?body=Relay%20{version}%20on%20Windows")
}

/// The changelog section as a dialog shows it: without the Markdown marks.
pub fn whats_new() -> String {
    WHATS_NEW
        .lines()
        .map(|l| {
            let l = l.replace(['*', '`'], "");
            match (l.strip_prefix("### "), l.strip_prefix("- ")) {
                (Some(head), _) => head.to_owned(),
                (_, Some(item)) => format!("\u{2022} {item}"),
                _ => l,
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_owned()
}

/// What "Copy details for a report" puts on the clipboard. Every line is picked here by name: the settings also
/// hold folders, a phone's id and app names, and none of those may leave this PC.
pub fn report(s: &Settings, version: &str, windows: u32, arch: &str, phones: usize) -> String {
    let on = |b: bool| if b { "on" } else { "off" };
    [
        format!("Relay {version}"),
        format!("Windows build {windows}, {arch}"),
        format!("Paired phones: {phones}"),
        format!("Paused: {}", on(s.paused)),
        format!("Theme: {}", s.theme),
        format!("Look: {}", s.look),
        format!("Share clipboard: {}", on(s.universal_clipboard)),
        format!("Share images: {}", on(s.share_images)),
        format!("Accept files automatically: {}", on(s.auto_accept)),
        format!("Phone control allowed: {}", on(s.allow_control)),
        format!("Phone notifications: {}", on(s.notify_enabled)),
        format!("Sharp phone screen: {}", on(s.screen_sharp)),
        format!("Windows Hello checks: {}", on(s.unlock_gate)),
        format!("History: {}", on(s.keep_history)),
        format!("Logs: {}", on(s.keep_logs)),
    ]
    .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_report_has_no_private_words() {
        let secret = "PRIVATE-MARKER";
        let s = Settings {
            save_dir: secret.into(),
            log_dir: secret.into(),
            default_device: secret.into(),
            notify_apps: vec![(secret.into(), secret.into(), true)],
            timeline_days: secret.into(),
            extra: vec![(secret.into(), secret.into())],
            ..Settings::default()
        };
        let r = report(&s, "0.3.0", 26100, "x86_64", 2);
        assert!(!r.contains(secret), "{r}");
        for line in [
            "Relay 0.3.0",
            "Windows build 26100, x86_64",
            "Paired phones: 2",
        ] {
            assert!(r.lines().any(|l| l == line), "{line}: {r}");
        }
    }

    #[test]
    fn whats_new_is_this_versions_part_without_marks() {
        let text = whats_new();
        assert!(
            !text.is_empty() && !text.contains("**") && !text.contains("## "),
            "{text}"
        );
    }

    #[test]
    fn a_problem_report_opens_with_only_the_version() {
        assert_eq!(
            report_url("0.3.0"),
            "https://github.com/Lin-2352/phone-bridge/issues/new?body=Relay%200.3.0%20on%20Windows"
        );
    }
}
