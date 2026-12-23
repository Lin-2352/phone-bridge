//! A slow reading the thread that draws asks for often: it gets the last answer at once, and an old
//! one is read again on another thread.

use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

struct Slot<T> {
    value: Option<(Instant, T)>,
    reading: bool,
    /// Raised by `forget`: a reading that started before it is thrown away.
    round: u64,
}

pub struct Stale<T>(Mutex<Slot<T>>);

impl<T: Clone + Send + 'static> Stale<T> {
    pub const fn new() -> Self {
        Stale(Mutex::new(Slot {
            value: None,
            reading: false,
            round: 0,
        }))
    }

    fn slot(&self) -> MutexGuard<'_, Slot<T>> {
        self.0.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// The first time (and after `forget`) this reads here: a made-up answer would be shown as real.
    pub fn get(&'static self, max_age: Duration, read: fn() -> T) -> T {
        let mut slot = self.slot();
        let Some((at, value)) = slot.value.clone() else {
            let value = read();
            slot.value = Some((Instant::now(), value.clone()));
            return value;
        };
        if at.elapsed() >= max_age && !slot.reading {
            slot.reading = true;
            let round = slot.round;
            std::thread::spawn(move || {
                let new = read();
                let mut slot = self.slot();
                slot.reading = false;
                if slot.round == round {
                    slot.value = Some((Instant::now(), new));
                }
            });
        }
        value
    }

    /// Something changed what `read` would say.
    pub fn forget(&self) {
        let mut slot = self.slot();
        slot.value = None;
        slot.round += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::Stale;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::time::{Duration, Instant};

    #[test]
    fn an_old_reading_is_handed_out_while_the_new_one_is_made_elsewhere() {
        static CACHE: Stale<u32> = Stale::new();
        static READS: AtomicU32 = AtomicU32::new(0);
        fn slow() -> u32 {
            std::thread::sleep(Duration::from_millis(200));
            READS.fetch_add(1, Ordering::SeqCst) + 1
        }
        let long = Duration::from_secs(60);
        assert_eq!(CACHE.get(long, slow), 1);
        assert_eq!(CACHE.get(long, slow), 1, "young: not read again");

        let start = Instant::now();
        assert_eq!(CACHE.get(Duration::ZERO, slow), 1);
        assert!(start.elapsed() < Duration::from_millis(100), "it waited");
        let end = Instant::now() + Duration::from_secs(3);
        while CACHE.get(long, slow) != 2 {
            assert!(Instant::now() < end, "the new reading never arrived");
            std::thread::sleep(Duration::from_millis(5));
        }

        // Forgotten while a reading is on its way: that one must not come back.
        CACHE.get(Duration::ZERO, slow);
        std::thread::sleep(Duration::from_millis(50));
        CACHE.forget();
        let after = CACHE.get(long, slow);
        std::thread::sleep(Duration::from_millis(400));
        assert_eq!(CACHE.get(long, slow), after);
    }
}
