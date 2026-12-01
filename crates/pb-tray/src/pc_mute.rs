//! "Play PC audio on the phone" keeps this PC's own speakers quiet while it runs, and puts them back on every end.
//!
//! The capture is WASAPI loopback, which is taken before the endpoint's mute and volume (measured 2026-11-30: the
//! same frames and peak with the output muted, at volume 0 and normal), so muting the PC does not silence what the
//! phone plays. The rules here are pure and tested with a fake speaker:
//!
//! * a record naming the endpoint is written (and flushed) **before** anything is muted, so a crash, a kill or a
//!   power cut leaves a note that the next start acts on (release builds abort on panic: no `Drop` runs);
//! * a PC that was already muted by the person is left alone, and so is its restore;
//! * the restore goes to the recorded endpoint by id, never to "the default" (the default may have changed);
//! * several holders (two phones) share one mute: it goes on with the first and off with the last.
//!
//! Known limit: a person who unmutes by hand during the share has the PC muted again only if a new share starts.

use std::path::{Path, PathBuf};

/// One output endpoint, as far as the rules need.
pub trait Speaker {
    fn id(&self) -> String;
    /// `None` when it cannot be read.
    fn muted(&self) -> Option<bool>;
    /// `true` when the mute was set.
    fn set_muted(&self, mute: bool) -> bool;
}

const KEY: &str = "relay_muted_endpoint=";

fn encode(endpoint: &str) -> String {
    format!("{KEY}{endpoint}\n")
}

fn decode(text: &str) -> Option<String> {
    text.lines()
        .find_map(|l| l.strip_prefix(KEY))
        .map(|id| id.trim().to_owned())
        .filter(|id| !id.is_empty())
}

pub type OpenDefault<'a> = &'a dyn Fn() -> Option<Box<dyn Speaker>>;
pub type OpenById<'a> = &'a dyn Fn(&str) -> Option<Box<dyn Speaker>>;

pub struct Keeper {
    path: PathBuf,
    holders: u32,
    /// Quit restored the speakers: nothing mutes them again before the process ends (review M13).
    closed: bool,
}

impl Keeper {
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            holders: 0,
            closed: false,
        }
    }

    /// A share that needs the PC quiet begins. Returns whether the PC is muted by Relay now.
    pub fn engage(&mut self, open_default: OpenDefault) -> bool {
        if self.closed {
            return false;
        }
        self.holders += 1;
        if self.holders > 1 {
            return self.path.exists();
        }
        let Some(sp) = open_default() else {
            return false;
        };
        if sp.muted() != Some(false) {
            // Already muted by the person (or unreadable): not Relay's to change, and not Relay's to undo.
            return false;
        }
        // The note first, flushed: if it cannot be written, nothing is muted.
        if write_flushed(&self.path, &encode(&sp.id())).is_err() {
            return false;
        }
        if !sp.set_muted(true) {
            let _ = std::fs::remove_file(&self.path);
            return false;
        }
        true
    }

    /// A share ends. The last one puts the speakers back.
    pub fn disengage(&mut self, open_by_id: OpenById) {
        self.holders = self.holders.saturating_sub(1);
        if self.holders == 0 {
            restore(&self.path, open_by_id, false);
        }
    }

    /// Put the speakers back now whatever is still running (quit): the process is about to end.
    pub fn restore_now(&mut self, open_by_id: OpenById) {
        self.holders = 0;
        self.closed = true;
        restore(&self.path, open_by_id, false);
    }

    /// At start: a note left by a Relay that did not get to restore. Acted on once, then removed.
    pub fn restore_leftover(&mut self, open_by_id: OpenById) {
        self.holders = 0;
        restore(&self.path, open_by_id, true);
    }
}

fn write_flushed(path: &Path, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    let mut f = std::fs::File::create(path)?;
    f.write_all(text.as_bytes())?;
    f.sync_all()
}

/// Unmute the recorded endpoint if it is muted now, and drop the note. When the endpoint cannot be reached the
/// note stays for the next start (`final_try` removes it anyway: a device that is gone cannot be helped).
fn restore(path: &Path, open_by_id: OpenById, final_try: bool) {
    let Ok(text) = std::fs::read_to_string(path) else {
        return;
    };
    let Some(id) = decode(&text) else {
        let _ = std::fs::remove_file(path);
        return;
    };
    match open_by_id(&id) {
        Some(sp) => {
            // Back on, or not muted any more: done. A read or an unmute that failed keeps the note, so the next
            // start tries again (review M14), unless this is that last try.
            let done = match sp.muted() {
                Some(true) => sp.set_muted(false),
                Some(false) => true,
                None => false,
            };
            if done || final_try {
                let _ = std::fs::remove_file(path);
            }
        }
        None if final_try => {
            let _ = std::fs::remove_file(path);
        }
        None => {}
    }
}

