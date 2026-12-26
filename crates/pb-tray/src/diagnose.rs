//! "Why am I not connected?": one cause, one sentence, one button. `cause` is pure; `read` only looks at this
//! PC's network type and firewall rules and changes neither. Also the one call that locks this PC.
#![allow(unsafe_code)]
// Its callers are the Windows tray; elsewhere the module is built for its tests only.
#![cfg_attr(not(windows), allow(dead_code))]

use pb_transport::presence::Link;
use std::net::SocketAddr;

/// In the order they are checked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cause {
    Paused,
    NoNetwork,
    Vpn,
    Firewall,
    PublicNetwork,
    OtherNetwork,
    KeepsApart,
    RelayOff,
}

/// What the last failed check read about this PC's network.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Net {
    pub no_network: bool,
    /// A firewall rule blocks this program's incoming connections.
    pub blocked: bool,
    pub public: bool,
    /// The phone's last address is on the network this PC is on; `None` when that is not known.
    pub same_net: Option<bool>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Facts {
    pub paused: bool,
    pub link: Option<Link>,
    /// This PC's route to the phone leaves through a VPN tunnel.
    pub vpn: bool,
    /// Found on this network although Relay on it did not answer.
    pub here: bool,
    pub net: Net,
}

pub fn cause(f: &Facts) -> Option<Cause> {
    if f.paused {
        return Some(Cause::Paused);
    }
    match f.link {
        // The phone said it was going: no network question to ask.
        Some(Link::Away) => return Some(Cause::RelayOff),
        Some(Link::CantReach) => {}
        _ => return None,
    }
    let n = f.net;
    Some(if n.no_network {
        Cause::NoNetwork
    } else if f.vpn {
        Cause::Vpn
    } else if n.blocked {
        Cause::Firewall
    } else if n.public {
        Cause::PublicNetwork
    } else if f.here {
        // It is on this network, so neither of the next two.
        Cause::RelayOff
    } else if n.same_net == Some(true) {
        Cause::KeepsApart
    } else {
        Cause::OtherNetwork
    })
}

/// The sentence and the button.
pub fn say(c: Cause) -> (&'static str, &'static str) {
    match c {
        Cause::Paused => ("Relay is paused on this PC", "Resume"),
        Cause::NoNetwork => ("This PC is not on a network", "Network settings"),
        Cause::Vpn => (
            "A VPN on this PC routes the phone's address away",
            "VPN settings",
        ),
        Cause::Firewall => ("Windows Firewall blocks Relay", "Firewall settings"),
        Cause::PublicNetwork => (
            "Windows calls this network Public, so it blocks your phone",
            "Network settings",
        ),
        Cause::OtherNetwork => ("The phone may be on another network", "Check again"),
        Cause::KeepsApart => (
            "This Wi-Fi may keep devices apart. A hotspot or USB gets around it",
            "Hotspot settings",
        ),
        Cause::RelayOff => ("Relay is off on the phone, or not answering", "Check again"),
    }
}

/// The Windows page the button opens; `None` for the two Relay does itself.
pub fn page(c: Cause) -> Option<&'static str> {
    match c {
        Cause::NoNetwork | Cause::PublicNetwork => Some("ms-settings:network-status"),
        Cause::Vpn => Some("ms-settings:network-vpn"),
        Cause::Firewall => Some("windowsdefender://network"),
        Cause::KeepsApart => Some("ms-settings:network-mobilehotspot"),
        Cause::Paused | Cause::OtherNetwork | Cause::RelayOff => None,
    }
}

/// Reads this PC's side for a phone last seen at `addr`. Blocking: never on the UI thread.
#[cfg(windows)]
pub fn read(addr: Option<SocketAddr>) -> Net {
    let kinds = crate::netprofile::connected();
    Net {
        no_network: kinds.is_empty(),
        blocked: firewall_blocks().unwrap_or(false),
        public: crate::netprofile::guidance(&kinds).is_some(),
        same_net: addr.and_then(same_net),
    }
}

#[cfg(not(windows))]
pub fn read(_addr: Option<SocketAddr>) -> Net {
    Net::default()
}

/// Whether `addr` shares this PC's /24 on the way to it.
// shortcut: the adapter's real mask is not read; on a wider network this says "another network", worded "may".
fn same_net(addr: SocketAddr) -> Option<bool> {
    let socket = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    // Connecting a UDP socket only picks the route: nothing is sent.
    socket.connect(addr).ok()?;
    match (socket.local_addr().ok()?.ip(), addr.ip()) {
        (std::net::IpAddr::V4(mine), std::net::IpAddr::V4(theirs)) => {
            Some(mine.octets()[..3] == theirs.octets()[..3])
        }
        _ => None,
    }
}

