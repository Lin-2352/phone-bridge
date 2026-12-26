//! What the PC says when files arrive from a phone (ruling R10.3): files from one phone that arrive close together
//! are one announcement with their count ("Pixel sent 3 files"), not one toast each. Pure; `ui.rs` shows the result.

use crate::transfers::fmt_bytes;

/// Files from one phone that arrive within this long of the previous one belong to the same batch.
pub const BATCH_WINDOW_MS: u64 = 10_000;

/// What to announce after a file arrived: the batch's count so far, and the toast's words.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Announce {
    pub count: usize,
    pub title: String,
    pub text: String,
}

struct Batch {
    from: String,
    count: usize,
    bytes: u64,
    last_ms: u64,
}

/// The open batch of each phone (by name).
#[derive(Default)]
pub struct Batches(Vec<Batch>);

impl Batches {
    pub const fn new() -> Self {
        Batches(Vec::new())
    }
}

impl Batches {
    /// A file `name` of `size` bytes from `from` arrived at `now_ms` and was saved into `folder`.
    pub fn add(
        &mut self,
        from: &str,
        name: &str,
        size: u64,
        folder: &str,
        now_ms: u64,
    ) -> Announce {
        let open = self
            .0
            .iter_mut()
            .find(|b| b.from == from && now_ms.saturating_sub(b.last_ms) <= BATCH_WINDOW_MS);
        let b = match open {
            Some(b) => b,
            None => {
                self.0.retain(|b| b.from != from);
                self.0.push(Batch {
                    from: from.to_owned(),
                    count: 0,
                    bytes: 0,
                    last_ms: now_ms,
                });
                self.0.last_mut().expect("just pushed")
            }
        };
        b.count += 1;
        b.bytes += size;
        b.last_ms = now_ms;
        let place = format!("saved to {folder}. Click to show.");
        if b.count == 1 {
            Announce {
                count: 1,
                title: format!("{from} sent {name}"),
                text: format!("{}, {place}", fmt_bytes(size)),
            }
        } else {
            Announce {
                count: b.count,
                title: format!("{from} sent {} files", b.count),
                text: format!(
                    "{name} and {} more, {}, {place}",
                    b.count - 1,
                    fmt_bytes(b.bytes)
                ),
            }
        }
    }
}

// --- Sets of files (`Offer.batch`): one row and one notice for the whole set ---

/// What a set is called: the folder that was sent, or how many files.
pub fn set_label(folder: &str, count: u32) -> String {
    match pb_transport::files::batch_path(folder).iter().next() {
        Some(top) => top.to_string_lossy().into_owned(),
        None => format!("{count} files"),
    }
}

/// The phone's id and its number for the set.
pub type SetKey = (String, u64);

/// A set of files that is arriving: its row in the transfer list and what has been saved.
#[derive(Clone, Debug)]
pub struct Incoming {
    pub row: u64,
    pub count: u32,
    pub bytes: u64,
    /// The places in the set already saved, so a file offered twice counts once.
    done: std::collections::BTreeSet<u32>,
    /// The folder every file so far sits in; `None` once two differ.
    top: Option<String>,
    /// Moves on with every file, so a late "it went quiet" is told apart.
    seq: u64,
}

impl Incoming {
    pub fn saved_count(&self) -> u32 {
        self.done.len() as u32
    }

    /// The file now arriving, from 1.
    pub fn index(&self) -> u32 {
        (self.saved_count() + 1).min(self.count)
    }

    pub fn label(&self) -> String {
        set_label(self.top.as_deref().unwrap_or_default(), self.count)
    }

    fn note(&mut self, folder: &str) {
        let top = top_of(folder);
        if self.top.as_ref() != Some(&top) {
            self.top = None;
        }
    }
}

fn top_of(folder: &str) -> String {
    pb_transport::files::batch_path(folder)
        .iter()
        .next()
        .map(|t| t.to_string_lossy().into_owned())
        .unwrap_or_default()
}

#[derive(Default)]
pub struct Sets {
    open: std::collections::BTreeMap<SetKey, Incoming>,
    seq: u64,
}

impl Sets {
    pub const fn new() -> Self {
        Sets {
            open: std::collections::BTreeMap::new(),
            seq: 0,
        }
    }

    pub fn get(&self, key: &SetKey) -> Option<Incoming> {
        self.open.get(key).cloned()
    }

    /// A set met at a file in `folder`.
    pub fn open(&mut self, key: SetKey, row: u64, count: u32, folder: &str) {
        let set = Incoming {
            row,
            count,
            bytes: 0,
            done: Default::default(),
            top: Some(top_of(folder)),
            seq: 0,
        };
        self.open.insert(key, set);
    }

    /// The row a set moved to, and the files before the one that opens it (a set met half way, after a restart).
    pub fn resume(&mut self, key: &SetKey, row: u64, before: u32) {
        if let Some(set) = self.open.get_mut(key) {
            set.row = row;
            set.done.extend(0..before.min(set.count.saturating_sub(1)));
        }
    }

