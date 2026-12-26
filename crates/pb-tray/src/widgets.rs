//! Widget kit for the Relay windows: scrolling, virtual list range, nav rail,
//! rows, cards, badges, info bars, empty states and skeletons. Layout is pure
//! (testable); the draw parts run over a Direct2D `Canvas`.
pub mod scrollbar;

use std::{
    ops::Range,
    sync::OnceLock,
    time::{Duration, Instant},
};

use crate::{
    fluent::{
        self, icon, icon_sized, rectf, round_rect, text, text_width, Align, Canvas, Font, RectF,
    },
    tokens::{self, SPACE},
};

/// One line of Windows' "lines to scroll" setting, in logical px: 100 px a notch at its default of 3, as in browsers.
const WHEEL_LINE: f32 = 100.0 / 3.0;
/// The same line for a touchpad, whose steps Windows measures in lines of text.
const TOUCH_LINE: f32 = 16.0;
/// A page follows its target: 63 % of the way is done after this long. Under two fingers it stays closer.
const WHEEL_FOLLOW_MS: f32 = 45.0;
const TOUCH_FOLLOW_MS: f32 = 18.0;
/// A whole notch this soon after a part of one belongs to the same touchpad swipe.
const SWIPE: Duration = Duration::from_millis(400);
/// The scrollbar thumb never gets shorter than this.
const MIN_THUMB: f32 = scrollbar::MIN_THUMB;

/// A scroll on its way: where to, how closely it follows and how far in time it has come.
#[derive(Debug, Clone, Copy)]
struct Glide {
    to: f32,
    follow_ms: f32,
    at: Instant,
}

/// Scroll state of a list or page. Lengths share one unit chosen by the
/// caller; the wheel steps are in logical px, so use logical px.
#[derive(Debug, Clone)]
pub struct Scroll {
    pub offset: f32,
    pub content: f32,
    pub view: f32,
    glide: Option<Glide>,
    /// The last part of a notch: only a precise device (a touchpad) sends those.
    touched: Option<Instant>,
}

impl Scroll {
    /// `content` is the full height, `view` the visible height.
    pub fn new(content: f32, view: f32) -> Self {
        Self {
            offset: 0.0,
            content,
            view,
            glide: None,
            touched: None,
        }
    }

    fn max_offset(&self) -> f32 {
        (self.content - self.view).max(0.0)
    }

    /// Keeps `offset` inside 0..=content-view.
    pub fn clamp(&mut self) {
        self.offset = self.offset.clamp(0.0, self.max_offset());
    }

    /// A wheel event (120 = one notch, positive = up). It moves the target; `tick` moves the page after it, a
    /// little in every frame, however often or seldom the device reports.
    pub fn wheel(&mut self, delta: i32, now: Instant) {
        let (reduced, lines) = (
            crate::fluent::reduced_motion(),
            crate::fluent::wheel_lines(),
        );
        self.wheel_with(reduced, lines, delta, now);
    }

    /// `wheel`, with reduced motion and Windows' lines per notch given (`u32::MAX`: a page per notch).
    fn wheel_with(&mut self, reduced: bool, lines: u32, delta: i32, now: Instant) {
        let swiping = |t| now.saturating_duration_since(t) < SWIPE;
        let touch = delta % 120 != 0 || self.touched.is_some_and(swiping);
        let (line, follow_ms) = if touch {
            self.touched = Some(now);
            (TOUCH_LINE, TOUCH_FOLLOW_MS)
        } else {
            (WHEEL_LINE, WHEEL_FOLLOW_MS)
        };
        let step = if lines == u32::MAX {
            self.view * 0.9
        } else {
            lines as f32 * line
        };
        let to = self.target() - delta as f32 / 120.0 * step;
        self.follow(reduced, to, follow_ms, now);
    }

    fn follow(&mut self, reduced: bool, to: f32, follow_ms: f32, now: Instant) {
        let to = to.clamp(0.0, self.max_offset());
        // At a limit there is nothing to move, so no frame is asked for.
        if reduced || to == self.offset {
            return self.jump(to);
        }
        let at = self.glide.map_or(now, |g| g.at);
        self.glide = Some(Glide { to, follow_ms, at });
    }

    /// Where the offset is heading: the target of the scroll on its way, else the
    /// offset itself.
    pub fn target(&self) -> f32 {
        self.glide.map_or(self.offset, |g| g.to)
    }

    /// Glides to `target` (clamped), like a wheel step of any size: paging
    /// keys and track clicks.
    pub fn ease_to(&mut self, target: f32, now: Instant) {
        self.follow(
            crate::fluent::reduced_motion(),
            target,
            WHEEL_FOLLOW_MS,
            now,
        );
    }

    /// Jumps to `offset` (clamped) with no animation: dragging the thumb,
    /// or keeping the view still while the content changes.
    pub fn jump(&mut self, offset: f32) {
        self.glide = None;
        self.offset = offset;
        self.clamp();
    }

    /// True while a scroll is on its way (read-only; `tick` advances it).
    pub fn animating(&self) -> bool {
        self.glide.is_some()
    }

