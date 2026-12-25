//! How this PC reaches the phone: the network adapter that routes to the
//! phone's address. A USB-tethering adapter (RNDIS or NCM) means USB, a
//! wireless one Wi-Fi, other Ethernet "Network". The phone's own subnet
//! says nothing reliable (a USB tether can hand out 10.x addresses), so the
//! PC's route decides. `classify` is pure; the lookup is a thin Win32 call.
#![allow(unsafe_code)]
// Its callers are the Windows tray; elsewhere the module is built for its tests only.
#![cfg_attr(not(windows), allow(dead_code))]

use std::net::IpAddr;

/// The kind of link the phone was reached over.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Path {
    /// The network's name, empty while it is not known.
    Wifi(String),
    PhoneHotspot,
    PcHotspot,
    Usb,
    /// Wired Ethernet (or another adapter that is neither).
    Network,
    #[default]
    Unknown,
}

impl Path {
    /// What the status line calls it; `None` when it cannot be told.
    pub fn words(&self) -> Option<&str> {
        Some(match self {
            Path::Wifi(name) if name.is_empty() => "Wi-Fi",
            Path::Wifi(name) => name,
            Path::PhoneHotspot => "Phone's hotspot",
            Path::PcHotspot => "This PC's hotspot",
            Path::Usb => "USB",
            Path::Network => "Local network",
            Path::Unknown => return None,
        })
    }
}

/// `IF_TYPE_ETHERNET_CSMACD` and `IF_TYPE_IEEE80211` (ipifcons.h).
const IF_TYPE_ETHERNET: u32 = 6;
const IF_TYPE_WIFI: u32 = 71;

/// The kind of adapter of interface type `if_type` whose description
/// and alias are `names`. RNDIS and NCM tether adapters report Ethernet, so
/// their names are checked first; "USB" alone says nothing (USB network cards).
pub fn classify(if_type: u32, names: &str) -> Path {
    let n = names.to_ascii_lowercase();
    if n.contains("remote ndis") || n.contains("rndis") || n.contains("ncm") {
        Path::Usb
    } else if if_type == IF_TYPE_WIFI {
        Path::Wifi(String::new())
    } else if if_type == IF_TYPE_ETHERNET {
        Path::Network
    } else {
        Path::Unknown
    }
}

/// The path to the phone over the adapter of type `if_type` named `names`: `own` are that adapter's addresses,
/// `gateways` its gateways, `phone` the phone's addresses and `ssid` the Wi-Fi's name when it has one.
pub fn decide(
    if_type: u32,
    names: &str,
    own: &[IpAddr],
    gateways: &[IpAddr],
    phone: &[IpAddr],
    ssid: Option<String>,
) -> Path {
    // Behind a tunnel nothing about the adapter says how the phone is reached.
    if is_tunnel(if_type, names) {
        return Path::Unknown;
    }
    // Windows' own hotspot: its adapter, or the address it always gives this PC.
    if names.to_ascii_lowercase().contains("wi-fi direct virtual")
        || own.contains(&IpAddr::from([192, 168, 137, 1]))
    {
        return Path::PcHotspot;
    }
    match classify(if_type, names) {
        Path::Wifi(_) if gateways.iter().any(|g| phone.contains(g)) => Path::PhoneHotspot,
        Path::Wifi(_) => Path::Wifi(ssid.unwrap_or_default()),
        other => other,
    }
}

/// Whether the adapter of interface type `if_type` named `names` is a tunnel: a VPN, WireGuard, TAP or Wintun
/// adapter (Part 9, ruling P18: the PC blames its own VPN only when its route to the phone leaves through one).
pub fn is_tunnel(if_type: u32, names: &str) -> bool {
    /// `IF_TYPE_PROP_VIRTUAL` and `IF_TYPE_TUNNEL` (ipifcons.h).
    const IF_TYPE_PROP_VIRTUAL: u32 = 53;
    const IF_TYPE_TUNNEL: u32 = 131;
    let n = names.to_ascii_lowercase();
    if_type == IF_TYPE_PROP_VIRTUAL
        || if_type == IF_TYPE_TUNNEL
        || [
            "vpn",
            "tunnel",
            "tap-windows",
            "wireguard",
            "wintun",
            "protun",
        ]
        .iter()
        .any(|w| n.contains(w))
}

