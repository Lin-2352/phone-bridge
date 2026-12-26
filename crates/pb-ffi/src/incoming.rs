//! What is being received from the PCs now, so that a file offered again and a cancelled batch are not asked about.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::sync::{oneshot, Notify};

/// A batch heard from this recently is one a Cancel is about; the next file of a running one follows at once.
const BATCH_RECENT: Duration = Duration::from_secs(60);

struct Entry {
    number: u64,
    peer: String,
    token: Vec<u8>,
    name: String,
    size: u64,
    batch: Option<u64>,
    stop: Arc<Notify>,
    gone: Option<oneshot::Receiver<()>>,
}

struct Batch {
    peer: String,
    id: u64,
    seen: Instant,
    refused: bool,
}

static RUNNING: Mutex<Vec<Entry>> = Mutex::new(Vec::new());
static BATCHES: Mutex<Vec<Batch>> = Mutex::new(Vec::new());

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

/// One accepted file on its way in, listed until dropped.
pub(crate) struct Running {
    number: u64,
    stop: Arc<Notify>,
    _gone: oneshot::Sender<()>,
}

impl Running {
    pub(crate) fn start(
        peer: &str,
        token: &[u8],
        name: &str,
        size: u64,
        batch: Option<u64>,
    ) -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let number = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let stop = Arc::new(Notify::new());
        let (tx, rx) = oneshot::channel();
        lock(&RUNNING).push(Entry {
            number,
            peer: peer.to_owned(),
            token: token.to_vec(),
            name: name.to_owned(),
            size,
            batch,
            stop: stop.clone(),
            gone: Some(rx),
        });
        Self {
            number,
            stop,
            _gone: tx,
        }
    }

    /// Resolves when the same file was offered again: this receive is stale.
    pub(crate) async fn superseded(&self) {
        self.stop.notified().await;
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        lock(&RUNNING).retain(|e| e.number != self.number);
    }
}

/// The same file (PC, resume token, name and size) offered while it is still being received: its sender gave up on
/// that receive, which is told to end. The returned channel resolves once it has. The token is the sender's secret
/// for this one file, so this is the file that was already accepted.
pub(crate) fn supersede(
    peer: &str,
    token: &[u8],
    name: &str,
    size: u64,
) -> Option<oneshot::Receiver<()>> {
    if token.is_empty() {
        return None;
    }
    let mut running = lock(&RUNNING);
    let e = running.iter_mut().find(|e| {
        e.peer == peer && e.token == token && e.name == name && e.size == size && e.gone.is_some()
    })?;
    e.stop.notify_one();
    e.gone.take()
}

/// A file of batch `id` was offered or finished at `now`.
pub(crate) fn batch_seen(peer: &str, id: u64, now: Instant) {
    let mut batches = lock(&BATCHES);
    match batches.iter_mut().find(|b| b.peer == peer && b.id == id) {
        Some(b) => b.seen = now,
        None => {
            // A day of quiet: the transport has forgotten it too.
            batches.retain(|b| now.saturating_duration_since(b.seen) < Duration::from_secs(86_400));
            batches.push(Batch {
                peer: peer.to_owned(),
                id,
                seen: now,
                refused: false,
            });
        }
    }
}

/// The person cancelled what is being received: no further file of those batches is taken.
pub(crate) fn refuse_batches(now: Instant) {
    let running: Vec<(String, u64)> = lock(&RUNNING)
        .iter()
        .filter_map(|e| e.batch.map(|id| (e.peer.clone(), id)))
        .collect();
    for b in lock(&BATCHES).iter_mut() {
        if now.saturating_duration_since(b.seen) < BATCH_RECENT
            || running.iter().any(|(p, id)| *p == b.peer && *id == b.id)
        {
            b.refused = true;
        }
    }
}

pub(crate) fn batch_refused(peer: &str, id: u64) -> bool {
    lock(&BATCHES)
        .iter()
        .any(|b| b.peer == peer && b.id == id && b.refused)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Names no other test uses: the lists are one for the process.
    #[tokio::test]
    async fn a_file_offered_again_ends_the_old_receive() {
        let old = Running::start("pc-again", &[1; 16], "a.zip", 9, None);
        assert!(supersede("pc-other", &[1; 16], "a.zip", 9).is_none());
        assert!(supersede("pc-again", &[2; 16], "a.zip", 9).is_none());
        assert!(supersede("pc-again", &[1; 16], "b.zip", 9).is_none());
        assert!(supersede("pc-again", &[1; 16], "a.zip", 8).is_none());
        let gone = supersede("pc-again", &[1; 16], "a.zip", 9).expect("the same file");
        old.superseded().await;
        drop(old);
        assert!(gone.await.is_err(), "resolves once the old receive is gone");
        assert!(supersede("pc-again", &[1; 16], "a.zip", 9).is_none());
    }

    #[test]
    fn a_file_without_a_token_is_never_the_same_one() {
        let _old = Running::start("pc-no-token", &[], "a.zip", 9, None);
        assert!(supersede("pc-no-token", &[], "a.zip", 9).is_none());
    }

    #[test]
    fn cancel_refuses_the_rest_of_the_batch() {
        let t = Instant::now();
        let running = Running::start("pc-batch", &[3; 16], "a", 1, Some(7));
        batch_seen("pc-batch", 7, t - Duration::from_secs(600));
        batch_seen("pc-between", 8, t);
        assert!(!batch_refused("pc-batch", 7));
        refuse_batches(t + Duration::from_secs(30));
        assert!(
            batch_refused("pc-batch", 7),
            "a file of it is being received"
        );
        assert!(batch_refused("pc-between", 8), "between two of its files");
        batch_seen("pc-later", 10, t);
        assert!(!batch_refused("pc-later", 10), "began after the cancel");
        batch_seen("pc-stale", 11, t);
        refuse_batches(t + Duration::from_secs(120));
        assert!(!batch_refused("pc-stale", 11), "long over");
        drop(running);
    }
}
