//! Content pages of the main window. Each page lays out its clickable parts
//! as [`Hit`]s (pure, testable without a window), draws itself and the hits
//! over a `Canvas`, and turns a click on a hit into an [`Action`]. The window
//! owns the frame, the nav rail, scrolling, keyboard focus and the Settings
//! search box (a native child it places at `settings::search_rect`).

pub mod combined;
pub mod devices;
pub mod home;
pub mod settings;
pub mod timeline;
pub mod timeline_view;
pub mod transfers;

use std::borrow::Cow;
use std::sync::Arc;

use crate::fluent::{Canvas, RectF};
use crate::main_window::Page;
use crate::{settings_groups, settings_rows};

/// A list as it was before the change it is crossing from: its rows glide from where they stood, so that a day
/// closes over its rows and the rows below a removed one move up instead of jumping.
#[derive(Clone, Debug, PartialEq)]
pub struct Was {
    pub timeline: Option<Arc<timeline::TimelineModel>>,
    pub transfers: Option<Arc<transfers::TransfersModel>>,
    /// How much further the page is scrolled now than it was then, in pixels.
    pub shift: f32,
    /// How far the rows have come (0 to 1).
    pub t: f32,
}

/// How far from its place a row still is, `t` of the way there: `old` and `new` are its place in the list then
/// and now (pixels), never further off than the view is tall.
pub(crate) fn left_to_go(old: f32, new: f32, shift: f32, t: f32, reach: f32) -> f32 {
    (old - new + shift).clamp(-reach, reach) * (1.0 - t)
}

/// What the pages show, rebuilt by the UI thread on every model change
/// (`main_window::refresh`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Model {
    pub home: home::HomeModel,
    /// Set for a frame while a list's rows are on their way.
    pub was: Option<Was>,
    /// Shared: the paint snapshot clones the model every frame.
    pub timeline: Arc<timeline::TimelineModel>,
    pub devices: devices::DevicesModel,
    pub transfers: transfers::TransfersModel,
    /// The tray fills `rows`; the window keeps the sub-page and the query
    /// (they are its own state) and copies them in.
    pub settings: settings::SettingsModel,
}

impl Model {
    /// What Home says about the shown phone that the other pages already hold: which phone it is, its battery and
    /// the files waiting in its queue.
    pub fn fill_home(&mut self) {
        let Some(live) = self.devices.default.and_then(|k| self.devices.live.get(k)) else {
            return;
        };
        let id = live.id.to_string();
        if let Some(card) = self.home.phone.as_mut() {
            card.id = Some(live.id);
            card.battery = live.battery;
        }
        self.home.slot = self.devices.default;
        self.home.queued = self
            .transfers
            .queued
            .iter()
            .filter(|q| q.peer == id)
            .map(|q| (q.id, q.name.clone(), q.status.clone()))
            .collect();
    }

    /// Tells every page which look lays it out.
    pub fn set_relay(&mut self, on: bool) {
        self.home.relay = on;
        self.devices.relay = on;
        self.transfers.relay = on;
        self.settings.rows.relay = on;
        // Shared with the cache it came from: copied only when it was built for the other look.
        if self.timeline.relay != on {
            let t = Arc::make_mut(&mut self.timeline);
            t.relay = on;
            *t = t.with_expansion(&t.exp);
        }
    }
}

/// A clickable, focusable part of a page. `id` is unique within its page and
/// stable across layouts (keyboard focus follows it); `r` is in pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hit {
    pub id: u32,
    pub r: RectF,
}