    /// Advances the scroll to `now`; true while it is still on its way (ask for another frame).
    pub fn tick(&mut self, now: Instant) -> bool {
        let Some(g) = self.glide else {
            return false;
        };
        // The page may have become shorter since.
        let to = g.to.min(self.max_offset());
        let ms = now.saturating_duration_since(g.at).as_secs_f32() * 1000.0;
        let left = (to - self.offset) * (-ms / g.follow_ms).exp();
        self.offset = to - left;
        self.glide = (left.abs() >= 0.25).then_some(Glide { to, at: now, ..g });
        if self.glide.is_none() {
            self.offset = to;
        }
        self.clamp();
        self.glide.is_some()
    }

    /// Scrollbar thumb as (top, height) in the view; None when all fits.
    pub fn thumb(&self) -> Option<(f32, f32)> {
        if self.content <= self.view || self.view <= 0.0 {
            return None;
        }
        let h = (self.view * self.view / self.content)
            .max(MIN_THUMB)
            .min(self.view);
        let top = self.offset.clamp(0.0, self.max_offset()) / self.max_offset() * (self.view - h);
        Some((top, h))
    }
}

/// Rows to build for a virtual list: those in view plus one of overscan
/// on each side, never past `count`.
pub fn visible_range(offset: f32, view: f32, row_h: f32, count: usize) -> Range<usize> {
    if row_h <= 0.0 || count == 0 {
        return 0..0;
    }
    let top = offset.max(0.0);
    let first = (top / row_h).floor() as usize;
    let last = ((top + view.max(0.0)) / row_h).ceil() as usize;
    first.saturating_sub(1).min(count)..(last + 1).min(count)
}

/// Item rectangles of the nav rail, top to bottom, as (rect, index). The
/// positions do not depend on `_selected` (selecting never shifts the
/// layout); callers pass the selection to `draw_nav_item`.
pub fn nav_rail(r: RectF, s: f32, items: &[&str], _selected: usize) -> Vec<(RectF, usize)> {
    // A sidebar (words beside the icons) has shorter rows than the icon rail.
    let row = if is_side(r, s) { 44.0 } else { 56.0 };
    let (margin, h, gap) = (SPACE[1] * s, row * s, SPACE[0] * s);
    (0..items.len())
        .map(|i| {
            let top = r.top + margin + i as f32 * (h + gap);
            (rectf(r.left + margin, top, r.right - margin, top + h), i)
        })
        .collect()
}

/// Whether a nav area or item is wide enough to put the words beside the icon.
fn is_side(r: RectF, s: f32) -> bool {
    r.right - r.left > 100.0 * s
}

/// How a selection is marked: its fill and the colour of its label and icon. In the Relay look every selection
/// (side bar, Settings sub-nav, the chosen phone) is a tonal accent fill with the label in the accent; Native keeps
/// the system's hover fill and plain text.
pub fn selected_style(p: &fluent::Palette) -> ((u32, f32), u32) {
    if p.relay {
        ((p.primary, 0.12), p.primary)
    } else {
        ((p.hover, 1.0), p.text)
    }
}

/// A row of the open Relay side bar (logical px).
pub const SIDE_OPEN: f32 = 168.0;

/// One nav item: a pill and accent bar when selected; glyph over caption in the rail, beside it in the sidebar.
pub fn draw_nav_item(c: &Canvas, r: RectF, glyph: char, label: &str, selected: bool) {
    if selected {
        draw_selection(c, r);
    }
    draw_nav_label(c, r, glyph, label, selected);
}

/// What marks the chosen row: a tonal fill with an accent bar at its start.
pub fn draw_selection(c: &Canvas, r: RectF) {
    let p = c.p;
    let (fill, _) = selected_style(&p);
    // One 16 px bar on the glass panel's rows; else 16 px clear above and below on a tall item, and never a stub.
    let h = (r.bottom - r.top) / c.s;
    let bar = if p.relay { 16.0 } else { (h - 32.0).max(16.0) };
    let bar_gap = (h - bar) / 2.0;
    round_rect(c, &r, Some(fill), None, fluent::row_radius(c), false);
    let bar = rectf(
        r.left,
        r.top + bar_gap * c.s,
        r.left + 3.0 * c.s,
        r.bottom - bar_gap * c.s,
    );
    round_rect(
        c,
        &bar,
        Some((p.primary, 1.0)),
        None,
        fluent::pill(&bar),
        false,
    );
}

