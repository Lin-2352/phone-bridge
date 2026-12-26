//! The screen reader's tree of the main window: built from the same hit
//! list the window hit-tests and draws, plus each hit's description from its
//! page (`pages::describe`), so the tree cannot drift from the painted
//! controls. Pure: the UI Automation provider (`uia`) only publishes and
//! reads it.

use crate::{
    fluent::RectF,
    pages::{self, Hit, Model, Role},
};

/// One accessible element. `id` is the window's focus id (nav 1..=4,
/// page hits `hit_base + id`), the same number keyboard focus uses.
#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    pub id: u32,
    pub name: String,
    pub role: Role,
    /// Client pixels; empty when the control is scrolled out of view.
    pub rect: RectF,
    pub toggled: Option<bool>,
    pub expanded: Option<bool>,
    pub selected: bool,
    /// What it does, or why it is off (HelpText).
    pub hint: String,
    pub keys: &'static str,
    /// False for a control that takes no click.
    pub enabled: bool,
    /// Words only: read, never pressed or focused.
    pub text: bool,
}

impl Node {
    /// A button (or, with `role` changed, another control) that is on and has nothing more to say.
    pub fn control(id: u32, name: &str, role: Role, rect: RectF) -> Self {
        Node {
            id,
            name: name.to_owned(),
            role,
            rect,
            toggled: None,
            expanded: None,
            selected: false,
            hint: String::new(),
            keys: "",
            enabled: true,
            text: false,
        }
    }

    /// Words on screen.
    pub fn text(id: u32, words: &str, rect: RectF) -> Self {
        Node {
            text: true,
            ..Node::control(id, words, Role::Item, rect)
        }
    }

    /// A button as its hint card describes it.
    pub fn described(id: u32, d: pages::Desc, rect: RectF) -> Self {
        Node {
            hint: help(&d),
            keys: d.keys,
            enabled: d.off.is_none(),
            toggled: d.toggled,
            ..Node::control(id, &d.name, d.role, rect)
        }
    }
}

/// The node at a client point: the smallest one there, so a button on a tile or a bar is found before what
/// holds it.
pub fn at(nodes: &[Node], x: f32, y: f32) -> Option<u32> {
    let area = |r: &RectF| (r.right - r.left) * (r.bottom - r.top);
    nodes
        .iter()
        .filter(|n| x >= n.rect.left && x < n.rect.right && y >= n.rect.top && y < n.rect.bottom)
        .min_by(|a, b| area(&a.rect).total_cmp(&area(&b.rect)))
        .map(|n| n.id)
}

/// What a window other than the main one gives a screen reader, and what pressing one of its controls does.
pub trait Tree {
    fn nodes(&self) -> Vec<Node>;
    /// Does what a click on control `id` does, on the window's own thread.
    fn act(&self, id: u32);
}

/// A nav rail item: focus id, label, rect, and whether it is the page shown.
pub struct NavItem<'a> {
    pub id: u32,
    pub label: &'a str,
    pub rect: RectF,
    pub current: bool,
    pub desc: pages::Desc,
}

/// The nav rail, then the page's hits in layout order (the Tab order). A
/// hit its page cannot describe is left out rather than shown unnamed.
pub fn tree(
    nav: &[NavItem],
    page: crate::main_window::Page,
    hits: &[Hit],
    hit_base: u32,
    m: &Model,
) -> Vec<Node> {
    let mut v: Vec<Node> = nav
        .iter()
        .map(|n| Node {
            id: n.id,
            name: n.label.to_owned(),
            role: Role::Tab,
            rect: n.rect,
            toggled: None,
            expanded: None,
            selected: n.current,
            hint: n.desc.hint.to_string(),
            keys: n.desc.keys,
            enabled: true,
            text: false,
        })
        .collect();
    v.extend(hits.iter().filter_map(|h| {
        let d = pages::describe(page, h, m)?;
        let hint = help(&d);
        Some(Node {
            id: hit_base + h.id,
            name: d.name,
            role: d.role,
            rect: h.r,
            toggled: d.toggled,
            expanded: d.expanded,
            selected: d.selected,
            hint,
            keys: d.keys,
            enabled: d.off.is_none(),
            text: false,
        })
    }));
    v
}