/// What a click on a page asks of the window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    /// Switch to another page ("See all" on Home opens the Timeline).
    Go(Page),
    /// Run a flyout command (Home's quick actions and Pair), through the
    /// same handler the flyout uses.
    Flyout(crate::flyout::Action),
    /// Start audio sharing in this direction, or cancel its open question
    /// (the tray menu's entry).
    Audio(crate::audio_state::Dir),
    /// Send the clipboard's text once (the tray's "Send clipboard").
    SendClipboard,
    /// Send what is typed in the message box; the window holds it and turns this into `SendText`.
    SendDraft,
    /// Open the name field on phone `usize`'s row.
    StartRename(usize),
    Rename(usize, String),
    /// Send this typed message to the default phone.
    SendText(String),
    /// Start Relay again after its core stopped (the tray restarts itself).
    Restart,
    /// Resume Relay after a pause (the tray menu's Resume).
    Resume,
    /// The button beside why the phone is not connected.
    Fix(crate::diagnose::Cause),
    /// Pause Relay (the tray menu's Pause).
    /// End a running session the way the tray menu does.
    Stop(home::SessionKind),
    /// Remove the paired device at this index (the tray asks first).
    Unpair(usize),
    /// Make the paired device at this index the one sends go to when none is chosen.
    MakeDefault(usize),
    /// Show this phone's conversation: it becomes the default and Home opens.
    OpenPhone(usize),
    /// Cancel or retry the transfer with this id (the registry's own cancel and retry).
    TransferCancel(u64),
    TransferRetry(u64),
    /// Pause or resume the whole send queue (the file sending stops too and keeps its place).
    QueuePause,
    QueueResume,
    /// Take a waiting file out of a phone's queue (its queue key and the item id).
    QueueRemove(String, u64),
    /// Hold one waiting file, or let a held one go again (queue key and item id).
    QueueHold(String, u64),
    QueueRelease(String, u64),
    /// Cancel everything: what waits and what sends.
    QueueCancelAll,
    /// Pause the file being sent from this path (it goes back to the queue, held).
    /// The phone (hex id) and the file being sent to it.
    TransferHold(String, std::path::PathBuf),
    /// Take a finished, failed or cancelled transfer off the list.
    TransferDismiss(u64),
    /// Tick or untick one Transfers row; tick every row; untick all.
    ToggleSelect(transfers::SelKey),
    SelectAll(Vec<transfers::SelKey>),
    ClearSelection,
    /// Several actions from one click (the bar over ticked rows).
    Many(Vec<Action>),
    /// Files dropped on the main window: sent to a phone (asking which when several are paired).
    DropFiles(Vec<std::path::PathBuf>),
    /// Open a received or sent file, or show it in Explorer; the tray
    /// checks first that it is still there.
    OpenFile(String),
    ShowInFolder(String),
    /// A Settings control, applied by the tray as the settings window did.
    Settings(settings_rows::Action),
    /// Show another Settings page (handled by the window, like `Go`).
    SettingsPage(settings_groups::Page),
    /// Timeline: open or close one day (its local day number), or all of
    /// them (`true` = open). Handled by the window, which owns the state.
    TimelineDay(i64),
    TimelineAll(bool),
    /// Timeline: show only one kind of row.
    TimelineFilter(timeline::Filter),
    /// Timeline: the bar over ticked rows.
    ShowSelected,
    DeleteSelected,
    /// Do this on the phone with this id (hex), without making it the default.
    OnPhone(String, PhoneDo),
    /// Home's "...": the shown phone's menu (handled by the window, which owns the menu).
    PhoneMenu,
    /// Timeline: the row with this key asked for its "..." menu (handled by
    /// the window, which owns the menu).
    TimelineMenu(u32),
    /// A History row that does not open (not a file, or the file is gone): show its Details, which
    /// say why (COMPONENTS C5.2).
    TimelineDetails(u32),
    /// Put this text on the clipboard (a row's path); not shared with the phone.
    CopyText(String),
    /// The eye on a message: its entry's id.
    Reveal(u32),
    /// "Show more" / "Show less" under a message on Home (handled by the window): its entry's id.
    ShowMore(u32),
    /// Home's conversation, scrolled up: back to its end (handled by the window).
    Newest,
}

/// What a row or a phone's menu asks of one phone.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PhoneDo {
    SendFiles,
    /// The folder picker (the file picker cannot take folders).
    SendFolder,
    /// Ring the phone, or stop it ringing.
    Ring(bool),
    SendClipboard,
    /// Show its screen, or close it if it is the one showing.
    Screen,
    /// Send this text again.
    Text(String),
}