#[cfg(windows)]
mod real {
    use super::*;
    use pb_platform_win::endpoint_mute::Endpoint;
    use std::sync::Mutex;

    struct Real(Endpoint);

    impl Speaker for Real {
        fn id(&self) -> String {
            self.0.id().to_owned()
        }
        fn muted(&self) -> Option<bool> {
            self.0.muted().ok()
        }
        fn set_muted(&self, mute: bool) -> bool {
            self.0.set_muted(mute).is_ok()
        }
    }

    fn default() -> Option<Box<dyn Speaker>> {
        Endpoint::default_render()
            .ok()
            .map(|e| Box::new(Real(e)) as Box<dyn Speaker>)
    }

    fn by_id(id: &str) -> Option<Box<dyn Speaker>> {
        Endpoint::by_id(id)
            .ok()
            .map(|e| Box::new(Real(e)) as Box<dyn Speaker>)
    }

    static KEEPER: Mutex<Option<Keeper>> = Mutex::new(None);

    fn with<T>(f: impl FnOnce(&mut Keeper) -> T) -> Option<T> {
        KEEPER
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .as_mut()
            .map(f)
    }

    /// At start: remember where the note lives and act on one a crashed Relay left.
    pub fn init(dir: &Path) {
        let mut k = Keeper::new(dir.join("pc-mute.txt"));
        // On a short-lived thread: Core Audio joins its own COM apartment there, never the UI thread's, which the
        // toasts need as a single-threaded one (review M12).
        let k = std::thread::spawn(move || {
            k.restore_leftover(&by_id);
            k
        })
        .join()
        .unwrap_or_else(|_| Keeper::new(dir.join("pc-mute.txt")));
        *KEEPER.lock().unwrap_or_else(|p| p.into_inner()) = Some(k);
    }

    /// Holds the PC quiet while it lives; dropping it (any end, a dropped task included) lets the last one restore.
    pub struct Hold(bool);

    impl Hold {
        pub fn new() -> Self {
            Hold(with(|k| k.engage(&default)).unwrap_or(false))
        }

        /// Whether the PC is muted by Relay because of this share.
        pub fn muted(&self) -> bool {
            self.0
        }
    }

    impl Drop for Hold {
        fn drop(&mut self) {
            let _ = with(|k| k.disengage(&by_id));
        }
    }

    /// Quit: put the speakers back before the process ends.
    pub fn restore_now() {
        let _ = with(|k| k.restore_now(&by_id));
    }
}

