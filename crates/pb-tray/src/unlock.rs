//! The PC's unlock gate (M7.2): whether Windows Hello can guard the sensitive actions on this PC, and why not
//! when it cannot. Pure: the Hello state and the Windows facts come in as values, so the rules are tested
//! everywhere. The verification call itself lives in pb-platform-win (a worker thread only).
#![cfg_attr(not(windows), allow(dead_code))]

pub use pb_platform_win::hello::HelloState;
use pb_platform_win::hello::Verdict;

/// Windows 11's build (22000) is the first with the Hello consent verifier interop.
pub const MIN_BUILD: u32 = 22000;

/// Whether the gate can run on this PC, and the reason when it cannot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GateAvailability {
    Available,
    OldWindows,
    RemoteDesktop,
    NoHello(HelloState),
}

/// The gate runs when the build is Windows 11, the session is local and Hello is set up.
pub fn availability(build: u32, remote_session: bool, hello: HelloState) -> GateAvailability {
    if build < MIN_BUILD {
        GateAvailability::OldWindows
    } else if remote_session {
        GateAvailability::RemoteDesktop
    } else if hello != HelloState::Available {
        GateAvailability::NoHello(hello)
    } else {
        GateAvailability::Available
    }
}

/// Whether this PC has a lock Relay can ask for; without one, message text is never saved. `None`: a passing
/// state (Remote Desktop, a busy or silent Hello) answers nothing, and the last definite answer stands.
pub fn has_lock(a: GateAvailability) -> Option<bool> {
    match a {
        GateAvailability::Available => Some(true),
        GateAvailability::OldWindows
        | GateAvailability::NoHello(
            HelloState::NotConfigured | HelloState::DisabledByPolicy | HelloState::Unavailable,
        ) => Some(false),
        GateAvailability::RemoteDesktop | GateAvailability::NoHello(_) => None,
    }
}

/// The line the settings row shows under the switch (in English; strings move with the PC's strings table).
pub fn reason_text(a: &GateAvailability) -> &'static str {
    match a {
        GateAvailability::Available => "Ask for Windows Hello before sensitive actions",
        GateAvailability::OldWindows => "Needs Windows 11 (version 22000 or later)",
        GateAvailability::RemoteDesktop => "Not available over Remote Desktop",
        GateAvailability::NoHello(HelloState::NotConfigured) => {
            "Set up Windows Hello (PIN, face or fingerprint) first"
        }
        GateAvailability::NoHello(HelloState::DisabledByPolicy) => {
            "Windows Hello is turned off by your administrator"
        }
        GateAvailability::NoHello(HelloState::DeviceBusy) => {
            "Windows Hello is busy; try again in a moment"
        }
        GateAvailability::NoHello(HelloState::CallFailed) => {
            "Windows Hello did not answer; try again in a moment"
        }
        GateAvailability::NoHello(_) => "Windows Hello is not available on this PC",
    }
}

/// What the gate's row says: where the switch still works with Hello out, it says so.
pub fn row_text(a: &GateAvailability, on: bool) -> &'static str {
    match a {
        GateAvailability::RemoteDesktop if on => {
            "Not available over Remote Desktop; you can still turn this off"
        }
        GateAvailability::NoHello(HelloState::CallFailed) if on => {
            "Windows Hello did not answer; you can still turn this off"
        }
        GateAvailability::OldWindows if on => "Needs Windows 11; you can still turn this off",
        GateAvailability::NoHello(HelloState::NotConfigured) if on => {
            "Hello is not set up; you can still turn this off"
        }
        GateAvailability::NoHello(HelloState::DisabledByPolicy) if on => {
            "Hello is off by policy; you can still turn this off"
        }
        GateAvailability::NoHello(HelloState::Unavailable) if on => {
            "Hello is not available; you can still turn this off"
        }
        _ => reason_text(a),
    }
}

/// After a successful unlock nothing asks again for this long.
pub const GRACE: std::time::Duration = std::time::Duration::from_secs(60);

/// The actions the gate guards (the phone also guards allow-list changes, which the PC does not have).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Guarded {
    AllowFile,
    AllowAudio,
    AllowControl,
    AlwaysAllow,
    AutoAccept,
    ConfirmPairing,
    Unpair,
    GateOff,
    /// Showing a message's text: asked with the gate off too ([`crate::settings::Settings::gate_on`]).
    ShowText,
}

