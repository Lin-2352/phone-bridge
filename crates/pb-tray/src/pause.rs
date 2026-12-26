//! "Pause Relay": while paused nothing is accepted or sent. The state lives
//! in `Settings::paused` (one source of truth, saved with the other
//! settings); this module holds the pure rules around it and the registry
//! of open sessions that a pause closes.

use std::sync::Mutex;

use pb_transport::SessionCloser;

use crate::core::Cmd;

/// What a change of the pause state is called in the logs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Transition {
    Paused,
    Resumed,
}

/// The event for going from `was` to `now`; none when nothing changed, so
/// pausing twice is logged once.
pub fn transition(was: bool, now: bool) -> Option<Transition> {
    match (was, now) {
        (false, true) => Some(Transition::Paused),
        (true, false) => Some(Transition::Resumed),
        _ => None,
    }
}

/// How long "Pause for an hour" pauses, in seconds.
pub const TIMED_PAUSE_S: u64 = 3600;

/// When a timed pause started at `now` ends (Unix seconds).
pub fn pause_until(now: u64) -> u64 {
    now.saturating_add(TIMED_PAUSE_S)
}

/// The end a saved timed pause really has at `now`. One further away than a whole timed pause cannot be right
/// (the clock was set back since): it ends an hour from now instead. 0 (no end) stays 0.
pub fn sane_until(until: u64, now: u64) -> u64 {
    until.min(pause_until(now))
}

/// What a saved pause still has to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pending {
    /// Not paused, or paused with no end: nothing to wait for.
    Nothing,
    /// Ends in this many seconds.
    After(u64),
    /// Its end has passed: resume now.
    Over,
}

/// What a pause saved as (`paused`, `until`; 0 = no end) still has to do at `now`.
pub fn pending(paused: bool, until: u64, now: u64) -> Pending {
    if !paused || until == 0 {
        Pending::Nothing
    } else if now >= until {
        Pending::Over
    } else {
        Pending::After(until - now)
    }
}

/// Whether the command talks to a phone (or opens a way for one). While
/// paused these are refused. Exhaustive on purpose: a new command must be
/// decided here.
pub fn needs_network(c: &Cmd) -> bool {
    match c {
        Cmd::Pair
        | Cmd::CheckPeers
        | Cmd::NetworkChanged
        | Cmd::Ring(_, true)
        | Cmd::SendClipboard(..)
        | Cmd::SendFiles(..)
        | Cmd::QueueResume
        | Cmd::QueueRelease { .. }
        | Cmd::ClipboardChanged { .. }
        | Cmd::ClipboardImageChanged { .. }
        | Cmd::PullClipboard { .. }
        | Cmd::ControlPhone
        | Cmd::ShowScreen(_)
        | Cmd::StartCamera(_)
        | Cmd::StartAudio(..)
        | Cmd::SendText { .. }
        | Cmd::NotifyAction { .. } => true,
        // Pausing and resuming tell the transport: never refused for being paused.
        Cmd::Away(_)
        | Cmd::CancelPair
        | Cmd::Ring(_, false)
        | Cmd::QueuePause
        | Cmd::QueueRemove { .. }
        | Cmd::QueueHold { .. }
        | Cmd::QueueHoldPath { .. }
        | Cmd::QueueCancelAll
        | Cmd::StopCamera
        | Cmd::CancelScreen
        | Cmd::StopAudio(_)
        | Cmd::SwitchCameraLens
        | Cmd::RepairCamera
        | Cmd::RemoveCamera
        | Cmd::Decide { .. }
        | Cmd::Unpair(_)
        | Cmd::Rename { .. }
        | Cmd::FollowRemoval(_)
        | Cmd::IncludeClipboard { .. }
        | Cmd::TellPhones => false,
    }
}

/// Commands a pause keeps for later, so that they are not lost and not answered with "Relay is paused".
#[derive(Default)]
pub struct Held(std::collections::VecDeque<Cmd>);

impl Held {
    /// A command that came while paused: kept, or refused with the words to say (`None`: quietly).
    pub fn refuse(&mut self, c: Cmd) -> Option<&'static str> {
        use pb_protocol::control::NotifyActionKind::Dismiss;
        if matches!(&c, Cmd::NotifyAction { kind, .. } if *kind == Dismiss) {
            self.0.push_back(c);
            return None;
        }
        (!is_quiet(&c)).then_some("Relay is paused")
    }

    /// What was kept, for a Relay that is back.
    pub fn take(&mut self) -> std::collections::VecDeque<Cmd> {
        std::mem::take(&mut self.0)
    }
}

/// What a pairing comparison is answered with: a "yes" given while Relay is paused is a "no".
pub fn pairing_answer(accept: bool, paused: bool) -> bool {
    accept && !paused
}

/// What the pill says when Relay going away closes an unanswered comparison.
pub fn pairing_withdrawn_text(away: &[u8]) -> &'static str {
    if away == b"asleep" {
        "Pairing cancelled: this PC went to sleep"
    } else {
        "Pairing cancelled: Relay was paused"
    }
}

