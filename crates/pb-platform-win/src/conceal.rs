//! Concealment on the clock: when the player is about to run dry and nothing new has come, the Opus decoder makes up
//! a frame or two, so a short gap in the network is heard as a little smeared sound rather than a break. Each made-up
//! frame stands in for the next slot from the network; when that packet comes late it is skipped (never decoded: the
//! decoder then blends its concealment into the next packet, where decoding and discarding left a jump 3.5 times a
//! normal one in a test on a sweep), so concealment never adds delay. Once the player has run dry, today's rule
//! applies: it waits for a full queue, which resets the delay anyway, so nothing is owed any more.

/// Below this much queued sound (ms) a frame is made up. The tray looks every 5 ms, but Windows may wake it only
/// every 15.6 ms; the device takes about 10 ms per callback (15-38 ms at worst, measured 2026-11-15).
pub const LOW_MS: u64 = 30;
/// Frames made up in a row at most: libopus 1.3.1 conceals from the pitch for about 5 chunks, then turns to noise.
pub const MAX_RUN: u32 = 2;

/// What to do with a slot from the network (a packet, or the transport's marker for a lost one).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Slot {
    /// Decode it and play it.
    Play,
    /// A made-up frame already played in its place: skip it without decoding.
    Skip,
}

/// Counters since the last [`ClockConceal::take_window`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ConcealWindow {
    /// Frames made up.
    pub concealed: u64,
    /// Late slots skipped because a made-up frame stood in for them.
    pub repaid: u64,
    /// Made-up frames nothing was skipped for, because the player ran dry first.
    pub cleared: u64,
}

/// See the module notes. One per share; the caller passes the player's state each time.
#[derive(Debug, Default)]
pub struct ClockConceal {
    debt: u32,
    run: u32,
    window: ConcealWindow,
}

impl ClockConceal {
    fn clear(&mut self) {
        self.window.cleared += u64::from(self.debt);
        self.debt = 0;
        self.run = 0;
    }

    /// The clock ticked with nothing new: whether to make up one frame now.
    pub fn on_tick(&mut self, playing: bool, queued_ms: u64) -> bool {
        if !playing {
            self.clear();
            return false;
        }
        if queued_ms >= LOW_MS || self.run >= MAX_RUN {
            return false;
        }
        self.run += 1;
        self.debt += 1;
        self.window.concealed += 1;
        true
    }

    /// A slot came from the network, in order.
    pub fn on_slot(&mut self, playing: bool) -> Slot {
        if !playing {
            self.clear();
        }
        if self.debt > 0 {
            self.debt -= 1;
            self.window.repaid += 1;
            return Slot::Skip;
        }
        self.run = 0;
        Slot::Play
    }

    /// The counters since the last call, which restarts them.
    pub fn take_window(&mut self) -> ConcealWindow {
        std::mem::take(&mut self.window)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_low_queue_gets_at_most_two_made_up_frames_in_a_row() {
        let mut c = ClockConceal::default();
        assert!(!c.on_tick(true, LOW_MS), "enough queued");
        assert!(c.on_tick(true, LOW_MS - 1));
        assert!(c.on_tick(true, 5));
        assert!(!c.on_tick(true, 0), "a third would turn to noise");
        assert_eq!(c.take_window().concealed, 2);
    }

    #[test]
    fn nothing_is_made_up_before_the_sound_starts_or_after_it_ran_dry() {
        let mut c = ClockConceal::default();
        assert!(!c.on_tick(false, 0));
        assert_eq!(c.take_window(), ConcealWindow::default());
    }

    #[test]
    fn the_late_slots_a_made_up_frame_stood_for_are_skipped_then_play_resumes() {
        let mut c = ClockConceal::default();
        assert!(c.on_tick(true, 10));
        assert!(c.on_tick(true, 10));
        assert_eq!(c.on_slot(true), Slot::Skip);
        assert_eq!(c.on_slot(true), Slot::Skip);
        assert_eq!(c.on_slot(true), Slot::Play);
        assert_eq!(
            c.take_window(),
            ConcealWindow {
                concealed: 2,
                repaid: 2,
                cleared: 0
            }
        );
    }

    #[test]
    fn skipping_a_late_slot_does_not_allow_more_made_up_frames_but_playing_one_does() {
        let mut c = ClockConceal::default();
        c.on_tick(true, 10);
        c.on_tick(true, 10);
        assert_eq!(c.on_slot(true), Slot::Skip);
        assert!(!c.on_tick(true, 10), "still two in a row");
        assert_eq!(c.on_slot(true), Slot::Skip);
        assert_eq!(c.on_slot(true), Slot::Play);
        assert!(c.on_tick(true, 10), "a real frame played in between");
    }

    #[test]
    fn running_dry_forgives_the_debt_so_fresh_sound_is_not_skipped() {
        let mut c = ClockConceal::default();
        c.on_tick(true, 10);
        c.on_tick(true, 10);
        assert!(!c.on_tick(false, 0), "ran dry");
        assert_eq!(c.on_slot(false), Slot::Play);
        assert_eq!(
            c.take_window(),
            ConcealWindow {
                concealed: 2,
                repaid: 0,
                cleared: 2
            }
        );
        assert_eq!(
            c.take_window(),
            ConcealWindow::default(),
            "a window restarts"
        );
    }

    #[test]
    fn a_marker_for_a_lost_slot_repays_like_a_late_packet() {
        // The transport passes a lost packet on as an empty slot; it is a slot like any other.
        let mut c = ClockConceal::default();
        c.on_tick(true, 10);
        assert_eq!(c.on_slot(true), Slot::Skip);
        assert_eq!(c.on_slot(true), Slot::Play);
    }
}
