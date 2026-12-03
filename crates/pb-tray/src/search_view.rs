//! What the search field shows, as pure arithmetic: where the text starts, the caret, the selection and
//! the placeholder, and which position a click lands on. Positions are UTF-16 units (what the `EDIT`
//! reports); x values are pixels from the left edge of the text box. Measuring is injected, so the rules
//! are tested without a window (COMPONENTS C4.3).

/// The field's state as the `EDIT` and the blink timer report it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SearchView {
    pub text: String,
    /// The selection, start <= end, in UTF-16 units.
    pub sel: (u32, u32),
    /// The end of the selection that moves (where the caret is).
    pub caret: u32,
    pub focused: bool,
    /// The blink phase: false while the caret is blinked off.
    pub caret_on: bool,
}

/// What to draw, in pixels from the text box's left edge.
#[derive(Clone, Debug, PartialEq)]
pub struct FieldPaint {
    /// Where the text's first character starts (0 or less: the text scrolled left).
    pub origin_x: f32,
    pub placeholder: bool,
    pub selection: Option<(f32, f32)>,
    pub caret: Option<f32>,
    /// The scroll to keep for the next frame.
    pub scroll_x: f32,
}

/// Lays out the field `width` pixels wide. `x_of(i)` is the unscrolled x of position `i`, `total` the
/// width of the whole text, `caret_w` the caret's width, `prev_scroll` the last frame's scroll.
pub fn layout(
    v: &SearchView,
    width: f32,
    caret_w: f32,
    prev_scroll: f32,
    total: f32,
    x_of: &dyn Fn(u32) -> f32,
) -> FieldPaint {
    let caret_abs = x_of(v.caret);
    let scroll_x = scroll_for(caret_abs, caret_w, total, width, prev_scroll);
    let (a, b) = v.sel;
    let selection = (v.focused && a != b).then(|| (x_of(a) - scroll_x, x_of(b) - scroll_x));
    let caret = (v.focused && v.caret_on && a == b).then_some(caret_abs - scroll_x);
    FieldPaint {
        origin_x: -scroll_x,
        placeholder: v.text.is_empty(),
        selection,
        caret,
        scroll_x,
    }
}

/// The scroll that keeps the caret (at unscrolled `caret_x`) in a box `width` wide, moving as little as
/// possible from `prev`, never past the end of text `total` wide.
pub fn scroll_for(caret_x: f32, caret_w: f32, total: f32, width: f32, prev: f32) -> f32 {
    let mut s = prev;
    if caret_x < s {
        s = caret_x;
    } else if caret_x + caret_w > s + width {
        s = caret_x + caret_w - width;
    }
    let max = (total + caret_w - width).max(0.0);
    s.clamp(0.0, max)
}

/// The position a click at `px_in_box` lands on, through the scroll. `pos_at(x)` is the nearest
/// position to the unscrolled x.
pub fn hit(px_in_box: f32, scroll_x: f32, pos_at: &dyn Fn(f32) -> u32) -> u32 {
    pos_at(px_in_box + scroll_x)
}

/// Which end of the selection moved between two frames: that is where the caret is.
pub fn active_end(prev_sel: (u32, u32), now: (u32, u32), prev_caret: u32) -> u32 {
    if now.0 == now.1 {
        return now.0;
    }
    if now.0 != prev_sel.0 && now.1 == prev_sel.1 {
        now.0
    } else if now.1 != prev_sel.1 && now.0 == prev_sel.0 {
        now.1
    } else if now == prev_sel && (prev_caret == now.0 || prev_caret == now.1) {
        prev_caret
    } else {
        now.1
    }
}

/// The blink interval from `GetCaretBlinkTime`: `None` when Windows says not to blink (0 or INFINITE).
pub fn blink_interval(ms: u32) -> Option<u32> {
    (ms != 0 && ms != u32::MAX).then_some(ms)
}

/// The text as UTF-16 units with a flag per unit: is it part of a word (letters and digits).
fn word_units(text: &str) -> Vec<bool> {
    let mut v = Vec::new();
    for ch in text.chars() {
        let w = ch.is_alphanumeric();
        for _ in 0..ch.len_utf16() {
            v.push(w);
        }
    }
    v
}