/// A nav item's icon and word, without the mark behind them.
pub fn draw_nav_label(c: &Canvas, r: RectF, glyph: char, label: &str, selected: bool) {
    let p = c.p;
    let (_, ink) = selected_style(&p);
    // On a glass panel words take the full text colour.
    let quiet = if p.relay { p.text } else { p.text2 };
    // The side bar folded to icons: the glyph alone, its name in a tooltip.
    if p.relay && r.right - r.left < 49.0 * c.s {
        let ink = if selected { p.primary } else { quiet };
        icon_sized(c, Font::IconLarge, glyph, r, ink);
        return;
    }
    if p.relay || is_side(r, c.s) {
        let g = rectf(r.left + 12.0 * c.s, r.top, r.left + 36.0 * c.s, r.bottom);
        icon_sized(
            c,
            Font::IconLarge,
            glyph,
            g,
            if selected { p.primary } else { quiet },
        );
        // While the side bar slides, the word stays where it will rest and is cut at the row's end.
        let end = if p.relay {
            r.right.max(r.left + SIDE_OPEN * c.s)
        } else {
            r.right
        };
        let l = rectf(g.right + SPACE[2] * c.s, r.top, end - 8.0 * c.s, r.bottom);
        let rgb = if selected { ink } else { quiet };
        fluent::clipped(c, r, || text(c, Font::Body, label, l, rgb, Align::Left));
        return;
    }
    // Icon and word as one block in the middle of the row.
    let (icon, word) = if p.relay {
        ((7.0, 27.0), (30.0, 46.0))
    } else {
        ((8.0, 30.0), (32.0, (r.bottom - r.top) / c.s - 4.0))
    };
    let line = |(a, b): (f32, f32)| rectf(r.left, r.top + a * c.s, r.right, r.top + b * c.s);
    icon_sized(
        c,
        Font::IconLarge,
        glyph,
        line(icon),
        if selected { p.primary } else { quiet },
    );
    let rgb = if selected { ink } else { quiet };
    text(c, Font::Caption, label, line(word), rgb, Align::Center);
}

/// Where a list page and its rows put things, in logical px. In the Relay look every list page shares one grid.
pub struct Grid {
    /// From the page's sides to its cards, from its top to the first card, and from the last card to its foot.
    pub side: f32,
    pub first: f32,
    pub foot: f32,
    /// A row's leading 20 px glyph box, from the row's left edge (Relay's 28 px square stands 4 px out of it).
    pub icon: f32,
    /// From the glyph box to the words.
    pub words: f32,
    /// From the row's right edge to its last button or word.
    pub end: f32,
    /// Between two buttons.
    pub buttons: f32,
}

pub const fn grid(relay: bool) -> Grid {
    if relay {
        Grid {
            side: 0.0,
            first: 12.0,
            foot: 12.0,
            icon: 20.0,
            words: 16.0,
            end: 16.0,
            buttons: 8.0,
        }
    } else {
        Grid {
            side: 24.0,
            first: 72.0,
            foot: 24.0,
            icon: 12.0,
            words: 12.0,
            end: 16.0,
            buttons: 8.0,
        }
    }
}

/// The glass head over Relay's list pages, as high as Home's: it stays while the rows pass under it.
pub const HEAD_H: f32 = 64.0;

/// A list page's title, with the page's buttons at its right end and as high as they are in the Relay look: on the
/// head over `view`. Elsewhere the first line of the scrolled page `r`.
pub fn title_line(r: RectF, view: RectF, s: f32, relay: bool) -> RectF {
    let (left, top, right, h) = if relay {
        let top = view.top - (HEAD_H + 32.0) / 2.0 * s;
        (r.left + SPACE[3] * s, top, r.right - SPACE[3] * s, 32.0)
    } else {
        let pad = SPACE[4] * s;
        (r.left + pad, r.top + pad, r.right - pad, 40.0)
    };
    rectf(left, top, right.max(left), top + h * s)
}

/// The colour of a line that separates rows or groups: the 3:1 edge, so it is seen (owner, 26 December).
pub const fn line_of(strong: u32) -> u32 {
    strong
}

/// The line between two rows of one card, Relay look only. `y`: where the rows meet.
pub fn row_divider(c: &Canvas, card: RectF, y: f32) {
    if !c.p.relay {
        return;
    }
    let inset = grid(true).end * c.s;
    let line = rectf(card.left + inset, y, card.right - inset, y + 1.0);
    let fill = (line_of(c.p.outline_strong), 1.0);
    round_rect(c, &line, Some(fill), None, 0.0, false);
}

/// Row parts as (icon, title, meta, trailing). The trailing column
/// (`trailing_w` px, already measured) is reserved first at the right, so
/// the title and meta stop 12 logical px short of it.
pub fn row_layout(r: RectF, s: f32, trailing_w: f32, relay: bool) -> (RectF, RectF, RectF, RectF) {
    let g = grid(relay);
    let (pad, gap) = (g.icon * s, g.words * s);
    let cy = (r.top + r.bottom) / 2.0;
    let icon_sz = 20.0 * s;
    let icon_r = rectf(
        r.left + pad,
        cy - icon_sz / 2.0,
        r.left + pad + icon_sz,
        cy + icon_sz / 2.0,
    );
    let trail_right = r.right - g.end * s;
    // The trailing column shrinks before it may touch the icon's gap; the
    // text then stops `gap` short of it (zero width if there is no room).
    let min_left = icon_r.right + gap;
    let trail_left = (trail_right - trailing_w.max(0.0)).max(min_left);
    let trail_right = trail_right.max(trail_left);
    let text_right = if trailing_w > 0.0 {
        trail_left - gap
    } else {
        trail_right
    };
    let text_left = min_left.min(text_right);
    let (title_h, meta_h) = (20.0 * s, 16.0 * s);
    let top = cy - (title_h + meta_h) / 2.0;
    let title = rectf(text_left, top, text_right, top + title_h);
    let meta = rectf(text_left, top + title_h, text_right, top + title_h + meta_h);
    let trail = rectf(trail_left, r.top, trail_right, r.bottom);
    (icon_r, title, meta, trail)
}