    /// The file at `place`, in `folder`, is saved. The set as it ended, when that was the last one.
    pub fn saved(&mut self, key: &SetKey, place: u32, size: u64, folder: &str) -> Option<Incoming> {
        let set = self.open.get_mut(key)?;
        if set.done.insert(place) {
            set.bytes += size;
        }
        set.note(folder);
        if set.saved_count() >= set.count {
            return self.open.remove(key);
        }
        None
    }

    /// Something happened to the set: the number [`Sets::stale`] must be given to end it for being quiet.
    pub fn touch(&mut self, key: &SetKey) -> u64 {
        self.seq += 1;
        if let Some(set) = self.open.get_mut(key) {
            set.seq = self.seq;
        }
        self.seq
    }

    /// The set, once, if nothing happened since `seq`. It is kept: the phone may send its missing files later.
    pub fn stale(&mut self, key: &SetKey, seq: u64) -> Option<Incoming> {
        let set = self.open.get_mut(key).filter(|set| set.seq == seq)?;
        set.seq = 0;
        Some(set.clone())
    }
}

/// The phone, the set and the file's place in it.
pub type FileKey = (String, u64, u32);

struct Live {
    close: Box<dyn Fn() + Send>,
    replaced: std::sync::Arc<std::sync::atomic::AtomicBool>,
    mine: u64,
}

/// The files of sets being received now. A phone whose link died offers a file again while this PC still
/// holds it: the old session is ended first, or the new offer is not covered by the set's answer.
#[derive(Default)]
pub struct Running {
    live: std::sync::Mutex<std::collections::BTreeMap<FileKey, Live>>,
    next: std::sync::atomic::AtomicU64,
}

/// How long the old session is waited for.
const STALE_WAIT: std::time::Duration = std::time::Duration::from_secs(10);

/// Held while the file is received; dropping it says the session is over.
pub struct RunningGuard {
    set: std::sync::Arc<Running>,
    key: FileKey,
    mine: u64,
    replaced: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl RunningGuard {
    /// A newer offer of this file ended this one: its failure is not the person's news.
    pub fn replaced(&self) -> bool {
        self.replaced.load(std::sync::atomic::Ordering::SeqCst)
    }
}

impl Drop for RunningGuard {
    fn drop(&mut self) {
        let mut live = self.set.live.lock().unwrap_or_else(|p| p.into_inner());
        if live.get(&self.key).is_some_and(|l| l.mine == self.mine) {
            live.remove(&self.key);
        }
    }
}

impl Running {
    pub fn start(
        self: &std::sync::Arc<Self>,
        key: FileKey,
        close: impl Fn() + Send + 'static,
    ) -> RunningGuard {
        let mine = self.next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let replaced = std::sync::Arc::<std::sync::atomic::AtomicBool>::default();
        let live = Live {
            close: Box::new(close),
            replaced: replaced.clone(),
            mine,
        };
        self.live
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(key.clone(), live);
        RunningGuard {
            set: self.clone(),
            key,
            mine,
            replaced,
        }
    }

    /// Ends the session receiving this file, if any, and waits (10 s at most) until it has gone.
    pub async fn end_stale(&self, key: &FileKey) {
        let here = |live: &std::collections::BTreeMap<FileKey, Live>| live.contains_key(key);
        {
            let live = self.live.lock().unwrap_or_else(|p| p.into_inner());
            let Some(old) = live.get(key) else { return };
            old.replaced
                .store(true, std::sync::atomic::Ordering::SeqCst);
            (old.close)();
        }
        let gone = async {
            while here(&self.live.lock().unwrap_or_else(|p| p.into_inner())) {
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            }
        };
        let _ = tokio::time::timeout(STALE_WAIT, gone).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FOLDER: &str = r"C:\Users\me\Downloads";

    #[test]
    fn one_file_reads_as_before() {
        let mut b = Batches::default();
        let a = b.add("Pixel", "photo.jpg", 2048, FOLDER, 0);
        assert_eq!(a.count, 1);
        assert_eq!(a.title, "Pixel sent photo.jpg");
        assert!(
            a.text.contains(r"saved to C:\Users\me\Downloads"),
            "{}",
            a.text
        );
        assert!(a.text.ends_with("Click to show."), "{}", a.text);
    }

    #[test]
    fn three_files_within_ten_seconds_are_one_announcement_of_three() {
        let mut b = Batches::default();
        b.add("Pixel", "a.jpg", 1000, FOLDER, 0);
        b.add("Pixel", "b.jpg", 1000, FOLDER, 4_000);
        let a = b.add("Pixel", "c.jpg", 1000, FOLDER, 9_000);
        assert_eq!(a.count, 3);
        assert_eq!(a.title, "Pixel sent 3 files");
        assert!(a.text.starts_with("c.jpg and 2 more"), "{}", a.text);
    }

    #[test]
    fn a_file_from_another_phone_starts_its_own() {
        let mut b = Batches::default();
        b.add("Pixel", "a.jpg", 1, FOLDER, 0);
        let other = b.add("Galaxy", "x.jpg", 1, FOLDER, 1_000);
        assert_eq!(other.count, 1);
        assert_eq!(other.title, "Galaxy sent x.jpg");
        let back = b.add("Pixel", "b.jpg", 1, FOLDER, 2_000);
        assert_eq!(back.count, 2, "each phone keeps its own count");
    }

    #[test]
    fn a_gap_longer_than_the_window_starts_a_new_batch() {
        let mut b = Batches::default();
        b.add("Pixel", "a.jpg", 1, FOLDER, 0);
        b.add("Pixel", "b.jpg", 1, FOLDER, 5_000);
        let late = b.add("Pixel", "c.jpg", 1, FOLDER, 5_000 + BATCH_WINDOW_MS + 1);
        assert_eq!(late.count, 1);
    }

    #[test]
    fn the_window_runs_from_the_last_file_not_the_first() {
        let mut b = Batches::default();
        for i in 0..5u64 {
            let a = b.add("Pixel", "f", 1, FOLDER, i * 8_000);
            assert_eq!(a.count, i as usize + 1);
        }
    }

    #[test]
    fn the_total_size_is_the_sum() {
        let mut b = Batches::default();
        b.add("Pixel", "a", 1_048_576, FOLDER, 0);
        let a = b.add("Pixel", "b", 1_048_576, FOLDER, 1);
        assert!(a.text.contains("2.1 MB"), "{}", a.text);
    }
}

#[cfg(test)]
mod set_tests {
    use super::*;

