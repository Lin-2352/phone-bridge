# noq-udp 1.7.0, patched for Windows

An unmodified copy of [noq-udp 1.7.0](https://crates.io/crates/noq-udp/1.7.0) (MIT OR Apache-2.0) without its
benchmarks, plus one change in `src/windows.rs`.

**Why.** Windows 11 sometimes refuses (`WSAEINVAL`, 10022) every IPv4 datagram whose source address is named with
`IP_PKTINFO` on a socket bound to `0.0.0.0`, although the address is valid. The PC then never answers a phone.
Seen on build 26320 with VPN adapters present, 2026-12-22; the same as https://github.com/quinn-rs/quinn/issues/2957.
noq-udp 1.7.0 does not handle it. A segmented batch (GSO) is refused with `WSAEHOSTUNREACH` (10065) instead: measured 2026-12-23
on the same PC, to itself and to the phone, 0 of about 3,800 sends each, and every one went out without the hint.

**The change.** After either error the datagram is sent once more without the source hint, only when Windows' own route to
the destination has that very source address, so nothing leaves through another adapter such as a VPN.

**When updating iroh/noq:** copy the matching noq-udp version here and apply the change again, or drop this folder and
the `[patch.crates-io]` entry once noq handles the error itself. Tests: `cargo test --manifest-path vendor/noq-udp/Cargo.toml`.
