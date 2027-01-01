//! The one "Copied" answer of every Copy button: a green check for 1.5 s, only after the clipboard write worked.

use std::{
    sync::Mutex,
    time::{Duration, Instant},
};

use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F as RectF;

use crate::fluent::{self, Canvas};

pub const FOR: Duration = Duration::from_millis(1500);
pub const WORD: &str = "Copied";

/// What was copied and when; the button is found by what it copies ("" for About's report).
static LAST: Mutex<Option<(String, Instant)>> = Mutex::new(None);

fn shows(last: Option<&(String, Instant)>, what: &str, now: Instant) -> bool {
    last.is_some_and(|(w, at)| w == what && now.duration_since(*at) < FOR)
}

/// The write worked: says so, and draws the button again when the 1.5 s are over.
pub fn done(what: &str) {
    *LAST.lock().unwrap_or_else(|p| p.into_inner()) = Some((what.to_owned(), Instant::now()));
    crate::main_window::announce(WORD);
    std::thread::spawn(|| {
        std::thread::sleep(FOR);
        crate::main_window::invalidate();
    });
}

pub fn is(what: &str) -> bool {
    let last = LAST.lock().unwrap_or_else(|p| p.into_inner());
    shows(last.as_ref(), what, Instant::now())
}

/// A Copy button, or its answer.
pub fn button(c: &Canvas, r: RectF, label: &str) {
    if label == WORD {
        let ink = c.p.success;
        fluent::paint_button(c, r, Some('\u{E73E}'), WORD, (None, Some(ink), ink, 0.0));
    } else {
        fluent::button(c, r, label, false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copied_shows_for_a_second_and_a_half_on_what_was_copied() {
        let t0 = Instant::now();
        let last = ("meet at five".to_owned(), t0);
        let at = |what, ms| shows(Some(&last), what, t0 + Duration::from_millis(ms));
        assert!(at("meet at five", 1499));
        assert!(!at("meet at five", 1500));
        assert!(!at("something else", 0));
        assert!(!shows(None, "", t0), "nothing before a write worked");
    }
}