/// Whether an enabled rule blocks incoming connections to this program on the kind of network in use now. A
/// missing allow rule is not proof of a block, so it is not claimed.
#[cfg(windows)]
fn firewall_blocks() -> Option<bool> {
    use windows::core::Interface;
    use windows::Win32::NetworkManagement::WindowsFirewall::{
        INetFwPolicy2, INetFwRule, NetFwPolicy2, NET_FW_ACTION_BLOCK, NET_FW_RULE_DIR_IN,
    };
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoUninitialize, IDispatch, CLSCTX_INPROC_SERVER,
        COINIT_MULTITHREADED,
    };
    use windows::Win32::System::Ole::IEnumVARIANT;
    use windows::Win32::System::Variant::{VARIANT, VT_DISPATCH};
    let me = std::env::current_exe()
        .ok()?
        .to_string_lossy()
        .to_lowercase();
    // A thread of its own: COM is initialised and released around the read.
    std::thread::spawn(move || {
        // SAFETY: COM is initialised on this thread first and every interface is released before it is
        // uninitialised. A VARIANT's pointer is read only when its type says it holds one.
        unsafe {
            let inited = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
            let out = (|| -> windows::core::Result<bool> {
                let policy: INetFwPolicy2 =
                    CoCreateInstance(&NetFwPolicy2, None, CLSCTX_INPROC_SERVER)?;
                let now = policy.CurrentProfileTypes()?;
                let rules: IEnumVARIANT = policy.Rules()?._NewEnum()?.cast()?;
                loop {
                    let mut one = [VARIANT::default()];
                    let mut got = 0u32;
                    if rules.Next(&mut one, &mut got).is_err() || got != 1 {
                        return Ok(false);
                    }
                    let v = &one[0].Anonymous.Anonymous;
                    if v.vt != VT_DISPATCH {
                        continue;
                    }
                    let Some(item): Option<IDispatch> = (*v.Anonymous.pdispVal).clone() else {
                        continue;
                    };
                    let rule: INetFwRule = item.cast()?;
                    if rule.Enabled()?.as_bool()
                        && rule.Direction()? == NET_FW_RULE_DIR_IN
                        && rule.Action()? == NET_FW_ACTION_BLOCK
                        && rule.Profiles()? & now != 0
                        && rule.ApplicationName()?.to_string().to_lowercase() == me
                    {
                        return Ok(true);
                    }
                }
            })();
            if inited {
                CoUninitialize();
            }
            out.ok()
        }
    })
    .join()
    .ok()
    .flatten()
}

/// Locks this PC's screen, as Win+L does. False when Windows refused.
#[cfg(windows)]
pub fn lock_this_pc() -> bool {
    windows::core::link!("user32.dll" "system" fn LockWorkStation() -> i32);
    // SAFETY: takes nothing and only asks Windows to lock the session.
    unsafe { LockWorkStation() != 0 }
}

#[cfg(not(windows))]
pub fn lock_this_pc() -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_cause_has_one_sentence_and_one_button() {
        let down = Facts {
            link: Some(Link::CantReach),
            ..Facts::default()
        };
        let net = |net: Net| Facts { net, ..down };
        let everything = Net {
            no_network: true,
            blocked: true,
            public: true,
            same_net: Some(true),
        };
        // In the order they are checked: each row also has the facts of the rows below it.
        let table = [
            (
                Facts {
                    paused: true,
                    vpn: true,
                    net: everything,
                    ..down
                },
                Cause::Paused,
            ),
            (
                Facts {
                    vpn: true,
                    net: everything,
                    ..down
                },
                Cause::NoNetwork,
            ),
            (
                Facts {
                    vpn: true,
                    net: Net {
                        no_network: false,
                        ..everything
                    },
                    ..down
                },
                Cause::Vpn,
            ),
            (
                net(Net {
                    no_network: false,
                    ..everything
                }),
                Cause::Firewall,
            ),
            (
                net(Net {
                    public: true,
                    ..Net::default()
                }),
                Cause::PublicNetwork,
            ),
            (
                net(Net {
                    same_net: Some(false),
                    ..Net::default()
                }),
                Cause::OtherNetwork,
            ),
            (
                net(Net {
                    same_net: Some(true),
                    ..Net::default()
                }),
                Cause::KeepsApart,
            ),
            (
                Facts {
                    here: true,
                    ..net(Net {
                        same_net: Some(true),
                        ..Net::default()
                    })
                },
                Cause::RelayOff,
            ),
            (
                Facts {
                    link: Some(Link::Away),
                    ..Facts::default()
                },
                Cause::RelayOff,
            ),
            (down, Cause::OtherNetwork),
        ];
        let mut sentences = std::collections::HashSet::new();
        for (facts, want) in table {
            assert_eq!(cause(&facts), Some(want), "{facts:?}");
            let (sentence, button) = say(want);
            assert!(!sentence.is_empty() && !button.is_empty());
            assert!(!sentence.contains('!') && !sentence.to_lowercase().contains("please"));
            assert!(sentence.len() <= 90, "{sentence}");
            sentences.insert(sentence);
        }
        assert_eq!(sentences.len(), 8, "one sentence per cause");
        // Connected, connecting or not tried yet: nothing to explain.
        for link in [
            None,
            Some(Link::Connected),
            Some(Link::Connecting),
            Some(Link::Ready),
        ] {
            assert_eq!(
                cause(&Facts {
                    link,
                    ..Facts::default()
                }),
                None
            );
        }
    }

    #[cfg(windows)]
    #[test]
    fn reading_this_pcs_network_only_reads() {
        let _ = read(Some("192.0.2.7:4000".parse().unwrap()));
    }
}