/// What kind of control a hit is, for screen readers (UI Automation).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Button,
    /// On / off (switch).
    Toggle,
    /// One of a group of choices; `selected` says which.
    Radio,
    /// A day header: expands and collapses.
    Header,
    /// A list entry (a Timeline row).
    Item,
    /// A nav rail item; `selected` marks the page shown.
    Tab,
}

/// The accessible description of a hit: derived from the same model that
/// draws and hit-tests it, so the screen reader's tree cannot drift.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Desc {
    pub name: String,
    pub role: Role,
    pub toggled: Option<bool>,
    pub expanded: Option<bool>,
    pub selected: bool,
    /// What it does: the line of its hint card, and what a screen reader reads after the name.
    pub hint: Cow<'static, str>,
    /// The shortcut, empty when it has none.
    pub keys: &'static str,
    /// The card's title where it is not the name.
    pub title: Option<&'static str>,
    /// Drawn with no words, so the card names it even with hints off.
    pub icon_only: bool,
    /// Why it cannot be used now. Such a control takes no click and no Tab.
    pub off: Option<&'static str>,
    /// The hint is a line the row already shows: a card opens only when that line is cut.
    pub on_screen: bool,
}

impl Desc {
    pub fn new(name: impl Into<String>, role: Role) -> Desc {
        Desc {
            name: name.into(),
            role,
            toggled: None,
            expanded: None,
            selected: false,
            hint: Cow::Borrowed(""),
            keys: "",
            title: None,
            icon_only: false,
            off: None,
            on_screen: false,
        }
    }

    pub fn hint(mut self, text: impl Into<Cow<'static, str>>) -> Desc {
        self.hint = text.into();
        self
    }

    pub fn keys(mut self, keys: &'static str) -> Desc {
        self.keys = keys;
        self
    }

    pub fn title(mut self, title: &'static str) -> Desc {
        self.title = Some(title);
        self
    }

    pub fn icon_only(mut self) -> Desc {
        self.icon_only = true;
        self
    }

    pub fn off(mut self, why: impl Into<Option<&'static str>>) -> Desc {
        self.off = why.into();
        self
    }

    pub fn on_screen(mut self) -> Desc {
        self.on_screen = true;
        self
    }
}

/// A page in the side bar. `folded`: only its icon shows.
pub fn nav_desc(page: Page, folded: bool) -> Desc {
    let hint = match page {
        Page::Home => "Your phone, what's running and your messages",
        Page::Devices => "Paired phones: rename, remove, set the default",
        Page::Transfers => "Files moving now, waiting or finished",
        Page::Timeline => "What was sent and received",
        Page::Settings => "Devices, clipboard, notifications, files and looks",
    };
    let d = Desc::new(page.label(), Role::Tab).hint(hint);
    if folded {
        d.icon_only()
    } else {
        d
    }
}

/// The side bar's fold button.
pub fn fold_desc(folded: bool) -> Desc {
    let name = if folded {
        "Open side bar"
    } else {
        "Fold side bar"
    };
    Desc::new(name, Role::Button)
        .hint("Shows the names beside the icons, or only the icons")
        .keys("Ctrl+B")
        .icon_only()
}

/// The description of `hit` on `page`.
pub fn describe(page: Page, hit: &Hit, m: &Model) -> Option<Desc> {
    if combined::is_side(hit) {
        return combined::side_describe(hit, &m.devices);
    }
    match page {
        Page::Home => combined::describe(hit, &m.home),
        Page::Timeline => timeline::describe(hit, &m.timeline),
        Page::Devices => devices::describe(hit, &m.devices),
        Page::Transfers => transfers::describe(hit, &m.transfers),
        Page::Settings => settings::describe(hit, &m.settings),
    }
}