/// What to do for a guarded action.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GateStep {
    /// Go ahead: the gate is off, or the person unlocked a moment ago.
    Proceed,
    /// Ask for Windows Hello first.
    Prompt,
    /// The gate is on but cannot run (Hello was removed, Remote Desktop): the old consent still stands.
    ProceedNoGate,
    /// Hello is set up but did not answer: nothing is allowed this time.
    Deny,
}

/// The step for a guarded action while the gate is on and no grace holds.
pub fn step_for(a: GateAvailability, what: Guarded) -> GateStep {
    let busy = a == GateAvailability::NoHello(HelloState::DeviceBusy);
    // A failed call must not lock the person in: turning the gate off still goes through.
    let failed = a == GateAvailability::NoHello(HelloState::CallFailed) && what != Guarded::GateOff;
    // A message would go to the far screen, and Hello cannot ask for it there.
    let far = a == GateAvailability::RemoteDesktop && what == Guarded::ShowText;
    if busy || failed || far {
        GateStep::Deny
    } else {
        gate_step(true, a == GateAvailability::Available, false)
    }
}

pub fn gate_step(enabled: bool, available: bool, grace_ok: bool) -> GateStep {
    if !enabled {
        GateStep::Proceed
    } else if !available {
        GateStep::ProceedNoGate
    } else if grace_ok {
        GateStep::Proceed
    } else {
        GateStep::Prompt
    }
}

/// The 60 s after a successful unlock. A failed or cancelled unlock starts none; locking the session resets it; a
/// clock that moved backwards cannot prove it, so that asks too.
#[derive(Default)]
pub struct Grace {
    last: Option<std::time::Instant>,
}

impl Grace {
    pub const fn new() -> Self {
        Self { last: None }
    }

    pub fn needs_unlock(&self, now: std::time::Instant) -> bool {
        match self.last {
            None => true,
            Some(at) => now < at || now.duration_since(at) >= GRACE,
        }
    }

    pub fn passed(&mut self, now: std::time::Instant) {
        self.last = Some(now);
    }

    pub fn reset(&mut self) {
        self.last = None;
    }
}

static GRACE_STATE: std::sync::Mutex<Grace> = std::sync::Mutex::new(Grace::new());

fn grace() -> std::sync::MutexGuard<'static, Grace> {
    GRACE_STATE.lock().unwrap_or_else(|p| p.into_inner())
}

#[cfg(windows)]
static AVAILABILITY: std::sync::Mutex<Option<(std::time::Instant, GateAvailability)>> =
    std::sync::Mutex::new(None);

#[cfg(windows)]
/// How long a read of Windows Hello's state is reused (it is asked of Windows, so not on every repaint).
const AVAILABILITY_TTL: std::time::Duration = std::time::Duration::from_secs(10);

#[cfg(windows)]
/// The gate's availability for the settings row, without blocking the window: the last answer, refreshed on a
/// worker thread when it is older than ten seconds. Until the first answer arrives it reads "available".
pub fn cached_availability() -> GateAvailability {
    let now = std::time::Instant::now();
    let (known, fresh) = {
        let g = AVAILABILITY.lock().unwrap_or_else(|p| p.into_inner());
        match *g {
            Some((at, a)) => (a, now.duration_since(at) < AVAILABILITY_TTL),
            None => (GateAvailability::Available, false),
        }
    };
    if !fresh {
        // Mark it fresh first so a burst of repaints starts one refresh, not many.
        *AVAILABILITY.lock().unwrap_or_else(|p| p.into_inner()) = Some((now, known));
        std::thread::spawn(|| {
            let a = current_availability();
            *AVAILABILITY.lock().unwrap_or_else(|p| p.into_inner()) =
                Some((std::time::Instant::now(), a));
        });
    }
    known
}

