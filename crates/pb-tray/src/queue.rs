//! The send queue of each phone: what waits, what is sending, what is paused.
//!
//! Plain data and rules only (no Windows, no network), so it is tested without a window. The
//! engine (`core.rs`) asks `next` for the item to send, reports `finish`/`fail`, and the transfers
//! page draws `rows`. The state shown is derived from the engine through `reconcile`, never kept
//! as a second truth. Pause, resume and cancel are local only: no wire message.
#![allow(dead_code)]

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

/// At most this many unfinished items wait for one phone; a whole set (folders, many files) takes one place.
pub const MAX_PER_DEVICE: usize = 64;

/// At most this many files go at once (the wire's limit for a set).
pub const MAX_SET: usize = pb_protocol::control::MAX_BATCH_FILES as usize;

pub use pb_protocol::control::Batch as SetPlace;

/// A file to send, as found in what the person picked or dropped.
#[derive(Debug)]
pub struct Found {
    pub path: PathBuf,
    pub name: String,
    pub size: u64,
    /// Unix seconds, 0 unknown.
    pub modified: i64,
    /// Where it sits under what was picked, with `/`; empty for a file picked by itself.
    pub folder: String,
}

#[derive(Default, Debug)]
pub struct Expanded {
    pub files: Vec<Found>,
    /// Files beyond [`MAX_SET`], and the name of the first of them.
    pub left_out: usize,
    pub first_left_out: String,
    /// Folders or files that could not be read.
    pub unreadable: usize,
}

/// The files behind what was picked or dropped, folders walked in name order. Links and junctions are not
/// followed (one could lead back into itself). Reads the disk: keep it off the UI thread.
pub fn expand(paths: &[PathBuf]) -> Expanded {
    let mut out = Expanded::default();
    for p in paths {
        match std::fs::metadata(p) {
            Ok(m) if m.is_dir() => walk(p, &name_of(p), &mut out),
            Ok(m) => take(p.clone(), &m, String::new(), &mut out),
            // Gone or locked: the send of it fails and says why.
            Err(_) => add(p.clone(), 0, 0, String::new(), &mut out),
        }
    }
    out
}

fn name_of(p: &Path) -> String {
    // A drive's root has no name of its own.
    p.file_name()
        .map_or_else(|| "Drive".into(), |n| n.to_string_lossy().into_owned())
}

fn walk(dir: &Path, folder: &str, out: &mut Expanded) {
    let Ok(read) = std::fs::read_dir(dir) else {
        out.unreadable += 1;
        return;
    };
    let mut entries = Vec::new();
    for e in read {
        match e {
            Ok(e) => entries.push(e),
            Err(_) => out.unreadable += 1,
        }
    }
    entries.sort_by_key(|e| e.file_name().to_string_lossy().to_lowercase());
    for e in entries {
        // Of the entry itself: a link is neither a file nor a folder here.
        match e.metadata() {
            Ok(m) if m.is_dir() => {
                let inner = format!("{folder}/{}", e.file_name().to_string_lossy());
                walk(&e.path(), &inner, out);
            }
            Ok(m) if m.is_file() => take(e.path(), &m, folder.to_owned(), out),
            Ok(_) => {}
            Err(_) => out.unreadable += 1,
        }
    }
}

fn take(path: PathBuf, m: &std::fs::Metadata, folder: String, out: &mut Expanded) {
    let modified = m
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs() as i64);
    add(path, m.len(), modified, folder, out);
}

fn add(path: PathBuf, size: u64, modified: i64, folder: String, out: &mut Expanded) {
    let name = name_of(&path);
    if out.files.len() >= MAX_SET {
        if out.left_out == 0 {
            out.first_left_out = name;
        }
        out.left_out += 1;
        return;
    }
    out.files.push(Found {
        path,
        name,
        size,
        modified,
        folder,
    });
}

/// What of a set is still to come.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SetLeft {
    /// Files not finished and not failed, the one sending included.
    pub waiting: usize,
    pub failed: usize,
    /// Bytes of both.
    pub bytes: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QueueState {
    Waiting,
    Sending,
    Paused,
    /// The source file cannot be read any more (after a restart, or it was moved).
    NeedsFile,
    Done,
    Failed,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub id: u64,
    pub path: PathBuf,
    pub name: String,
    pub size: u64,
    /// The resume token of this item, kept across retries and restarts.
    pub token: [u8; 16],
    pub state: QueueState,
    /// Unix seconds the file was last changed, 0 unknown.
    pub modified: i64,
    /// Its place in a set, kept across retries and restarts.
    pub batch: Option<SetPlace>,
}