/// The word around UTF-16 position `pos`: the letters and digits at it (or just before it, at the end
/// of a word); on a space or a mark, just that one character.
pub fn word_at(text: &str, pos: u32) -> (u32, u32) {
    let w = word_units(text);
    let n = w.len();
    if n == 0 {
        return (0, 0);
    }
    let p = (pos as usize).min(n);
    let i = if p < n && w[p] {
        p
    } else if p > 0 && w[p - 1] {
        p - 1
    } else {
        // Not in a word: the one character at the position (both halves of a surrogate pair).
        let at = p.min(n - 1);
        let units: Vec<u16> = text.encode_utf16().collect();
        let start = if (0xDC00..0xE000).contains(&units[at]) && at > 0 {
            at - 1
        } else {
            at
        };
        let end = if (0xD800..0xDC00).contains(&units[start]) {
            start + 2
        } else {
            start + 1
        };
        return (start as u32, end.min(n) as u32);
    };
    let mut a = i;
    while a > 0 && w[a - 1] {
        a -= 1;
    }
    let mut b = i;
    while b < n && w[b] {
        b += 1;
    }
    (a as u32, b as u32)
}

/// A drag after a double click: the selection grows by whole words from the double-clicked `word`.
/// Returns (anchor, caret).
pub fn extend_word(text: &str, word: (u32, u32), pos: u32) -> (u32, u32) {
    let (a, b) = word;
    if pos < a {
        (b, word_at(text, pos).0)
    } else if pos > b {
        (a, word_at(text, pos).1)
    } else {
        (a, b)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The character boundaries of `text` in UTF-16 units: 0, each start of a character, and the end.
    fn boundaries(text: &str) -> Vec<u32> {
        let mut v = vec![0];
        let mut at = 0u32;
        for ch in text.chars() {
            at += ch.len_utf16() as u32;
            v.push(at);
        }
        v
    }

    /// The nearest character boundary to `x`: DirectWrite's hit test, stood in for with `x_of`.
    fn nearest(x: f32, text: &str, x_of: &dyn Fn(u32) -> f32) -> u32 {
        boundaries(text)
            .into_iter()
            .min_by(|&a, &b| (x_of(a) - x).abs().total_cmp(&(x_of(b) - x).abs()))
            .unwrap_or(0)
    }

    #[test]
    fn a_word_drag_extends_by_whole_words() {
        let t = "alpha beta gamma";
        let beta = (6, 10);
        assert_eq!(
            extend_word(t, beta, 8),
            (6, 10),
            "inside the word: the word"
        );
        assert_eq!(extend_word(t, beta, 10), (6, 10));
        assert_eq!(
            extend_word(t, beta, 13),
            (6, 16),
            "right: to the end of gamma"
        );
        assert_eq!(
            extend_word(t, beta, 2),
            (10, 0),
            "left: from beta's end to alpha's start"
        );
    }

    /// 10 px per UTF-16 unit.
    fn ten(i: u32) -> f32 {
        i as f32 * 10.0
    }

    fn len(s: &str) -> u32 {
        s.encode_utf16().count() as u32
    }

    fn view(text: &str, sel: (u32, u32), focused: bool) -> SearchView {
        SearchView {
            text: text.into(),
            sel,
            caret: sel.1,
            focused,
            caret_on: true,
        }
    }

    fn lay(v: &SearchView, width: f32, prev: f32) -> FieldPaint {
        layout(v, width, 1.0, prev, ten(len(&v.text)), &ten)
    }

    #[test]
    fn an_empty_unfocused_field_shows_the_placeholder_and_no_caret() {
        let d = lay(&view("", (0, 0), false), 200.0, 0.0);
        assert!(d.placeholder);
        assert_eq!(d.caret, None);
        assert_eq!(d.selection, None);
    }

    #[test]
    fn a_focused_empty_field_keeps_the_placeholder_with_the_caret_at_the_start() {
        let d = lay(&view("", (0, 0), true), 200.0, 0.0);
        assert!(d.placeholder);
        assert_eq!(d.caret, Some(0.0));
    }

    #[test]
    fn the_caret_sits_after_the_last_character() {
        let d = lay(&view("cam", (3, 3), true), 200.0, 0.0);
        assert!(!d.placeholder);
        assert_eq!(d.caret, Some(30.0));
        assert_eq!(d.origin_x, 0.0);
        assert_eq!(d.selection, None);
    }

    #[test]
    fn a_blinked_off_caret_or_an_unfocused_field_draws_no_caret() {
        let mut v = view("cam", (3, 3), true);
        v.caret_on = false;
        assert_eq!(lay(&v, 200.0, 0.0).caret, None);
        assert_eq!(lay(&view("cam", (3, 3), false), 200.0, 0.0).caret, None);
    }

    #[test]
    fn a_selection_covers_its_characters_and_hides_the_caret() {
        let d = lay(&view("camera", (1, 4), true), 200.0, 0.0);
        assert_eq!(d.selection, Some((10.0, 40.0)));
        assert_eq!(d.caret, None);
        // Like the Windows edit: no selection shown while the field is not focused.
        assert_eq!(
            lay(&view("camera", (1, 4), false), 200.0, 0.0).selection,
            None
        );
    }

    #[test]
    fn the_caret_stays_inside_a_field_narrower_than_its_text() {
        let text = "abcdefghijklmnopqrstuvwxyz0123"; // 300 px
        let mut prev = 0.0;
        for caret in 0..=30 {
            let d = lay(&view(text, (caret, caret), true), 100.0, prev);
            let x = d.caret.expect("caret");
            assert!((0.0..=99.0).contains(&x), "caret {caret} drawn at {x}");
            assert!(d.origin_x <= 0.0);
            prev = d.scroll_x;
        }
        // Back home: the text scrolls back.
        assert_eq!(lay(&view(text, (0, 0), true), 100.0, prev).scroll_x, 0.0);
    }

    #[test]
    fn a_caret_already_in_view_does_not_move_the_text() {
        assert_eq!(scroll_for(150.0, 1.0, 300.0, 100.0, 100.0), 100.0);
    }

    #[test]
    fn text_that_fits_never_scrolls_and_deleting_text_clamps_the_scroll() {
        assert_eq!(scroll_for(30.0, 1.0, 30.0, 100.0, 120.0), 0.0);
        // 150 px of text left after a delete, 100 px box: at most 51 px of scroll.
        assert!(scroll_for(150.0, 1.0, 150.0, 100.0, 200.0) <= 51.0);
    }

    #[test]
    fn a_click_maps_through_the_scroll_to_the_nearest_position() {
        let pos = |x: f32| nearest(x, "abcdefghij", &ten);
        assert_eq!(hit(4.0, 0.0, &pos), 0);
        assert_eq!(hit(6.0, 0.0, &pos), 1);
        assert_eq!(hit(6.0, 30.0, &pos), 4);
        assert_eq!(hit(-50.0, 0.0, &pos), 0);
        assert_eq!(hit(900.0, 0.0, &pos), 10);
    }

    #[test]
    fn positions_are_utf16_units_and_a_surrogate_pair_is_never_split() {
        let s = "a📄b"; // a = 0..1, 📄 = 1..3, b = 3..4
        assert_eq!(len(s), 4);
        let i = nearest(22.0, s, &ten);
        assert!(i == 1 || i == 3, "landed inside the pair: {i}");
        let d = lay(&view(s, (3, 3), true), 200.0, 0.0);
        assert_eq!(d.caret, Some(30.0));
    }

    #[test]
    fn a_drag_past_the_right_edge_scrolls_the_text() {
        let text = "abcdefghijklmnopqrstuvwxyz0123";
        let pos = |x: f32| nearest(x, text, &ten);
        let i = hit(140.0, 0.0, &pos);
        assert_eq!(i, 14);
        let mut v = view(text, (2, i), true);
        v.caret = i;
        let d = lay(&v, 100.0, 0.0);
        assert!(d.scroll_x > 0.0);
        let (a, b) = d.selection.expect("selection");
        assert!(a < 0.0 && b > 0.0 && b <= 100.0, "{a}..{b}");
    }

    #[test]
    fn the_active_end_is_the_side_that_moved() {
        // Shift+Left from a caret at 5: the start moved.
        assert_eq!(active_end((5, 5), (4, 5), 5), 4);
        // Shift+Right: the end moved.
        assert_eq!(active_end((5, 5), (5, 6), 5), 6);
        // Nothing moved: keep the caret where it was.
        assert_eq!(active_end((2, 6), (2, 6), 2), 2);
        // A new caret with no selection: there.
        assert_eq!(active_end((2, 6), (3, 3), 2), 3);
    }

    #[test]
    fn no_blink_timer_when_windows_says_do_not_blink() {
        assert_eq!(blink_interval(530), Some(530));
        assert_eq!(blink_interval(0), None);
        assert_eq!(blink_interval(u32::MAX), None);
    }

    #[test]
    fn a_word_is_found_around_a_position() {
        assert_eq!(word_at("send a file", 6), (5, 6));
        assert_eq!(word_at("send a file", 2), (0, 4));
        assert_eq!(word_at("send a file", 11), (7, 11));
        assert_eq!(word_at("send  x", 5), (5, 6));
        assert_eq!(word_at("a 📄", 2), (2, 4));
        assert_eq!(word_at("", 0), (0, 0));
    }
}
