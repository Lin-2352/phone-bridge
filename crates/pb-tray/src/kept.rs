//! Which kept message texts may be on screen now. The history holds them sealed (`timeline::Entry::kept`); only a
//! screen's copy of an entry gets the plain text (`said`), so what is hidden reaches no title, tooltip, screen
//! reader or menu.

use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};

use crate::timeline::Entry;

/// How long a text shown with the eye stays.
pub const SHOWN_FOR: Duration = Duration::from_secs(60);

#[derive(Default)]
pub struct Shown {
    /// "Show message text" is on.
    all: bool,
    /// Opened texts, by entry id, with when each hides again (`None`: shown by the setting).
    open: HashMap<u32, (Arc<str>, Option<Instant>)>,
    generation: u64,
    /// How often Relay left the screen or the PC locked: an unlock asked before that shows nothing.
    leaves: u64,
}

impl Shown {
    /// Changes whenever what may be shown does.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn leaves(&self) -> u64 {
        self.leaves
    }

    pub fn set_all(&mut self, on: bool) {
        if self.all != on {
            self.all = on;
            self.open.clear();
            self.generation += 1;
        }
    }

    /// The eye was pressed and the unlock passed.
    pub fn reveal(&mut self, id: u32, text: Arc<str>, now: Instant, asked: u64) {
        if self.all || asked != self.leaves {
            return;
        }
        self.open.insert(id, (text, Some(now + SHOWN_FOR)));
        self.generation += 1;
    }

    /// Relay left the screen or the PC locked: what the eye showed is hidden again.
    pub fn hide(&mut self) -> bool {
        self.leaves += 1;
        self.drop_where(|until| until.is_some())
    }

    /// Hides what has had its 60 s.
    pub fn expire(&mut self, now: Instant) -> bool {
        self.drop_where(|until| until.is_some_and(|u| now >= u))
    }

    /// Every opened text is forgotten (the history was cleared).
    pub fn forget(&mut self) {
        self.drop_where(|_| true);
    }

    fn drop_where(&mut self, gone: impl Fn(Option<Instant>) -> bool) -> bool {
        let before = self.open.len();
        self.open.retain(|_, (_, until)| !gone(*until));
        let some = self.open.len() != before;
        self.generation += u64::from(some);
        some
    }

    /// Gives a screen's copies the texts they may show, and returns the ids the setting shows that are not open yet.
    pub fn fill(&self, entries: &mut [Entry], now: Instant) -> Vec<u32> {
        let mut closed = Vec::new();
        for e in entries.iter_mut().filter(|e| e.kept.is_some()) {
            match self.open.get(&e.id) {
                Some((t, until)) if until.map_or(self.all, |u| now < u) => e.said = Some(t.clone()),
                _ if self.all => closed.push(e.id),
                _ => {}
            }
        }
        closed
    }

    /// Takes in the texts opened for the setting, if it is still on.
    pub fn opened(&mut self, texts: Vec<(u32, Arc<str>)>) {
        if self.all && !texts.is_empty() {
            self.open
                .extend(texts.into_iter().map(|(id, t)| (id, (t, None))));
            self.generation += 1;
        }
    }
}

static SHOWN: Mutex<Option<Shown>> = Mutex::new(None);

pub fn with<R>(f: impl FnOnce(&mut Shown) -> R) -> R {
    let mut g = SHOWN.lock().unwrap_or_else(|p| p.into_inner());
    f(g.get_or_insert_with(Shown::default))
}

fn open_text(id: u32) -> Option<Arc<str>> {
    let mut text = None;
    crate::timeline::with(|t| text = t.open_text(id));
    text
}

/// [`Shown::fill`], opening what the setting shows on a worker thread and then calling `redraw`.
pub fn fill(entries: &mut [Entry], redraw: fn()) {
    static OPENING: AtomicBool = AtomicBool::new(false);
    let closed = with(|s| s.fill(entries, Instant::now()));
    if closed.is_empty() || OPENING.swap(true, Ordering::SeqCst) {
        return;
    }
    std::thread::spawn(move || {
        // One lock of the history per text, so the window is never held up for long.
        let texts = closed
            .into_iter()
            .filter_map(|id| Some((id, open_text(id)?)))
            .collect();
        with(|s| s.opened(texts));
        OPENING.store(false, Ordering::SeqCst);
        redraw();
    });
}

/// What the eye does once the unlock answered: opens the text off this thread, shows it for [`SHOWN_FOR`] and
/// hides it again.
pub fn answered(ok: bool, id: u32, asked: u64, redraw: fn()) {
    if !ok {
        return;
    }
    std::thread::spawn(move || {
        let Some(text) = open_text(id) else {
            redraw();
            return;
        };
        with(|s| s.reveal(id, text, Instant::now(), asked));
        redraw();
        std::thread::sleep(SHOWN_FOR);
        if with(|s| s.expire(Instant::now())) {
            redraw();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kept_entry() -> Entry {
        let mut e = crate::timeline::clip_text_entry(
            "Pixel 8",
            crate::timeline::Dir::ToPc,
            "meet at five",
            false,
        );
        e.kept = Some(vec![1].into());
        e
    }

    fn said(s: &Shown, e: &Entry, now: Instant) -> (Option<Arc<str>>, Vec<u32>) {
        let mut v = [e.clone()];
        let closed = s.fill(&mut v, now);
        (v[0].said.clone(), closed)
    }

    #[test]
    fn the_eye_shows_for_60_s_and_leaving_or_locking_hides_at_once() {
        let (mut s, e, t0) = (Shown::default(), kept_entry(), Instant::now());
        assert_eq!(said(&s, &e, t0), (None, vec![]), "hidden until asked");
        s.reveal(e.id, "meet at five".into(), t0, 0);
        let just = t0 + Duration::from_secs(59);
        assert_eq!(said(&s, &e, just).0.as_deref(), Some("meet at five"));
        assert_eq!(said(&s, &e, t0 + SHOWN_FOR).0, None);
        assert!(s.expire(t0 + SHOWN_FOR) && !s.expire(t0 + SHOWN_FOR));
        s.reveal(e.id, "meet at five".into(), t0, 0);
        let was = s.generation();
        assert!(s.hide());
        assert!(s.generation() != was);
        assert_eq!(said(&s, &e, t0).0, None);
        s.reveal(e.id, "meet at five".into(), t0, 0);
        assert_eq!(
            said(&s, &e, t0).0,
            None,
            "asked before Relay left the screen"
        );
    }

    #[test]
    fn the_setting_shows_all_and_turning_it_off_hides_all() {
        let (mut s, e, t0) = (Shown::default(), kept_entry(), Instant::now());
        s.set_all(true);
        assert_eq!(said(&s, &e, t0), (None, vec![e.id]), "to be opened");
        s.opened(vec![(e.id, "meet at five".into())]);
        assert!(!s.hide(), "the setting's texts stay through a lock");
        assert_eq!(
            said(&s, &e, t0 + SHOWN_FOR * 2).0.as_deref(),
            Some("meet at five")
        );
        s.set_all(false);
        assert_eq!(said(&s, &e, t0).0, None);
        s.opened(vec![(e.id, "late".into())]);
        assert_eq!(said(&s, &e, t0).0, None, "a late worker shows nothing");
    }

    #[test]
    fn a_refused_unlock_opens_nothing() {
        fn never() {
            panic!("nothing to draw");
        }
        answered(false, 1, 0, never);
    }
}