/// A list row: glyph, ellipsized title over a caption line, and a trailing
/// text column (time, size, status) that is never trimmed.
pub fn row(
    c: &Canvas,
    r: RectF,
    glyph: char,
    title: &str,
    meta: &str,
    trailing: &str,
    relay: bool,
) {
    let p = c.p;
    let trailing_w = text_width(c, Font::Caption, trailing).ceil() + 1.0;
    let (icon_r, mut title_r, meta_r, trail_r) = row_layout(r, c.s, trailing_w, relay);
    lead_icon(c, glyph, icon_r, p.primary, p.text2);
    if meta.is_empty() {
        // One line: the title takes the whole text block, centred.
        title_r.bottom = meta_r.bottom;
    }
    text(c, Font::Body, title, title_r, p.text, Align::Left);
    text(c, Font::Caption, meta, meta_r, p.text2, Align::Left);
    text(c, Font::Caption, trailing, trail_r, p.text2, Align::Right);
}

/// A row's leading glyph in the 20 px box `g`: in the Relay look in a 28 px tonal square in `tone`, so every list
/// opens with the same mark; elsewhere the plain glyph in `plain`.
pub fn lead_icon(c: &Canvas, glyph: char, g: RectF, tone: u32, plain: u32) {
    if !c.p.relay {
        return icon(c, glyph, g, plain);
    }
    let (cx, cy, h) = (
        (g.left + g.right) / 2.0,
        (g.top + g.bottom) / 2.0,
        14.0 * c.s,
    );
    let square = rectf(cx - h, cy - h, cx + h, cy + h);
    // The tone behind a glyph is a circle in the Relay look, like every icon button.
    let radius = if c.p.relay {
        fluent::pill(&square)
    } else {
        fluent::row_radius(c)
    };
    round_rect(c, &square, Some((tone, 0.10)), None, radius, false);
    icon(c, glyph, g, tone);
}

/// Card surface: token card fill and 1 px stroke; in the Relay look a pane with the corners of every other pane.
pub fn card(c: &Canvas, r: RectF) {
    #[cfg(test)]
    fluent::seen::push(fluent::seen::Ink::Card(r));
    let radius = if c.p.relay {
        fluent::pane_radius(c)
    } else {
        fluent::row_radius(c)
    };
    round_rect(
        c,
        &r,
        Some((c.p.card, 1.0)),
        Some(c.p.stroke),
        radius,
        false,
    );
}