/// What `guard` decides on its worker thread once the gate is on and no grace holds. `verify` shows the Hello prompt
/// and blocks, so the grace is locked only afterwards (the window thread reads it). Returns whether the action may go
/// ahead and, when it may not, the state that says why. Every go-ahead opens the grace, a proceed on a failed Hello
/// call too, because Settings apply a guarded action on its second pass and only while the grace holds; that gives
/// nothing the gate-off route does not already give (DECISIONS "A failed Windows Hello call").
fn decide(
    grace: &std::sync::Mutex<Grace>,
    a: GateAvailability,
    what: Guarded,
    verify: impl FnOnce() -> std::io::Result<Verdict>,
) -> (bool, Option<GateAvailability>) {
    let (ok, why) = match step_for(a, what) {
        GateStep::Prompt => match verify() {
            Ok(Verdict::Yes) => (true, None),
            Ok(Verdict::Canceled) => (false, None),
            // Windows answered and said no: not a broken Hello, so turning the gate off is refused too.
            Ok(Verdict::Refused(why)) => (false, Some(GateAvailability::NoHello(why))),
            // The prompt itself failed: the rule for a failed availability check, so a broken Hello cannot lock the
            // person in, and anything else is refused with its reason, never silently.
            Err(_) => {
                let failed = GateAvailability::NoHello(HelloState::CallFailed);
                let ok = step_for(failed, what) != GateStep::Deny;
                (ok, (!ok).then_some(failed))
            }
        },
        // Cannot run: the consent dialog still stands, so the person is not locked out of their own PC.
        GateStep::ProceedNoGate | GateStep::Proceed => (true, None),
        GateStep::Deny => (false, Some(a)),
    };
    if ok {
        grace
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .passed(std::time::Instant::now());
    }
    (ok, why)
}

/// Locking the session ends the grace: the next guarded action asks again.
pub fn reset_grace() {
    grace().reset();
}

/// Whether a guarded action would ask for Hello now (the gate is on and the last unlock is over). It does not know
/// whether Hello can run; `guard` finds that out (`step_for`): the old consent stands when it cannot run, a busy
/// Hello denies, and one Windows could not ask denies everything but turning the gate off.
#[cfg(windows)]
pub fn would_prompt(what: Guarded, enabled: bool) -> bool {
    let grace_ok = !grace().needs_unlock(std::time::Instant::now());
    !skips_wait(what, enabled, grace_ok, crate::fluent::remote_session())
}

/// Whether the action goes ahead at once. An unlock a moment ago shows no message over Remote Desktop.
fn skips_wait(what: Guarded, enabled: bool, grace_ok: bool, remote: bool) -> bool {
    gate_step(enabled, true, grace_ok) == GateStep::Proceed
        && !(remote && what == Guarded::ShowText)
}

/// The short line a refused action shows.
fn refusal(what: Guarded, why: GateAvailability) -> &'static str {
    if what == Guarded::ShowText && why == GateAvailability::RemoteDesktop {
        "Not over Remote Desktop"
    } else {
        reason_text(&why)
    }
}

#[cfg(windows)]
/// Whether the gate can run on this PC right now (asks Windows: call it off the window thread).
pub fn current_availability() -> GateAvailability {
    let a = availability(
        crate::fluent::os_build(),
        crate::fluent::remote_session(),
        pb_platform_win::hello::hello_state(),
    );
    if let Some(lock) = has_lock(a) {
        crate::timeline::with(|t| t.set_lock(lock));
    }
    a
}

#[cfg(windows)]
/// Runs the gate for a guarded action on a worker thread (Windows Hello blocks), then calls `then(true)` when the
/// action may go ahead and `then(false)` when it may not. A gate that is off, a grace that holds, or a PC where
/// Hello cannot run (the old consent stands) all go ahead; every go-ahead after the check starts the grace, so an
/// action re-queued after it does not ask again (`decide`). A busy Hello denies and says so; one Windows could not
/// ask does too, except for turning the gate off.
pub fn guard(
    what: Guarded,
    enabled: bool,
    hwnd: isize,
    message: String,
    then: impl FnOnce(bool) + Send + 'static,
) {
    // Whether Hello can run is not known yet: assume it can, and let the grace and the setting decide first.
    let grace_ok = !grace().needs_unlock(std::time::Instant::now());
    let remote = crate::fluent::remote_session();
    if skips_wait(what, enabled, grace_ok, remote) {
        then(true);
        return;
    }
    std::thread::spawn(move || {
        let mut a = current_availability();
        // Windows 10 over Remote Desktop reads `OldWindows`.
        if what == Guarded::ShowText && remote {
            a = GateAvailability::RemoteDesktop;
        }
        let (ok, why) = decide(&GRACE_STATE, a, what, || {
            pb_platform_win::hello::verify(hwnd, &message)
        });
        if let Some(why) = why {
            crate::ui::pill(refusal(what, why), 8);
        }
        then(ok);
    });
}

