//! "You came back to this PC": the moment to fetch the phone's clipboard by itself. A person can't type on
//! both devices at once, so when input resumes after a while away, the phone is not in use and Relay can ask
//! it for what was copied there. Pure and tested; the Windows side only reports how long the PC has been idle.

use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Away at least this long before coming back counts as "went to the phone": copying on the phone and walking back takes a few seconds, and a longer wait made the usual quick copy-and-paste miss.
pub const AWAY: Duration = Duration::from_secs(4);

/// Two automatic requests are never closer than this. Equal to [`AWAY`]: a second return to the PC always means
/// a new away, and with no checks while the PC sits idle a longer gap would miss "back, copy on the phone, back".
pub const MIN_GAP: Duration = Duration::from_secs(4);

/// How long after the phone's screen went off (its link closed as idle) a return to the PC still asks it.
pub const LOCKED_GRACE_MS: u64 = 60_000;

/// Whether an automatic request may go to the phone: someone may have copied there only while its screen is on
/// (its link reads Connected) or went off a moment ago. Anything else would wake a phone nobody is using
/// (measured 2026-12-04: about two requests a minute with nobody at either device).
/// `last_contact_ago_ms` is how long ago the phone was last heard.
pub fn phone_in_use(
    link: Option<pb_transport::presence::Link>,
    last_contact_ago_ms: Option<u64>,
) -> bool {
    use pb_transport::presence::Link;
    match link {
        Some(Link::Connected) => true,
        Some(Link::Ready) => last_contact_ago_ms.is_some_and(|ago| ago <= LOCKED_GRACE_MS),
        _ => false,
    }
}

/// Whether the idle-time timer needs to run: a return to the PC can only pull a clipboard while sharing is on and Relay
/// is not paused (the core refuses every request when paused). Otherwise the 250 ms timer would wake the PC for nothing.
pub fn away_timer_wanted(sharing: bool, paused: bool) -> bool {
    sharing && !paused
}

/// How long ago a phone may last have been heard for a return to the PC to be worth watching for.
pub const SEEN_WITHIN_MS: u64 = 24 * 60 * 60 * 1000;

/// Whether there is a phone the timer could ask: the chosen one may share the clipboard and was seen lately.
pub fn phone_to_ask(may_share: bool, seen_ago_ms: Option<u64>) -> bool {
    may_share && seen_ago_ms.is_some_and(|ago| ago <= SEEN_WITHIN_MS)
}

/// A PC copy made after the request went out is newer than the clip that was asked for: the arriving clip must not
/// overwrite it.
pub fn superseded(request_started: Option<Instant>, last_local_change: Option<Instant>) -> bool {
    match (request_started, last_local_change) {
        (Some(started), Some(changed)) => changed > started,
        _ => false,
    }
}

/// Watches the idle time, sampled four times a second.
#[derive(Default)]
pub struct Away {
    was_away: bool,
    last_ask: Option<Instant>,
}

impl Away {
    pub const fn new() -> Self {
        Self {
            was_away: false,
            last_ask: None,
        }
    }

    /// One sample: `idle` is how long since the last key or mouse input. True when the phone should be asked now.
    pub fn tick(&mut self, idle: Duration, now: Instant) -> bool {
        if idle >= AWAY {
            self.was_away = true;
            return false;
        }
        if !self.was_away {
            return false;
        }
        self.was_away = false;
        if self
            .last_ask
            .is_some_and(|at| now.saturating_duration_since(at) < MIN_GAP)
        {
            return false;
        }
        self.last_ask = Some(now);
        true
    }
}

/// One sample of the idle time: true when the phone should be asked now. Only a return to the PC asks.
pub fn ask_now(away: &mut Away, idle: Duration, now: Instant) -> bool {
    away.tick(idle, now)
}

/// Like [`ask_now`], but while the PC is locked input is someone typing the password: the PC still counts as away,
/// so the ask waits for the first input after the unlock instead of being spent at the lock screen.
pub fn ask_now_unless_locked(away: &mut Away, idle: Duration, now: Instant, locked: bool) -> bool {
    if locked {
        ask_now(away, AWAY.max(idle), now);
        return false;
    }
    ask_now(away, idle, now)
}

static AWAY_STATE: Mutex<Away> = Mutex::new(Away::new());
static LOCAL_CHANGE: Mutex<Option<Instant>> = Mutex::new(None);