/// What it does, or why it is off; an off row keeps the line it shows after the reason.
fn help(d: &pages::Desc) -> String {
    match d.off {
        Some(why) if d.on_screen && why != d.hint => format!("{why}. {}", d.hint),
        Some(why) => why.to_owned(),
        None => d.hint.to_string(),
    }
}

/// The flyout's tiles as a tree: one toggle per tile, named by its label, with its on state. Built from the
/// same tiles the flyout draws, so the screen reader cannot drift from the painted tiles.
pub fn flyout_tree(tiles: &[crate::flyout_tiles::Tile]) -> Vec<Node> {
    tiles
        .iter()
        .enumerate()
        .map(|(i, t)| (i, t, crate::flyout_tiles::desc(t)))
        .map(|(i, t, d)| Node {
            hint: help(&d),
            keys: d.keys,
            enabled: d.off.is_none(),
            id: i as u32 + 1,
            name: t.label.clone(),
            role: Role::Toggle,
            rect: crate::fluent::rectf(0.0, 0.0, 0.0, 0.0),
            toggled: Some(t.on),
            expanded: None,
            selected: false,
            text: false,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::flyout_tiles::{Tile, TileKind};

    fn tile(kind: TileKind, label: &str, on: bool) -> Tile {
        Tile {
            kind,
            label: label.into(),
            on,
            enabled: true,
            off: None,
        }
    }

    #[test]
    fn flyout_tree_names_every_tile_and_its_state() {
        let tiles = vec![
            tile(TileKind::Camera, "Camera", true),
            tile(TileKind::Audio, "Audio", false),
        ];
        let nodes = flyout_tree(&tiles);
        assert_eq!(nodes.len(), tiles.len(), "one node per tile");
        assert_eq!(nodes[0].name, "Camera");
        assert_eq!(nodes[0].role, Role::Toggle);
        assert_eq!(nodes[0].toggled, Some(true));
        assert_eq!(nodes[1].name, "Audio");
        assert_eq!(nodes[1].toggled, Some(false));
        // Ids are unique, so focus can name a node.
        assert_ne!(nodes[0].id, nodes[1].id);
    }
    use crate::fluent::rectf;
    use crate::main_window::Page;
    use crate::pages::devices::DevicesModel;

    /// Every window besides the main one and the tray window: each thing it shows or offers has a name, and no
    /// two share an id.
    #[test]
    fn every_window_names_its_controls() {
        let windows = [
            (
                "dialog",
                crate::dialog_window::sample_nodes(),
                vec!["628 183", "Yes, it matches", "No"],
            ),
            (
                "menu",
                crate::menu::sample_nodes(),
                vec!["Open Relay", "Pause Relay", "Quit"],
            ),
            (
                "pairing code",
                crate::qr_window::sample_nodes(),
                vec!["Code to scan with your phone"],
            ),
            (
                "camera",
                crate::camera_window::sample_nodes(),
                vec!["Start camera", "Switch lens", "Camera privacy", "Remove"],
            ),
            (
                "screen",
                crate::screen_window::sample_nodes(),
                vec!["Back", "Home", "Recents", "Touch", "Pin", "Dim"],
            ),
            (
                "tray window",
                crate::flyout::sample_nodes(),
                vec!["Camera", "Camera window", "Send files", "Close"],
            ),
            (
                "transfer card",
                crate::transfer_window::sample_nodes(),
                vec!["Cancel a.zip"],
            ),
            (
                "title bar",
                crate::main_window::caption_nodes(&crate::titlebar::layout(900.0, 1.0), false),
                vec!["Minimise", "Maximise", "Close"],
            ),
            (
                "answer",
                crate::status::sample_nodes(),
                vec!["Sent to Pixel 8"],
            ),
            (
                "main window",
                crate::main_window::sample_nodes(),
                vec!["Transfers", "Settings", "Send files", "Minimise", "Close"],
            ),
        ];
        for (window, nodes, wanted) in windows {
            assert!(
                nodes.iter().all(|n| !n.name.trim().is_empty()),
                "{window}: {nodes:?}"
            );
            let mut ids: Vec<u32> = nodes.iter().map(|n| n.id).collect();
            ids.sort_unstable();
            ids.dedup();
            assert_eq!(ids.len(), nodes.len(), "{window}: two share an id");
            for n in &nodes {
                let r = n.rect;
                assert!(
                    r.right > r.left && r.bottom > r.top,
                    "{window}: {} is nowhere",
                    n.name
                );
                // Pointing at a control finds that control, not what lies under it.
                if !n.text {
                    let (x, y) = ((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0);
                    assert_eq!(at(&nodes, x, y), Some(n.id), "{window}: {}", n.name);
                }
            }
            for w in wanted {
                assert!(
                    nodes.iter().any(|n| n.name == w),
                    "{window} lacks {w}: {nodes:?}"
                );
            }
        }
    }

    /// The main window: on every page, with something in every list, and on every Settings page, a screen reader
    /// gets every control that takes the pointer, each with a name; the side bar's entries too.
    #[test]
    fn the_screen_reader_names_every_control_on_every_page_of_the_main_window() {
        let nav: Vec<NavItem> = Page::ALL
            .iter()
            .enumerate()
            .map(|(k, p)| NavItem {
                id: k as u32 + 1,
                label: p.label(),
                desc: pages::nav_desc(*p, false),
                rect: rectf(0.0, k as f32 * 70.0, 80.0, k as f32 * 70.0 + 64.0),
                current: k == 0,
            })
            .collect();
        let r = rectf(0.0, 0.0, 900.0, 4000.0);
        let check = |page: Page, m: &Model| {
            let hits = pages::layout(page, r, r, 1.0, m);
            let t = tree(&nav, page, &hits, 100, m);
            assert_eq!(
                t.len(),
                nav.len() + hits.len(),
                "{page:?}: a control has no name"
            );
            assert!(
                t.iter().all(|n| !n.name.trim().is_empty()),
                "{page:?}: {t:?}"
            );
            t
        };
        let mut m = crate::review_samples::main_model();
        for page in Page::ALL {
            check(page, &m);
        }
        for (sub, title) in crate::settings_groups::pages() {
            m.settings.sub = sub;
            let t = check(Page::Settings, &m);
            assert!(t.iter().any(|n| n.name == title), "no link to {title}");
        }
        // The About page's copy button is the one thing on a Settings page to copy.
        m.settings.sub = crate::settings_groups::Page::About;
        let about = check(Page::Settings, &m);
        for name in [
            "Copy details for a report",
            "Read what's new",
            "Open licences",
        ] {
            assert!(about.iter().any(|n| n.name == name), "{name}");
        }
        let fold = pages::fold_desc(false);
        assert!(!fold.name.is_empty() && !fold.hint.is_empty());
    }

    #[test]
    fn nav_comes_first_and_ids_are_unique_and_named() {
        let m = Model {
            devices: DevicesModel {
                devices: vec![("Pixel 8".into(), "AB".into(), false)],
                default: Some(0),
                relay: false,
                ..Default::default()
            },
            ..Default::default()
        };
        let hits = pages::layout(
            Page::Devices,
            rectf(0.0, 0.0, 900.0, 600.0),
            rectf(0.0, 0.0, 900.0, 600.0),
            1.0,
            &m,
        );
        let nav: Vec<NavItem> = ["Home", "History", "Devices", "Settings"]
            .iter()
            .enumerate()
            .map(|(k, l)| NavItem {
                id: k as u32 + 1,
                label: l,
                desc: pages::Desc::new(*l, Role::Tab),
                rect: rectf(0.0, k as f32 * 70.0, 80.0, k as f32 * 70.0 + 64.0),
                current: k == 2,
            })
            .collect();
        let t = tree(&nav, Page::Devices, &hits, 100, &m);
        assert_eq!(t.len(), 4 + hits.len());
        assert!(t[..4].iter().all(|n| n.role == Role::Tab));
        assert!(t[2].selected && !t[0].selected);
        let mut ids: Vec<u32> = t.iter().map(|n| n.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), t.len());
        assert!(t.iter().all(|n| !n.name.is_empty()));
        assert!(t.iter().any(|n| n.name == "Remove Pixel 8"));
    }
}
