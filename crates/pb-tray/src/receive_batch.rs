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
