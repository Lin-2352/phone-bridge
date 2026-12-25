//! The five starts: one set of words and icons for Home, the tray window, the tray menu and the hints.

use crate::{fluent::glyph, pages::home::Quick};

pub struct Start {
    pub id: Quick,
    /// On a tile.
    pub name: &'static str,
    /// In a menu.
    #[allow(dead_code)] // the tray menu and the hints read it
    pub menu: &'static str,
    /// What ends it.
    #[allow(dead_code)] // as above
    pub stop: &'static str,
    pub icon: char,
}

const fn start(
    id: Quick,
    name: &'static str,
    menu: &'static str,
    stop: &'static str,
    icon: char,
) -> Start {
    Start {
        id,
        name,
        menu,
        stop,
        icon,
    }
}

pub const STARTS: [Start; 5] = [
    start(
        Quick::Screen,
        "Screen",
        "Show the phone's screen",
        "Stop the screen",
        glyph::PHONE,
    ),
    start(
        Quick::Control,
        "Control",
        "Control the phone",
        "Stop control",
        glyph::KEYBOARD,
    ),
    start(
        Quick::Camera,
        "Camera",
        "Use the phone as webcam",
        "Stop the camera",
        '\u{E714}',
    ),
    start(
        Quick::PhoneAudio,
        "Phone audio",
        "Play the phone's audio here",
        "Stop phone audio",
        '\u{E767}',
    ),
    start(
        Quick::PcAudio,
        "PC audio",
        "Play this PC's audio on the phone",
        "Stop PC audio",
        '\u{E7F4}',
    ),
];

/// The start that `q` runs; `None` for the two sends, which start nothing.
pub fn of(q: Quick) -> Option<&'static Start> {
    STARTS.iter().find(|s| s.id == q)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn every_quick_that_starts_something_has_one_start_and_its_own_icon() {
        for q in Quick::ALL {
            let sends = matches!(q, Quick::SendFile | Quick::Clipboard);
            assert_eq!(of(q).is_none(), sends, "{q:?}");
        }
        let icons: HashSet<char> = STARTS.iter().map(|s| s.icon).collect();
        assert_eq!(icons.len(), STARTS.len());
    }
}