/// Commands the user does not expect an answer to (background work such as
/// the clipboard listener): refused without a notice.
pub fn is_quiet(c: &Cmd) -> bool {
    matches!(
        c,
        Cmd::ClipboardChanged { .. }
            | Cmd::ClipboardImageChanged { .. }
            | Cmd::CheckPeers
            | Cmd::NetworkChanged
    )
}

/// A content-free diagnostic when a paused clipboard command is dropped.
pub fn clipboard_drop_log(command: &Cmd) -> Option<&'static str> {
    match command {
        Cmd::ClipboardChanged { .. } | Cmd::ClipboardImageChanged { .. } => {
            Some("CLIPSYNC skipped: Relay is paused")
        }
        _ => None,
    }
}

/// The tray tooltip after the core stopped: what happened and the way out.
pub fn failed_tooltip(reason: &str) -> String {
    // A tooltip holds 127 characters.
    let head = "Relay stopped. Open Relay and choose Restart. ";
    let room = 127usize.saturating_sub(head.chars().count());
    let why: String = reason.chars().take(room).collect();
    format!("{head}{why}")
}

/// The tray tooltip: the short fingerprint, and the pause when it is on.
pub fn tooltip(paused: bool, fingerprint: &str) -> String {
    match (paused, fingerprint.is_empty()) {
        (true, _) => "Relay is paused".to_owned(),
        (false, true) => "Relay".to_owned(),
        (false, false) => format!("Relay ({fingerprint})"),
    }
}

/// The tray tooltip: a stopped core wins (nothing works), then paused, then
/// running audio, then the plain name. One function, so every place that sets
/// the tooltip (start, pause or resume, Explorer restart, audio) agrees.
pub fn current_tooltip(
    stopped: Option<&str>,
    paused: bool,
    fingerprint: &str,
    audio_running: bool,
) -> String {
    if let Some(why) = stopped {
        return failed_tooltip(why);
    }
    if audio_running && !paused {
        return match fingerprint.is_empty() {
            true => "Relay: sharing audio".to_owned(),
            false => format!("Relay ({fingerprint}): sharing audio"),
        };
    }
    tooltip(paused, fingerprint)
}

static OPEN: Mutex<Vec<(u64, SessionCloser)>> = Mutex::new(Vec::new());
static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// Keeps a session findable by `close_all` until dropped.
pub struct Registered(u64);

pub fn register(c: SessionCloser) -> Registered {
    let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    OPEN.lock().unwrap_or_else(|p| p.into_inner()).push((id, c));
    Registered(id)
}

impl Drop for Registered {
    fn drop(&mut self) {
        OPEN.lock()
            .unwrap_or_else(|p| p.into_inner())
            .retain(|(id, _)| *id != self.0);
    }
}

/// End every open session now.
pub fn close_all() {
    let all: Vec<SessionCloser> = OPEN
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .iter()
        .map(|(_, c)| c.clone())
        .collect();
    // As "going away": the phones read this PC as away (and their links wait), not as an ordinary end.
    for c in all {
        c.close_going_away(b"paused");
    }
}

#[cfg(test)]
mod tests {
    /// A comparison left open survived Pause and "Disconnect everything" and could still be confirmed.
    #[test]
    fn a_pairing_answer_while_paused_is_refused() {
        assert!(
            !pairing_answer(true, true),
            "a yes given while paused is a no"
        );
        assert!(pairing_answer(true, false));
        assert!(!pairing_answer(false, false));
        assert!(!pairing_answer(false, true));
    }

    #[test]
    fn a_timed_pause_ends_by_itself() {
        let until = pause_until(1000);
        assert_eq!(until, 1000 + TIMED_PAUSE_S);
        assert_eq!(pending(true, until, 1000), Pending::After(TIMED_PAUSE_S));
        assert_eq!(pending(true, until, until - 1), Pending::After(1));
        assert_eq!(pending(true, until, until), Pending::Over);
        assert_eq!(pending(true, until, until + 500), Pending::Over);
    }

    #[test]
    fn a_restart_keeps_the_remaining_time() {
        // Saved at 1000, the PC starts again at 2000: 2600 s are left, not a new hour.
        let until = pause_until(1000);
        assert_eq!(pending(true, until, 2000), Pending::After(until - 2000));
        // Resumed by hand before: nothing to wait for. A pause with no end stays until resumed.
        assert_eq!(pending(false, until, 2000), Pending::Nothing);
        assert_eq!(pending(true, 0, 2000), Pending::Nothing);
    }

    #[test]
    fn a_clock_set_back_cannot_stretch_the_hour() {
        // Paused at 100 000 for an hour, then the clock goes back a day: the pause ends an hour from now at most.
        let until = pause_until(100_000);
        let now = 100_000 - 86_400;
        assert_eq!(sane_until(until, now), now + TIMED_PAUSE_S);
        assert_eq!(
            pending(true, sane_until(until, now), now),
            Pending::After(TIMED_PAUSE_S)
        );
        // An end inside the hour and a pause with no end are left as they are.
        assert_eq!(sane_until(until, 100_500), until);
        assert_eq!(sane_until(0, 100_500), 0);
    }