/// Something other than Relay changed this PC's clipboard just now.
pub fn note_local_copy() {
    *LOCAL_CHANGE.lock().unwrap_or_else(|p| p.into_inner()) = Some(Instant::now());
}

/// One sample of the idle time. `Some(age)` when the phone should be asked now (the person just came back to
/// this PC, and it is unlocked): `age` is what goes in the request as `pc_changed_ago_ms`.
pub fn poll(idle: Duration, locked: bool) -> Option<u64> {
    let now = Instant::now();
    let ask = ask_now_unless_locked(
        &mut AWAY_STATE.lock().unwrap_or_else(|p| p.into_inner()),
        idle,
        now,
        locked,
    );
    ask.then(|| changed_ago_ms(*LOCAL_CHANGE.lock().unwrap_or_else(|p| p.into_inner()), now))
}

/// When the PC's own clipboard last changed (None: not since Relay started).
pub fn last_local_change() -> Option<Instant> {
    *LOCAL_CHANGE.lock().unwrap_or_else(|p| p.into_inner())
}

/// What the PC tells the phone about its own clipboard: how long ago it last changed, in ms. 0 means the PC
/// has not seen it change since Relay started, so the phone has nothing to compare with.
pub fn changed_ago_ms(last_change: Option<Instant>, now: Instant) -> u64 {
    last_change.map_or(0, |at| {
        u64::try_from(now.saturating_duration_since(at).as_millis())
            .unwrap_or(u64::MAX)
            .max(1)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    mod phone_in_use {
        use super::super::phone_in_use;
        use pb_transport::presence::Link;

        /// The phone holds its link while its screen is on: someone may have just copied there.
        #[test]
        fn a_phone_with_its_screen_on_is_asked() {
            assert!(phone_in_use(Some(Link::Connected), None));
        }

        /// Copy, lock the phone, sit down at the PC: still asked for a minute after the screen went off.
        #[test]
        fn a_phone_that_just_locked_is_still_asked() {
            assert!(phone_in_use(Some(Link::Ready), Some(20_000)));
        }

        /// Measured 2026-12-04: about two automatic pulls a minute with nobody there, each a connection that woke
        /// the phone. A phone whose screen has been off for over a minute cannot have just copied anything.
        #[test]
        fn a_phone_whose_screen_went_off_a_while_ago_is_not_asked() {
            assert!(!phone_in_use(Some(Link::Ready), Some(61_000)));
        }

        #[test]
        fn a_phone_that_cannot_be_reached_is_not_asked() {
            assert!(!phone_in_use(Some(Link::CantReach), Some(1_000)));
            assert!(!phone_in_use(Some(Link::Away), Some(1_000)));
            assert!(!phone_in_use(None, None));
        }
    }

    fn secs(n: u64) -> Duration {
        Duration::from_secs(n)
    }

    #[test]
    fn nothing_is_asked_while_the_user_stays_at_the_pc() {
        let t0 = Instant::now();
        let mut a = Away::default();
        for i in 0..20 {
            assert!(!a.tick(secs(1), t0 + secs(i)));
        }
    }

    #[test]
    fn coming_back_after_a_long_away_asks_once() {
        let t0 = Instant::now();
        let mut a = Away::default();
        assert!(!a.tick(AWAY + secs(5), t0));
        assert!(a.tick(secs(0), t0 + secs(1)), "first input after the away");
        assert!(
            !a.tick(secs(1), t0 + secs(2)),
            "still typing: no second ask"
        );
    }

    #[test]
    fn a_short_pause_is_not_an_away() {
        let t0 = Instant::now();
        let mut a = Away::default();
        assert!(!a.tick(AWAY - secs(1), t0));
        assert!(!a.tick(secs(0), t0 + secs(1)));
    }

    #[test]
    fn a_second_away_is_asked_again() {
        let t0 = Instant::now();
        let mut a = Away::default();
        a.tick(AWAY, t0);
        assert!(a.tick(secs(0), t0 + secs(31)));
        a.tick(AWAY, t0 + secs(62));
        assert!(a.tick(secs(0), t0 + secs(63)));
    }

    #[test]
    fn two_asks_are_never_closer_than_the_gap() {
        let t0 = Instant::now();
        let mut a = Away {
            was_away: true,
            last_ask: Some(t0),
        };
        assert!(!a.tick(secs(0), t0 + MIN_GAP - Duration::from_millis(1)));
        a.was_away = true;
        assert!(a.tick(secs(0), t0 + MIN_GAP));
    }

    #[test]
    fn the_pcs_own_copy_age_is_never_zero_unless_unknown() {
        let t0 = Instant::now();
        assert_eq!(changed_ago_ms(None, t0), 0);
        assert_eq!(
            changed_ago_ms(Some(t0), t0),
            1,
            "a copy this instant is 1 ms old, not unknown"
        );
        assert_eq!(changed_ago_ms(Some(t0), t0 + secs(4)), 4000);
    }

    #[test]
    fn a_pc_copy_made_after_the_request_went_out_beats_the_arriving_clip() {
        let t0 = Instant::now();
        assert!(superseded(Some(t0), Some(t0 + secs(1))));
        assert!(
            !superseded(Some(t0), Some(t0)),
            "same instant: the request wins"
        );
        assert!(
            !superseded(Some(t0 + secs(1)), Some(t0)),
            "an older PC copy is the phone's to beat"
        );
        assert!(!superseded(Some(t0), None));
        assert!(
            !superseded(None, Some(t0)),
            "no request, nothing to supersede"
        );
    }

    /// While the PC sits idle its owner is most likely on the phone: a request then makes the phone take focus for
    /// a moment, which can interrupt text selection (measured 2026-11-15). The PC asks only when someone is back.
    #[test]
    fn nothing_is_asked_while_the_pc_stays_idle() {
        let t0 = Instant::now();
        let mut a = Away::default();
        for step in 0..480u64 {
            let idle = Duration::from_millis(step * 250);
            assert!(
                !ask_now(&mut a, idle, t0 + idle),
                "asked while idle for {idle:?}"
            );
        }
    }

    /// Coming back to a locked PC: typing the password is input, but nobody can paste yet. The ask must wait for the
    /// first input after the unlock, or the copy made on the phone never arrives (no checks while idle any more).
    #[test]
    fn a_return_to_a_locked_pc_asks_after_the_unlock() {
        let t0 = Instant::now();
        let mut a = Away::default();
        assert!(!ask_now_unless_locked(&mut a, AWAY, t0, false));
        let typing = t0 + secs(5);
        assert!(
            !ask_now_unless_locked(&mut a, secs(0), typing, true),
            "locked: no ask"
        );
        assert!(
            ask_now_unless_locked(&mut a, secs(0), typing + secs(2), false),
            "the first input after the unlock asks"
        );
    }

    /// Back, a quick copy on the phone, back again: with no checks while idle, the second return must ask too.
    #[test]
    fn two_returns_four_seconds_apart_both_ask() {
        let t0 = Instant::now();
        let mut a = Away::default();
        assert!(!ask_now(&mut a, AWAY, t0));
        assert!(ask_now(&mut a, secs(0), t0 + Duration::from_millis(250)));
        assert!(!ask_now(&mut a, AWAY, t0 + AWAY));
        assert!(
            ask_now(&mut a, secs(0), t0 + AWAY + Duration::from_millis(250)),
            "the second return was swallowed by the gap"
        );
    }

    /// Part 5 D1: the 250 ms idle-time timer ran from start-up whatever the settings (about 345,600 wakeups a day, even
    /// paused, unpaired or with sharing off). It runs only when a return to the PC can do something.
    #[test]
    fn the_away_timer_runs_only_while_clipboard_sharing_can_pull() {
        assert!(away_timer_wanted(true, false));
        assert!(
            !away_timer_wanted(false, false),
            "sharing off: nothing to pull"
        );
        assert!(
            !away_timer_wanted(true, true),
            "paused: the core refuses every request"
        );
        assert!(!away_timer_wanted(false, true));
    }

    #[test]
    fn the_timer_rests_without_a_phone_to_ask() {
        assert!(phone_to_ask(true, Some(0)));
        assert!(phone_to_ask(true, Some(SEEN_WITHIN_MS)));
        assert!(!phone_to_ask(true, Some(SEEN_WITHIN_MS + 1)));
        assert!(!phone_to_ask(true, None), "never seen");
        assert!(!phone_to_ask(false, Some(0)), "may not share");
    }
}