/// The guard a dialog's answer needs: "Always allow" stores a standing grant, so it asks like the Settings switch for
/// it does (while the gate is on), whatever that area's own switch says; "Allow once" follows its area.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn answer_guard(area: Guarded, always: bool) -> Guarded {
    if always {
        Guarded::AlwaysAllow
    } else {
        area
    }
}

#[cfg(windows)]
/// The gate for a question's "yes" in `area`, for [`crate::dialog_window::ask_guarded`]: Hello opens over the question.
pub fn gate(
    area: Guarded,
    settings: crate::core::SharedSettings,
    message: &'static str,
) -> crate::dialog_window::Gate {
    Box::new(move |hwnd, a, then| {
        let what = answer_guard(area, a == crate::dialog_window::Answer::Always);
        let enabled = settings.lock().map(|s| s.gate_on(what)).unwrap_or(false);
        guard(what, enabled, hwnd, message.to_owned(), then);
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn over_remote_desktop_a_message_is_not_shown_and_the_rest_stays_as_it_was() {
        let remote = GateAvailability::RemoteDesktop;
        let grace = std::sync::Mutex::new(Grace::new());
        let shown = decide(&grace, remote, Guarded::ShowText, || panic!("no prompt"));
        assert_eq!(shown, (false, Some(remote)));
        assert_eq!(
            refusal(Guarded::ShowText, remote),
            "Not over Remote Desktop"
        );
        for other in [Guarded::AllowFile, Guarded::GateOff, Guarded::Unpair] {
            assert_eq!(step_for(remote, other), GateStep::ProceedNoGate);
        }
        // An unlock a moment ago does not carry into a remote session.
        assert!(!skips_wait(Guarded::ShowText, true, true, true));
        assert!(skips_wait(Guarded::ShowText, true, true, false));
        assert!(skips_wait(Guarded::AllowFile, true, true, true));
    }

    /// The row read "try again in a moment" beside a switch that worked.
    #[test]
    fn a_switch_that_still_works_says_it_can_be_turned_off() {
        for a in [
            GateAvailability::RemoteDesktop,
            GateAvailability::OldWindows,
            GateAvailability::NoHello(HelloState::CallFailed),
            GateAvailability::NoHello(HelloState::NotConfigured),
            GateAvailability::NoHello(HelloState::DisabledByPolicy),
            GateAvailability::NoHello(HelloState::Unavailable),
        ] {
            assert!(
                row_text(&a, true).ends_with("you can still turn this off"),
                "{a:?}"
            );
            assert_eq!(row_text(&a, false), reason_text(&a));
        }
        let busy = GateAvailability::NoHello(HelloState::DeviceBusy);
        assert_eq!(
            row_text(&busy, true),
            reason_text(&busy),
            "a busy Hello refuses turning it off too"
        );
    }
    use std::time::{Duration, Instant};

    // Part 10: "Always allow" in a consent dialog stores a standing grant, like the Settings switch, so it asks while the
    // gate is on even when that area's own switch is off (the area switches are for "Allow once").
    #[test]
    fn always_allow_in_a_dialog_is_guarded_like_the_settings_switch() {
        assert_eq!(
            answer_guard(Guarded::AllowControl, true),
            Guarded::AlwaysAllow
        );
        assert_eq!(
            answer_guard(Guarded::AllowAudio, true),
            Guarded::AlwaysAllow
        );
        assert_eq!(
            answer_guard(Guarded::AllowControl, false),
            Guarded::AllowControl
        );
        assert_eq!(answer_guard(Guarded::AllowFile, false), Guarded::AllowFile);
    }

    #[test]
    fn an_area_switch_off_still_leaves_always_allow_asking() {
        let s = crate::settings::Settings {
            unlock_gate: true,
            gate_control: false,
            ..Default::default()
        };
        assert!(!s.gate_on(answer_guard(Guarded::AllowControl, false)));
        assert!(s.gate_on(answer_guard(Guarded::AllowControl, true)));
    }

    #[test]
    fn asks_the_first_time_and_not_within_60_s() {
        let t0 = Instant::now();
        let mut g = Grace::default();
        assert!(g.needs_unlock(t0), "nothing unlocked yet");
        g.passed(t0);
        assert!(!g.needs_unlock(t0 + Duration::from_secs(59)));
        assert!(g.needs_unlock(t0 + GRACE), "asks again at 60 s");
    }

    #[test]
    fn a_failed_unlock_starts_no_grace_and_locking_resets_it() {
        let t0 = Instant::now();
        let mut g = Grace::default();
        // A failed or cancelled attempt never calls passed(): the next action asks again at once.
        assert!(g.needs_unlock(t0 + Duration::from_secs(1)));
        g.passed(t0);
        g.reset();
        assert!(
            g.needs_unlock(t0 + Duration::from_secs(1)),
            "locking the session resets the grace"
        );
    }

    #[test]
    fn gate_off_means_proceed_and_unavailable_means_proceed_with_reason() {
        assert_eq!(gate_step(false, true, false), GateStep::Proceed);
        assert_eq!(gate_step(true, false, false), GateStep::ProceedNoGate);
        assert_eq!(gate_step(true, true, false), GateStep::Prompt);
        assert_eq!(gate_step(true, true, true), GateStep::Proceed);
    }

    #[test]
    fn windows_10_is_unavailable_with_a_reason() {
        let a = availability(19045, false, HelloState::Available);
        assert_eq!(a, GateAvailability::OldWindows);
        assert!(reason_text(&a).contains("Windows 11"));
    }

    #[test]
    fn remote_desktop_is_unavailable_with_a_reason() {
        let a = availability(26100, true, HelloState::Available);
        assert_eq!(a, GateAvailability::RemoteDesktop);
        assert!(reason_text(&a).contains("Remote Desktop"));
    }

    #[test]
    fn hello_not_set_up_is_unavailable_with_a_reason() {
        let a = availability(26100, false, HelloState::NotConfigured);
        assert_eq!(a, GateAvailability::NoHello(HelloState::NotConfigured));
        assert!(reason_text(&a).contains("Set up Windows Hello"));
    }

    #[test]
    fn windows_11_with_hello_is_available() {
        assert_eq!(
            availability(22000, false, HelloState::Available),
            GateAvailability::Available
        );
        assert_eq!(
            availability(22000, false, HelloState::Available),
            GateAvailability::Available
        );
    }

    #[test]
    fn the_eye_asks_with_the_gate_off_and_a_pc_with_no_lock_reveals_directly() {
        let off = crate::settings::Settings {
            unlock_gate: false,
            ..Default::default()
        };
        assert!(off.gate_on(Guarded::ShowText));
        assert!(!off.gate_on(Guarded::Unpair));
        assert_eq!(
            step_for(GateAvailability::Available, Guarded::ShowText),
            GateStep::Prompt
        );
        let none = GateAvailability::NoHello(HelloState::NotConfigured);
        assert_eq!(step_for(none, Guarded::ShowText), GateStep::ProceedNoGate);
        assert_eq!(has_lock(none), Some(false));
        assert_eq!(has_lock(GateAvailability::OldWindows), Some(false));
        assert_eq!(has_lock(GateAvailability::Available), Some(true));
        // A passing state answers nothing: the last definite answer stands.
        for passing in [
            GateAvailability::RemoteDesktop,
            GateAvailability::NoHello(HelloState::DeviceBusy),
            GateAvailability::NoHello(HelloState::CallFailed),
        ] {
            assert_eq!(has_lock(passing), None, "{passing:?}");
        }
    }

    /// A busy Hello is not "this PC has no Hello": letting the action through would skip the gate. A PC without Hello
    /// still goes ahead, or its owner could never turn the gate off.
    #[test]
    fn a_busy_hello_denies_and_a_missing_one_does_not() {
        assert_eq!(
            step_for(
                GateAvailability::NoHello(HelloState::DeviceBusy),
                Guarded::Unpair
            ),
            GateStep::Deny
        );
        assert_eq!(
            step_for(GateAvailability::Available, Guarded::Unpair),
            GateStep::Prompt
        );
        for a in [
            GateAvailability::OldWindows,
            GateAvailability::RemoteDesktop,
            GateAvailability::NoHello(HelloState::NotConfigured),
            GateAvailability::NoHello(HelloState::DisabledByPolicy),
            GateAvailability::NoHello(HelloState::Unavailable),
        ] {
            assert_eq!(
                step_for(a, Guarded::Unpair),
                GateStep::ProceedNoGate,
                "{a:?}"
            );
        }
    }

    /// Windows not answering at all (the call failed) denies the guarded actions like a busy Hello, but the person can
    /// still turn the gate off, or a broken Hello would lock them in.
    #[test]
    fn a_failed_hello_call_denies_everything_but_turning_the_gate_off() {
        let failed = GateAvailability::NoHello(HelloState::CallFailed);
        assert_eq!(step_for(failed, Guarded::Unpair), GateStep::Deny);
        assert_eq!(step_for(failed, Guarded::AllowFile), GateStep::Deny);
        assert_eq!(step_for(failed, Guarded::GateOff), GateStep::ProceedNoGate);
        // A busy Hello still denies turning it off: it will answer in a moment.
        let busy = GateAvailability::NoHello(HelloState::DeviceBusy);
        assert_eq!(step_for(busy, Guarded::GateOff), GateStep::Deny);
        assert!(reason_text(&failed).contains("did not answer"));
    }

    const EVERY_GUARDED: [Guarded; 9] = [
        Guarded::AllowFile,
        Guarded::AllowAudio,
        Guarded::AllowControl,
        Guarded::AlwaysAllow,
        Guarded::AutoAccept,
        Guarded::ConfirmPairing,
        Guarded::Unpair,
        Guarded::GateOff,
        Guarded::ShowText,
    ];

    fn every_availability() -> Vec<GateAvailability> {
        let mut all = vec![
            GateAvailability::Available,
            GateAvailability::OldWindows,
            GateAvailability::RemoteDesktop,
        ];
        all.extend(
            [
                HelloState::Available,
                HelloState::NotConfigured,
                HelloState::DisabledByPolicy,
                HelloState::DeviceBusy,
                HelloState::CallFailed,
                HelloState::Unavailable,
            ]
            .map(GateAvailability::NoHello),
        );
        all
    }

    fn no_answer() -> std::io::Result<Verdict> {
        Err(std::io::Error::other("Hello did not answer"))
    }

    /// Settings re-queue a guarded action after `guard` says yes and apply it only if no prompt would follow
    /// (`ui.rs` `apply_settings_action`). A go-ahead that leaves the grace closed sends that action round forever.
    #[test]
    fn every_go_ahead_opens_the_grace_and_no_refusal_does() {
        for a in every_availability() {
            for what in EVERY_GUARDED {
                for answer in 0..3 {
                    let g = std::sync::Mutex::new(Grace::new());
                    let (ok, _) = decide(&g, a, what, || match answer {
                        0 => Ok(Verdict::Yes),
                        1 => Ok(Verdict::Canceled),
                        _ => no_answer(),
                    });
                    let open = !g.lock().unwrap().needs_unlock(std::time::Instant::now());
                    assert_eq!(ok, open, "{a:?} {what:?} answer {answer}");
                }
            }
        }
    }

    /// Windows answered and said no (too many tries, busy, unplugged): that is not a broken Hello, so nothing goes
    /// through, turning the gate off included, and the person is told.
    #[test]
    fn a_refused_prompt_lets_nothing_through_and_says_why() {
        for what in EVERY_GUARDED {
            let g = std::sync::Mutex::new(Grace::new());
            assert_eq!(
                decide(&g, GateAvailability::Available, what, || Ok(
                    Verdict::Refused(HelloState::DeviceBusy)
                )),
                (
                    false,
                    Some(GateAvailability::NoHello(HelloState::DeviceBusy))
                ),
                "{what:?}"
            );
        }
    }

    /// A Hello prompt that fails (not cancelled: the call errs) is a failed call: turning the gate off still goes
    /// through, anything else is refused with the reason, never silently.
    #[test]
    fn a_failed_prompt_lets_only_the_gate_off_through_and_says_why() {
        let fresh = || std::sync::Mutex::new(Grace::new());
        let a = GateAvailability::Available;
        assert_eq!(
            decide(&fresh(), a, Guarded::GateOff, no_answer),
            (true, None)
        );
        let failed = GateAvailability::NoHello(HelloState::CallFailed);
        for what in EVERY_GUARDED.into_iter().filter(|w| *w != Guarded::GateOff) {
            assert_eq!(
                decide(&fresh(), a, what, no_answer),
                (false, Some(failed)),
                "{what:?}"
            );
        }
        // A cancelled prompt is a plain no: nothing to explain.
        assert_eq!(
            decide(&fresh(), a, Guarded::Unpair, || Ok(Verdict::Canceled)),
            (false, None)
        );
        assert_eq!(
            decide(&fresh(), a, Guarded::Unpair, || Ok(Verdict::Yes)),
            (true, None)
        );
    }
}