    #[test]
    fn the_pause_timer_checks_the_saved_end_against_the_clock() {
        // The rule above is only worth something where the 30 s tick reads the saved end.
        assert!(include_str!("ui.rs").contains("sane_until(s.pause_until, now)"));
    }

    use super::*;

    #[test]
    fn a_stopped_core_says_so_in_the_tooltip_within_the_limit() {
        let t = failed_tooltip("address already in use");
        assert!(t.starts_with("Relay stopped"));
        assert!(t.contains("address already in use"));
        assert!(failed_tooltip(&"x".repeat(500)).chars().count() <= 127);
    }

    #[test]
    fn transitions_fire_only_on_a_change() {
        assert_eq!(transition(false, true), Some(Transition::Paused));
        assert_eq!(transition(true, false), Some(Transition::Resumed));
        assert_eq!(transition(true, true), None);
        assert_eq!(transition(false, false), None);
    }

    #[test]
    fn sending_is_refused_but_stopping_and_unpairing_are_not() {
        assert!(needs_network(&Cmd::SendFiles(None, vec![])));
        assert!(needs_network(&Cmd::ShowScreen(None)));
        assert!(needs_network(&Cmd::StartCamera(None)));
        assert!(needs_network(&Cmd::ControlPhone));
        assert!(needs_network(&Cmd::StartAudio(
            crate::audio_state::Dir::PcToPhone,
            None
        )));
        assert!(!needs_network(&Cmd::StopAudio(
            crate::audio_state::Dir::PcToPhone
        )));
        assert!(needs_network(&Cmd::Pair));
        assert!(!needs_network(&Cmd::StopCamera));
        assert!(!needs_network(&Cmd::CancelScreen));
        assert!(!needs_network(&Cmd::CancelPair));
        assert!(!needs_network(&Cmd::Decide {
            id: 1,
            accept: true
        }));
    }

    #[test]
    fn background_commands_are_refused_quietly() {
        assert!(is_quiet(&Cmd::ClipboardChanged {
            text: String::new(),
            sensitive: false
        }));
        assert!(!is_quiet(&Cmd::SendFiles(None, vec![])));
    }

    #[test]
    fn the_tooltip_keeps_a_stopped_core_and_names_running_audio() {
        let t = current_tooltip(Some("port in use"), true, "ABC", true);
        assert!(t.starts_with("Relay stopped"), "{t}");
        assert_eq!(current_tooltip(None, true, "ABC", true), "Relay is paused");
        assert_eq!(
            current_tooltip(None, false, "ABC", true),
            "Relay (ABC): sharing audio"
        );
        assert_eq!(current_tooltip(None, false, "ABC", false), "Relay (ABC)");
    }

    #[test]
    fn tooltip_says_paused_and_restores_the_fingerprint() {
        assert_eq!(tooltip(true, "ABCDEF123"), "Relay is paused");
        assert_eq!(tooltip(false, "ABCDEF123"), "Relay (ABCDEF123)");
        assert_eq!(tooltip(false, ""), "Relay");
    }
    #[test]
    fn paused_clipboard_drops_explain_themselves_without_logging_the_content() {
        for command in [
            Cmd::ClipboardChanged {
                text: "a secret password".into(),
                sensitive: true,
            },
            Cmd::ClipboardChanged {
                text: "ordinary text".into(),
                sensitive: false,
            },
            Cmd::ClipboardImageChanged { png: vec![1, 2, 3] },
        ] {
            assert!(
                is_quiet(&command),
                "background copies must not cause toast spam"
            );
            assert_eq!(
                clipboard_drop_log(&command),
                Some("CLIPSYNC skipped: Relay is paused")
            );
        }
        assert_eq!(clipboard_drop_log(&Cmd::Pair), None);
        assert_eq!(clipboard_drop_log(&Cmd::CheckPeers), None);
    }

    /// An answer to "Share clipboard with this phone?" talks to no one, so a pause must not drop it.
    #[test]
    fn including_a_phone_is_kept_while_paused() {
        let id = pb_identity::Identity::from_seed([8; 32]).peer_id();
        assert!(!needs_network(&Cmd::IncludeClipboard { id }));
    }

    #[test]
    fn clearing_toasts_while_paused_is_quiet() {
        use pb_protocol::control::NotifyActionKind as K;
        let peer = pb_identity::Identity::from_seed([8; 32]).peer_id();
        let act = |kind| Cmd::NotifyAction {
            peer,
            key: "k".into(),
            kind,
            index: 0,
            text: String::new(),
        };
        let mut held = Held::default();
        assert_eq!(held.refuse(act(K::Dismiss)), None);
        assert_eq!(held.refuse(act(K::Dismiss)), None);
        assert_eq!(
            held.refuse(act(K::Reply)),
            Some("Relay is paused"),
            "a reply is not sent later"
        );
        assert_eq!(held.take().len(), 2);
        assert!(held.take().is_empty());
    }

    /// A battery reading only goes to phones already linked: a pause must not drop it.
    #[test]
    fn a_power_change_is_heard_while_paused() {
        assert!(!needs_network(&Cmd::TellPhones));
    }
}
