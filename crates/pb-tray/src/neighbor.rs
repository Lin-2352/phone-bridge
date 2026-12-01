//! Whether a phone that does not answer Relay is still on this network (Part 9, ruling P18). While a phone is
//! connected the PC notes the hardware address at its address; when a later check gets no answer from Relay, the PC
//! asks the local network who holds that address now. The same hardware address means the phone is here and Relay on
//! it is not answering (off, or a VPN on the phone swallowing its traffic); anything else says nothing. The lookup is
//! one ARP question on the local link, answered from Windows' cache when it can be.
#![allow(unsafe_code)]

use std::net::{Ipv4Addr, SocketAddr};

/// The IPv4 address to ask the local network about (a hardware-address lookup only works there).
pub fn lookup_ip(addr: Option<SocketAddr>) -> Option<Ipv4Addr> {
    match addr? {
        SocketAddr::V4(a) if !a.ip().is_loopback() && !a.ip().is_unspecified() => Some(*a.ip()),
        _ => None,
    }
}

/// On this network: the device at the phone's last address is the one seen there while it was connected.
pub fn on_network(noted: Option<[u8; 6]>, answer: Option<[u8; 6]>) -> bool {
    matches!((noted, answer), (Some(a), Some(b)) if a == b)
}

/// The hardware address at `ip` on this PC's local network, or `None` off the local link or without an answer.
/// It can block for a few seconds: never on the UI thread or an async worker.
#[cfg(windows)]
pub fn hardware_addr(ip: Ipv4Addr) -> Option<[u8; 6]> {
    use windows::Win32::NetworkManagement::IpHelper::SendARP;
    if ip.is_loopback() || ip.is_unspecified() {
        return None;
    }
    let mut mac = [0u8; 8];
    let mut len = mac.len() as u32;
    // SAFETY: an 8-byte buffer and its length, both alive for the whole call.
    let r = unsafe {
        SendARP(
            u32::from_ne_bytes(ip.octets()),
            0,
            mac.as_mut_ptr().cast(),
            &mut len,
        )
    };
    if r != 0 || len < 6 {
        return None;
    }
    let m: [u8; 6] = mac[..6].try_into().ok()?;
    (m != [0; 6]).then_some(m)
}

#[cfg(not(windows))]
pub fn hardware_addr(_ip: Ipv4Addr) -> Option<[u8; 6]> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const PHONE: [u8; 6] = [0xc4, 0xdf, 0x39, 0xad, 0x19, 0x01];

    #[test]
    fn the_same_hardware_address_reads_on_the_network() {
        assert!(on_network(Some(PHONE), Some(PHONE)));
    }

    /// A campus network hands an address to another device once the phone has left it: that is not the phone.
    #[test]
    fn another_device_at_that_address_reads_unknown() {
        assert!(!on_network(Some(PHONE), Some([1, 2, 3, 4, 5, 6])));
        assert!(!on_network(None, Some(PHONE)));
        assert!(!on_network(Some(PHONE), None));
    }

    #[test]
    fn no_address_means_no_question() {
        assert_eq!(lookup_ip(None), None);
        assert_eq!(lookup_ip(Some("[fe80::1]:4".parse().unwrap())), None);
        assert_eq!(lookup_ip(Some("127.0.0.1:4".parse().unwrap())), None);
        assert_eq!(lookup_ip(Some("0.0.0.0:4".parse().unwrap())), None);
        assert_eq!(
            lookup_ip(Some("10.21.12.26:4".parse().unwrap())),
            Some("10.21.12.26".parse().unwrap())
        );
    }

    #[cfg(windows)]
    #[test]
    fn an_address_off_this_link_has_no_hardware_address() {
        assert_eq!(hardware_addr("192.0.2.1".parse().unwrap()), None);
        assert_eq!(hardware_addr("127.0.0.1".parse().unwrap()), None);
    }
}