/// Pill with a tinted fill and `rgb` text.
pub fn badge(c: &Canvas, r: RectF, label: &str, rgb: u32) {
    let radius = (r.bottom - r.top) / 2.0;
    round_rect(c, &r, Some((rgb, 0.16)), None, radius, false);
    text(c, Font::Caption, label, r, rgb, Align::Center);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InfoKind {
    Info,
    Warning,
    Error,
}

/// Inline message bar: tinted fill, kind glyph in the kind colour, text.
pub fn info_bar(c: &Canvas, r: RectF, kind: InfoKind, message: &str) {
    let p = c.p;
    let (rgb, glyph) = match kind {
        InfoKind::Info => (p.primary, '\u{E946}'),
        InfoKind::Warning => (p.warning, '\u{E7BA}'),
        InfoKind::Error => (p.danger, '\u{EA39}'),
    };
    let radius = fluent::row_radius(c);
    round_rect(c, &r, Some((rgb, 0.12)), Some(p.stroke), radius, false);
    let pad = SPACE[2] * c.s;
    let g = rectf(r.left + pad, r.top, r.left + pad + 20.0 * c.s, r.bottom);
    icon(c, glyph, g, rgb);
    let t = rectf(g.right + SPACE[1] * c.s, r.top, r.right - pad, r.bottom);
    text(c, Font::Body, message, t, p.text, Align::Left);
}

/// What a page says when it has nothing to show: glyph, title and body as one block in the middle of `r`.
pub fn empty_state(c: &Canvas, r: RectF, glyph: char, title: &str, body: &str) {
    let p = c.p;
    if p.relay {
        return draw_empty_page(c, &empty_page(r, c.s, body, 0.0), glyph, title, body);
    }
    let (ih, th, gap) = (32.0 * c.s, 24.0 * c.s, SPACE[1] * c.s);
    // The hint wraps, clear of the pane's sides: a narrow window cuts none of it.
    let (l, rr) = (r.left + SPACE[3] * c.s, r.right - SPACE[3] * c.s);
    let bh = fluent::wrapped_height(Font::Body, c.s, body, rr - l)
        .0
        .max(20.0 * c.s);
    let top = (r.top + r.bottom - (ih + gap + th + bh)) / 2.0;
    let g = rectf(r.left, top, r.right, top + ih);
    icon_sized(c, Font::IconLarge, glyph, g, p.text2);
    let t = rectf(r.left, g.bottom + gap, r.right, g.bottom + gap + th);
    text(c, Font::BodyStrong, title, t, p.text, Align::Center);
    let b = rectf(l, t.bottom, rr, t.bottom + bh);
    fluent::text_wrapped(c, Font::Body, body, b, p.text2, Align::Center);
}

/// An empty list page of the Relay look: the words and, under them, the button that gets it going, centred as one
/// block between the title line and the page's bottom padding.
pub struct EmptyPage {
    /// Under it all: words lie on a pane, never on the wallpaper itself.
    pub pane: RectF,
    pub words: RectF,
    /// The tonal square, the block's top edge.
    pub square: RectF,
    pub button: RectF,
}

/// `area`: from the first card's top to the bottom padding. `button_w` 0: no button.
pub fn empty_page(area: RectF, s: f32, body: &str, button_w: f32) -> EmptyPage {
    let below = if button_w > 0.0 { 16.0 + 32.0 } else { 0.0 } * s;
    let pad = SPACE[4] * s;
    let wide = empty_width(area.right - area.left - 2.0 * pad, s);
    let words_h = empty_height(wide, s, 28.0, body);
    let top = ((area.top + area.bottom - words_h - below) / 2.0)
        .max(area.top + pad)
        .round();
    let (cx, half) = ((area.left + area.right) / 2.0, button_w * s / 2.0);
    let words = rectf(cx - wide / 2.0, top, cx + wide / 2.0, top + words_h);
    let bottom = words.bottom + below;
    EmptyPage {
        pane: rectf(words.left - pad, top - pad, words.right + pad, bottom + pad),
        words,
        square: rectf(cx - 20.0 * s, top, cx + 20.0 * s, top + 40.0 * s),
        button: rectf(cx - half, bottom - 32.0 * s, cx + half, bottom),
    }
}

pub fn draw_empty_page(c: &Canvas, page: &EmptyPage, glyph: char, title: &str, body: &str) {
    card(c, page.pane);
    empty_block(c, page.words, glyph, (Font::Title, 28.0), title, body);
}

/// Lines of about 40 letters, or as wide as there is room.
fn empty_width(width: f32, s: f32) -> f32 {
    width.min(320.0 * s)
}

/// How high an empty state is: the square, the title and its wrapped body.
fn empty_height(width: f32, s: f32, title_h: f32, body: &str) -> f32 {
    let body_h = fluent::wrapped_height(Font::Body, s, body, empty_width(width, s)).0;
    (40.0 + SPACE[2] + title_h + SPACE[0]) * s + body_h
}

/// The same for one pane of a page: its title is no bigger than the pane's heading.
pub fn empty_pane(c: &Canvas, r: RectF, glyph: char, title: &str, body: &str) {
    empty_block(c, r, glyph, (Font::BodyStrong, 20.0), title, body);
}

fn empty_block(
    c: &Canvas,
    r: RectF,
    glyph: char,
    (font, title_h): (Font, f32),
    title: &str,
    body: &str,
) {
    let (s, p) = (c.s, c.p);
    let cx = (r.left + r.right) / 2.0;
    let half = empty_width(r.right - r.left, s) / 2.0;
    let (icon, gap) = (40.0 * s, SPACE[2] * s);
    let high = empty_height(r.right - r.left, s, title_h, body);
    let top = ((r.top + r.bottom - high) / 2.0).max(r.top).round();
    let square = rectf(cx - icon / 2.0, top, cx + icon / 2.0, top + icon);
    let radius = if p.relay {
        fluent::pill(&square)
    } else {
        fluent::row_radius(c)
    };
    round_rect(c, &square, Some((p.primary, 0.10)), None, radius, false);
    icon_sized(c, Font::IconLarge, glyph, square, p.primary);
    let y = square.bottom + gap;
    let t = rectf(r.left, y, r.right, y + title_h * s);
    text(c, font, title, t, p.text, Align::Center);
    let b = rectf(cx - half, t.bottom + SPACE[0] * s, cx + half, r.bottom);
    fluent::text_wrapped(c, Font::Body, body, b, p.text2, Align::Center);
}

/// Pulse period of loading placeholders.
const PULSE_MS: u128 = 1200;

/// Placeholder fill opacity `ms` after the start: a triangle wave, 0.06..0.14.
fn pulse_alpha(ms: u128) -> f32 {
    let phase = (ms % PULSE_MS) as f32 / PULSE_MS as f32;
    let tri = 1.0 - (phase * 2.0 - 1.0).abs();
    0.06 + 0.08 * tri
}

/// The placeholder's opacity: still (the middle of the pulse) under reduced motion.
fn skeleton_alpha(ms: u128, reduced: bool) -> f32 {
    if reduced {
        0.10
    } else {
        pulse_alpha(ms)
    }
}

/// A page showing a skeleton must keep its frame timer running while the placeholder pulses; with
/// reduced motion it is still, so no timer is needed.
#[allow(dead_code)] // the pages that show a skeleton ask it when they set their frame timer
pub fn skeleton_animates(reduced: bool) -> bool {
    !reduced
}

/// Loading placeholder block that pulses with `now` (it needs frames until
/// replaced by real content).
pub fn skeleton(c: &Canvas, r: RectF, now: Instant) {
    static START: OnceLock<Instant> = OnceLock::new();
    let start = *START.get_or_init(Instant::now);
    let ms = now.saturating_duration_since(start).as_millis();
    let radius = if c.p.relay {
        fluent::row_radius(c)
    } else {
        tokens::RADIUS[0] * c.s
    };
    round_rect(
        c,
        &r,
        Some((
            c.p.text,
            skeleton_alpha(ms, crate::fluent::reduced_motion()),
        )),
        None,
        radius,
        false,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn skeleton_is_still_with_reduced_motion() {
        let still = skeleton_alpha(0, true);
        for ms in [1, 300, 600, 900, 1_199, 5_000] {
            assert_eq!(skeleton_alpha(ms, true), still, "{ms} ms");
        }
        assert!(
            !skeleton_animates(true),
            "no frame timer for a still skeleton"
        );
        assert!(skeleton_animates(false));
        // Moving otherwise.
        assert_ne!(skeleton_alpha(0, false), skeleton_alpha(600, false));
    }

    #[test]
    fn only_visible_rows_plus_overscan() {
        assert_eq!(visible_range(0.0, 400.0, 48.0, 1000), 0..10);
        assert_eq!(visible_range(48.0 * 500.0, 400.0, 48.0, 1000), 499..510);
        assert_eq!(visible_range(0.0, 400.0, 48.0, 3), 0..3);
    }
    #[test]
    fn scroll_clamps_and_hides_thumb_when_content_fits() {
        let mut s = Scroll::new(300.0, 400.0);
        assert!(s.thumb().is_none());
        s.content = 2000.0;
        s.offset = 5000.0;
        s.clamp();
        assert_eq!(s.offset, 1600.0);
    }
    #[test]
    fn live_figures_keep_one_width() {
        // Sizes and progress change digit by digit: proportional figures would make the line jitter (M5).
        let shot = crate::d2d::Shot {
            look: crate::look::Look::Relay,
            dark: false,
            high_contrast: false,
            s: 1.0,
        };
        let mut w = [(0.0f32, 0.0f32); 2];
        crate::d2d::render_surface(
            crate::look::SurfaceKind::MainWindow,
            shot,
            120,
            40,
            |c, _| {
                for (k, font) in [Font::Caption, Font::Body].into_iter().enumerate() {
                    w[k] = (
                        crate::fluent::figures_width(c, font, "1111"),
                        crate::fluent::figures_width(c, font, "8888"),
                    );
                }
            },
        );
        for (a, b) in w {
            assert!(
                a > 0.0 && (a - b).abs() < 0.5,
                "1111 is {a} px, 8888 is {b} px"
            );
        }
    }

    #[test]
    fn one_selected_style_in_the_relay_look() {
        // The side bar, the Settings sub-nav and the chosen phone chip all mark a selection the same way: a tonal
        // accent fill with the label and icon in the accent. Native keeps the system's hover fill and plain text.
        for dark in [false, true] {
            let relay = crate::fluent::palette_for(crate::look::Look::Relay, dark);
            assert_eq!(
                selected_style(&relay),
                ((relay.primary, 0.12), relay.primary),
                "dark={dark}"
            );
            let native = crate::fluent::palette_for(crate::look::Look::Native, dark);
            assert_eq!(
                selected_style(&native),
                ((native.hover, 1.0), native.text),
                "dark={dark}"
            );
        }
    }

    #[test]
    fn long_titles_never_reach_the_trailing_column() {
        let (_, title, _, trail) = row_layout(rectf(0., 0., 360., 48.), 1.0, 90.0, false);
        assert!(title.right <= trail.left - 8.0);
    }
    #[test]
    fn nav_rail_marks_the_selected_item() {
        let r = nav_rail(
            rectf(0., 0., 72., 600.),
            1.0,
            &["Home", "History", "Devices", "Settings"],
            2,
        );
        assert_eq!(r.len(), 4);
        assert!(r[0].0.top < r[1].0.top);
    }

    /// Where the page is after each frame of a 240 Hz screen, while wheel steps (at ms, delta) come in.
    fn frames(s: &mut Scroll, steps: &[(u64, i32)], count: u32) -> Vec<f32> {
        let t0 = Instant::now();
        let mut steps = steps.iter().peekable();
        (1..=count)
            .map(|k| {
                let now = t0 + Duration::from_micros(u64::from(k) * 4_167);
                while let Some((ms, delta)) =
                    steps.next_if(|(ms, _)| t0 + Duration::from_millis(*ms) <= now)
                {
                    s.wheel_with(false, 3, *delta, t0 + Duration::from_millis(*ms));
                }
                s.tick(now);
                s.offset
            })
            .collect()
    }

    #[test]
    fn two_fingers_move_the_page_a_little_in_every_frame() {
        // A touchpad reports every 7 ms, the screen shows a frame every 4.2 ms.
        let steps: Vec<_> = (0..100).map(|k| (k * 7, -17)).collect();
        let mut s = Scroll::new(20_000.0, 400.0);
        let at = frames(&mut s, &steps, 200);
        let moved: Vec<f32> = at[24..160].windows(2).map(|w| w[1] - w[0]).collect();
        let mean = moved.iter().sum::<f32>() / moved.len() as f32;
        for m in &moved {
            assert!(
                (0.6 * mean..1.4 * mean).contains(m),
                "a frame moved {m} px, the average is {mean}"
            );
        }
        // Lifted: it comes to rest soon, exactly where the fingers left it.
        assert!((s.offset - 100.0 * 17.0 / 120.0 * 48.0).abs() < 0.01);
        assert!(!s.animating());
    }

    #[test]
    fn a_whole_notch_inside_a_touchpad_swipe_is_one_more_step_of_it() {
        // A fast swipe can report exactly 120: it goes as far as its neighbours, and nothing before it is lost.
        let mut s = Scroll::new(20_000.0, 400.0);
        frames(&mut s, &[(0, -110), (7, -120), (14, -130)], 200);
        assert!(
            (s.offset - 360.0 / 120.0 * 48.0).abs() < 0.01,
            "{}",
            s.offset
        );
    }

    #[test]
    fn another_notch_never_slows_the_page() {
        let mut s = Scroll::new(20_000.0, 400.0);
        let at = frames(&mut s, &[(0, -120), (50, -120), (100, -120)], 40);
        let speed: Vec<f32> = at.windows(2).map(|w| w[1] - w[0]).collect();
        // The notches of 50 and 100 ms reach the frames that end at 50.0 and 100.0 ms.
        for k in [10, 22] {
            assert!(
                speed[k] >= speed[k - 1],
                "frame {k}: {} px after {}",
                speed[k],
                speed[k - 1]
            );
        }
    }

    #[test]
    fn a_step_counts_by_device_and_a_notch_follows_windows_line_setting() {
        let t0 = Instant::now();
        let mut s = Scroll::new(2000.0, 400.0);
        // A precise device sends parts of a notch.
        s.wheel_with(false, 3, -30, t0);
        assert_eq!(s.target(), 12.0);
        s.wheel_with(false, 3, 10, t0);
        assert_eq!(s.target(), 8.0);
        // A mouse: three lines go 100 px as in a browser, six twice as far, "a page" most of the view.
        for (lines, to) in [(3, 100.0), (6, 200.0), (u32::MAX, 360.0), (0, 0.0)] {
            let mut s = Scroll::new(2000.0, 400.0);
            s.wheel_with(false, lines, -120, t0);
            assert_eq!(s.target(), to, "{lines} lines");
        }
        // Animations off in Windows: it is there at once.
        let mut s = Scroll::new(2000.0, 400.0);
        s.wheel_with(true, 3, -120, t0);
        assert_eq!(s.offset, 100.0);
        assert!(!s.animating());
    }

    #[test]
    fn a_scroll_ends_when_its_page_gets_shorter() {
        let t0 = Instant::now();
        let mut s = Scroll::new(2000.0, 400.0);
        s.ease_to(1600.0, t0);
        s.tick(t0 + Duration::from_millis(20));
        s.content = 900.0;
        assert!(
            !s.tick(t0 + Duration::from_secs(1)),
            "no frame is asked for"
        );
        assert_eq!(s.offset, 500.0);
    }

    #[test]
    fn wheel_eases_one_notch_down_and_stays_in_range() {
        let t0 = Instant::now();
        let mut s = Scroll::new(2000.0, 400.0);
        s.wheel_with(false, 3, -120, t0);
        assert!(s.tick(t0 + Duration::from_millis(10)));
        assert!(s.offset > 0.0 && s.offset < 100.0);
        assert!(!s.tick(t0 + Duration::from_millis(500)));
        assert_eq!(s.offset, 100.0);
        s.wheel_with(false, 3, 120 * 5, t0 + Duration::from_millis(600));
        s.tick(t0 + Duration::from_millis(1200));
        assert_eq!(s.offset, 0.0);
    }

    #[test]
    fn thumb_tracks_the_offset() {
        let mut s = Scroll::new(2000.0, 400.0);
        assert_eq!(s.thumb(), Some((0.0, 80.0)));
        s.offset = 1600.0;
        let (top, h) = s.thumb().unwrap();
        assert_eq!(top + h, 400.0);
    }

    #[test]
    fn jump_and_ease_to_clamp_and_cancel_the_ease() {
        let t0 = Instant::now();
        let mut s = Scroll::new(2000.0, 400.0);
        s.ease_to(5000.0, t0);
        assert_eq!(s.target(), 1600.0);
        assert!(!s.tick(t0 + Duration::from_millis(500)));
        assert_eq!(s.offset, 1600.0);
        s.ease_to(0.0, t0);
        s.jump(300.0);
        assert!(!s.animating(), "a jump ends the ease");
        assert_eq!((s.offset, s.target()), (300.0, 300.0));
        s.jump(-10.0);
        assert_eq!(s.offset, 0.0);
    }

    #[test]
    fn pulse_stays_in_its_band() {
        for ms in (0..2400).step_by(50) {
            let a = pulse_alpha(ms);
            assert!((0.06..=0.14 + 1e-6).contains(&a), "{ms}: {a}");
        }
    }

    #[test]
    fn trailing_column_shrinks_instead_of_overlapping_the_text() {
        let gap = SPACE[2];
        for (w, h, trailing) in [
            (360.0, 48.0, 360.0),
            (40.0, 48.0, 90.0),
            (120.0, 48.0, 500.0),
        ] {
            let (icon, title, meta, trail) = row_layout(rectf(0., 0., w, h), 1.0, trailing, false);
            for t in [title, meta] {
                assert!(t.right >= t.left, "width >= 0 in {w}px row");
                assert!(
                    t.right <= trail.left - gap,
                    "{w}px row, trailing {trailing}"
                );
            }
            assert!(trail.right >= trail.left);
            assert!(trail.left >= icon.right, "trailing stays off the icon");
        }
    }

    #[test]
    fn scroll_animation_is_read_only_and_idle_at_the_limits() {
        let t0 = Instant::now();
        let mut s = Scroll::new(2000.0, 400.0);
        s.wheel_with(false, 3, 120, t0); // up at the top: nothing to ease
        assert!(!s.animating());
        s.wheel_with(false, 3, -120, t0);
        assert!(s.animating());
        assert_eq!(s.offset, 0.0, "animating() does not advance the ease");
        s.tick(t0 + Duration::from_millis(500));
        assert!(!s.animating());
        let mut end = Scroll::new(2000.0, 400.0);
        end.offset = 1600.0;
        end.wheel_with(false, 3, -120, t0); // down at the bottom
        assert!(!end.animating());
    }

    #[test]
    #[allow(unsafe_code)]
    fn long_mixed_titles_stay_inside_their_rect() {
        let hwnd = crate::d2d::test_window();
        let mut surface = crate::d2d::Surface::new(
            hwnd,
            crate::d2d::Backdrop::Opaque,
            crate::look::SurfaceKind::MainWindow,
        )
        .expect("surface");
        let title = "photo \u{1F4F7} \u{05E9}\u{05DC}\u{05D5}\u{05DD} ".repeat(16);
        assert!(title.chars().count() >= 200);
        let mut widths = (0.0, f32::MAX);
        surface
            .draw(|dc| {
                let c = Canvas {
                    dc,
                    s: 1.0,
                    p: fluent::palette(),
                };
                let r = rectf(0.0, 0.0, 200.0, 48.0);
                let tw = text_width(&c, Font::Caption, "12:04").ceil() + 1.0;
                let (_, title_r, _, _) = row_layout(r, 1.0, tw, false);
                row(&c, r, '\u{E8A5}', &title, "meta", "12:04", false);
                widths = (
                    title_r.right - title_r.left,
                    fluent::laid_out_width(&c, Font::Body, &title, title_r, Align::Left),
                );
            })
            .expect("draw");
        assert!(widths.1 <= widths.0 + 0.5, "{} > {}", widths.1, widths.0);
        drop(surface);
        // SAFETY: our own test window, made above on this thread.
        unsafe {
            let _ = windows::Win32::UI::WindowsAndMessaging::DestroyWindow(hwnd);
        }
    }

    #[test]
    #[allow(unsafe_code)]
    fn widgets_draw_in_a_hidden_window() {
        use crate::{
            d2d::{Backdrop, Surface},
            fluent::palette,
        };
        let hwnd = crate::d2d::test_window();
        let mut surface =
            Surface::new(hwnd, Backdrop::Opaque, crate::look::SurfaceKind::MainWindow)
                .expect("surface");
        surface
            .draw(|dc| {
                let c = Canvas {
                    dc,
                    s: 1.0,
                    p: palette(),
                };
                let r = rectf(0.0, 0.0, 200.0, 48.0);
                card(&c, r);
                badge(&c, r, "Online", c.p.success);
                info_bar(&c, r, InfoKind::Warning, "Reconnecting\u{2026}");
                empty_state(&c, r, '\u{E8EA}', "Nothing here", "Send a file to start");
                row(
                    &c,
                    r,
                    '\u{E8A5}',
                    "a very long file name.txt",
                    "from phone",
                    "12:04",
                    false,
                );
                skeleton(&c, r, Instant::now());
                for (rect, i) in nav_rail(r, 1.0, &["Home"], 0) {
                    draw_nav_item(&c, rect, '\u{E80F}', "Home", i == 0);
                }
            })
            .expect("draw");
        drop(surface);
        // SAFETY: our own test window, made above on this thread.
        unsafe {
            let _ = windows::Win32::UI::WindowsAndMessaging::DestroyWindow(hwnd);
        }
    }
}

#[cfg(test)]
mod line_tests {
    #[test]
    fn a_separating_line_reaches_three_to_one_on_its_card() {
        fn lum(c: u32) -> f64 {
            let ch = |v: u32| {
                let v = f64::from(v & 0xff) / 255.0;
                if v <= 0.04045 {
                    v / 12.92
                } else {
                    ((v + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * ch(c >> 16) + 0.7152 * ch(c >> 8) + 0.0722 * ch(c)
        }
        use crate::tokens::{DARK, LIGHT, RELAY_DARK_COLORS, RELAY_LIGHT_COLORS};
        for t in [LIGHT, DARK, RELAY_LIGHT_COLORS, RELAY_DARK_COLORS] {
            let (a, b) = (
                lum(super::line_of(t.outline_strong)),
                lum(t.surface_variant),
            );
            let ratio = (a.max(b) + 0.05) / (a.min(b) + 0.05);
            assert!(ratio >= 3.0, "{ratio:.2}");
        }
    }
}