    #[test]
    fn a_set_from_a_phone_is_one_row_that_counts_its_files() {
        let mut s = Sets::default();
        let key = ("pixel".to_owned(), 7);
        assert!(s.get(&key).is_none());
        s.open(key.clone(), 5, 3, "Holiday");
        assert_eq!(s.get(&key).map(|i| (i.row, i.index())), Some((5, 1)));
        assert!(s.saved(&key, 0, 10, "Holiday").is_none(), "one of three");
        assert!(s.saved(&key, 1, 10, "Holiday/Day 1").is_none());
        // Offered again after its answer was lost: counted once.
        assert!(s.saved(&key, 1, 10, "Holiday/Day 1").is_none());
        assert_eq!(s.get(&key).map(|i| (i.bytes, i.index())), Some((20, 3)));
        let ended = s
            .saved(&key, 2, 10, "Holiday")
            .expect("the last one ends it");
        assert_eq!(ended.label(), "Holiday");
        assert!(s.get(&key).is_none());
        // The last file again, after the set ended: a set met at its end is complete with it.
        s.open(key.clone(), 6, 3, "Holiday");
        s.resume(&key, 6, 2);
        assert!(s.saved(&key, 2, 10, "Holiday").is_some());
    }

    #[test]
    fn a_set_of_different_folders_is_named_by_its_count() {
        let mut s = Sets::default();
        let key = ("pixel".to_owned(), 7);
        s.open(key.clone(), 5, 2, "Holiday");
        s.saved(&key, 0, 1, "Holiday");
        assert_eq!(s.saved(&key, 1, 1, "Work").unwrap().label(), "2 files");
    }

    #[test]
    fn a_set_is_named_after_its_folder_or_its_count() {
        assert_eq!(set_label("Holiday/Day 1", 480), "Holiday");
        assert_eq!(set_label("", 12), "12 files");
        assert_eq!(set_label("../..", 2), "2 files");
    }

    #[test]
    fn a_quiet_set_ends_once() {
        let mut s = Sets::default();
        let key = ("pixel".to_owned(), 7);
        s.open(key.clone(), 5, 3, "");
        let first = s.touch(&key);
        let second = s.touch(&key);
        assert!(s.stale(&key, first).is_none(), "a later file moved it on");
        assert_eq!(s.stale(&key, second).map(|i| i.row), Some(5));
    }

    /// Task 4.1's note: a phone whose link died may offer a file again while this PC still holds the old permit.
    #[tokio::test]
    async fn the_same_file_offered_again_ends_the_old_session_first() {
        use std::sync::{
            atomic::{AtomicBool, Ordering},
            Arc,
        };
        let running = Arc::new(Running::default());
        let key = ("pixel".to_owned(), 7, 3);
        let closed = Arc::new(AtomicBool::new(false));
        let c = closed.clone();
        let old = running.start(key.clone(), move || c.store(true, Ordering::SeqCst));
        let r = running.clone();
        let k = key.clone();
        let waiting = tokio::spawn(async move { r.end_stale(&k).await });
        while !closed.load(Ordering::SeqCst) {
            tokio::task::yield_now().await;
        }
        assert!(!waiting.is_finished(), "waits for the old one to go");
        assert!(old.replaced(), "so its failure is not told to the person");
        drop(old);
        waiting.await.unwrap();
        let next = running.start(key, || {});
        assert!(!next.replaced());
    }
}