/// Whether `id` is a button on the head over Relay's list pages, which rows pass under.
pub fn on_head(page: Page, id: u32) -> bool {
    match page {
        Page::Timeline => id == timeline::ALL_ID,
        Page::Devices => id == devices::PAIR_HEAD,
        Page::Transfers => transfers::HEAD_IDS.contains(&id),
        Page::Home | Page::Settings => false,
    }
}

/// Draws the title and the buttons of a list page in `line` (`widgets::title_line`).
pub fn draw_head(page: Page, c: &mut Canvas, line: RectF, m: &Model) {
    match page {
        Page::Home => {}
        Page::Timeline => timeline::draw_head(c, line, &m.timeline),
        Page::Devices => devices::draw_head(c, line, &m.devices),
        Page::Transfers => transfers::draw_head(c, line, &m.transfers),
        Page::Settings => settings::draw_head(c, line),
    }
}

/// Where `hit` really is when its rect is empty (a Settings control out of
/// view), so keyboard focus can scroll to it.
pub fn full_rect(page: Page, id: u32, r: RectF, view: RectF, s: f32, m: &Model) -> Option<RectF> {
    match page {
        Page::Home => combined::full_rect(id, r, view, s, &m.home),
        Page::Settings => settings::full_rect(id, r, s, &m.settings),
        _ => None,
    }
}

/// The page's hits inside `r` (its content rect, already scrolled), at
/// scale `s`. `view` is the visible pane in pixels: long lists lay out only
/// what is in it.
pub fn layout(page: Page, r: RectF, view: RectF, s: f32, m: &Model) -> Vec<Hit> {
    match page {
        Page::Home => combined::layout(r, view, s, &m.home),
        Page::Timeline => timeline::layout(r, view, s, &m.timeline),
        Page::Devices => devices::layout(r, view, s, &m.devices),
        Page::Transfers => transfers::layout(r, view, s, &m.transfers),
        Page::Settings => settings::layout(r, view, s, &m.settings),
    }
}

/// Height of the page's content in logical px, for scrolling; 0 when it
/// always fits.
pub fn content_height(page: Page, width: f32, s: f32, m: &Model) -> f32 {
    match page {
        Page::Home => combined::content_height(width, s, &m.home),
        Page::Timeline => timeline::content_height(width, s, &m.timeline),
        Page::Devices => devices::content_height(width, s, &m.devices),
        Page::Transfers => transfers::content_height(width, s, &m.transfers),
        Page::Settings => settings::content_height(width, s, &m.settings),
    }
}

/// Draws the page into `r`, the same scrolled content rect `layout` got
/// (the window clips to the visible pane `view`). `hits` is this frame's
/// `layout`.
pub fn draw(page: Page, c: &mut Canvas, r: RectF, view: RectF, m: &Model, hits: &[Hit]) {
    match page {
        Page::Home => combined::draw(c, r, view, &m.home),
        Page::Timeline => timeline::draw(c, r, view, &m.timeline, hits, m.was.as_ref()),
        Page::Devices => devices::draw(c, r, view, &m.devices),
        Page::Transfers => transfers::draw(c, r, view, &m.transfers, m.was.as_ref()),
        Page::Settings => settings::draw(c, r, view, &m.settings, hits),
    }
}