#[cfg(windows)]
pub use real::{init, restore_now, Hold};

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::rc::Rc;

    struct Fake {
        id: &'static str,
        muted: Rc<Cell<bool>>,
        /// Asserted at the moment the mute is set: the note must exist already.
        note: Option<PathBuf>,
    }

    impl Speaker for Fake {
        fn id(&self) -> String {
            self.id.into()
        }
        fn muted(&self) -> Option<bool> {
            Some(self.muted.get())
        }
        fn set_muted(&self, mute: bool) -> bool {
            if mute {
                if let Some(n) = &self.note {
                    assert!(n.exists(), "the note is written before the mute");
                }
            }
            self.muted.set(mute);
            true
        }
    }

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("pb-pcmute-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d.join("pc-mute.txt")
    }

    fn fake(muted: &Rc<Cell<bool>>, note: Option<&Path>) -> Box<dyn Speaker> {
        Box::new(Fake {
            id: "ep-1",
            muted: muted.clone(),
            note: note.map(Path::to_path_buf),
        })
    }

    /// Review M13: a share still starting when Relay quits must not mute the PC after the last restore.
    #[test]
    fn nothing_is_muted_after_the_final_restore() {
        let path = tmp("final");
        let m = Rc::new(Cell::new(false));
        let mut k = Keeper::new(path.clone());
        k.restore_now(&|_| Some(fake(&m, None)));
        assert!(!k.engage(&|| Some(fake(&m, Some(&path)))));
        assert!(!m.get(), "muted after quit restored the speakers");
    }

    /// Review M14: an unmute that did not take keeps its note, so the next start tries again.
    #[test]
    fn a_failed_restore_keeps_its_note() {
        struct Stuck;
        impl Speaker for Stuck {
            fn id(&self) -> String {
                "ep-1".into()
            }
            fn muted(&self) -> Option<bool> {
                Some(true)
            }
            fn set_muted(&self, _: bool) -> bool {
                false
            }
        }
        let path = tmp("stuck");
        std::fs::write(&path, encode("ep-1")).unwrap();
        let mut k = Keeper::new(path.clone());
        k.disengage(&|_| Some(Box::new(Stuck) as Box<dyn Speaker>));
        assert!(
            path.exists(),
            "the note was dropped although the PC stays muted"
        );
    }

    #[test]
    fn a_record_is_written_before_muting() {
        let path = tmp("before");
        let m = Rc::new(Cell::new(false));
        let mut k = Keeper::new(path.clone());
        assert!(k.engage(&|| Some(fake(&m, Some(&path)))));
        assert!(m.get());
        assert_eq!(
            decode(&std::fs::read_to_string(&path).unwrap()).unwrap(),
            "ep-1"
        );
    }

    #[test]
    fn nothing_is_muted_when_the_record_cannot_be_written() {
        let m = Rc::new(Cell::new(false));
        let mut k = Keeper::new(
            std::env::temp_dir()
                .join("pb-no-such-dir-x")
                .join("pc-mute.txt"),
        );
        assert!(!k.engage(&|| Some(fake(&m, None))));
        assert!(!m.get(), "no durable note, no mute");
    }

    #[test]
    fn restore_skips_an_endpoint_the_person_muted_themselves() {
        let path = tmp("person");
        let m = Rc::new(Cell::new(true));
        let mut k = Keeper::new(path.clone());
        assert!(!k.engage(&|| Some(fake(&m, None))), "not Relay's mute");
        assert!(!path.exists(), "no note for a mute that is not Relay's");
        k.disengage(&|_| Some(fake(&m, None)));
        assert!(m.get(), "still muted: the person's choice stands");
    }

    #[test]
    fn the_last_holder_restores_and_removes_the_note() {
        let path = tmp("two");
        let m = Rc::new(Cell::new(false));
        let mut k = Keeper::new(path.clone());
        assert!(k.engage(&|| Some(fake(&m, None))));
        assert!(
            k.engage(&|| Some(fake(&m, None))),
            "a second share shares the mute"
        );
        k.disengage(&|_| Some(fake(&m, None)));
        assert!(m.get(), "one share still runs");
        k.disengage(&|_| Some(fake(&m, None)));
        assert!(!m.get());
        assert!(!path.exists());
    }

    #[test]
    fn a_leftover_record_is_restored_at_start() {
        let path = tmp("leftover");
        std::fs::write(&path, encode("ep-9")).unwrap();
        let m = Rc::new(Cell::new(true));
        let asked = Rc::new(std::cell::RefCell::new(String::new()));
        let mut k = Keeper::new(path.clone());
        let a = asked.clone();
        k.restore_leftover(&|id| {
            *a.borrow_mut() = id.into();
            Some(fake(&m, None))
        });
        assert_eq!(
            *asked.borrow(),
            "ep-9",
            "the recorded endpoint, not the default"
        );
        assert!(!m.get());
        assert!(!path.exists());
    }

    #[test]
    fn restore_leaves_an_endpoint_that_is_not_muted_now() {
        let path = tmp("notmuted");
        std::fs::write(&path, encode("ep-1")).unwrap();
        let m = Rc::new(Cell::new(false));
        let mut k = Keeper::new(path.clone());
        k.restore_now(&|_| Some(fake(&m, None)));
        assert!(!m.get());
        assert!(!path.exists());
    }

    #[test]
    fn an_endpoint_that_is_gone_keeps_the_note_until_start_then_drops_it() {
        let path = tmp("gone");
        std::fs::write(&path, encode("ep-1")).unwrap();
        let mut k = Keeper::new(path.clone());
        k.restore_now(&|_| None);
        assert!(path.exists(), "kept for the next start");
        k.restore_leftover(&|_| None);
        assert!(!path.exists(), "a device that is gone cannot be helped");
    }

    #[test]
    fn quit_restores_even_while_a_share_still_runs() {
        let path = tmp("quit");
        let m = Rc::new(Cell::new(false));
        let mut k = Keeper::new(path.clone());
        assert!(k.engage(&|| Some(fake(&m, None))));
        k.restore_now(&|_| Some(fake(&m, None)));
        assert!(!m.get());
    }

    #[test]
    fn a_garbled_note_is_dropped_without_touching_anything() {
        let path = tmp("garbled");
        std::fs::write(&path, "nonsense\n").unwrap();
        let m = Rc::new(Cell::new(true));
        let mut k = Keeper::new(path.clone());
        k.restore_leftover(&|_| Some(fake(&m, None)));
        assert!(m.get());
        assert!(!path.exists());
    }
}