impl Item {
    pub fn set_id(&self) -> Option<u64> {
        self.batch.as_ref().map(|b| b.id)
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum EnqueueError {
    Full,
}

#[derive(Default, Debug)]
pub struct SendQueue {
    items: Vec<Item>,
    paused: bool,
    next_id: u64,
    /// Files whose sending was stopped on purpose to hold them (not the whole queue).
    holding: Vec<u64>,
}

impl SendQueue {
    fn unfinished(&self) -> usize {
        let mut sets = std::collections::HashSet::new();
        self.items
            .iter()
            .filter(|i| !matches!(i.state, QueueState::Done | QueueState::Failed))
            .filter(|i| i.set_id().is_none_or(|set| sets.insert(set)))
            .count()
    }

    /// The files of one choice. More than one, or one from a folder, is a set with `set` as its id.
    pub fn enqueue_set(
        &mut self,
        files: Vec<Found>,
        set: u64,
        mut token: impl FnMut() -> [u8; 16],
    ) -> Result<(), EnqueueError> {
        if self.unfinished() >= MAX_PER_DEVICE {
            return Err(EnqueueError::Full);
        }
        let count = files.len() as u32;
        let total = files.iter().map(|f| f.size).sum();
        let alone = count == 1 && files[0].folder.is_empty();
        for (index, f) in files.into_iter().enumerate() {
            self.next_id += 1;
            self.items.push(Item {
                id: self.next_id,
                path: f.path,
                name: f.name,
                size: f.size,
                token: token(),
                state: QueueState::Waiting,
                modified: f.modified,
                batch: (!alone).then_some(SetPlace {
                    id: set,
                    index: index as u32,
                    count,
                    total,
                    folder: f.folder,
                }),
            });
        }
        Ok(())
    }

    /// Retry on a file's own row: it waits its turn again, once, with the token of the attempt before.
    pub fn send_again(&mut self, file: Found, token: [u8; 16]) -> Result<(), EnqueueError> {
        let sending = |i: &Item| i.path == file.path && i.state == QueueState::Sending;
        if self.items.iter().any(sending) {
            return Ok(());
        }
        self.drop_path(&file.path);
        // A file by itself takes no set number.
        self.enqueue_set(vec![file], 0, || token)
    }

    fn set_of(&self, id: u64) -> Option<u64> {
        self.items.iter().find(|i| i.id == id)?.set_id()
    }

    /// The item `id`, with every other file of its set.
    fn with_set(&self, id: u64) -> impl Fn(&Item) -> bool {
        let set = self.set_of(id);
        move |i: &Item| i.id == id || (set.is_some() && i.set_id() == set)
    }

    /// What a set is called: the folder all of it sits in, else how many files.
    pub fn set_label(&self, set: u64) -> String {
        let mut places = self
            .items
            .iter()
            .filter(|i| i.set_id() == Some(set))
            .filter_map(|i| i.batch.as_ref());
        let Some(first) = places.next() else {
            return String::new();
        };
        let top = |b: &SetPlace| b.folder.split('/').next().unwrap_or_default().to_owned();
        let shared = places.all(|b| top(b) == top(first));
        crate::receive_batch::set_label(if shared { &first.folder } else { "" }, first.count)
    }

    pub fn set_left(&self, set: u64) -> SetLeft {
        let mut left = SetLeft::default();
        for i in self.items.iter().filter(|i| i.set_id() == Some(set)) {
            match i.state {
                QueueState::Done => continue,
                QueueState::Failed => left.failed += 1,
                _ => left.waiting += 1,
            }
            left.bytes += i.size;
        }
        left
    }

    /// The set cannot go on (declined, no room): what has not gone has failed.
    pub fn fail_set(&mut self, set: u64) {
        for i in &mut self.items {
            if i.set_id() == Some(set) && i.state != QueueState::Done {
                i.state = QueueState::Failed;
            }
        }
    }

    pub fn drop_set(&mut self, set: u64) {
        self.items.retain(|i| i.set_id() != Some(set));
    }

    /// The failed files of a set wait again. `again_as` makes them a set of their own, for a set the other
    /// device has said no to (that answer stays with the old id).
    pub fn retry_set(&mut self, set: u64, again_as: Option<u64>) {
        let failed = |i: &&mut Item| i.set_id() == Some(set) && i.state == QueueState::Failed;
        let count = self.set_left(set).failed as u32;
        let total = self
            .items
            .iter()
            .filter(|i| i.set_id() == Some(set) && i.state == QueueState::Failed)
            .map(|i| i.size)
            .sum();
        for (index, i) in self.items.iter_mut().filter(failed).enumerate() {
            i.state = QueueState::Waiting;
            if let (Some(id), Some(b)) = (again_as, i.batch.as_mut()) {
                (b.id, b.index, b.count, b.total) = (id, index as u32, count, total);
            }
        }
    }

    pub fn enqueue(
        &mut self,
        path: PathBuf,
        name: String,
        size: u64,
        token: [u8; 16],
    ) -> Result<u64, EnqueueError> {
        if self.unfinished() >= MAX_PER_DEVICE {
            return Err(EnqueueError::Full);
        }
        self.next_id += 1;
        let id = self.next_id;
        self.items.push(Item {
            id,
            path,
            name,
            size,
            token,
            state: QueueState::Waiting,
            modified: 0,
            batch: None,
        });
        Ok(id)
    }

    /// The next item to send, now marked Sending; None while one is sending, while paused, or
    /// when nothing waits. This queue only stops the next item; the tray also pauses the file in flight
    /// (`transfers::cancel_all_sending(CancelBy::Pause)`), which keeps the receiver's partial for the Resume.
    pub fn next(&mut self) -> Option<Item> {
        if self.paused || self.items.iter().any(|i| i.state == QueueState::Sending) {
            return None;
        }
        let item = self
            .items
            .iter_mut()
            .find(|i| i.state == QueueState::Waiting)?;
        item.state = QueueState::Sending;
        Some(item.clone())
    }

    fn set(&mut self, id: u64, state: QueueState) {
        if let Some(i) = self.items.iter_mut().find(|i| i.id == id) {
            i.state = state;
        }
    }

    pub fn finish(&mut self, id: u64) {
        self.set(id, QueueState::Done);
    }

    pub fn fail(&mut self, id: u64) {
        self.set(id, QueueState::Failed);
    }

    /// The engine was interrupted (link lost): the item waits again with the same token.
    pub fn retry(&mut self, id: u64) {
        self.set(id, QueueState::Waiting);
    }

    pub fn pause(&mut self) {
        self.paused = true;
    }

    /// Holds one file: it is skipped until [`release`](Self::release). True when it is the file sending,
    /// which the caller must stop (the engine then reports it through [`stopped_for_hold`](Self::stopped_for_hold)).
    pub fn hold(&mut self, id: u64) -> bool {
        let same = self.with_set(id);
        let mut stop = false;
        for i in self.items.iter_mut().filter(|i| same(i)) {
            match i.state {
                QueueState::Waiting | QueueState::NeedsFile => i.state = QueueState::Paused,
                QueueState::Sending => {
                    if !self.holding.contains(&i.id) {
                        self.holding.push(i.id);
                    }
                    stop = true;
                }
                _ => {}
            }
        }
        stop
    }

    /// A held file waits its turn again.
    pub fn release(&mut self, id: u64) {
        let same = self.with_set(id);
        for i in self.items.iter_mut().filter(|i| same(i)) {
            if i.state == QueueState::Paused {
                i.state = QueueState::Waiting;
            }
            self.holding.retain(|h| *h != i.id);
        }
    }

    /// The engine stopped file `id` because Relay was told to pause. True when that was a hold of this one
    /// file: it is now parked (same token) and the queue goes on; false when it was the whole queue pausing.
    pub fn stopped_for_hold(&mut self, id: u64) -> bool {
        let Some(at) = self.holding.iter().position(|h| *h == id) else {
            return false;
        };
        self.holding.remove(at);
        self.set(id, QueueState::Paused);
        true
    }

    /// Takes out a file that has not started. The one sending is left alone (false): its transfer would
    /// go on without a place in the queue.
    pub fn remove_waiting(&mut self, id: u64) -> bool {
        let before = self.items.len();
        let same = self.with_set(id);
        self.items
            .retain(|i| !same(i) || i.state == QueueState::Sending);
        self.items.len() != before
    }

    /// The file was retried by hand: its place in the queue goes, so it is not sent twice.
    pub fn drop_path(&mut self, path: &Path) {
        self.items
            .retain(|i| i.path != path || i.state == QueueState::Sending);
    }

    /// Files that still have to be sent or are sending.
    pub fn pending(&self) -> usize {
        self.items
            .iter()
            .filter(|i| matches!(i.state, QueueState::Waiting | QueueState::Sending))
            .count()
    }

    /// Removes every item that has not started (the user cancelled what was queued); the one
    /// sending, if any, is left to the caller to cancel.
    pub fn clear_waiting(&mut self) {
        self.items.retain(|i| {
            !matches!(
                i.state,
                QueueState::Waiting | QueueState::NeedsFile | QueueState::Paused
            )
        });
    }

    /// Holds the file being sent from `path` (Pause on its Transfers row); false when it is not sending.
    pub fn hold_sending_path(&mut self, path: &Path) -> bool {
        let sending = |i: &&Item| i.state == QueueState::Sending && i.path == path;
        let id = self.items.iter().find(sending).map(|i| i.id);
        id.is_some_and(|id| self.hold(id))
    }

    /// A file that was missing may be back (a USB stick, a share): Waiting again when `exists` finds it.
    pub fn recheck(&mut self, exists: impl Fn(&Path) -> bool) {
        for i in &mut self.items {
            if i.state == QueueState::NeedsFile && exists(&i.path) {
                i.state = QueueState::Waiting;
            }
        }
    }

    pub fn resume(&mut self) {
        self.paused = false;
    }

    pub fn is_paused(&self) -> bool {
        self.paused
    }

    /// Removes an item. Returns true when it was the one sending: the caller must cancel the
    /// transfer, which deletes the partial on the receiver.
    pub fn cancel(&mut self, id: u64) -> bool {
        let was_sending = self
            .items
            .iter()
            .any(|i| i.id == id && i.state == QueueState::Sending);
        self.items.retain(|i| i.id != id);
        was_sending
    }

    /// Makes the state agree with the engine: an item marked Sending that the engine does not
    /// run (it died with the process or the link) waits again instead of showing "sending".
    pub fn reconcile(&mut self, active: &[u64]) {
        for i in &mut self.items {
            if i.state == QueueState::Sending && !active.contains(&i.id) {
                i.state = QueueState::Waiting;
            }
        }
    }

    /// What the page draws. A paused queue shows its waiting items as Paused.
    pub fn rows(&self) -> Vec<Item> {
        self.items
            .iter()
            .map(|i| {
                let mut r = i.clone();
                if self.paused && r.state == QueueState::Waiting {
                    r.state = QueueState::Paused;
                }
                r
            })
            .collect()
    }

    pub fn items(&self) -> &[Item] {
        &self.items
    }
}

/// One queue per phone.
#[derive(Default, Debug)]
pub struct Queues {
    by_peer: HashMap<String, SendQueue>,
    /// The page's one switch: a phone met later starts paused too, so the page never says
    /// "Resume queue" while a queue is sending.
    paused_all: bool,
}

impl Queues {
    pub fn of(&mut self, peer: &str) -> &mut SendQueue {
        let paused = self.paused_all;
        self.by_peer
            .entry(peer.to_owned())
            .or_insert_with(|| SendQueue {
                paused,
                ..SendQueue::default()
            })
    }

    pub fn get(&self, peer: &str) -> Option<&SendQueue> {
        self.by_peer.get(peer)
    }

    /// The page's one Pause / Resume switch covers every phone.
    /// The phone was unpaired: its queue goes with it.
    pub fn forget(&mut self, peer: &str) {
        self.by_peer.remove(peer);
    }

    /// Cancel all: every phone's queue loses what has not started (held files too).
    pub fn clear_all_waiting(&mut self) {
        for q in self.by_peer.values_mut() {
            q.clear_waiting();
        }
    }

    pub fn set_all_paused(&mut self, paused: bool) {
        self.paused_all = paused;
        for q in self.by_peer.values_mut() {
            q.paused = paused;
            if !paused {
                // Resume queue means everything: files held one by one go too.
                for i in &mut q.items {
                    if i.state == QueueState::Paused {
                        i.state = QueueState::Waiting;
                    }
                }
            }
        }
    }

    /// Whether the switch reads "Resume": the person paused, or what is left is held (a phone that
    /// could not be reached) while nothing else is sending or waiting to.
    pub fn any_paused(&self) -> bool {
        let active = |q: &SendQueue| !q.paused && q.pending() > 0;
        self.paused_all
            || (self.by_peer.values().any(|q| q.paused) && !self.by_peer.values().any(active))
    }

    /// Every queue's rows (paused shown as such), with the phone's queue key, in a stable order.
    pub fn rows_all(&self) -> Vec<(String, Item)> {
        let mut peers: Vec<_> = self.by_peer.keys().cloned().collect();
        peers.sort();
        peers
            .into_iter()
            .flat_map(|p| {
                self.by_peer[&p]
                    .rows()
                    .into_iter()
                    .map(move |i| (p.clone(), i))
            })
            .collect()
    }

    /// After Resume: files that were missing are looked for again.
    pub fn recheck(&mut self, exists: impl Fn(&Path) -> bool) {
        for q in self.by_peer.values_mut() {
            q.recheck(&exists);
        }
    }

    /// The files that were not found, to look for again.
    pub fn missing(&self) -> Vec<PathBuf> {
        let all = self.by_peer.values().flat_map(|q| &q.items);
        all.filter(|i| i.state == QueueState::NeedsFile)
            .map(|i| i.path.clone())
            .collect()
    }

    /// Phones that have an item ready to send (after Resume, each needs a worker).
    pub fn peers_with_waiting(&self) -> Vec<String> {
        let mut v: Vec<String> = self
            .by_peer
            .iter()
            .filter(|(_, q)| q.items.iter().any(|i| i.state == QueueState::Waiting))
            .map(|(p, _)| p.clone())
            .collect();
        v.sort();
        v
    }

    /// `queue.txt`: one line per unfinished item, `peer \t id \t token \t size \t name \t path`
    /// with tab, newline and `%` percent-escaped in the free-text fields. Done and failed items
    /// are not kept.
    pub fn save(&self) -> String {
        let mut peers: Vec<_> = self.by_peer.keys().collect();
        peers.sort();
        let mut out = String::new();
        for p in peers {
            for i in &self.by_peer[p].items {
                if matches!(i.state, QueueState::Done | QueueState::Failed) {
                    continue;
                }
                out.push_str(&format!(
                    "{}\t{}\t{}\t{}\t{}\t{}",
                    esc(p),
                    i.id,
                    hex(&i.token),
                    i.size,
                    esc(&i.name),
                    esc(&i.path.to_string_lossy())
                ));
                if i.batch.is_some() || i.modified != 0 {
                    let b = i.batch.clone().unwrap_or_default();
                    out.push_str(&format!(
                        "\t{}\t{}\t{}\t{}\t{}\t{}",
                        i.modified,
                        b.id,
                        b.index,
                        b.count,
                        b.total,
                        esc(&b.folder)
                    ));
                }
                out.push('\n');
            }
        }
        out
    }

    /// Reads `queue.txt` after a start. Every queue comes back paused (nothing sends before the
    /// user resumes) and an item whose source `exists` no longer finds is NeedsFile. Lines that
    /// do not parse are skipped.
    pub fn load(text: &str, exists: impl Fn(&Path) -> bool) -> Self {
        let mut q = Queues::default();
        for line in text.lines() {
            let f: Vec<&str> = line.split('\t').collect();
            if f.len() != 6 && f.len() != 12 {
                continue;
            }
            let number = |k: usize| f.get(k).and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
            let batch = (number(9) > 0).then(|| SetPlace {
                id: number(7),
                index: number(8) as u32,
                count: number(9) as u32,
                total: number(10),
                folder: unesc(f[11]),
            });
            let (Ok(id), Ok(size), Some(token)) =
                (f[1].parse::<u64>(), f[3].parse::<u64>(), unhex(f[2]))
            else {
                continue;
            };
            let path = PathBuf::from(unesc(f[5]));
            let queue = q.of(&unesc(f[0]));
            let known = batch
                .as_ref()
                .is_some_and(|b| queue.items.iter().any(|i| i.set_id() == Some(b.id)));
            if !known && queue.unfinished() >= MAX_PER_DEVICE {
                continue;
            }
            queue.paused = true;
            queue.next_id = queue.next_id.max(id);
            let state = if exists(&path) {
                QueueState::Waiting
            } else {
                QueueState::NeedsFile
            };
            queue.items.push(Item {
                id,
                path,
                name: unesc(f[4]),
                size,
                token,
                state,
                modified: number(6) as i64,
                batch,
            });
        }
        // Everything that came back is paused, and so is a phone met after the restart.
        q.paused_all = !q.by_peer.is_empty();
        q
    }
}

/// Retries a send after a broken link at most this many times.
pub const MAX_RETRIES: u32 = 3;

/// Whether a failed send is tried again with the same token. Only a link that broke after the
/// other device accepted and bytes flowed (`bytes_sent > 0`) is retried: an unanswered or
/// dismissed prompt also ends in a timeout, and re-offering it would ask the person again.
pub fn should_retry(transient: bool, attempt: u32, cancelled: bool, bytes_sent: u64) -> bool {
    transient && !cancelled && bytes_sent > 0 && attempt < MAX_RETRIES
}

fn esc(s: &str) -> String {
    s.replace('%', "%25")
        .replace('\t', "%09")
        .replace('\n', "%0A")
        .replace('\r', "%0D")
}

fn unesc(s: &str) -> String {
    s.replace("%0D", "\r")
        .replace("%0A", "\n")
        .replace("%09", "\t")
        .replace("%25", "%")
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn unhex(s: &str) -> Option<[u8; 16]> {
    if s.len() != 32 || !s.is_ascii() {
        return None;
    }
    let mut out = [0u8; 16];
    for (i, o) in out.iter_mut().enumerate() {
        *o = u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn add(q: &mut SendQueue, n: &str) -> u64 {
        q.enqueue(
            PathBuf::from(format!("C:/x/{n}")),
            n.into(),
            10,
            [n.len() as u8; 16],
        )
        .unwrap()
    }

    #[test]
    fn only_a_broken_transfer_is_retried_never_an_unanswered_prompt() {
        assert!(should_retry(true, 0, false, 1_000), "link lost mid-file");
        assert!(
            !should_retry(true, 0, false, 0),
            "no byte flowed: the prompt timed out or was dismissed"
        );
        assert!(
            !should_retry(true, 3, false, 1_000),
            "three retries at most"
        );
        assert!(!should_retry(true, 0, true, 1_000), "a cancel is final");
        assert!(
            !should_retry(false, 0, false, 1_000),
            "declined, too large and the like"
        );
    }

    #[test]
    fn items_send_in_order() {
        let mut q = SendQueue::default();
        let (a, b) = (add(&mut q, "a"), add(&mut q, "b"));
        assert_eq!(q.next().unwrap().id, a);
        assert!(q.next().is_none(), "one at a time");
        q.finish(a);
        assert_eq!(q.next().unwrap().id, b);
    }

    #[test]
    fn a_held_file_is_skipped_until_released_and_the_others_go_on() {
        let mut q = SendQueue::default();
        let (a, b, c) = (add(&mut q, "a"), add(&mut q, "b"), add(&mut q, "c"));
        assert!(!q.hold(a), "a waits: nothing to stop");
        assert_eq!(q.next().unwrap().id, b, "a is skipped");
        q.finish(b);
        assert_eq!(q.next().unwrap().id, c);
        q.finish(c);
        assert!(q.next().is_none(), "a stays held");
        let shown = q.rows().into_iter().find(|i| i.id == a).unwrap();
        assert_eq!(shown.state, QueueState::Paused);
        q.release(a);
        assert_eq!(q.next().unwrap().id, a);
    }

    #[test]
    fn holding_the_file_that_sends_parks_it_when_the_engine_stops_it() {
        let mut q = SendQueue::default();
        let (a, b) = (add(&mut q, "a"), add(&mut q, "b"));
        assert_eq!(q.next().unwrap().id, a);
        assert!(q.hold(a), "it is sending: the caller stops the transfer");
        assert!(
            q.stopped_for_hold(a),
            "the stop was a hold, not a queue pause"
        );
        assert!(!q.stopped_for_hold(a), "said once");
        assert_eq!(q.next().unwrap().id, b, "the queue goes on without it");
        let shown = q.rows().into_iter().find(|i| i.id == a).unwrap();
        assert_eq!(shown.state, QueueState::Paused);
        assert!(!q.is_paused(), "only that file is held");
    }

    #[test]
    fn held_files_can_be_removed_cleared_and_released_by_resume() {
        let mut qs = Queues::default();
        let (a, b, c) = {
            let q = qs.of("pc");
            (add(q, "a"), add(q, "b"), add(q, "c"))
        };
        qs.of("pc").hold(a);
        qs.of("pc").hold(b);
        assert!(qs.of("pc").remove_waiting(a), "a held file can be removed");
        qs.set_all_paused(true);
        qs.set_all_paused(false);
        let next = qs.of("pc").next().unwrap();
        assert_eq!(
            next.id, b,
            "Resume queue also releases what was held one by one"
        );
        qs.of("pc").finish(b);
        qs.of("pc").hold(c);
        let d = add(qs.of("other"), "d");
        qs.clear_all_waiting();
        assert!(
            qs.of("pc").items().iter().all(|i| i.id != c),
            "Cancel all takes held files too"
        );
        assert!(
            qs.of("other").items().iter().all(|i| i.id != d),
            "every phone's queue"
        );
    }

    #[test]
    fn queues_are_per_device() {
        let mut qs = Queues::default();
        add(qs.of("phone-1"), "a");
        add(qs.of("phone-2"), "b");
        qs.of("phone-1").pause();
        assert!(qs.of("phone-1").next().is_none());
        assert_eq!(qs.of("phone-2").next().unwrap().name, "b");
    }

    #[test]
    fn pause_stops_the_next_item_not_the_current_byte_stream() {
        let mut q = SendQueue::default();
        let (a, b) = (add(&mut q, "a"), add(&mut q, "b"));
        assert_eq!(q.next().unwrap().id, a);
        q.pause();
        assert_eq!(
            q.items()[0].state,
            QueueState::Sending,
            "current keeps going"
        );
        q.finish(a);
        assert!(q.next().is_none(), "the next one waits for resume");
        assert_eq!(q.rows()[1].state, QueueState::Paused);
        q.resume();
        assert_eq!(q.next().unwrap().id, b);
    }

    #[test]
    fn cancel_while_sending_tells_the_caller_to_cancel_the_transfer() {
        let mut q = SendQueue::default();
        let (a, b) = (add(&mut q, "a"), add(&mut q, "b"));
        q.next();
        assert!(
            q.cancel(a),
            "the caller must stop the stream (deletes the partial)"
        );
        assert!(!q.cancel(b), "a waiting item just leaves");
        assert!(q.items().is_empty());
    }

    #[test]
    fn queue_survives_restart_as_paused() {
        let mut qs = Queues::default();
        let a = add(qs.of("phone-1"), "a");
        add(qs.of("phone-1"), "b");
        qs.of("phone-1").next();
        qs.of("phone-1").finish(a);
        let text = qs.save();
        let mut back = Queues::load(&text, |_| true);
        let q = back.of("phone-1");
        assert!(q.is_paused());
        assert_eq!(q.items().len(), 1, "the finished item is not kept");
        assert_eq!(
            q.items()[0].token,
            [1; 16],
            "the token survives so a resume can match"
        );
        assert!(q.next().is_none(), "nothing sends before the user resumes");
    }

    #[test]
    fn pausing_all_queues_and_resuming_them_is_one_switch() {
        let mut qs = Queues::default();
        add(qs.of("a"), "1");
        add(qs.of("b"), "2");
        assert!(!qs.any_paused());
        qs.set_all_paused(true);
        assert!(qs.any_paused());
        assert!(qs.of("a").next().is_none() && qs.of("b").next().is_none());
        qs.set_all_paused(false);
        assert!(!qs.any_paused());
        assert!(qs.of("a").next().is_some());
        assert_eq!(qs.peers_with_waiting(), vec!["b".to_string()]);
    }

    #[test]
    fn remove_never_touches_the_file_that_is_sending() {
        let mut q = SendQueue::default();
        let a = add(&mut q, "a");
        let b = add(&mut q, "b");
        q.next();
        assert!(!q.remove_waiting(a), "a has started: Remove cannot take it");
        assert!(q.remove_waiting(b));
        assert_eq!(q.items().len(), 1);
        assert_eq!(q.pending(), 1);
    }

    #[test]
    fn a_retried_file_leaves_its_queue_place_and_unpairing_drops_the_queue() {
        let mut qs = Queues::default();
        add(qs.of("a"), "x.bin");
        add(qs.of("a"), "y.bin");
        let path = qs.of("a").items()[0].path.clone();
        qs.of("a").drop_path(&path);
        assert_eq!(qs.of("a").items().len(), 1);
        qs.forget("a");
        assert!(qs.get("a").is_none());
        assert!(qs.rows_all().is_empty());
    }

    #[test]
    fn a_phone_met_after_pausing_starts_paused_too() {
        let mut qs = Queues::default();
        add(qs.of("a"), "1");
        qs.set_all_paused(true);
        // A phone with no queue yet must not send while the page says "Resume queue".
        add(qs.of("b"), "2");
        assert!(qs.of("b").is_paused());
        assert!(qs.of("b").next().is_none());
        qs.set_all_paused(false);
        assert!(qs.of("b").next().is_some());
        assert!(!qs.any_paused());
    }

    #[test]
    fn one_held_phone_does_not_turn_pause_into_resume() {
        let mut qs = Queues::default();
        add(qs.of("away"), "1");
        add(qs.of("here"), "2");
        qs.of("away").pause();
        assert!(!qs.any_paused(), "the other phone can still be paused");
        // With nothing else left to send, Resume is what brings the held phone's files back.
        let id = qs.of("here").next().unwrap().id;
        qs.of("here").finish(id);
        assert!(qs.any_paused());
    }

    #[test]
    fn a_rows_retry_waits_its_turn_again_once() {
        let mut q = SendQueue::default();
        let (a, b) = (add(&mut q, "a"), add(&mut q, "b"));
        q.next();
        q.fail(a);
        q.next();
        let again = || Found {
            path: PathBuf::from("C:/x/a"),
            name: "a".into(),
            size: 1,
            modified: 0,
            folder: String::new(),
        };
        q.send_again(again(), [7; 16]).unwrap();
        q.send_again(again(), [7; 16]).unwrap();
        assert_eq!(q.items().len(), 2, "its old place goes");
        assert!(q.next().is_none(), "b is still sending");
        q.finish(b);
        let next = q.next().unwrap();
        assert_eq!((next.name.as_str(), next.token), ("a", [7; 16]));
        q.send_again(again(), [7; 16]).unwrap();
        assert_eq!(q.items().len(), 2, "the one sending is not added twice");
    }

    #[test]
    fn resume_rechecks_files_that_were_missing() {
        let mut qs = Queues::default();
        add(qs.of("p"), "usb.bin");
        let mut back = Queues::load(&qs.save(), |_| false);
        assert_eq!(back.of("p").items()[0].state, QueueState::NeedsFile);
        // The stick is back: Resume finds the file again.
        back.recheck(|_| true);
        assert_eq!(back.of("p").items()[0].state, QueueState::Waiting);
        // Still gone: it stays "needs the file" and does not block a new send forever.
        let mut gone = Queues::load(&qs.save(), |_| false);
        gone.recheck(|_| false);
        assert_eq!(gone.of("p").items()[0].state, QueueState::NeedsFile);
        let id = gone.of("p").items()[0].id;
        assert!(
            !gone.of("p").cancel(id),
            "removing a missing file is not a running transfer"
        );
        assert!(gone.of("p").items().is_empty());
    }

    #[test]
    fn cancelling_what_is_waiting_keeps_the_file_that_is_sending() {
        let mut q = SendQueue::default();
        let a = add(&mut q, "a");
        add(&mut q, "b");
        add(&mut q, "c");
        q.next();
        q.clear_waiting();
        assert_eq!(q.items().len(), 1);
        assert_eq!(q.items()[0].id, a);
        assert_eq!(q.items()[0].state, QueueState::Sending);
    }

    #[test]
    fn a_missing_source_after_restart_needs_the_file() {
        let mut qs = Queues::default();
        add(qs.of("p"), "gone.bin");
        let mut back = Queues::load(&qs.save(), |_| false);
        assert_eq!(back.of("p").items()[0].state, QueueState::NeedsFile);
    }

    #[test]
    fn max_64_items_per_device() {
        let mut q = SendQueue::default();
        for i in 0..MAX_PER_DEVICE {
            add(&mut q, &format!("f{i}"));
        }
        assert_eq!(
            q.enqueue(PathBuf::from("x"), "x".into(), 1, [0; 16]),
            Err(EnqueueError::Full)
        );
        let id = q.items()[0].id;
        q.next();
        q.finish(id);
        assert!(
            q.enqueue(PathBuf::from("y"), "y".into(), 1, [0; 16])
                .is_ok(),
            "done frees a slot"
        );
    }

    #[test]
    fn row_state_matches_engine_state() {
        let mut q = SendQueue::default();
        let a = add(&mut q, "a");
        q.next();
        assert_eq!(q.rows()[0].state, QueueState::Sending);
        q.reconcile(&[]);
        assert_eq!(
            q.rows()[0].state,
            QueueState::Waiting,
            "the engine is not sending it"
        );
        q.next();
        q.reconcile(&[a]);
        assert_eq!(q.rows()[0].state, QueueState::Sending);
    }

    #[test]
    fn odd_names_and_paths_round_trip_and_bad_lines_are_skipped() {
        let mut qs = Queues::default();
        qs.of("a\tb")
            .enqueue(
                PathBuf::from("C:/we ird/na\tme\n%.bin"),
                "na\tme\n%.bin".into(),
                5,
                [7; 16],
            )
            .unwrap();
        let text = format!("{}garbage\n1\t2\n", qs.save());
        let back = Queues::load(&text, |_| true);
        let q = back.get("a\tb").unwrap();
        assert_eq!(q.items()[0].name, "na\tme\n%.bin");
        assert_eq!(q.items().len(), 1);
    }
}

#[cfg(test)]
mod set_tests {
    use super::*;

    fn scratch(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("pb-queue-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn token() -> [u8; 16] {
        [7; 16]
    }

    #[test]
    fn a_dropped_folder_is_sent_with_its_folders() {
        let d = scratch("folder");
        std::fs::create_dir_all(d.join("Holiday/Day 1")).unwrap();
        std::fs::write(d.join("Holiday/a.txt"), "aa").unwrap();
        std::fs::write(d.join("Holiday/Day 1/b.txt"), "bbb").unwrap();
        std::fs::write(d.join("note.txt"), "n").unwrap();
        let found = expand(&[d.join("Holiday"), d.join("note.txt")]);
        let folders: Vec<_> = found.files.iter().map(|f| (&*f.name, &*f.folder)).collect();
        assert_eq!(
            folders,
            [
                ("a.txt", "Holiday"),
                ("b.txt", "Holiday/Day 1"),
                ("note.txt", "")
            ]
        );
        assert!(found.files.iter().all(|f| f.modified > 0), "dates are kept");
        let mut q = Queues::default();
        q.of("p").enqueue_set(found.files, 9, token).unwrap();
        // The set survives a restart with its numbers.
        let back = Queues::load(&q.save(), |_| true);
        let items = back.get("p").unwrap().items();
        let b = items[1].batch.as_ref().unwrap();
        assert_eq!((b.id, b.index, b.count, b.total), (9, 1, 3, 6));
        assert_eq!(b.folder, "Holiday/Day 1");
        assert!(items[1].modified > 0);
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn five_thousand_files_are_queued_within_two_seconds() {
        let d = scratch("many");
        for i in 0..MAX_SET + 2 {
            std::fs::write(d.join(format!("{i:05}.txt")), "x").unwrap();
        }
        let started = std::time::Instant::now();
        let found = expand(std::slice::from_ref(&d));
        assert_eq!((found.files.len(), found.left_out), (MAX_SET, 2));
        let mut q = Queues::default();
        q.of("p").enqueue_set(found.files, 1, token).unwrap();
        let _ = q.save();
        assert!(
            started.elapsed().as_secs_f64() < 2.0,
            "{:?}",
            started.elapsed()
        );
        assert_eq!(q.get("p").unwrap().pending(), MAX_SET);
        // A whole set takes one of the places.
        assert_eq!(
            Queues::load(&q.save(), |_| true)
                .get("p")
                .unwrap()
                .pending(),
            MAX_SET
        );
        assert!(q
            .of("p")
            .enqueue(PathBuf::from("C:/x"), "x".into(), 1, token())
            .is_ok());
        std::fs::remove_dir_all(d).unwrap();
    }

    fn set_of(q: &mut SendQueue, n: usize) {
        let files = (0..n)
            .map(|i| Found {
                path: PathBuf::from(format!("C:/x/{i}")),
                name: format!("{i}"),
                size: 10,
                modified: 1,
                folder: "Holiday".into(),
            })
            .collect();
        q.enqueue_set(files, 5, token).unwrap();
    }

    #[test]
    fn retry_sends_only_what_failed_and_a_declined_set_is_asked_again() {
        let mut q = SendQueue::default();
        set_of(&mut q, 3);
        let a = q.next().unwrap();
        q.fail(a.id);
        let b = q.next().unwrap();
        q.finish(b.id);
        assert_eq!(
            q.set_left(5),
            SetLeft {
                waiting: 1,
                failed: 1,
                bytes: 20
            }
        );
        let c = q.next().unwrap();
        q.fail(c.id);
        q.retry_set(5, None);
        let again = q.next().unwrap();
        let set = again.batch.unwrap();
        assert_eq!(
            (set.id, set.index, set.count),
            (5, 0, 3),
            "the same answer covers it"
        );
        // Declined: nothing more goes, and sending again is a new set.
        q.fail_set(5);
        assert_eq!(q.set_left(5).failed, 2);
        q.retry_set(5, Some(6));
        let first = q.next().unwrap().batch.unwrap();
        assert_eq!(
            (first.id, first.index, first.count, first.total),
            (6, 0, 2, 20)
        );
    }

    #[test]
    fn a_set_of_two_folders_is_named_by_its_count() {
        let mut q = SendQueue::default();
        set_of(&mut q, 2);
        assert_eq!(q.set_label(5), "Holiday");
        q.items[1].batch.as_mut().unwrap().folder = "Work".into();
        assert_eq!(q.set_label(5), "2 files");
    }

    #[test]
    fn hold_and_cancel_take_the_whole_set() {
        let mut q = SendQueue::default();
        set_of(&mut q, 3);
        let first = q.items()[0].id;
        q.hold(first);
        assert!(q.next().is_none());
        q.release(first);
        assert!(q.next().is_some());
        q.drop_set(5);
        assert!(q.items().is_empty());
    }
}
