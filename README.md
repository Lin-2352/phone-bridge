# Relay

[![CI status](https://github.com/Lin-2352/phone-bridge/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/Lin-2352/phone-bridge/actions/workflows/ci.yml)
[![License: MIT OR Apache-2.0](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue)](#license)

Relay is a free, open-source app that connects an Android phone and a Windows PC directly over your local network: a shared clipboard, file and link sending, phone notifications on the PC, phone screen mirroring with mouse and keyboard control, the phone as a webcam, and audio both ways. It does the things you'd otherwise reach for a cable, a chat app or several separate tools for, with no account and no cloud service in the middle.

**Status: beta.** It is used daily on one Windows 11 PC and one Android 13 phone. Other phones and PCs are untested, and it has had no external security audit. See [Known issues](#known-issues).

## What it does

| | |
|---|---|
| **Clipboard** | Copy on one device, paste on the other: text and pictures. Off until you turn it on. To fetch the phone's copy, the PC needs Relay to have *Display over other apps* on the phone. |
| **Files and links** | Send from Explorer's *Send to* or Android's share sheet. Files that arrive together are announced once, with their count (a setting turns the announcement off). Two optional switches, off until you turn them on: open web links from the phone right away (on the PC), and *Send without confirming*, which skips the question before a share leaves (on the phone). When the PC asks about an ordinary file, you can also answer *Always accept from this phone*. Relay's own information notifications can remove themselves after a time you pick. |
| **Notifications** | Phone notifications appear in Windows. Reply and call buttons exist but are less tested. |
| **Phone screen** | View the phone in a window on the PC and control it with your mouse and keyboard. *Sharp phone screen* in Settings shows it at full resolution. |
| **Control** | Use the phone from the PC, after the phone asks you. It can also work as a touchpad for the PC. |
| **Camera** | Use the phone as a Windows 11 webcam, seen by any app as a normal camera. |
| **Audio** | Hear the phone on the PC, or the PC on the phone. With *Silence this phone while streaming* on (it starts off), the phone stays silent while you share its audio, and its volume keys set the level on the PC. Playing the PC's audio on the phone keeps the PC's speakers quiet until it stops. |
| **From the phone** | Start phone audio, PC audio, screen or camera on the PC, or lock it, from the phone's Home. |
| **Messages** | Text you send is hidden behind an eye until you unlock it, and kept encrypted for as long as you choose, or not saved at all. |

## Install

You need Android 10 or later and Windows 11.

| Windows | |
|---|---|
| Windows 11 | Tested, on one PC |
| Other Windows 11 PCs, 22H2 and later | Should work, not tested |
| Windows 11 before 22H2, and Windows 10 | Not tested and not promised |

This page describes version 0.3.0, which is not released yet. The latest release is the 0.2.0 pre-release. It has no installer and lacks much of what the [changelog](docs/CHANGELOG.md) lists under 0.3.0.

Download both parts from the [releases page](https://github.com/Lin-2352/phone-bridge/releases):

1. **PC:** either unzip `Relay-<version>-windows-x64-portable.zip` on a local drive and run `Relay.exe` (settings, keys and logs stay in the `data` folder beside it; received files go to `Downloads\Relay`), or run `Relay-<version>-windows-x64-setup.exe` (installs for your account only; choose *install for all users* to also add a firewall rule for Private networks, otherwise Windows asks once the first time Relay starts). Allow it on **private** networks only.
2. **Phone:** install `Relay-<version>.apk`. It isn't on an app store, so Android asks you to allow the install.
3. **Pair:** choose *Pair a phone* from the tray icon, scan the QR code with the phone, and check that both screens show the same six digits.

### If Android blocks the app

Relay isn't on Google Play, and it declares a notification listener and an accessibility service. Android treats that combination as high risk when it comes from outside a store, so you may see one or both of these:

- **Play Protect: "App blocked to protect your device."** In regions with Google's enhanced fraud protection, including India, Play Protect blocks installs of such apps from browsers, messaging apps and file managers. Pausing Play Protect lets the install through. That's your decision to make; turn it back on afterwards.
- **"Controlled by restricted setting" or "App was denied access."** From Android 13, the Notification access, Accessibility and Display over other apps switches can be locked for an APK you downloaded. Try the switch once and close the message. Then open Relay's App info, tap the ⋮ menu, choose *Allow restricted settings* and confirm. Menus vary by phone, and installing a later version from a file can lock them again.

These are protections, so only lift them for a build you trust, and check its SHA-256 against the release notes.

### If it doesn't connect

- **Windows firewall and the *Public* network type:** Relay is allowed on **Private** networks only, and Windows blocks the phone on a network it calls *Public*. Many shared Wi-Fi networks count as Public. If yours does, either set that network to Private in Windows settings (your decision: it also relaxes Windows' other rules for that network) or use USB tethering or a hotspot you trust.
- **VPN:** a VPN on the phone or PC can block the local network unless its LAN access option is on. Relay says so: the phone shows "A VPN on this phone is blocking Relay", and the PC says the phone is on the network but Relay on it isn't answering. Some VPN apps apply that option only when they connect, so reconnect the VPN after joining a new Wi-Fi. This holds on a hotspot too, whichever device hosts it.
- **Device isolation:** some shared Wi-Fi networks stop devices reaching each other at all. USB tethering or a phone hotspot avoids that.

**Updates.** Relay never checks for updates by itself. *Check for updates* in Settings (on the PC and on the phone) asks GitHub's release list once, when you press it, and says whether a newer version is listed; a newer one is only a link to its [release page](https://github.com/Lin-2352/phone-bridge/releases). Nothing is downloaded or installed for you, and the check does not verify a signature, so check the SHA-256 in the release notes before you install.

Each release is also on the [Packages page](https://github.com/Lin-2352/phone-bridge/pkgs/container/relay), for pulling with `oras pull ghcr.io/lin-2352/relay:<version>`.

## Privacy and security

- **No account, no server.** Devices talk directly, so they must be able to reach each other, such as on the same Wi-Fi or over USB tethering. Traffic is encrypted over QUIC and TLS 1.3, with each device's key pinned at pairing.
- **Pairing needs both screens.** A QR code carries the key, and you compare a six-digit code to catch anyone in the middle.
- **Sensitive features ask first.** Screen, control, camera and phone audio each ask on the phone: *Allow once*, *Always allow* (for that PC only) or *Deny*. Nothing in Relay for Windows can ask for the phone's microphone. Every *Always allow* can be set back to asking in Settings, per PC.
- **Lowering protection needs the unlock.** With the unlock gate on, the phone asks for your fingerprint or screen lock before a switch that lowers protection goes on (sharing the clipboard, accepting files automatically, any "without asking" or *Always allow*). The PC asks for Windows Hello (Windows 11) before you turn on automatic file accept, phone control, open links right away or PC audio without asking. It does not ask for its clipboard switches. Turning a feature off never asks. Turning off the gate, or one of its *Hello for ...* switches, does.
- **You can see what's running.** Every live share shows on the phone's notification and Home screen, with a Stop button.

What stays on your devices, what the logs hold and how to delete it all is in [PRIVACY.md](PRIVACY.md). Details are in the [threat model](docs/THREAT_MODEL.md). To report a vulnerability, see [SECURITY.md](.github/SECURITY.md).

### Banking apps

Some banking apps refuse to open while Android's accessibility service or USB debugging is on. Relay doesn't ask for developer settings, though this hasn't yet been tried with them switched off and a banking app open. Its *Control* feature does use an accessibility service. You turn it on in Android's Accessibility settings, and Relay switches it off after the session unless *Keep Control on between sessions* is on. *Volume keys in every app*, if you turn it on, uses the same service. Relay does not try to hide any of this from those apps. On the phone, *Settings, General, Make way for banking apps* switches off what Relay itself has on (Relay control, *Keep Control on between sessions*, *Volume keys in every app*, *Send copies right away*) and names what only you can switch off, such as USB debugging. It cannot promise that a particular bank will then open.

## Speed

File transfers between the two apps, in MB per second, measured on one phone and one PC on **2026-10-19**. These runs have not been repeated since, and your Wi-Fi decides most of it.

| Path | PC to phone | Phone to PC |
|---|---|---|
| 5 GHz, a third phone's hotspot | about 21 | 33 to 37 |
| 5 GHz, the PC's own hotspot | 34 to 38 (back-to-back runs: 27 to 46) | not measured in the app |
| 2.4 GHz hotspot | 7 to 9 | 7 to 10 |

More in the [design notes](docs/DECISIONS.md).

## Questions

### Does Relay need an account or the internet?
No. The phone and the PC talk to each other directly, so they need to reach each other on the same network (Wi-Fi, USB tethering or a hotspot). Nothing goes through a server. *Check for updates* asks GitHub, only when you press it.

### What does "Connected" mean?
Both devices can reach each other through Relay right now. While the phone's screen is on, Relay keeps one quiet connection to each paired PC, so both sides show *Connected* and notice within about 15 seconds when the other goes away. With the screen off that connection closes, and both sides show when they last heard from each other.

### Is it safe to use?
Traffic is encrypted (QUIC with TLS 1.3), each device's key is pinned at pairing, and you confirm a six-digit code on both screens when pairing. Screen, control, camera and phone audio ask on the phone, unless you chose *Always allow* for that PC. Nothing on the PC can ask for the phone's microphone. Playing the PC's audio on the phone does not ask on the phone. Relay is beta and has had no external security audit; the [threat model](docs/THREAT_MODEL.md) lists what it protects against and what it does not.

### Which phones and PCs does it work with?
Android 10 or later and Windows 11 (22H2 or later should work). It is tested on one Windows 11 PC and one Android 13 phone, so other models may have problems no one has seen yet.

### Why can't the phone and the PC find each other?
Usually the Windows firewall (the network is set to *Public*), a VPN without local network access, or a Wi-Fi network that keeps devices apart. See [If it doesn't connect](#if-it-doesnt-connect).

### Does it cost anything?
No. Relay is free and open source under the MIT or Apache 2.0 licence.

## How it works

A shared Rust core handles identity, pairing and transport. Each platform adds a thin native layer.

```
Android (Kotlin, Compose)              Windows (Win32, Direct2D)
        |                                      |
     pb-ffi (UniFFI)                        pb-tray
        \____________ pb-transport ___________/
                 pb-protocol, pb-identity
```

| Path | What's there |
|---|---|
| `crates/pb-transport` | Connections, pairing, file, audio, screen and camera sessions |
| `crates/pb-protocol`, `pb-identity` | Wire format; device keys and the paired-device store |
| `crates/pb-tray` | The Windows app |
| `crates/pb-platform-win`, `pb-video`, `pb-camera-*` | Windows audio, video decoding, the virtual camera |
| `crates/pb-ffi` | Bindings used by the Android app |
| `android/` | The Android app |
| `docs/` | [Wire protocol](docs/WIRE_PROTOCOL.md), [threat model](docs/THREAT_MODEL.md), [design decisions and measurements](docs/DECISIONS.md) |

The project started under the name Phone Bridge, which is why crates are prefixed `pb-` and the Android package is `dev.phonebridge.app`.

## Build from source

You need Rust (the version pinned in `.github/workflows/ci.yml`) and, for Android, JDK 21, the Android SDK and NDK, `cargo-ndk`, and the `aarch64-linux-android`, `armv7-linux-androideabi` and `x86_64-linux-android` Rust targets.

```powershell
# Windows app
cargo build --release -p pb-camera-source
$env:PB_CAMERA_DLL = "$PWD\target\release\pb_camera_source.dll"; cargo build --release -p pb-tray
pwsh scripts/make-portable.ps1 -Zip      # dist\Relay and a zip

# Android app (debug APK)
pwsh scripts/android-build.ps1 -Debug
```

Checks to run before a pull request (CI runs all of them):

```powershell
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cd android; ./gradlew lintRelease testDebugUnitTest
```

See [CONTRIBUTING.md](.github/CONTRIBUTING.md) before opening a pull request.

## Known issues

- **Very large files don't resume.** A file of 2 to 4 GiB that is cut off starts again from the beginning.
- **English only.** Both apps are in English.
- **One tested phone.** Only one Android 13 phone has been used with Relay.
- **Several PCs.** You can pair several. When you share to Relay with more than one PC paired, the confirm step lets you change which PC gets it; the tile, the widget and notification actions use the default PC. Choose it on the phone under Settings, *Connection*, with *Make default* in the PC's menu, or from the widget's PC list.
- **Control needs turning on each time.** *Relay control* switches its accessibility service off after each session, because many banking apps refuse to open while one is on. The switch is in Android's Accessibility settings. *Keep Control on between sessions* leaves it on.
- **Locking the phone ends a screen share.** Android stops the capture, and starting again needs a new yes on the phone.
- **Games and the volume bar.** With silencing on, the phone's normal volume bar sets the PC's level in most apps. A game on Android's low-latency audio output gets a cast-style bar instead, because raising the real volume would unmute the phone. When a new sound starts, Relay unmutes for up to a third of a second at the lowest volume to tell which kind it is. In a game that both uses that output and keeps the volume keys for itself, a press can be heard very faintly for an instant. Tested on one phone.
- **Earphones during a share.** With silencing on they're silenced too, unless you turn off *Silence earphones too*. Android keeps a separate volume for each output, so the phone's own volume comes back only once the output it belongs to is in use again.
- **If Relay is killed during a silenced share**, the phone stays muted until Relay restarts and puts its volume back.
- **Phone calls don't reach the PC.** Android lets only its own system apps capture call audio, so a call plays on the earpiece or speaker as usual.
- **Audio is not instant.** Android's capture, the encoder and Wi-Fi all add delay, so a game's sounds can feel a little behind. How much depends on your Wi-Fi. Short gaps can still happen when Wi-Fi stalls, since Relay keeps the delay low rather than buffering for them.
- **PC audio plays on the phone without a question on the phone.** The request comes from a PC you paired, and it shows on the phone with a Stop button.

The [changelog](docs/CHANGELOG.md) lists more for each release.

## License

Licensed under either of [Apache License 2.0](License/LICENSE-APACHE) or [MIT](License/LICENSE-MIT), at your option.