/// The path to `addr` (`ip:port`, the address a session used), from the adapter Windows routes it through;
/// `Unknown` if that cannot be told. `phone` are the phone's addresses. Asks Windows: never on the UI thread.
#[cfg(windows)]
pub fn look(addr: std::net::SocketAddr, phone: &[IpAddr]) -> Path {
    let addr = std::net::SocketAddr::new(addr.ip().to_canonical(), addr.port());
    let Some(r) = route_adapter(addr) else {
        return Path::Unknown;
    };
    let a = adapters()
        .into_iter()
        .find(|a| a.luid == r.luid)
        .unwrap_or_default();
    let ssid = (r.if_type == IF_TYPE_WIFI)
        .then(|| connected_ssid(r.guid))
        .flatten();
    let phone: Vec<IpAddr> = phone.iter().map(|ip| ip.to_canonical()).collect();
    decide(r.if_type, &r.names, &a.own, &a.gateways, &phone, ssid)
}

/// The name of the Wi-Fi the adapter `guid` is on. Neither call needs the location permission
/// (learn.microsoft.com/windows/win32/nativewifi/wi-fi-access-location-changes).
#[cfg(windows)]
fn connected_ssid(guid: windows::core::GUID) -> Option<String> {
    use windows::Networking::Connectivity::{NetworkConnectivityLevel, NetworkInformation};
    let clean = |n: windows::core::HSTRING| {
        let n = pb_identity::clean_peer_name(&n.to_string_lossy());
        Some(n.trim().to_owned()).filter(|n| !n.is_empty())
    };
    let profile = NetworkInformation::GetConnectionProfiles()
        .ok()?
        .into_iter()
        // Saved profiles of the same adapter that are not connected name other networks.
        .filter(|p| {
            p.GetNetworkConnectivityLevel()
                .is_ok_and(|l| l != NetworkConnectivityLevel::None)
        })
        .find(|p| {
            p.NetworkAdapter()
                .and_then(|a| a.NetworkAdapterId())
                .is_ok_and(|id| id == guid)
        })?;
    profile
        .WlanConnectionProfileDetails()
        .and_then(|d| d.GetConnectedSsid())
        .ok()
        .and_then(clean)
        .or_else(|| profile.ProfileName().ok().and_then(clean))
}

/// One network adapter of this PC, as Windows lists it now.
#[derive(Default)]
pub struct Adapter {
    luid: u64,
    /// Connected.
    pub up: bool,
    pub own: Vec<IpAddr>,
    pub gateways: Vec<IpAddr>,
}