/// The action for a click (or Enter / Space) on `hit`.
pub fn click(page: Page, hit: &Hit, m: &Model) -> Option<Action> {
    if combined::is_side(hit) {
        return combined::side_click(hit, &m.devices);
    }
    match page {
        Page::Home => combined::click(hit, &m.home),
        Page::Timeline => timeline::click_with(hit, &m.timeline, &timeline::files::lookup),
        Page::Devices => devices::click(hit, &m.devices),
        Page::Transfers => transfers::click(hit, &m.transfers),
        Page::Settings => settings::click(hit, &m.settings),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fluent::rectf;
    use home::{Session, SessionKind};

    #[test]
    fn home_knows_the_shown_phones_id_battery_and_waiting_files() {
        let mut m = crate::review_samples::main_model();
        let id = m.devices.live[0].id;
        m.transfers.queued[0].peer = id.to_string();
        m.fill_home();
        let card = m.home.phone.as_ref().expect("a phone");
        assert_eq!((card.id, card.battery), (Some(id), Some((80, false))));
        assert_eq!(m.home.queued.len(), 1);
        assert_eq!(m.home.queued[0].1, "queued.zip");
        m.transfers.queued[0].peer = "another".into();
        m.fill_home();
        assert!(m.home.queued.is_empty());
    }

    #[test]
    fn every_list_page_shares_one_grid() {
        let mut m = crate::review_samples::main_model();
        m.set_relay(true);
        for s in [1.0f32, 1.25, 1.5] {
            let near = |a: f32, b: f32| (a - b).abs() <= 1.0;
            let (head, r, view) = crate::main_window::relay_list(1000.0, 700.0, s);
            for page in [Page::Timeline, Page::Devices, Page::Transfers] {
                let hits = layout(page, r, view, s, &m);
                let (top, rows): (Vec<Hit>, Vec<Hit>) =
                    hits.into_iter().partition(|h| on_head(page, h.id));
                // Of the 32 px buttons none passes the inset; the rows' last buttons end on it.
                let edge = r.right - 16.0 * s;
                let buttons: Vec<_> = rows
                    .iter()
                    .filter(|h| near(h.r.bottom - h.r.top, 32.0 * s))
                    .filter(|h| h.r.right - h.r.left < 200.0 * s)
                    .collect();
                assert!(!buttons.is_empty(), "{page:?}@{s}");
                assert!(
                    buttons.iter().all(|h| h.r.right <= edge + 1.0),
                    "{page:?}@{s}"
                );
                assert!(
                    buttons.iter().any(|h| near(h.r.right, edge)),
                    "{page:?}@{s}"
                );
                // No row starts closer to the head than one gap.
                let first = rows.iter().map(|h| h.r.top).fold(f32::MAX, f32::min);
                assert!(first >= view.top + 12.0 * s - 1.0, "{page:?}@{s}: {first}");
                // The head's buttons sit in its middle and end on the rows' line.
                assert!(!top.is_empty(), "{page:?}@{s}");
                for h in &top {
                    assert!(
                        near(h.r.top - head.top, 16.0 * s),
                        "{page:?}@{s}: {:?}",
                        h.r
                    );
                    assert!(near(head.bottom - h.r.bottom, 16.0 * s), "{page:?}@{s}");
                }
                assert!(top.iter().any(|h| near(h.r.right, edge)), "{page:?}@{s}");
            }
        }
    }

    /// Every state the pages can be in, by name, for both looks.
    fn scenes(relay: bool) -> Vec<(String, Model)> {
        use transfers::Kind;
        let mut base = crate::review_samples::main_model();
        base.set_relay(relay);
        let mut entries = crate::review_samples::history_entries();
        entries[0].path = Some("C:\\Relay\\IMG_2041.jpg".into());
        entries[2].path = Some("C:\\Relay\\gone.pdf".into());
        base.home.recent = entries.clone();
        let days = timeline::build(&entries, true, crate::review_samples::NOW, 0);
        base.timeline = Arc::new(days);
        base.set_relay(relay);
        let mut out = vec![("two phones".to_owned(), base.clone())];
        let mut add = |name: &str, change: &dyn Fn(&mut Model)| {
            let mut m = base.clone();
            change(&mut m);
            out.push((name.to_owned(), m));
        };
        add("one phone", &|m| m.devices.devices.truncate(1));
        add("no phone", &|m| {
            m.home.phone = None;
            m.devices.devices.clear();
            m.devices.default = None;
            m.settings.rows.devices.clear();
        });
        add("paused", &|m| m.home.paused = true);
        add("stopped", &|m| m.home.error = Some("no".into()));
        add("away", &|m| {
            m.home.phone.as_mut().unwrap().connected = false
        });
        add("asking", &|m| {
            (m.home.camera_pending, m.home.screen_pending) = (true, true);
            m.home.audio_pending = [true, true];
        });
        add("five sessions", &|m| {
            m.home.sessions = [
                SessionKind::Screen,
                SessionKind::Camera,
                SessionKind::Control,
                SessionKind::PhoneAudio,
                SessionKind::PcAudio,
            ]
            .map(|kind| Session {
                kind,
                stop: Action::Stop(kind),
                live: true,
                since: 0,
            })
            .into()
        });
        let every_transfer = |m: &mut Model| {
            let t = &mut m.transfers;
            let one = t.rows[0].clone();
            t.rows.clear();
            for kind in [
                Kind::Running,
                Kind::Waiting,
                Kind::Done,
                Kind::Failed,
                Kind::Cancelled,
            ] {
                for outgoing in [true, false] {
                    t.rows.push(transfers::TransferRow {
                        id: t.rows.len() as u64 + 1,
                        name: format!("{kind:?} {outgoing}"),
                        kind,
                        outgoing,
                        can_cancel: matches!(kind, Kind::Running | Kind::Waiting),
                        can_retry: kind == Kind::Failed,
                        path: outgoing.then(|| "C:\\a.mp4".into()),
                        ..one.clone()
                    });
                }
            }
            let q = t.queued[0].clone();
            for (id, held, needs_file) in [(10, true, false), (11, false, true)] {
                t.queued.push(transfers::QueuedRow {
                    id,
                    held,
                    needs_file,
                    ..q.clone()
                });
            }
        };
        add("every transfer", &every_transfer);
        add("queue paused", &|m| {
            every_transfer(m);
            m.transfers.paused = true;
        });
        add("one ticked", &|m| {
            every_transfer(m);
            m.transfers.selected = m.transfers.keys()[..1].to_vec();
        });
        add("all ticked", &|m| {
            every_transfer(m);
            m.transfers.selected = m.transfers.keys();
        });
        add("no transfers", &|m| {
            m.transfers.rows.clear();
            m.transfers.queued.clear();
        });
        for open in [true, false] {
            add(&format!("days open {open}"), &|m| {
                let t = Arc::make_mut(&mut m.timeline);
                let days: Vec<i64> = t.groups.iter().map(|g| g.day).collect();
                let mut exp = t.exp.clone();
                exp.set_all(&days, open);
                *t = t.with_expansion(&exp);
            });
        }
        add("history searched", &|m| {
            m.timeline = Arc::new(m.timeline.filtered("img", &Default::default()))
        });
        for (sub, name) in settings_groups::pages() {
            add(&format!("settings {name}"), &|m| m.settings.sub = sub);
        }
        for q in ["clip", "a"] {
            add(&format!("settings search {q}"), &|m| {
                m.settings.query = q.into()
            });
        }
        out
    }

    #[test]
    fn every_control_on_every_page_has_a_hint() {
        use crate::settings_rows::Row;
        let mut bad = std::collections::BTreeSet::new();
        for relay in [false, true] {
            for (scene, m) in scenes(relay) {
                let lines: Vec<&str> = crate::settings_rows::rows(&m.settings.rows)
                    .iter()
                    .filter_map(|r| match r {
                        Row::Toggle(_, _, line) => Some(*line),
                        _ => None,
                    })
                    .collect();
                let mut all: Vec<Desc> = Vec::new();
                for page in Page::ALL {
                    let h = content_height(page, 900.0, 1.0, &m).max(900.0);
                    let r = rectf(0.0, 0.0, 900.0, h);
                    let hits = layout(page, r, r, 1.0, &m);
                    all.extend(hits.iter().filter_map(|h| describe(page, h, &m)));
                    all.extend([nav_desc(page, false), nav_desc(page, true)]);
                }
                let side = rectf(0.0, 0.0, 180.0, 300.0);
                let hits = combined::side_layout(side, 1.0, &m.devices);
                all.extend(hits.iter().filter_map(|h| describe(Page::Home, h, &m)));
                all.extend([fold_desc(false), fold_desc(true)]);
                for d in all {
                    let h: &str = &d.hint;
                    let long = h.chars().count() > 90;
                    // A row's own line may repeat its title (Windows Hello, when it is available).
                    let own_line = d.on_screen && lines.contains(&h);
                    if h.is_empty()
                        || (h == d.name && !own_line)
                        || h.ends_with('.')
                        || (d.on_screen && !own_line)
                        || (long && !own_line)
                    {
                        bad.insert(format!("{scene}: {:?} -> {h:?}", d.name));
                    }
                }
            }
        }
        assert!(bad.is_empty(), "{bad:#?}");
    }

    #[test]
    fn a_control_that_is_off_says_why_and_does_nothing() {
        for relay in [false, true] {
            let (_, base) = scenes(relay).remove(0);
            let r = rectf(0.0, 0.0, 900.0, 1400.0);
            let offs = |m: &Model, page: Page| -> Vec<(Desc, Option<Action>)> {
                layout(page, r, r, 1.0, m)
                    .iter()
                    .filter_map(|h| Some((describe(page, h, m)?, click(page, h, m))))
                    .filter(|(d, _)| d.off.is_some())
                    .collect()
            };
            let mut paused = base.clone();
            paused.home.paused = true;
            let home = offs(&paused, Page::Home);
            assert!(!home.is_empty(), "relay={relay}");
            for (d, a) in &home {
                assert_eq!(d.off, Some("Resume Relay first"), "{d:?}");
                assert_eq!(*a, None, "{d:?}");
            }
            let mut quiet = base.clone();
            quiet.settings.sub = settings_groups::Page::Notifications;
            quiet.settings.rows.notify = false;
            quiet.settings.rows.note_expire = false;
            let rows = offs(&quiet, Page::Settings);
            assert!(rows.len() >= 10, "relay={relay}: {}", rows.len());
            assert!(rows.iter().all(|(_, a)| a.is_none()));
        }
    }

    /// With nothing cut, the card is titled as the table says, and each start by its one name.
    #[test]
    fn a_hints_title_is_the_tables_and_a_starts_is_its_name() {
        use home::Quick;
        for relay in [false, true] {
            for (scene, mut m) in scenes(relay) {
                let long = "A phone with a very long name";
                for d in &mut m.devices.devices {
                    d.0 = long.into();
                }
                for page in Page::ALL {
                    let r = rectf(0.0, 0.0, 900.0, 3000.0);
                    for h in layout(page, r, r, 1.0, &m) {
                        let Some(d) = describe(page, &h, &m) else {
                            continue;
                        };
                        let Some(card) = crate::hint::card(&d, true, None) else {
                            continue;
                        };
                        let want = d.title.unwrap_or(&d.name);
                        assert_eq!(card.title, want, "{scene} {d:?}");
                        assert!(!card.title.contains(" / "), "{scene} {d:?}");
                    }
                }
            }
        }
        let m = crate::review_samples::main_model().home;
        let tiles = crate::flyout_tiles::tiles(&crate::flyout::Model {
            peer: Some("Pixel 8".into()),
            ..Default::default()
        });
        let titles: Vec<_> = tiles
            .iter()
            .map(|t| crate::flyout_tiles::desc(t).title)
            .collect();
        for q in [
            Quick::Camera,
            Quick::Screen,
            Quick::PhoneAudio,
            Quick::Control,
        ] {
            assert!(titles.contains(&Some(q.label())), "{q:?}: {titles:?}");
        }
        let mut relay = m;
        relay.relay = true;
        let r = rectf(0.0, 0.0, 900.0, 900.0);
        let dock: Vec<_> = combined::layout(r, r, 1.0, &relay)
            .iter()
            .filter_map(|h| combined::describe(h, &relay)?.title)
            .collect();
        for q in Quick::ALL {
            let sends = matches!(q, Quick::SendFile | Quick::Clipboard);
            assert!(sends || dock.contains(&q.label()), "{q:?}: {dock:?}");
        }
    }

    /// A name counts as cut by how wide it is drawn.
    #[test]
    fn a_name_is_cut_by_its_width() {
        let long = "A phone with a very long name indeed, and then some";
        let mut m = crate::review_samples::main_model();
        for d in &mut m.devices.devices {
            d.0 = long.into();
        }
        for t in &mut m.transfers.rows {
            t.name = long.into();
        }
        for d in &mut m.settings.rows.devices {
            d.0 = long.into();
        }
        for a in &mut m.settings.rows.apps {
            a.0 = long.into();
        }
        for (width, cut) in [(420.0, true), (4000.0, false)] {
            let r = rectf(0.0, 0.0, width, 3000.0);
            let names = |page, m: &Model| -> Vec<String> {
                layout(page, r, r, 1.0, m)
                    .iter()
                    .filter_map(|h| match page {
                        Page::Devices => devices::name_cut(h.id, r, r, 1.0, &m.devices),
                        Page::Transfers => transfers::name_cut(h.id, r, r, 1.0, &m.transfers),
                        _ => settings::cuts(h.id, r, 1.0, &m.settings).0,
                    })
                    .filter(|n| n == long)
                    .collect()
            };
            for page in [Page::Devices, Page::Transfers] {
                assert_eq!(!names(page, &m).is_empty(), cut, "{page:?} at {width}");
            }
            let mut found = 0;
            for (sub, _) in crate::settings_groups::pages() {
                m.settings.sub = sub;
                found += names(Page::Settings, &m).len();
            }
            assert_eq!(found > 0, cut, "Settings at {width}");
        }
    }

    /// Laying a control out, naming it and acting on it are separate steps, so one can miss a control. With
    /// `PB_CONTROLS_OUT` set, every control's place, name and action is written there, to compare two builds.
    #[test]
    fn every_control_on_every_page_has_a_name_and_an_action() {
        use std::fmt::Write;
        let state = |p: &str| {
            if p.contains("gone") {
                timeline::FileState::Missing
            } else {
                timeline::FileState::Present
            }
        };
        let (mut dead, mut all) = (Vec::new(), String::new());
        for (relay, s) in [false, true]
            .into_iter()
            .flat_map(|l| [1.0f32, 1.25, 1.5].map(|s| (l, s)))
        {
            for (name, m) in scenes(relay) {
                let mut note =
                    |place: &str, hits: &[Hit], click: &dyn Fn(&Hit) -> Option<Action>| {
                        let at = format!("relay={relay} x{s} {name} {place}");
                        let mut ids = std::collections::HashSet::new();
                        for h in hits {
                            let page = Page::ALL.into_iter().find(|p| format!("{p:?}") == place);
                            let d = describe(page.unwrap_or(Page::Home), h, &m);
                            let a = click(h);
                            // A control that is off says why and has no action; every other has one.
                            let off = d.as_ref().is_some_and(|d| d.off.is_some());
                            if d.is_none() || a.is_some() == off || !ids.insert(h.id) {
                                dead.push(format!("{at} id {}: {d:?} {a:?}", h.id));
                            }
                            writeln!(all, "{at} {:?} {d:?} {a:?}", h.r).unwrap();
                        }
                    };
                for page in Page::ALL {
                    let h = content_height(page, 900.0 * s, s, &m).max(900.0);
                    let r = rectf(0.0, 0.0, 900.0 * s, h * s);
                    if page == Page::Timeline {
                        let hits = timeline::layout_with(r, r, s, &m.timeline, &state);
                        let click = |h: &Hit| timeline::click_with(h, &m.timeline, &state);
                        note("Timeline", &hits, &click);
                    } else {
                        let hits = layout(page, r, r, s, &m);
                        note(&format!("{page:?}"), &hits, &|h| click(page, h, &m));
                    }
                }
                let side = rectf(0.0, 0.0, 180.0 * s, 300.0 * s);
                let hits = combined::side_layout(side, s, &m.devices);
                note("side", &hits, &|h| click(Page::Home, h, &m));
            }
        }
        if let Some(to) = std::env::var_os("PB_CONTROLS_OUT") {
            std::fs::write(to, &all).unwrap();
        }
        assert!(dead.is_empty(), "{}", dead.join("\n"));
    }
}
