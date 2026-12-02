//! This PC's own network changes (ruling P15, built 2026-12-03): a new Wi-Fi, a hotspot joined, an adapter or a VPN
//! coming or going. A change sends the discovery probe at once, so a phone that is already looking for this PC finds
//! it without waiting for its next retry (up to a minute while its screen is on). The debounce is pure; the Windows
//! notification is a thin wrapper around `NotifyIpInterfaceChange`.

#![allow(unsafe_code)]
// Its only caller is the Windows tray window; elsewhere the module is built for its tests only.
#![cfg_attr(not(windows), allow(dead_code))]

use std::time::{Duration, Instant};

/// Changes closer together than this are one change (an adapter flapping sends many).
pub const QUIET: Duration = Duration::from_secs(5);

/// Decides whether a change notification at `now` starts a probe: the first, and any one `QUIET` after the last probe.
#[derive(Default)]
pub struct Debounce {
    last: Option<Instant>,
}

impl Debounce {
    pub fn due(&mut self, now: Instant) -> bool {
        let due = self
            .last
            .is_none_or(|t| now.checked_duration_since(t).is_some_and(|d| d >= QUIET));
        if due {
            self.last = Some(now);
        }
        due
    }
}

/// Calls `on_change` (on a system thread) whenever an IP interface of this PC changes. Once per process; false when
/// Windows refuses or it was started before. No administrator needed.
#[cfg(windows)]
pub fn start(on_change: impl Fn() + Send + Sync + 'static) -> bool {
    use std::sync::OnceLock;
    use windows::Win32::{
        Foundation::HANDLE,
        NetworkManagement::IpHelper::{
            NotifyIpInterfaceChange, MIB_IPINTERFACE_ROW, MIB_NOTIFICATION_TYPE,
        },
        Networking::WinSock::AF_UNSPEC,
    };
    static CALLBACK: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();
    unsafe extern "system" fn changed(
        _ctx: *const core::ffi::c_void,
        _row: *const MIB_IPINTERFACE_ROW,
        _kind: MIB_NOTIFICATION_TYPE,
    ) {
        if let Some(f) = CALLBACK.get() {
            f();
        }
    }
    if CALLBACK.set(Box::new(on_change)).is_err() {
        return false;
    }
    let mut handle = HANDLE::default();
    // SAFETY: `changed` has the callback's signature and uses no context; the registration lives for the whole
    // process (the handle is never closed), and the callback only reads the `OnceLock`.
    unsafe { NotifyIpInterfaceChange(AF_UNSPEC, Some(changed), None, false, &mut handle) }.is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_burst_of_changes_probes_once() {
        let mut d = Debounce::default();
        let t0 = Instant::now();
        assert!(d.due(t0));
        for ms in [10u64, 200, 1_000, 4_999] {
            assert!(!d.due(t0 + Duration::from_millis(ms)), "{ms} ms");
        }
    }

    #[test]
    fn a_change_after_five_seconds_probes_again() {
        let mut d = Debounce::default();
        let t0 = Instant::now();
        assert!(d.due(t0));
        assert!(d.due(t0 + QUIET));
        assert!(!d.due(t0 + QUIET + Duration::from_secs(1)));
    }

    #[test]
    fn a_suppressed_change_does_not_push_the_next_one_out() {
        let mut d = Debounce::default();
        let t0 = Instant::now();
        assert!(d.due(t0));
        assert!(!d.due(t0 + Duration::from_secs(4)));
        assert!(
            d.due(t0 + Duration::from_secs(5)),
            "measured from the last probe, not the last change"
        );
    }
}