/// This PC's adapters; empty when Windows does not say.
#[cfg(windows)]
pub fn adapters() -> Vec<Adapter> {
    use windows::Win32::NetworkManagement::{
        IpHelper::{
            GetAdaptersAddresses, GAA_FLAG_INCLUDE_GATEWAYS, GAA_FLAG_SKIP_ANYCAST,
            GAA_FLAG_SKIP_DNS_SERVER, GAA_FLAG_SKIP_MULTICAST, IP_ADAPTER_ADDRESSES_LH,
        },
        Ndis::IfOperStatusUp,
    };
    const BUFFER_TOO_SMALL: u32 = 111; // ERROR_BUFFER_OVERFLOW
    let flags = GAA_FLAG_INCLUDE_GATEWAYS
        | GAA_FLAG_SKIP_ANYCAST
        | GAA_FLAG_SKIP_MULTICAST
        | GAA_FLAG_SKIP_DNS_SERVER;
    let mut size = 16 * 1024u32;
    // The list can grow between two calls.
    for _ in 0..3 {
        // u64 for the alignment the structure needs.
        let mut buf = vec![0u64; (size as usize).div_ceil(8)];
        let first = buf.as_mut_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
        // SAFETY: `first` points at `size` writable, aligned bytes; AF_UNSPEC is 0.
        let r = unsafe { GetAdaptersAddresses(0, flags, None, Some(first), &mut size) };
        if r == BUFFER_TOO_SMALL {
            continue;
        }
        if r != 0 {
            break;
        }
        let mut out = Vec::new();
        let mut next = first.cast_const();
        // SAFETY: on success the list and everything it points at lie in `buf`, which outlives this walk.
        while let Some(a) = unsafe { next.as_ref() } {
            let mut own = Vec::new();
            let mut u = a.FirstUnicastAddress.cast_const();
            // SAFETY: as above.
            while let Some(x) = unsafe { u.as_ref() } {
                // SAFETY: a SOCKET_ADDRESS Windows filled in.
                own.extend(unsafe { ip_of(x.Address.lpSockaddr) });
                u = x.Next.cast_const();
            }
            let mut gateways = Vec::new();
            let mut g = a.FirstGatewayAddress.cast_const();
            // SAFETY: as above.
            while let Some(x) = unsafe { g.as_ref() } {
                // SAFETY: a SOCKET_ADDRESS Windows filled in.
                gateways.extend(unsafe { ip_of(x.Address.lpSockaddr) });
                g = x.Next.cast_const();
            }
            out.push(Adapter {
                // SAFETY: every bit pattern of the union is a u64.
                luid: unsafe { a.Luid.Value },
                up: a.OperStatus == IfOperStatusUp,
                own,
                gateways,
            });
            next = a.Next.cast_const();
        }
        return out;
    }
    Vec::new()
}

/// # Safety
/// `sa` is null or points at a socket address as large as its family says.
#[cfg(windows)]
unsafe fn ip_of(sa: *const windows::Win32::Networking::WinSock::SOCKADDR) -> Option<IpAddr> {
    use windows::Win32::Networking::WinSock::{AF_INET, AF_INET6, SOCKADDR_IN, SOCKADDR_IN6};
    // SAFETY: the caller's promise.
    unsafe {
        let family = sa.as_ref()?.sa_family;
        if family == AF_INET {
            let a = sa.cast::<SOCKADDR_IN>().read_unaligned();
            Some(IpAddr::from(a.sin_addr.S_un.S_addr.to_ne_bytes()))
        } else if family == AF_INET6 {
            let a = sa.cast::<SOCKADDR_IN6>().read_unaligned();
            Some(IpAddr::from(a.sin6_addr.u.Byte))
        } else {
            None
        }
    }
}

/// This PC's battery in percent (`None` without one, or when Windows does not know) and whether it is charging.
#[cfg(windows)]
pub fn battery() -> (Option<u32>, bool) {
    use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
    let mut s = SYSTEM_POWER_STATUS::default();
    // SAFETY: `s` is a valid SYSTEM_POWER_STATUS.
    if unsafe { GetSystemPowerStatus(&mut s) }.is_err() {
        return (None, false);
    }
    // BatteryFlag: 8 charging, 128 no battery, 255 unknown. A percentage of 255 is unknown.
    if s.BatteryFlag == 255 || s.BatteryFlag & 128 != 0 || s.BatteryLifePercent > 100 {
        return (None, false);
    }
    (
        Some(u32::from(s.BatteryLifePercent)),
        s.BatteryFlag & 8 != 0,
    )
}

/// Whether this PC's route to `addr` leaves through a tunnel adapter (its own VPN).
#[cfg(windows)]
pub fn route_is_tunnel(addr: std::net::SocketAddr) -> bool {
    route_adapter(addr).is_some_and(|r| is_tunnel(r.if_type, &r.names))
}

#[cfg(not(windows))]
pub fn route_is_tunnel(_addr: std::net::SocketAddr) -> bool {
    false
}

#[cfg(windows)]
struct Routed {
    if_type: u32,
    /// Description and alias.
    names: String,
    luid: u64,
    guid: windows::core::GUID,
}

