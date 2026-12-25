//! This PC's own network changes (ruling P15, built 2026-12-03): a new Wi-Fi, a hotspot joined, an adapter or a VPN
//! coming or going. A change sends the discovery probe at once, so a phone that is already looking for this PC finds
//! it without waiting for its next retry (up to a minute while its screen is on). The debounce is pure; the Windows
//! notification is a thin wrapper around `NotifyIpInterfaceChange`.

#![allow(unsafe_code)]
// Its only caller is the Windows tray window; elsewhere the module is built for its tests only.
#![cfg_attr(not(windows), allow(dead_code))]

use std::{
    net::IpAddr,
    time::{Duration, Instant},
};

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

/// The connected adapters' addresses as they were when a probe last went out.
#[derive(Default)]
pub struct Addresses(Vec<IpAddr>);

impl Addresses {
    pub fn differs(&self, now: &[IpAddr]) -> bool {
        let mut now = now.to_vec();
        now.sort();
        now.dedup();
        now != self.0
    }

    pub fn note(&mut self, mut now: Vec<IpAddr>) {
        now.sort();
        now.dedup();
        self.0 = now;
    }
}

/// The addresses of this PC's connected adapters.
#[cfg(windows)]
fn connected() -> Vec<IpAddr> {
    crate::netpath::adapters()
        .into_iter()
        .filter(|a| a.up)
        .flat_map(|a| a.own)
        .filter(|ip| !ip.is_loopback())
        .collect()
}

/// Calls `on_change` (on a system thread) when the connected adapters' addresses change. It answers whether it
/// sent a probe: a change it held back still counts at the next notification. Once per process; false when Windows
/// refuses or it was started before. No administrator needed.
#[cfg(windows)]
pub fn start(on_change: impl Fn() -> bool + Send + Sync + 'static) -> bool {
    use std::sync::{Mutex, OnceLock};
    use windows::Win32::{
        Foundation::HANDLE,
        NetworkManagement::IpHelper::{
            NotifyIpInterfaceChange, NotifyUnicastIpAddressChange, MIB_IPINTERFACE_ROW,
            MIB_NOTIFICATION_TYPE, MIB_UNICASTIPADDRESS_ROW,
        },
        Networking::WinSock::AF_UNSPEC,
    };
    static CALLBACK: OnceLock<Box<dyn Fn() -> bool + Send + Sync>> = OnceLock::new();
    static SEEN: Mutex<Addresses> = Mutex::new(Addresses(Vec::new()));
    fn look() {
        let mut seen = SEEN.lock().unwrap_or_else(|p| p.into_inner());
        let now = connected();
        if seen.differs(&now) && CALLBACK.get().is_some_and(|f| f()) {
            seen.note(now);
        }
    }
    unsafe extern "system" fn changed(
        _ctx: *const core::ffi::c_void,
        _row: *const MIB_IPINTERFACE_ROW,
        _kind: MIB_NOTIFICATION_TYPE,
    ) {
        look();
    }
    // An address can arrive after its interface's last notification (a slow DHCP lease).
    unsafe extern "system" fn address_changed(
        _ctx: *const core::ffi::c_void,
        _row: *const MIB_UNICASTIPADDRESS_ROW,
        _kind: MIB_NOTIFICATION_TYPE,
    ) {
        look();
    }
    if CALLBACK.set(Box::new(on_change)).is_err() {
        return false;
    }
    // Off this thread (the window's). Asked under the lock, so it never replaces what a notification saw later.
    std::thread::spawn(|| {
        let mut seen = SEEN.lock().unwrap_or_else(|p| p.into_inner());
        seen.note(connected());
    });
    let (mut handle, mut address_handle) = (HANDLE::default(), HANDLE::default());
    // SAFETY: `changed` has the callback's signature and uses no context; the registration lives for the whole
    // process (the handle is never closed), and the callback only reads the `OnceLock`.
    let interfaces =
        unsafe { NotifyIpInterfaceChange(AF_UNSPEC, Some(changed), None, false, &mut handle) };
    // SAFETY: as above, for the address callback.
    let addresses = unsafe {
        NotifyUnicastIpAddressChange(
            AF_UNSPEC,
            Some(address_changed),
            None,
            false,
            &mut address_handle,
        )
    };
    interfaces.is_ok() && addresses.is_ok()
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

    #[test]
    fn an_unchanged_address_set_is_no_change() {
        let ip = |s: &str| s.parse::<IpAddr>().unwrap();
        let (a, b) = (ip("192.0.2.20"), ip("2001:db8::20"));
        let mut seen = Addresses::default();
        assert!(seen.differs(&[a, b]));
        seen.note(vec![a, b]);
        assert!(!seen.differs(&[b, a]), "the order says nothing");
        assert!(!seen.differs(&[a, b, a]), "nor does a repeat");
        assert!(seen.differs(&[a]));
        assert!(seen.differs(&[]));
    }
}