/// The adapter Windows routes `addr` through.
#[cfg(windows)]
fn route_adapter(addr: std::net::SocketAddr) -> Option<Routed> {
    use std::net::SocketAddr;
    use windows::Win32::{
        NetworkManagement::IpHelper::{GetBestInterfaceEx, GetIfEntry2, MIB_IF_ROW2},
        Networking::WinSock::{
            AF_INET, AF_INET6, IN6_ADDR, IN6_ADDR_0, IN_ADDR, IN_ADDR_0, SOCKADDR, SOCKADDR_IN,
            SOCKADDR_IN6, SOCKADDR_IN6_0,
        },
    };
    let mut index = 0u32;
    let r = match addr {
        SocketAddr::V4(a) => {
            let sa = SOCKADDR_IN {
                sin_family: AF_INET,
                sin_port: a.port().to_be(),
                sin_addr: IN_ADDR {
                    S_un: IN_ADDR_0 {
                        S_addr: u32::from_ne_bytes(a.ip().octets()),
                    },
                },
                sin_zero: [0; 8],
            };
            // SAFETY: a valid SOCKADDR_IN that outlives the call.
            unsafe { GetBestInterfaceEx(&sa as *const SOCKADDR_IN as *const SOCKADDR, &mut index) }
        }
        SocketAddr::V6(a) => {
            let sa = SOCKADDR_IN6 {
                sin6_family: AF_INET6,
                sin6_port: a.port().to_be(),
                sin6_flowinfo: 0,
                sin6_addr: IN6_ADDR {
                    u: IN6_ADDR_0 {
                        Byte: a.ip().octets(),
                    },
                },
                Anonymous: SOCKADDR_IN6_0 {
                    sin6_scope_id: a.scope_id(),
                },
            };
            // SAFETY: a valid SOCKADDR_IN6 that outlives the call.
            unsafe { GetBestInterfaceEx(&sa as *const SOCKADDR_IN6 as *const SOCKADDR, &mut index) }
        }
    };
    if r != 0 {
        return None;
    }
    let mut row = MIB_IF_ROW2 {
        InterfaceIndex: index,
        ..Default::default()
    };
    // SAFETY: `row` is a MIB_IF_ROW2 with InterfaceIndex set, as required.
    if unsafe { GetIfEntry2(&mut row) }.is_err() {
        return None;
    }
    let text = |w: &[u16]| {
        let end = w.iter().position(|&c| c == 0).unwrap_or(w.len());
        String::from_utf16_lossy(&w[..end])
    };
    let names = format!("{} {}", text(&row.Description), text(&row.Alias));
    Some(Routed {
        if_type: row.Type,
        names,
        // SAFETY: every bit pattern of the union is a u64.
        luid: unsafe { row.InterfaceLuid.Value },
        guid: row.InterfaceGuid,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_path_has_its_words() {
        for (path, words) in [
            (Path::Wifi("Campus WiFi".into()), Some("Campus WiFi")),
            (Path::Wifi(String::new()), Some("Wi-Fi")),
            (Path::PhoneHotspot, Some("Phone's hotspot")),
            (Path::PcHotspot, Some("This PC's hotspot")),
            (Path::Usb, Some("USB")),
            (Path::Network, Some("Local network")),
            (Path::Unknown, None),
        ] {
            assert_eq!(path.words(), words, "{path:?}");
        }
    }

    /// Part 9 (ruling P18): the PC blames its own VPN only when its route to the phone leaves through a tunnel.
    #[test]
    fn tunnel_adapters_are_tunnels_and_real_ones_are_not() {
        assert!(is_tunnel(131, "Some adapter"));
        assert!(is_tunnel(53, "Proton VPN Windows Tunnel ProTUN"));
        assert!(is_tunnel(6, "TAP-Windows Adapter V9"));
        assert!(is_tunnel(53, "Tailscale Tunnel Tailscale"));
        assert!(is_tunnel(6, "WireGuard Tunnel wg0"));
        assert!(!is_tunnel(71, "Intel(R) Wi-Fi 6E AX211 160MHz Wi-Fi"));
        assert!(!is_tunnel(6, "Realtek PCIe GbE Family Controller Ethernet"));
        assert!(!is_tunnel(6, "Remote NDIS based Internet Sharing Device"));
    }

    #[test]
    fn usb_tether_adapters_are_usb_whatever_their_type() {
        assert_eq!(
            classify(6, "Remote NDIS based Internet Sharing Device Ethernet 3"),
            Path::Usb
        );
        assert_eq!(classify(6, "UsbNcm Host Device Ethernet 4"), Path::Usb);
        assert_eq!(classify(6, "Android USB Ethernet/RNDIS"), Path::Usb);
    }

    #[test]
    fn wireless_is_wifi_and_other_ethernet_is_network() {
        assert_eq!(
            classify(71, "Intel(R) Wi-Fi 6 AX201 160MHz Wi-Fi"),
            Path::Wifi(String::new())
        );
        assert_eq!(
            classify(6, "Realtek PCIe GbE Family Controller Ethernet"),
            Path::Network
        );
        assert_eq!(classify(24, "Software Loopback Interface 1"), Path::Unknown);
        assert_eq!(classify(131, "Some VPN tunnel"), Path::Unknown);
    }

    /// Run by hand on a PC with the location permission off: the name is read without it.
    #[cfg(windows)]
    #[test]
    #[ignore = "asks this PC"]
    fn look_names_this_pcs_network() {
        match look("192.0.2.7:47200".parse().unwrap(), &[]) {
            Path::Wifi(name) => println!("Wi-Fi, name length {}", name.chars().count()),
            other => println!("not Wi-Fi: {}", other.words().unwrap_or("unknown")),
        }
    }

    #[test]
    fn every_way_to_reach_the_phone_has_its_name() {
        let ip = |s: &str| s.parse::<IpAddr>().unwrap();
        let (router, phone, own) = (ip("192.0.2.1"), ip("192.0.2.7"), ip("192.0.2.20"));
        let phones = [ip("2001:db8::7"), phone];
        let campus = Some("Campus WiFi".to_owned());
        let wifi = || Path::Wifi("Campus WiFi".into());
        let rows = [
            (
                71,
                "Intel(R) Wi-Fi 6 Wi-Fi",
                own,
                phone,
                &campus,
                Path::PhoneHotspot,
            ),
            (71, "Intel(R) Wi-Fi 6 Wi-Fi", own, router, &campus, wifi()),
            (
                71,
                "Intel(R) Wi-Fi 6 Wi-Fi",
                own,
                router,
                &None,
                Path::Wifi(String::new()),
            ),
            (53, "Some VPN Tunnel", own, phone, &campus, Path::Unknown),
            (
                6,
                "Remote NDIS based Internet Sharing Device",
                own,
                phone,
                &None,
                Path::Usb,
            ),
            (6, "UsbNcm Host Device", own, phone, &None, Path::Usb),
            (
                71,
                "Microsoft Wi-Fi Direct Virtual Adapter",
                own,
                router,
                &None,
                Path::PcHotspot,
            ),
            (
                71,
                "Some adapter",
                ip("192.168.137.1"),
                router,
                &None,
                Path::PcHotspot,
            ),
            (6, "Intel(R) Ethernet", own, router, &None, Path::Network),
            (
                6,
                "Realtek USB GbE Family Controller",
                own,
                router,
                &None,
                Path::Network,
            ),
            (
                71,
                "Realtek 8811CU Wireless LAN 802.11ac USB Adapter",
                own,
                router,
                &campus,
                wifi(),
            ),
            // The session runs over IPv6; the gateway is the phone's IPv4.
            (
                71,
                "Intel(R) Wi-Fi 6 Wi-Fi",
                ip("2001:db8::20"),
                phone,
                &None,
                Path::PhoneHotspot,
            ),
        ];
        for (if_type, names, own, gateway, ssid, want) in rows {
            let got = decide(if_type, names, &[own], &[gateway], &phones, ssid.clone());
            assert_eq!(got, want, "{names} via {gateway}");
        }
        assert_eq!(Path::Wifi(String::new()).words(), Some("Wi-Fi"));
    }
}
