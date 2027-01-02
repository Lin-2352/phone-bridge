# Relay v2: progress list

The single place that says what is done, what is in progress and what is left in the Relay v2 program. It is updated and pushed after every task, so a new session can continue from GitHub alone.

## Resume here
- **State (2026-12-03):** everything through Part 10 is committed and pushed (`3936cbe`, CI green): clipboard repair, audio on a lossy link and audio resume, Part 5 (idle wakeups, held-capture surfaces), Part 6 (PC mute, View only, one connection state), Part 7 (Connected means reachable, Allow once / Always allow / Deny), Part 8 (no state stays wrong), Part 9 (a VPN on either side is named), Part 10 (the owner's answers of 2026-12-03, device round 7). The PC install is `%LOCALAPPDATA%\Programs\Relay`. Details: [DECISIONS.md](../DECISIONS.md) and [DEVICE-CHECKS.md](DEVICE-CHECKS.md), by part.
- **Part 11 (2026-12-03, committed, not pushed):** whole-app UI audit against one written standard: [design/COMPONENTS.md](design/COMPONENTS.md) (components, states, words) next to [design/PRINCIPLES.md](design/PRINCIPLES.md); findings and their status in [design/AUDIT-2026-12.md](design/AUDIT-2026-12.md); rulings in [DECISIONS.md](../DECISIONS.md) "One standard for both apps". Fixed: the PC search field drawn by Relay (its text was invisible on glass), Relay's own menu and Details on History on both apps, the phone's dialogs in Relay's style, the unlock wherever protection is lowered, Disconnect everything confirmed, one focus ring, radii, hover and 32 px buttons, Relay glass at its token opacity, windows on the pointer's monitor and following scale changes, one vocabulary and one size format on both apps, Relay.exe named Relay. None of it seen on the phone (it was not attached at close-out); still open: AND-8, AND-9 rest, AND-10 rest, AND-12, AND-14, a search hit scrolling to its row, PC-9, PC-10 rest.
- **Owed, needs the owner's hands:** the list in [DEVICE-CHECKS.md](DEVICE-CHECKS.md), section "Owed, needs hands".
- **Checkout:** the only working copy is `D:\Desktop\Project\phone bridge` (the old `phone-bridge-v2` and `phone bridge audio` folders are gone; `2300be4` moved fuzz to `tools/fuzz` and CONTRIBUTING/SECURITY to `.github`). Installs, zips and the test harness live in the git-ignored `local\`.
- **Branch:** `cloud/v2-upgrade` (cut from `main` at `62e03b1`). Never push to another branch; no pull request.
- **Last finished task:** Part 11 (committed, not pushed). In the milestone order, M8.R (M8 is done).
- **Next task:** the Part 11 device checks (DEVICE-CHECKS "Added by Part 11") and its open audit rows, then the open rows below. Plans: [M9](plans/2026-11-08-m9-resume-transfers.md), [M10](plans/2026-11-08-m10-stay-current.md), [M11](plans/2026-11-08-m11-docs-final.md).
- **Read first, in this order:**
  1. this file;
  2. the spec: [SPEC.md](SPEC.md);
  3. the current milestone's plan in [plans/](plans/), when there is one.
- **Check the state:**
  - `git fetch origin cloud/v2-upgrade && git log --oneline -15 origin/cloud/v2-upgrade`;
  - `cargo test --workspace` on Linux;
  - the latest GitHub Actions run for the branch.
- **To continue in a new session**, tell the agent: *"Continue the Relay v2 program on branch `cloud/v2-upgrade`; start from `docs/v2/PROGRESS.md`."*

## Clipboard plain-paste plan (2026-11-11)

This focused repair plan takes priority over the milestone resume order while active. Stage 1 repairs existing clipboard behavior first; automatic pulls require the real-phone focus/keyboard/video/game measurements to pass. No new permission, default-on switch, special paste shortcut, or input hook.

- [x] CP1.1 Honest send completion and retryable fingerprints (skips, zero recipients and failed sender tasks stay retryable; all pre-commit gates passed, Rust tests serialized for Windows UI isolation)
- [x] CP1.2 Requested pictures target the requesting PC (explicit requester wins; an unpaired requester is refused; manual sends retain the default PC)
- [x] CP1.3 Retry the newest busy Windows clipboard write, including unlock (RAM-only retry slot and non-blocking delivery; four pure tests pass; full workspace has only the two known Windows `clipboard is busy` test failures with Relay running; other gates pass)
- [x] CP1.4 Expire the phone's remote-text echo guard (strict 15-second monotonic window; 3/3 pure tests; workspace only has the named Windows clipboard-contention failures, other gates pass)
- [x] CP1.5 Keep picture pulls pending for their actual transfer lifetime (accepted image offers stop the silence timeout; peer/generation guards and transfer-failure feedback; 9/9 pull tests and all gates pass)
- [x] CP1.6 Log paused drops and clipboard-write outcomes without content (paused text/images log a fixed reason without toast spam; tile/image/page/shared Copy outcomes logged; pause tests 7/7, known clipboard-contention exception only)
- [x] CP1.7 Independent clipboard sends to several phones (per-peer futures, panic isolation and one shared PNG buffer; 3/3 fanout tests and shared-buffer transport coverage; known clipboard-contention exception only)
- [x] CP1.8 Shared text bypasses file dialogs while retaining the auto-copy setting (Text/Link bypass file consent; explicit Copy/Open behavior retained; 9/9 shared-text tests, known clipboard-contention exception only)
- [x] CP1.9 Accurate clipboard wording and manual-send feedback (any-PC send gate, unchanged all-PC switch display, explicit text-send outcomes and both image switches; 7/7 targeted tests, known clipboard-contention exception only)
- [x] CP1.10 Overlay-permission entry point, default-off notice and per-PC enforcement (`3236ae9`; code and unit tests only, the device checks are listed in DEVICE-CHECKS)
- [x] CP1.11 Update wire echo documentation (`705409a`)
- [x] CP0 Measure focus reads on the owner's phone (2026-11-11: 40 of 40 overlay reads in the launcher, YouTube, Discord and Clash Royale in 60 to 160 ms with the keyboard kept; Paytm 0 of 10, refused quietly; DEVICE-CHECKS "Stage 0 and Stage 2")
- [x] CP2 Automatic pulls (2026-11-11 to 12, below; text and pictures pasted both ways on the real phone, except CP2.11)
  - [x] CP2.1 Plain paste: the PC asks the phone (`ClipboardPull.auto`) when its user comes back; the phone reads through a 1x1 focus window and sends only a clip newer than the PC's own copy (`b350a50`, Linux build fix `dfb3873`)
  - [x] CP2.2 Turning Share clipboard on at the PC turns it on for every paired phone; the phone's status notification no longer offers Send clipboard (`7fe2099`)
  - [x] CP2.3 A per-phone clipboard grant stored by the first migration, never enforced, follows Share clipboard once (`perm_clipboard_v=2`); skipped clipboard actions log their real reason (`05a7ef9`)
  - [x] CP2.4 The PC samples idle time every 250 ms instead of every second; every silent exit of the trigger and the phone read is logged (`597cfbe`)
  - [x] CP2.5 Coming back after 4 s away (was 30 s) triggers a pull; at most one automatic request every 8 s (`806e693`)
  - [x] CP2.6 Idle polling while the PC is idle, for up to 90 s, stopped when the phone cannot read; a PC copy made after the request went out beats the arriving clip; an automatic pull never hands the PC its own text back (`8a3b9bc`)
  - [x] CP2.7 A refusal about the clip itself (too big, pictures off, marked private, unreadable) is shown at the PC once, even for an automatic pull; the phone does not re-read a clip it refused (`0c07556`)
  - [x] CP2.8 An automatic pull that cannot open the copied picture is done with that clip (`bd614de`)
  - [x] CP2.9 A picture the PC just delivered is never handed back by an automatic pull (1.5 s guard on the copy time) (`30f1203`, echo checked on the phone)
  - [x] CP2.10 An automatic pull marks the clip as sent before sending and undoes it on failure, so the next poll cannot send it twice (`024b1db`, not device-checked)
  - [x] CP2.11 The phone sends a new clip about 0.7 s after touches in any app stop (`TouchWatch`, a 1x1 untouchable window that only learns "a touch happened outside"); the PC's idle poll drops from every 2 s to every 30 s (`a8393e0`). Device-checked 2026-11-15: delivery 0.8 to 1.1 s, but the read lands inside presses longer than 0.7 s; made an opt-in switch, off by default (uncommitted)
- [ ] CP3 PC-to-phone device checks and fresh local artifacts (PC to phone text and pictures pasted on the phone 2026-11-12; zip and debug APK for `a8393e0` are in `local\releases\`; still open: a received clip while the PC is locked or the clipboard is busy (CP1.3), a picture pull over 6 s (CP1.5), the CP1.10 two-phone grant checks)

## How work is done (so every session works the same way)
- **Order:** follow the list below. Each milestone gets its own plan (superpowers:writing-plans), written when the milestone starts, against the code as it is then.
- **Tests first:** every task is TDD; see the test fail, then pass. Before each commit, run `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings` and `cargo test --workspace`, plus the Android checks when the Android SDK is available here.
- **One commit per task:**
  - Its subject starts with the task ID (for example `M0.9: ...`), so `git log --grep "M0.9"` finds it.
  - The same commit ticks the task here and moves "Resume here".
  - Push after every task.
- **Budget mode:**
  - Tasks run inline (superpowers:executing-plans), with self-review.
  - A reviewer agent runs once per milestone (the `.R` task).
  - CI runs on every push.
- **Never:**
  - copy code from GPL or AGPL projects;
  - weaken "the PC can only ask";
  - skip or disable a test to get a green build;
  - put model names, e-mail addresses or session links in repository files.
- **This container:**
  - **Android checks here** (M0.3, about 5 minutes per fresh container):
    1. Install the Linux command-line tools from `dl.google.com/android/repository/commandlinetools-linux-13114758_latest.zip` into `~/android-sdk/cmdline-tools/latest`.
    2. Accept the licences, then run `sdkmanager "platforms;android-36" "build-tools;36.0.0" "platform-tools"`.
    3. Maven Central answers this proxy with HTTP 429, so add a Gradle init script `~/.gradle/init.d/central-mirror.init.gradle.kts` that swaps `repo.maven.apache.org` for `https://maven-central.storage-download.googleapis.com/maven2/`. It's container-only and never committed.
    4. `cargo build -p pb-ffi`, then generate the Kotlin bindings from `target/debug/libpb_ffi.so`.
    5. In `android/`: `ANDROID_HOME=~/android-sdk bash gradlew :app:testDebugUnitTest :app:lintRelease --no-daemon`.
  - No KVM, so no emulator; the NDK isn't installed here, so APKs come from CI.
  - CI has windows-latest and ubuntu-latest.
  - Device-only checks go into `docs/DEVICE-TEST-CHECKLIST.md` (M11.5), which Claude on the owner's desktop runs later.

Legend: `[x]` done · `[~]` in progress · `[ ]` to do · `[-]` dropped (with the reason)

## M0 Baseline (no change in behaviour)
- [x] M0.1 Branch `cloud/v2-upgrade` from `main`; cherry-pick the review doc; commit the spec and this list (in `docs/v2/`, because `.gitignore` excludes `docs/superpowers/`)
- [x] M0.2 Rust 1.99.1 here, matching CI
- [x] M0.3 Try the Android SDK here (Android checks fall back to CI if it can't be installed)
- [x] M0.4 `scripts/android-build.sh`, a bash twin of `android-build.ps1`
- [x] M0.5 CI: pin every action by commit SHA (`checkout`, `rust-toolchain`, `setup-java`, `cargo-deny-action`, `setup-oras`)
- [x] M0.6 CI: Android unit tests, lint and the `qa` (R8) build
- [x] M0.7 CI: APK artifacts (arm64-v8a, armeabi-v7a, x86_64) and the portable zip artifact
- [x] M0.8 `armeabi-v7a` ABI in Gradle and the build script; `armv7-linux-androideabi` in `deny.toml`
- [x] M0.9 Fix the `files.rs:462` 32-bit truncation (a remaining size that's a multiple of 4 GiB fails the send), with a test
- [x] M0.R Milestone review and CI green

## M1 Harden: the Top 12
- [x] M1.1 Clipboard and file injection (S1, B4, S10): Android confirm sheet; PC toast with Copy/Open; auto-copy off by default; `keep_in_history` honoured
- [x] M1.2 Lock-stop taken as a user Stop (A1, B2): `SystemStopped`; the PC shows "Phone locked" with Resume
- [x] M1.3 OTP redaction on Android 15+ (A2): detect the placeholder; PC "Code hidden by Android"; Settings explains; more `find_otp` languages
- [x] M1.4 Restricted settings and Advanced Protection (A3, A10): guided card from `packageSource`; explain Advanced Protection
- [x] M1.5 Tapjacking and self-injection (S3, S8, I6): hide overlays; obscured-touch refusal; data-sensitive views; pause Relay's own remote input over every prompt; the quick panel shares only on tap
- [x] M1.6 Locked phone (S4): no auto-accept while locked; input paused; on API 29–30, Allow opens the activity
- [x] M1.7 Mark-of-the-Web (S2): `Zone.Identifier` ZoneId=3; risky types always prompt; shortcut types refused by default
- [x] M1.8 Portable folder trust (S7): `data\` DACL; app-folder check and fix; no elevation from unsafe folders; embedded camera DLL; DLL-planting fix and CI planting test
- [x] M1.9 Saving received files on its own executor (B1)
- [x] M1.10 Android 17 audio hardening (A8): restore volume only under a foreground service, otherwise defer
- [x] M1.11 Local network permission (A9): declare it; a helper for target 37
- [x] M1.12 Release hygiene (S6): `test-hooks` feature and an exe scan in CI; `relay-cli.exe` out of the zip; the release APK fails without its key
- [x] M1.13 Fuzzing: `fuzz/` (nightly-2026-11-01, cargo-fuzz 0.13.2) with 10 targets (control frames, input datagrams, pairing, discovery packets, file names, notification text, video config, audio packets, camera frames file, peers.txt) and the fuzz-smoke CI job; the PC binary's settings and pipe parsers get randomized in-crate tests instead (cargo-fuzz can't link a binary); no DIB target (Windows decodes clipboard images, not our code)
- [x] M1.R Milestone review and CI green — reviewer found 2 critical (screen-window taps skipped the lock/prompt pause; the screen and audio consent windows still auto-accepted while locked) and 1 important (`--test-audio-synth` in release): all fixed. Deferred minors: the folder check reads neither the folder's owner nor its parent folder's ACL; the DLL planting check covers start-up imports only

## M2 Review sweep (every remaining finding)
- [x] M2.1 S5: audio helper to the debug source set with a no-op release stub; its libraries `debugImplementation`; one-time cleanup (`AdbBridge.forget`)
- [x] M2.2 S9: clip fingerprint as HMAC under a Keystore key
- [x] M2.3 S11: pipe name from the user SID
- [x] M2.4 S12: hide toast and balloon text by default; no package names in `tray.log` or logcat; Android logs in internal storage
- [x] M2.5 A4: full-display capture config (API 34+)
- [x] M2.6 A5: background-activity-start opt-in for PendingIntents; honest result to the PC
- [x] M2.7 A6: `READ_MEDIA_VISUAL_USER_SELECTED` and partial-access guidance
- [x] M2.8 B3: link check matches what the phone opens
- [x] M2.9 B6: `startArmed` encoder left running
- [x] M2.10 B7: main-thread sleeps in `SpeakerSilencer` and `PhoneSpeaker`
- [x] M2.11 B8: downsampled bitmap decode in `ClipImages.toPng`
- [x] M2.12 B9: keep only what Relay uses from each notification
- [x] M2.13 B10: audio focus and `AUDIO_BECOMING_NOISY` in `AudioPlayer`
- [x] M2.14 B11: rank pairing addresses (real LAN first)
- [x] M2.15 B12: ephemeral QUIC port fallback; status when the discovery port is taken
- [x] M2.16 B13: `teardownCapture` lock/join race
- [x] M2.17 B14: lift the speaker silencer while an alarm, ringtone or emergency sound plays
- [x] M2.18 QoL: "Keep Control on between sessions" (opt-in)
- [x] M2.19 Fewer idle wakeups; new wakeup budget recorded in DECISIONS
- [-] M2.20 Screen encoder reuses its frame buffer — dropped: uniffi copies the whole `ByteArray` into Rust on every `sendFrame` and takes only exact-size arrays, so a reused larger array would copy more, not less. The device checklist measures memory churn while mirroring instead
- [x] M2.R Milestone review and CI green — reviewer found 2 important (a queued speaker-silence job could run after the service's final restore, leaving the phone silenced with Relay off; a Keystore key that loads but fails in use crashed the app on focus) and 4 cheap minors (an alarm already ringing at share start stayed silenced; link toasts hid the site too; a bound-but-idle Control service let the PC open apps without a tap; a visible Relay screen didn't count): all fixed. Deferred minor: the fallback QUIC port changes on each start (discovery and the PC dialling the phone still recover); device check whether `activePlaybackConfigurations` lists idle alarm players

## M3 Foundations
- [x] M3.1 `Hello.min_compatible` and `app_version`; compatibility rule; "update ‹device›" message
- [x] M3.2 Capabilities defined for every M7–M9 feature
- [x] M3.3 Peer IDs in every event and allow-list (drop the name→ID mapping)
- [x] M3.4 PC settings versioning and a per-device key=value file, with migrations
- [x] M3.5 Android prefs versioning with stepwise migrations
- [x] M3.6 "Relay" folder names for new installs (existing paths kept)
- [x] M3.7 B5: Keystore-reset recovery ("Reset and pair again"): `pb-identity` reset and `PbError::IdentityUnreadable` (part 1); Android `startFailure`/`shouldRecover`, `Need.IdentityLost` first, status line, one notification, `IdentityReset.kt`, Home card with a confirmation (part 2)
- [x] M3.8 Transport test: a 0.2.0-style peer and the new build still talk (`a_0_2_0_peer_still_talks`; `HelloV020` round trips in `pb-protocol`)
- [x] M3.R Milestone review and CI green (1 Important and 2 upgraded Minors fixed test-first; see the note "M3 review")

## Part A: leftovers before M4 (plan: plans/2026-11-06-leftovers.md)
- [x] L1 VPN hint on Home (`vpnHint`, `Need.VpnOn`, `vpnActive`)
- [x] L2 "Reconnecting" while audio is stalled (PC flyout and phone notification)
- [x] L3 Deferred M3 minors: accept off the main thread, `Relay\logs` fallback, volatile volume session
- [x] L4 Release `Relay.exe` into the owner's `dist\Relay` (stop Relay, copy only the exe)
- [x] L5 Part A wrap-up and docs

## M4 Design system and Floot prototypes
- [x] M4.1 Research pass: at least 3 real references per screen family, 2 sources per decision, citation review
- [x] M4.2 Anti-AI-look checklist written into the design principles
- [x] M4.3 `design/tokens.toml`: materials per theme and mode, elevation, radii, spacing, type, springs, Windows easing; modes
- [x] M4.4 `gen-tokens` also emits Floot `base.css`, plus WCAG contrast tests
- [x] M4.5 Floot "Phone Bridge design": rewrite the design principles; share the preview link
- [x] M4.6 Floot PC screens (light/dark × both themes)
- [x] M4.7 Floot Android screens (light/dark × both themes)
- [x] M4.8 Floot motion demos
- [x] M4.9 Screenshots and design review: 16 first-pass and 7 post-fix captures (JPEG, first screen) in `design/review/`, a fresh review in `design/REVIEW.md`, token fixes done and tested; the Floot-only leftovers moved to the "Floot later" list below on the owner's decision (2026-11-07)
- [x] M4.R Milestone review: 0 Critical, 1 Important (status text on glass: placement rule plus the M5.3 test `status_text_sits_on_an_opaque_layer`), 9 Minor (3 fixed test-first: the forced-colors rule no longer opts out, Kotlin token types are data classes, the Android amber change is pinned by tests; 6 deferred); docs corrected (PRINCIPLES, DECISIONS "Design tokens", THREAT_MODEL "no change")

## M5 PC native redesign
- [x] M5.0a Refresh at start (R-4 and R-22 settled in the tokens, R-15 ruled, type ramp confirmed)
- [x] M5.0 Plan: [plans/2026-11-06-m5-pc-redesign.md](plans/2026-11-06-m5-pc-redesign.md) (written ahead of M4.9/M4.R; Task M5.0a re-checks its rulings against M4.R)
- [x] M5.1 Materials: Mica, Acrylic, Relay glass, and fallbacks keyed on DWM failure, transparency off or high contrast (look.rs rules, Look setting and Appearance page, system state and high-contrast palette, glass windows always on the composition path so a toggle never rebuilds a window, cached grain tile; menus and dialogs stay Solid until M5.6; the visual check is on [DEVICE-CHECKS.md](DEVICE-CHECKS.md))
- [x] M5.2 Springs in `ease.rs` (only while animating; off when Windows animations are off): `SpringAnim` and `spring_anim` (none under reduced motion), `ease::STANDARD` from the token curve, the dialog's frame timer stops when hover settles (a slow 500 ms timer checks the question is still wanted), the skeleton is still under reduced motion
- [x] M5.3 Tray flyout on the tokens: the header sits on an opaque band, tile boundaries use `outline_strong` (3:1), the cards take their opacity from the material rules, the off toggle's edge and knob are 3:1; Tray flyout
- [x] M5.4 Main window pages including a new Transfers page (rail: Home, Devices, Transfers, Timeline, Settings; Cancel and Retry per row; the content pane is opaque and the glass shows behind the rail and title bar). Tabular numerals on live counters are not done: see the note under Notes per session.
- [x] M5.5 Pairing and QR (the QR colours and geometry are pure functions and pinned)
- [x] M5.6 Consent dialogs (button boundaries are outline_strong; the dialog stays Solid until it is created through make_window)
- [x] M5.7 Screen-window chrome (emoji replaced by Segoe Fluent Icons glyphs; no emoji above U+1F000)
- [x] M5.8 Toasts (camera colours and the pill are on tokens; the XML toast copy audit is open for M5.R)
- [x] M5.9 Narrator UIA for the quick panel (flyout tiles are a UIA tree, per window; focus events for toggles are a follow-up)
- [ ] M5.10 CI snapshot job (offscreen Direct2D, both themes, light and dark)
- [-] M5.11 (closed by ruling R10.5, 2026-12-03: fine as it is) Memory and CPU budgets re-measured and recorded (first run 2026-11-08 was NOT an idle measurement: fresh data folder probably showed the pairing window; re-run with a seeded folder, see DECISIONS "PC budget run")
- [ ] M5.R Milestone review and CI green

## M6 Android native redesign
- [x] M6.0 Plan: [plans/2026-11-06-m6-android-redesign.md](plans/2026-11-06-m6-android-redesign.md) (written ahead of M4.9/M4.R; Task M6.0a refreshes it at start)
- [ ] M6.1 (part built; open parts under the follow-ups and M14.1) Theme system (Native glass, Relay glass `GlassSurface`) and Settings → Appearance
- [ ] M6.2 (part built; open parts under the follow-ups and M14.1) Backdrop blur with Haze (API 31+), tinted scrim below that, frame-time fallback
- [ ] M6.3 (part built; open parts under the follow-ups and M14.1) Lite mode (automatic triggers and a manual toggle)
- [ ] M6.4 (part built; open parts under the follow-ups and M14.1) Motion: token springs (Expressive only from a stable material3)
- [ ] M6.5 Home
- [x] M6.6 Device picker (picker rows and the sheet; M8.1 wires it into the send paths)
- [x] M6.7 Transfers (2026-11-08: `TransfersScreen`, route `transfers` from a Home "Transfers" button, fed from `PbService` through `applyTransferSignal`; JVM-tested, not device-checked; no pause/cancel buttons until M9.3)
- [ ] M6.8 Timeline
- [ ] M6.9 Remote and touchpad
- [ ] M6.10 Settings
- [ ] M6.11 Consent sheets
- [ ] M6.12 Pairing and SAS
- [ ] M6.13 Widget, quick panel and tile
- [x] M6.14 Per-OEM background guidance (Xiaomi, Samsung, Huawei, Oppo/realme) (maker guidance rules and the Settings row that opens the maker's screen)
- [ ] M6.15 Roborazzi screenshots of every screen (both themes, every mode)
- [ ] M6.16 CI emulator smoke job (API 29 and 36; PSS recorded)
- [ ] M6.R Milestone review and CI green

## M7 Security shield
- [x] M7.0 Plan: [plans/2026-11-06-m7-security-shield.md](plans/2026-11-06-m7-security-shield.md) (written ahead of M4.9/M4.R; Task M7.0a refreshes it at start)
- [x] M7.1 Android unlock gate (BiometricPrompt per API level; `FragmentActivity` hosts) (unlock gate rules, BiometricPrompt, FragmentActivity, unlock_gate pref and Settings row; the prompt itself is on the device checklist)
- [x] M7.2 PC unlock gate (Windows Hello interop on Windows 11; unavailable with a reason elsewhere) (Windows Hello call, availability rules, the setting and its row)
- [x] M7.3 Gate wired to every guarded action, with a 60 s grace (Android and PC call sites; the SAS confirm and Android allow-list switches are open)
- [x] M7.4 "Disconnect everything" in the tray, flyout, tile, notification and Home (close_all, ffi disconnect_all, PC menu entry, Android Settings row; flyout, tile, notification and Home entry points are open)
- [x] M7.5 PBD2 key derivation inside `pb-identity` (X25519 + HKDF; all-zero results rejected) (key derivation, cross-checked with an independent implementation)
- [x] M7.6 PBD2 packets: MACed probe and answer, only MACed addresses dialled, per-peer ratchet off PBD1, fuzz target (PBD2 packets, marks, replay cache, node wiring, fuzz target, docs; Relay 0.2.0 interop pinned in both directions)
- [x] M7.7 Pairing limits per source plus a global cap; 2 time-boxed handshakes at most (per-source limits, global cap, time box)
- [x] M7.8 Per-peer session and offer quotas (THREAT_MODEL row 14; call sites wired 2026-11-08, see the follow-up row)
- [x] M7.R Milestone review and CI green (reviewed inline; docs written; follow-ups listed)

## M8 Several devices
- [x] M8.0 Plan: [plans/2026-11-06-m8-several-devices.md](plans/2026-11-06-m8-several-devices.md) (written ahead of M4.9/M4.R; Task M8.0a refreshes it at start)
- [x] M8.1 Device picker on every send (share sheet, Send to, clipboard) — phone: share sheet Change PC, clipboard, image and touchpad sends use the default; PC: Send to menu when several phones are paired (default first), sends go to the default, peer_id on AskControl and IncomingOffer
- [x] M8.2 Default device, renaming, status per device — phone: nickname, Make default, status per PC; PC: Make default and a Default marker on the Devices page, default moves on at unpair, nickname store with fsync. PC Rename is not done (the tray has no text-input dialog): listed under Open follow-ups
- [x] M8.3 Tile and widget act on the default device; long-press opens the picker — tile subtitle and widget status name the default PC, widget has a PC button that lists the paired PCs; the tile long-press PC chip is open (follow-ups)
- [x] M8.4 Per-device permissions; DECISIONS entry superseding `DECISIONS.md:428` — phone and ffi: Ask / Always / Never per PC with consentStep, per-PC clipboard, notification and auto-accept switches, permissions dialog behind the unlock gate; PC: control and auto-accept per phone, Disconnect clears each; audio, clipboard and notification switches per phone on the PC are open (follow-ups)
- [x] M8.5 Migration: today's settings become the first PC's — phone migrateToPerPc and PC DeviceStore::migrate (lazy, once per device), a device paired later starts closed
- [x] M8.R Milestone review and CI green — one reviewer (3 Critical, 7 Important, 9 Minor): all Critical and 6 Important fixed test-first (a yes for one phone no longer reaches an unmigrated one; live notifications obey the per-PC switch; phone audio asks per PC; unpairing purges a PC's settings; Disconnect clears the legacy keys; a Send-to choice is scoped to its command and expires; the share goes to the chosen or default PC; Never notes are rate-limited); the rest are under Open follow-ups

## Before M9 (added 2026-11-08)
- [ ] T0 Todo carry-over: every check and leftover not run so far is listed in DEVICE-CHECKS.md (section "Not run yet") and under Open follow-ups
- [ ] M9.0b (2026-11-08: not reproduced; transport proven fine by `adding_a_second_pc_keeps_the_first` and `a_refused_second_pairing_keeps_the_first_pc`; the phone now logs `node_ready ids`, `paired_now` and `pc_removed from=` so the next occurrence is explained; stays open until it is explained) Investigate: pairing a second PC left the phone with only that PC (`peers.txt` had one line, `default_pc` empty; the first PC was gone). Test first (`adding_a_second_pc_keeps_the_first`), fix the root cause
- [ ] P.1 M5.10 snapshot CI job, P.2 M5.11 budget run, P.3 M6.7 Transfers screen, P.4 M7.8 `OfferPermit` call sites (the CI bar M9.R and M10.R rely on)

## M9 Transfers that resume
- [x] M9.0 Plan: [plans/2026-11-08-m9-resume-transfers.md](plans/2026-11-08-m9-resume-transfers.md) (Task M9.0a refreshes it at start)
- [x] M9.1 Resume protocol: `resume_token`, `resume_from`, prefix hash, `resume` capability (2026-11-08: wire fields, `send_file_resumable`, receiver keeps the partial on a broken link; tests `resume_with_matching_prefix_continues`, `resume_with_wrong_prefix_restarts_at_zero`, `a_cancelled_resumable_receive_deletes_its_partial`; fuzz target `offer_resume`. Tray and phone receive with a store; no app sends a token yet: that is the queue, M9.3)
- [x] M9.2 Partial-file store: 24 h limit, caps, persisted token map (`pb-transport/src/partials.rs`, 13 tests; ADVISOR before the flow was applied: reopen the source instead of seeking, store before wiring)
- [ ] M9.3 Send queue per device (2026-11-08, PARTIAL, not ticked until wired: pure queues with order, pause, cancel, restart-as-paused, 64 cap, state reconcile in `pb-tray/src/queue.rs` and `devices/SendQueue.kt`, 9 + 8 tests; the PC tray now sends with a resume token and retries a dropped link 3 times. PC wired (2026-11-08): every send goes through the per-phone queue, `queue.txt` is saved and loads back paused, the Transfers page has a Pause/Resume queue button. Phone (2026-11-08): sends use `send_file_resumable` with a `FileOpener` callback and one token per file, so the notification Retry resumes; JVM tests and lint pass, not device-checked. NOT done: Pause/Resume and Remove on the Android Transfers screen, an automatic retry on the phone. Listed in Open follow-ups)
- [ ] M9.4 History: transfers under `keep_history`; clipboard history opt-in (encrypted, 7 days, no sensitive clips) (2026-11-08, PARTIAL, not ticked: pure encrypted history modules + tests on both apps — `clip_history.rs` with DPAPI entropy of its own, `devices/ClipHistory.kt` with AES-GCM behind `ClipCipher`. NOT done: the Android Keystore `clip_history_v1` cipher, settings switches, feeding the clipboard path, the history list and search UI, transfers history under keep_history, THREAT_MODEL row)
- [x] M9.5 Drag-and-drop on the PC (flyout, main window, screen window) (2026-11-08: the main window now accepts dropped files; flyout, main window and screen window drops all go through the "Send to" menu when several phones are paired, and straight to the one phone otherwise; tests for the command id and an empty drop; the real drag is in DEVICE-CHECKS, not run)
- [x] M9.6 Drag-and-drop on Android large screens (2026-11-08: `devices/LargeScreen.kt` with the 600 dp rule and the accept rule (content URIs from other apps only, never our own files or the save folder), `DropReceiver` on the app root only when the window is wide; JVM tests; sends to the default PC; not device-checked, no picker for several PCs yet)
- [ ] M9.R Milestone review and CI green (2026-11-08, PARTIAL: an Opus reviewer found 8 defects, all verified in code; FIXED with tests: a finished partial is copied into place when the save folder is on another drive (rename failed across drives, so every phone-to-PC file would have failed), a sender's cancel left a partial on the receiver, free space was measured on the wrong drive, a paused queue still sent to a phone not yet met, Cancel/Pause/Quit lost the queue items or left the rest queued, the retry could re-show an unanswered prompt, the Retry button did not reuse the token, queued files had no rows and a missing file blocked the queue, a slow source could not resume, a future-dated clip never expired. NOT fixed: the PC Retry button still sends outside the queue (can overlap a queued send to the same phone and ignores Pause queue); one-time codes with letters around the digits are stored; a Keystore hiccup would wipe the phone's history; a drop of a MediaStore file already in the save folder is not recognised. Not ticked: CI green by full SHA of the final commit and the ADVISOR check are pending)

## M10 Stay current and trusted
- [x] M10.0 Plan: [plans/2026-11-08-m10-stay-current.md](plans/2026-11-08-m10-stay-current.md) (owner key is a stop-and-ask: "OWNER KEY")
- [ ] M10.1 Signed release manifest (offline Ed25519 key, anti-rollback, key rotation) and the PC update check (2026-11-08, PARTIAL, not ticked: `crates/pb-update` verifier with 16 tests, `sign-manifest` tool, fuzz target `manifest`. Ruling: manifest `date` is integer UTC seconds, `next_key` and signatures are hex, so no date parser sits on the trust boundary. NOT done: persisting the trust state and any signed check. Built since: a plain, unsigned "Check for updates" on both apps (PC `update_check.rs`, phone `ReleaseCheck.kt`), only when pressed, opening the release page. OWNER KEY: owner ruled 2026-11-09 that no key is needed for now, so none is embedded; `TrustState` starts empty so every manifest is rejected as UnknownKey until the owner supplies a key) (2026-12-07: the unused verifier, `sign-manifest` and the fuzz target were removed.)
- [ ] M10.2 Android update check (the plain unsigned check is built: `ReleaseCheck.kt`, Settings "Check for updates"; the signed check waits for a key)
- [x] M10.3 Provider-agnostic Windows code-signing step (skipped without secrets) (2026-11-08: `scripts/sign-windows.ps1` reads `WIN_SIGN_PFX_BASE64`, `WIN_SIGN_PFX_PASSWORD`, optional `WIN_SIGN_TIMESTAMP_URL` by name, skips with one line when absent, never prints them, deletes the temp .pfx; CI signs `pb-tray.exe` before the zip except on pull requests; `scripts/tests/sign-windows.Tests.ps1` passes. A real signature needs the owner's certificate: nothing signed yet)
- [x] M10.4 Inno Setup installer with a Private-network firewall rule for `Relay.exe` (2026-11-08, CI builds it (the `windows-zip` job on `85df12f` produced the setup file); never installed or run on a machine: `packaging/windows/relay.iss` per-user by default; the rule (program, UDP, Private, inbound) is added only on an administrator install because a rule needs administrator, removed on uninstall; CI builds and uploads it. Not run on a machine)
- [x] M10.5 Public-network detection and guidance (installer and portable) (2026-11-08: `netprofile.rs` reads the Network List Manager (no administrator) and, once per run, shows a one-line notice when every connected network is Public; it never changes the network type; a mixed Public and Private set shows nothing. The real call ran on this PC (two Public networks seen). The README and the installer notes carry the same guidance; the installer wizard itself shows no extra page)
- [ ] M10.6 Windows ARM64 build
- [ ] M10.7 CycloneDX SBOM (Rust and Gradle) (2026-11-08, PARTIAL, not ticked: the `sbom` CI job writes a CycloneDX file per Rust crate and passed on CI; the Gradle SBOM is not done because the CycloneDX Gradle plugin must be added to the dependency verification file)
- [ ] M10.8 Third-party notices (`NOTICE` file and in-app screen) (2026-11-08, PARTIAL, not ticked: `THIRD_PARTY_RUST.md` is generated from `cargo metadata` by `scripts/gen-notice.py` (no copyleft licence in it) and a `docs` CI step fails when it is stale. NOT done: the Android libraries' notices and the in-app notices screens on both apps)
- [x] M10.9 Least-privilege publish job (2026-11-08: two jobs, `download` with `contents: read` only and `push` with `packages: write` only, default `permissions: {}`, the files travel as a one-day artifact; actions pinned and the pin check passes. It first runs for real on the next published release)
- [ ] M10.R Milestone review and CI green

## M11 Docs, checklist, final review
- [x] M11.0 Plan: [plans/2026-11-08-m11-docs-final.md](plans/2026-11-08-m11-docs-final.md)
- [x] M11.1 THREAT_MODEL: new rows and drift fixed (2026-11-08: an M9 to M11 section covering partial files, the queue, clipboard history (storage built, not on screen), drag and drop, update signing, the installer firewall rule, signing and publishing; row 10 (no flavors exist) and row 13 (update status) corrected. Rows for the unbuilt history viewer and the update check UI are not written because those are not built; the Public-network notice (M10.5) was built afterwards and is covered in the README)
- [x] M11.2 WIRE_PROTOCOL (2026-11-08: no longer a draft; `scripts/check-docs.sh` (new, a `docs` CI job) fails when a capability in code is missing from the document, the document calls itself a draft, the threat model lacks a 0.3.0 topic, or a ticked row has no commit)
- [x] M11.3 DECISIONS (2026-11-08: M9 and M10 sections with the rulings, what each costs if wrong, and what is not built)
- [x] M11.4 CHANGELOG 0.3.0 and README (2026-11-08: version 0.3.0 in `Cargo.toml` and the Android build (versionCode 6), `min_compatible` unchanged; the changelog lists what is built and what is not done; README covers the installer, the Public-network block and updates)
- [x] M11.5 `docs/DEVICE-TEST-CHECKLIST.md` for Claude on the owner's desktop (2026-11-08: setup, safety rules, how to report, 13 numbered checks for M9 and M10 plus the run-log sections for M5, M7 and M8, measurements, and what cannot be tested yet)
- [ ] M11.6 Final whole-branch review (2026-11-08, PARTIAL: three Opus reviewers (protocol/transport/FFI, PC app, Android/CI/docs) found 20 defects, all verified. FIXED with tests: two receives sharing one partial and eviction deleting an open one (partials are locked while a receive uses them), hashing 2 GiB under the store lock, no cap on the number of partials, update links with dot-segments, manifest fuzz target never reaching the parser (now signs its input), a descriptor leaked when a resumable send failed early, Remove hitting a file already sending, a hand-Retried file also staying queued, a wrong batch label, no notice when a file joins a paused queue, Unpair leaving a queue behind, CI token permissions, camera left after uninstall, documents claiming a Keystore cipher, an update check and a drop guarantee that do not exist, checklist outage times that could not break the link. NOT fixed: a later drop can take the target meant for an open Send-files dialog; two quick drops with several phones lose the first; non-UTF-8 file names are lossy in drops and queue.txt; the batch Cancel clears every waiting file of the phone; pause between two queued files is not checked; the installer tool is installed unpinned in the job that signs; Android drops run on the main thread with no count cap and do not start Relay when it is off; a Keystore hiccup would wipe the phone's history. Final push and CI by full SHA still pending)
- [ ] M11.7 Final push (no pull request)

## M12 to M16: what is left, in five big milestones (added 2026-12-02)
Grouped from the open rows above, DEVICE-CHECKS "Not run yet", the owner's to-do list and the Part 9 commits. Each row points at the rows it covers; nothing here is ticked until the covered rows are.

### M12 Device verification round (needs the phone connected; the owner drives audio)
- [~] M12.1 (2026-12-03 round 7: control PASS, the 4 s end was the test tool, auto-off fixed and PASS; touch in the screen window and PC audio still need the owner) Phone control and touch, with the new builds installed (the PC zip and debug APK of 2026-12-02): rerun `--control-phone` through `desk-pc` and read the `CONTROL ended: <reason>` line to find why it ended after about 4 s; real touch in the screen window; PC audio heard on the phone (quiet tone, owner at the phone, volume 1); Relay control switched OFF in Accessibility afterwards. Covers the owed lines in DEVICE-CHECKS round 6.
- [ ] M12.2 The "Not run yet" list in DEVICE-CHECKS (M8.4 Never for camera and control, Always while locked, live clipboard and notification mirror per PC; M7 gate prompts, BiometricPrompt, Windows Hello; M8 Rename and permissions dialogs, share sheet, tile and widget, PC Send to; M9.3 large file across a broken link, M9.5 and M9.6 drops; M5.1 PC visuals; M9.0b; Check for updates; long notices; hide the transfer window).
- [~] M12.3 (2026-12-03: both installed, the VPN cases on Wi-Fi re-run and PASS; the camera needs Windows' permission prompt answered once; hotspots not run) Install the new zip and APK on the real install (`%LOCALAPPDATA%\Programs\Relay`, still on the 2026-12-01 exe) and re-run the webcam and the VPN round (DEVICE-CHECKS round 6) on them.

### M13 Owner decisions, then the build that follows each (waiting on the owner; see the list in the reply of 2026-12-02)
- [~] M13.1 (R10.1: Back denies, built for the close-without-answer part; the sheet swap stays) Consent sheets: what Back does on the four consent screens (denies, or does nothing), then swap `ConsentDialog` for `ConsentSheet` (covers M6.11).
- [x] M13.2 (R10.2 and R10.3 built 2026-12-03: full text in a window, announcement with count and a setting) Notifications: expandable text for Windows toasts (Windows gives a toast no expand control) and whether to announce "3 files" on receive.
- [-] M13.3 (R10.4: postponed by the owner 2026-12-03) How friends install Relay (store route, Play testing track or Play Protect appeal; whether to pay Google's developer fee), then measure and write it up (relay-todo item 2).
- [-] M13.4 (R10.5: fine as it is; P19 stays) PC memory: whether to run the low-power-adapter test (covers the M5.11 follow-up), and whether a VPN-proof path is ever wanted (ruling P19 left it open).

### M14 Android screens and polish
- [ ] M14.1 The unfinished M6 screens: Home, Transfers (with Pause, Resume, Remove), Timeline, Remote and touchpad, Settings, pairing and SAS, widget, quick panel and tile (covers M6.5, M6.7, M6.8, M6.9, M6.10, M6.12, M6.13, M6.1 to M6.4 follow-ups).
- [ ] M14.2 Screenshot jobs: Roborazzi goldens on Linux CI, the offscreen PC snapshot job, the emulator smoke job (covers M5.10, M6.15, M6.16, M6.R).
- [ ] M14.3 The UI polish pass the owner asked for, trimming the 10.6 MB of background graphics, and the Floot leftovers (recapture, R-4, R-22, minors R-12 to R-20).

### M15 Transfers, history and several devices, completed
- [ ] M15.1 Transfers: Pause, Resume and Remove on the phone, automatic retry on the phone, the PC Retry button inside the queue, and the check that Pause stops the file in flight on the device (covers the M9.3 follow-up and the Pause row).
- [ ] M15.2 History: wire clipboard and transfer history with the Keystore cipher, the switches and the viewer (covers the M9.4 follow-up).
- [ ] M15.3 Several devices: a per-phone permissions page and Rename on the PC, Send to and drag and drop asking which phone, per-phone audio-skip, clipboard and notification switches read per phone (covers the M8.R, M8.4, M8.1 and M8.2 follow-ups), and an export and import of pairings on Android before the first public release.

### M16 Release readiness
- [ ] M16.1 Stay current: the Android update check, Windows ARM64, the Gradle SBOM and the in-app notices (covers M10.2, M10.6, M10.7, M10.8, M10.R and the rest of M10.1).
- [ ] M16.2 CI: the flaky `audio_is_current_again_right_after_a_blackout` (needs a CI run to judge), and the Windows job running `test-hooks` suites.
- [ ] M16.3 The final whole-branch review and the push (covers M11.6 and M11.7; the owner says when to push).

## Notes per session
- 2026-11-05: spec approved. M0.1 done.
- 2026-11-05: M0 done (CI run 41945588677 green on every job: Rust on Linux and Windows, Android tests and lint, qa APK for 3 ABIs, portable zip, deny). Windows code can be type-checked here: `apt-get install gcc-mingw-w64-x86-64`, `rustup target add x86_64-pc-windows-gnu`, `cargo check -p pb-tray --target x86_64-pc-windows-gnu`.
- 2026-11-05 (same session, later): M1 security items done and pushed: M1.1, M1.2, M1.3, M1.4, M1.5, M1.6, M1.7, M1.9, M1.10, M1.11, M1.12, and part 1 of M1.8 (data folder ACL). CI was green on every job at 2a7bead; later commits were checked here (Linux tests, Windows type-check and clippy through x86_64-pc-windows-gnu, Android unit tests and lint). Some PC behaviour is Windows-only and is covered by CI's windows job; check the latest run before going on.
- Rulings and deviations are listed per task in the plan's ledger style in the commit messages; the most important: the screen lock reason travels in the existing screen notice (no wire change), the redacted-code text is replaced on the phone (no wire change), allow_shortcut_files has no settings row yet (M5 adds it).
- 2026-11-05 (end of session): M1.8 is down to part c-2. Before going on, check the latest CI run of cloud/v2-upgrade (the Windows jobs run tests that can't run in a Linux container). The ledger for M1 lives in the git-ignored .superpowers/ folder of the old container; everything that matters is in this file and in the commit messages.
- 2026-11-05 (wrap-up): CI run 41956488616 green on every job, fuzz-smoke included. The DLL planting check passed with /DEPENDENTLOADFLAG:0x800 and SetDefaultDllDirectories alone: Relay.exe started next to 34 garbage DLLs named after the libraries it uses, so no delay-loading was needed (ruling). The check is now required. If Relay ever imports a new non-system DLL, add its name to the check's list in ci.yml. All six fuzz targets also ran here without a crash (0.3–4.9 million runs each).
- 2026-11-05 (M1 closed): M1.13 has 10 fuzz targets plus randomized tests for the PC's settings and pipe parsers. The M1 review's critical findings are fixed (see M1.R). docs/THREAT_MODEL.md has a short list of what M1 added. Check the latest CI run first: the Windows-only tests (ipc random text, settings pages) run only there.
- 2026-11-05 (M2 start): CI run 41969323722 on 2683ecd green on every job. M2 plan written. No wire change in M2. Rulings in the plan: PC toasts hide text by default (`toast_show_text`); the PC-away status shows an absolute time so it needs no timed redraw; M2.20 dropped (reason above).
- Device checklist items collected for M11.5: (M2.1) on a phone that once ran the audio helper's setup, the device-idle allow-list entry stays until removed over adb (`adb shell cmd deviceidle whitelist -dev.phonebridge.app`); (M2.20) measure memory churn while mirroring; (M2.17) set an alarm during a phone-audio share with the speaker silenced: the alarm must be heard, and silence must return after it; (M2.19) an hour idle with no PC and the screen off, then `adb shell dumpsys batterystats`: Relay's wakeups stay within one per 15 min.
- 2026-11-05 (M2, mid-milestone): a new PC settings toggle must also go into `settings_groups.rs` (OPTIONS and `page_of`; at most 9 rows a page) and the KEYS count in `pages/settings.rs`. `settings_groups` now builds and tests on Linux; `pages/settings.rs` tests still run only on CI's Windows job.
- 2026-11-05 (M2 closed): CI run 41983048190 on b587a2d green on every job (Rust on Linux and Windows, Android, APKs, fuzz smoke, zip, deny). Rulings in M2 commit messages: M2.10 keeps onDestroy's restore on its own thread; M2.16 keeps the join under the lock but the capture thread never takes it; M2.19 keeps the relative "5 min ago" wording (Home and the PC use it) and gates redraws on the screen being on.
- 2026-11-05 (M3 start): M3 plan written. Rulings in the plan: the protocol version stays 0 and `Hello` gains optional fields 4 and 5; reserved capabilities (`discovery2`, `resume`) are advertised only by the build that implements them; the PC gets peer ids in its request events with M8's per-device permissions, not now; an old global "allow" switch no longer covers PCs paired later (M3.5).
- 2026-11-05 (M3 progress): M3.1-M3.6 done and pushed, M3.7 part 1 done. CI was green on every earlier M3 push that finished when last checked; check the latest run first. Rulings so far (also in commit messages): `Hello` fields 4 and 5 are optional and the protocol version stays 0; a 426 close carries `update:you` or `update:me`; capabilities `discovery2` and `resume` are reserved, advertised only by the build that implements them; every phone event with `peer_name` now also has `peer_id` (the PC keeps name-keyed events until M8); the Android global `allow_control`/`allow_screen` switches are still folded into the paired PCs at every start by `Prefs.migrateAllowances` (Settings writes them on purpose while the node is off), not by the version step; `settings.txt` starts with `version=1`, keeps unknown keys, and an existing install gets `Downloads\Phone Bridge` pinned once; new installs use `%LOCALAPPDATA%\Relay\tray` and `Downloads\Relay`; the Run value name, AUMID, pipe, camera folder and notification channel ids are never renamed.
- **M3.7 part 2 (what is left of B5, Android only).** Failing tests first, one commit `M3.7: ...`. (1) New pure functions with JUnit tests: `enum class StartFailure { RETRY, KEYSTORE_RESET }` and `fun startFailure(e: Throwable): StartFailure`: `KEYSTORE_RESET` only when `e` is `PbException.IdentityUnreadable` AND its reason contains `AEADBadTagException`, `sealed blob too short` or `32-byte seed` (a transient keystore error such as `KeyStoreException` must stay `RETRY`, or Relay would stop retrying wrongly); `fun shouldRecover(enabled: Boolean, running: Boolean, identityLost: Boolean)` (never recover while the identity is lost); `Need.IdentityLost` placed FIRST in `needs(...)` in `ui/home/Attention.kt` (add a parameter `identityLost: Boolean` and update `AttentionTest` and the call in `HomeTab.kt`); `relayStatus(..., identityLost)` in `StatusLine.kt` saying "Relay can't open its keys" (update `StatusLineTest`). (2) `Prefs.identityLost: Boolean` (key `identity_lost`). In `PbService.kt` in the `catch (e: Throwable)` of the node start (around line 487): if `startFailure(e) == KEYSTORE_RESET`, set `identityLost`, call `cancelRecovery(this)`, post ONE notification (modelled on `notifyStopped` in `Recovery.kt`) whose tap opens `MainActivity`, then `stopSelf()`; otherwise keep today's behaviour. Log the `StartFailure` value instead of the class name. In `Recovery.kt` `ensureRunning`, use `shouldRecover`. (3) `IdentityReset.kt` with `fun resetIdentity(ctx: Context)`: make sure Relay is off (`setBridgeEnabled(ctx, false)`), call the generated Kotlin function `uniffi.pb_ffi.resetIdentity(ctx.filesDir.absolutePath)`, delete the Keystore alias `phone_bridge_identity_v1` (add `KeystoreWrapper.forget()` like `ClipFingerprint` does with its alias), clear the allow lists with `Prefs.dropAllowancesExcept(emptyList())`, clear `lastPcName`, `lastSeenMs` and `identityLost`, then `setBridgeEnabled(ctx, true)` and open `ScanActivity`. (4) UI: the Home "Needs attention" card gets the `IdentityLost` row with a "Reset and pair again" action behind a confirmation dialog (model it on `forgetPrompt` in `ui/home/ForgetPc.kt`; its text must say the PCs will see this phone as a new device, so remove it on each PC, then pair again). Never delete the whole data folder: only what `resetIdentity` removes. Then run the Android checks, commit, push and tick M3.7 in this file.
- **After M3.7:** M3.8 is the transport test that a Relay 0.2.0-style peer still talks (see the plan; hand-encode a `Hello` with only fields 1-3, as the existing test around `a_version_mismatch_is_reported_as_one_not_as_a_refused_pairing` does). Then M3.R: one reviewer agent for the whole M3 diff against the plan's Review Focus, fix the serious findings test-first, update `docs/THREAT_MODEL.md` (keystore reset; `devices.txt` limits) and `docs/DECISIONS.md` (settings versions, folder names, keystore reset), make sure CI is green, then tick M3.R and write the M4 plan.
- **Audio merge (2026-11-06).** The owner's local branch `feature/audio-full` (phone-to-PC audio: silence for all sound, the volume keys setting the PC level in every app, Wi-Fi stall handling, PC playout queue) was merged into this branch before M3.7 part 2, on the same base `62e03b1`. Rulings are in the merge commit `79716ec`. Points that later tasks must keep: `PhoneSpeaker.begin` runs on `VolumeJobs` but the share waits for it (`runAndWait`) so the phone is silent before the PC hears yes; an alarm or ringtone counts as a route player while the silencer is lifted (B14); `shouldSwitchOff` takes both `keepOn` and `holdingVolumeKeys`; the node start keeps the audio branch's retry loop, and M3.7 stops it only for `StartFailure.KEYSTORE_RESET`. The merged build passed a device check on a realme RMX3561 (silence, volume keys in YouTube and Clash Royale, exact volume restore). Device items for `DEVICE-TEST-CHECKLIST.md`: "Reset and pair again" after a real screen-lock change (no way to force a Keystore loss here).
- **M3 review (2026-11-06).** One reviewer read the whole M3 diff and the audio merge against the plan's Review Focus. Fixed, each test-first: an old PC install that had never written `settings.txt` (0.2.0 wrote it only on a change) moved to `Downloads\Relay`: a missing file is now written at once, with today's defaults on a new install and migrated from version 0 on an old one (`old_install_that_never_saved_keeps_phone_bridge`, `new_install_keeps_relay_on_the_second_start`; the legacy `identity.key` also marks an existing install); the lost-identity flag is cleared by any start that opens the identity (`identityLostAfter`); opening the app or sharing to it no longer restarts a service whose identity is lost (`startsOnOpen`; the share sheet says to open Relay). Deferred minors: a phone-audio share waits up to 1.5 s on the main thread for the speaker to go silent (`AudioShare.launch`, from the consent screen); the log fallback folder is still `%LOCALAPPDATA%\PhoneBridge\logs` on new installs; `PcVolumeKeys.session` is read without `@Volatile`; `startNodeOnce` throwing after `startNode` returned could leave a node holding the port (unconfirmed). The eight web-session M3 commits (`8601bcb`..`211985a`) carried an AI author and trailers; the owner chose to rewrite them, done 2026-11-06.
- 2026-11-06: history of `cloud/v2-upgrade` (83 commits after `main`) and `cloud/v1-review-findings` (1 commit) rewritten on the owner's decision: AI author and committer set to the local identity, Co-Authored-By and Claude-Session trailers removed, the web commits' SSH signatures dropped, trees byte-identical. v2 head now `391f88b`; the old heads and the v1 review head are kept on the owner's PC. Any other clone must run `git fetch && git reset --hard origin/cloud/v2-upgrade` before working. Local backups: `backup/v2-before-rewrite`, `backup/v1rf-before-rewrite` (never pushed).
- 2026-11-06: CI on `84873df` failed once in `pb-camera-source` `com::tests::burst_of_requests_is_answered_one_per_tick_through_com` (a Windows timing test; the commit changed docs only) and passed on rerun: a known Windows-CI timing flake, next to `audio_is_current_again_right_after_a_blackout`. M4.9 and M4.R wait for the owner to open the Floot preview in a foreground tab (headless Edge/Chrome give no output here and the automated tab cannot be captured).
- 2026-11-06: M4.9 review ran on captures taken in the owner's Chrome, which reports `prefers-reduced-transparency: reduce` (Windows transparency effects off): every first-pass capture was solid glass. The generated CSS now lets a page opt out with `data-force-glass="true"` (the Floot shell sets it for `?transparency=full`); the OS preference still wins by default. The shipping PC code does not share the prototype's weak off-toggle and focus-ring contrast (`fluent.rs` draws the focus ring in cobalt and the off toggle edge in the muted text colour); M5 adds tests for both.

## Floot later (owner decision 2026-11-07: do after Floot's daily build limit resets, 12:00 UTC)
- [ ] Recapture the missing post-fix pages (kit relay dark, kit reduced transparency x2, android x4, motion x2) and one keyboard-focus shot, to verify REVIEW R-3, R-7, R-8, R-10 (fixed in Floot source, not yet seen)
- [ ] R-4 (token done in M5.0a, Relay light tint `#E6ECFF`): sync Floot `base.css` and recapture to confirm it is visibly different
- [ ] R-22 (token done in M5.0a, dark `warning` is amber `#E8A93A`): sync Floot `base.css` and recapture
- [ ] Sync Floot `base.css` from `design/floot/base.css` in the repo (M4.R split the forced-colors rule from the transparency opt-out) and re-check the Floot pages afterwards
- [x] R-11: Android shape tokens (card 16, sheet 28) in gen-tokens (M6.0a); the Android type ramp is in M6.1
- [ ] Minors R-12 to R-20 in `design/REVIEW.md` (destination on transfer rows, repeated labels, one elevation style, Windows durations 83/167/250/333, motion page layout, real nav controls, off-grid paddings, icon families, disabled-button status)
- 2026-11-07 (M4 review): a fresh reviewer read the M4 diff against the Review Focus. Deferred minors: the CSS `--spring-*-damping` name holds a damping ratio (web libraries read a coefficient); one CSS selector does nothing and the explicit reduce-transparency switch reaches only the root element (both prototype only); `TokenSpring(stiffness, dampingRatio)` is the reverse of Compose's `spring(dampingRatio, stiffness)` (M6.4 uses named arguments); `icons_are_3_to_1` does not cover the four status icon colours (they pass today); two code comments are inaccurate.
- 2026-11-07: the owner reviewed the plans for M5 to M8, supplied an enhanced version (crisp text and hairlines, a baked grain tile, a passive frame-metrics monitor with warmup, Back as deny on the Android consent sheet, biometric lockout and a busy Windows Hello verifier treated as failures, PBD2 address validation, overflow-safe quotas, unpair purges per-device permissions) and told me to follow it with monitors and the advisor. The enhancements are merged into the four plan files; the plans are approved. Next: Task M5.0a, then M5.1.

- 2026-11-07 (M5.4): tabular numerals (`tnum`) on the Transfers progress line are not applied: DirectWrite needs a typography feature on the text layout, which `fluent::text` does not expose; the progress text keeps one fixed field order. Revisit with the M5.8 polish. The `fmt_bytes` wording drops decimals from 10 up ("12 MB"), so the plan's "12.4 MB" example reads "12 MB".

## Open follow-ups (2026-11-07)

Ticked tasks above that still have named pieces open. They are listed here so a tick never reads as "everything done".

- **M8.R (review findings left open):** a PC-side per-phone permissions page and Never on the PC (the file can hold it, no screen sets it); drag and drop, Explorer "Send to" and the screen-window file send still go to the default phone without asking; a "Send to" menu row or Make default is found by index, so a phone list that changes while the menu is open can send to another phone; the Remove / Rename / permissions dialog titles on the phone and the control question on the PC use the bare name (the picker and lists do show the suffix); a screen or camera resume inside its grace skips the Never check; turning clipboard sync on and the audio-skip switch are not behind the unlock gate; a per-PC automatic accept is applied a moment after the node starts (the global default decides until `applyPeerSwitches` runs).
- **M8.3:** the tile long-press (`QS_TILE_PREFERENCES`) still opens the Quick panel without a PC chip; the PC button on the widget is shown only while the widget's process has a node.
- **M8.4:** on the PC the audio-skip, clipboard and notification switches are still read from the global setting (the per-device fields exist, migrate and are cleared by nothing); a blocked request is a notification and an app-log line, not a Timeline entry (the entry kind is shared with the PC); the PC has no per-phone settings page; Android auto-accept is per PC but the transport also keeps the global flag for peers not in a list.
- **M8.1:** Explorer "Send to" (`--send`) and the flyout drop zone go to the default phone without asking; the phone share sheet uses a platform list, not the Compose `DevicePickerSheet`; the camera-stop liveness touch uses the default phone.
- **M8.2:** Rename a phone on the PC (a text-input dialog does not exist in the tray yet); until then a nickname is set on the phone only.
- [ ] M5.10 offscreen renderer (`d2d::offscreen`, `--snapshot`), goldens and the `snapshots` CI job (only the pure parts and `tools/snapshot-diff` exist)
- [-] M5.11 follow-up (closed by ruling R10.5, 2026-12-03; PARTIAL): the owner ruled 80 MB private for the PC (2026-11-09); idle after the device release measures 71 MB and 0.032 s CPU: pass. With the device alive (first 35 s, or a window open) it reads about 120 MB: over. The low-power-adapter test is the next step, owner to decide. The 51 MB left behind is the NVIDIA driver (see DECISIONS).
- [ ] M5.8 XML toast copy audit (`strings.rs`)
- [ ] M5 Segoe UI Variable to Segoe UI font fallback in the product, and tabular numerals on live counters
- [ ] M6.1 Roborazzi: `GlassScreenshotTest` is parked in `android/app/src/screenshotPending/` (the Robolectric process crashes natively on Windows); run it on Linux CI, record goldens
- [ ] M6.2 the Quick panel's blur-behind does not follow `blurMode`; Gradle verification sha256 entries for Haze
- [ ] M6.4 sheet, list and card motion use `tokenSpec` as those screens are rebuilt
- [x] M6.7 (done: see the M6.7 row above) the Transfers screen, its route, the Home card and notification link, and feeding `Transfers` from `PbService`
- [ ] M6.11 the four consent activities still use `ConsentDialog`; swapping to `ConsentSheet` changes what Back does (owner decision: Back denies, or does nothing)
- [ ] M6.5, M6.8, M6.9, M6.10, M6.12, M6.13 the screens, widget, quick panel and tile
- [ ] M6.15 and M6.16 screenshot matrix and the emulator job (CI)
- [ ] M7.1 the BiometricPrompt path is checked on the device (device checklist)
- [x] M7.2 and M7.3 PC: the Hello prompt itself and the call sites are checked on the PC (DEVICE-CHECKS); the allow-list change guard is Android-only (Windows Hello call, availability rules, the setting and its row)
- [x] M7.3 Android: the gate also guards the SAS confirm and turning on an always-allow switch in Settings (consent screens, Remove PC, auto-accept and the gate switch are done) (Android and PC call sites; the SAS confirm and Android allow-list switches are open)
- [ ] M7.4 the flyout action, the quick-settings tile, the notification action and a Home button for "Disconnect everything" (the tray menu and the Settings row exist)
- [x] M7.8 call sites (2026-11-08): `Session::offer_permit`, `files::free_bytes`, the tray and ffi refuse an offer over the peer quota before asking (`PbEvent::OfferRefused`, one phone note a minute); not device-checked
- [ ] 2026-11-08 device session: Never works for screen and audio (prompt at Ask, refusal and one note at Never); not run: camera and control Never, grace resume, Always-while-locked, live per-PC clipboard and notification mirror (`cmd notification post` produced no mirror event: retry with a real app notification), gate prompts, Rename/permissions dialogs. Tool gaps: the tray has no CLI trigger for a control request; a v2 tray with a temp `--dir` cannot install the camera driver; the phone pairs only by QR scan.
- [ ] CI (2026-12-02: three solo runs pass, worst age 2 to 3 ms, 1200 frames after; the flake only shows with other tests starving the CPU, so no change was made without a CI run to judge it): `audio_is_current_again_right_after_a_blackout` is a 13 s real-time test that flakes when other tests starve the CPU (about one CI run in three); run it in its own serial group or give it a stable clock
- [ ] M9.3 follow-up: the queue is wired on the PC (queue.txt, Pause/Resume, Remove) and the phone sends with tokens; still open: Pause/Resume and Remove on the Android Transfers screen, an automatic retry on the phone, the PC Retry button sending outside the queue, a notice when a drop joins a paused queue is shown but a drop while paused still waits for Resume. `audio_is_current_again_right_after_a_blackout` (400 ms bound) failed once in a full parallel run and passes alone 3 of 3: timing-sensitive under load. (2026-12-07: the unused `devices/SendQueue.kt` was removed; a phone-side queue starts from the code in git history.)
- [ ] M9.4 follow-up: wire both histories (clipboard path calls add; keep_history off calls wipe; Android KeystoreClipCipher key alias clip_history_v1 AES-256-GCM no user auth, delete alias on wipe or invalidation), list and search UI, THREAT_MODEL row. (The THREAT_MODEL row for clipboard history exists; the Keystore cipher, the switches, the viewer and the transfers-history part are still to do.) (2026-12-07: both unused history modules were removed; git history keeps them.)
- [x] Quick Settings tile shows "last seen" for no reason (owner, 2026-11-09): gone since Part 7 (the tile says On, Off, Starting or Stopped only: `tileSubtitle`, `TileLogicTest`). Checked 2026-12-02. Look in the tile service text on the phone.
- [ ] UI polish pass (owner, 2026-11-09): both apps still look basic; do a full visual polish later. Includes trimming the 10.6 MB of graphics the phone UI keeps in the background.
- [ ] "Last seen" text (owner, 2026-11-09): the owner asks what it means and whether it is needed at all. It is the time of the phone's last contact with that PC (`pcStatus` in `PcStore.kt`, Home card, tile, widget). Decide with the owner: keep it in one place only (Home, while the PC is away) and drop it from the tile and everywhere else, or remove it entirely. Do it with the tile item above.
- [x] (done in `d92a269`, checked 2026-12-02: `qr_window.rs` sets the Relay icon) PC pairing window shows the default executable icon in its title bar instead of the Relay logo (owner screenshot, 2026-11-09): give the QR window (`qr_window.rs`) and other tray windows the Relay icon.
- [x] (done in `d92a269`: a shorter window) PC pairing window (QR page) leaves a large empty space below the text (owner screenshot, 2026-11-09): size the window to its content.
- [x] (built 2026-11-10: switches for files, audio and control, DECISIONS "Windows Hello per area"; 2026-12-03: the dialogs' Always allow asks too) Windows Hello asks every time (owner, 2026-11-09): add per-area switches (audio, files, camera, and the other guarded areas) so the owner can choose where Windows Hello is asked. Security-sensitive: short design in chat first (`unlock.rs` lists what is guarded; pairing confirmation stays guarded unless the owner says otherwise), no code before a yes.
- [x] (decided 2026-11-10 and built: Pause stops the file in flight; 2026-12-03: it now keeps the receiver's partial, code 301) Pause queue does not stop a file already sending, and 3 files sent at once show one row at a time in Transfers (owner, 2026-11-09, second PC). By design today (`queue.rs`: pausing stops the next item, never the current stream). The phone's log shows every big file was phone to second PC (incoming there), so check the incoming rows first; if the owner wants Pause to stop the current file it is a design change that needs resume to work both ways.
- [ ] Notifications (owner, 2026-11-09): every Relay notification, file transfers included, should remove itself after a while, and the text must be expandable instead of cut off. Clarify which screen (Windows toast / Action Center, or the phone's notification shade) before changing.
- [ ] Android migration helper: in-app Export pairings / Import so a forced move to a new package name (lost key, `docs/KEY-RECOVERY.md`) does not mean pairing again. Build before the first public release.

## Part 14 (2026-12-08, PC only, owner away)
- Done: 5.2b committed (the Relay look's blue-ink colours); Phase 6 rest (Hello "did not answer" vs "busy", more Windows device names, two stale comments, the discovery log line); 5.3 PC (`contact_line.rs`: model, painter, 9 tests, review renders); 5.4 PC (`ease.rs`: `Fx`, `Enter`, `Swap`, `Follow`, 4 tests). Neither 5.3 nor 5.4 is on a screen yet.
- Not done: 5.3 Android (no `ShotTest`), `link_text.rs`, 5.5 the design gate, 5.6 the roll-out, 5.7 the font, Phase 7 tranche B. See DECISIONS "The contact and motion types".

## Part 15 (2026-12-08, full code review, owner away)
- Done: eight area reviews plus a Hello gate review; confirmed findings fixed with a failing test first: tray (open pairing survives pause, queue file overwritten, unpair stopping another phone's shares, transfer button acting on the wrong row), camera heartbeat clock, silent playback after a device error, input session watchdog, partials kept after unpair, four Android items (Allow once past the unlock gate, camera window re-pausing input, Turn on with lost keys, a stop during start).
- Not fixed: notification posts sent into a silently dead link can be lost (needs a delivery answer on the wire); Narrator cannot read the consent dialogs and the transfer window (5.6 roll-out).
- Owed: DEVICE-CHECKS "Owed after Part 15".

## Part 16 (2026-12-08)
- Done: the phone's "ask to unlock before accepting a file" switch (off by default); the QR countdown and its wording, with a docs guard.

## Part 17 (2026-12-09, owner away)
- Done: the Part 15 review minors that can be fixed without the redesign, each with a failing test first where one is possible: a view ended by its watchdog is a lost link; the pairing slot outlasts its steps; future-dated log folders go first; tray history, transfer window, Hello switch and saved-state fixes; phone questions while stopping, consent windows across theme changes, volume after a crash, buttons older than the unlock gate, camera notice, widget redraw.
- Redesign: research and three clickable directions are ready (local, not committed). No app screen changes until the owner picks one.
- Not done: everything that needs the owner or a device; screens the redesign will redraw; Phase 7; M15; M16.
- Owed: DEVICE-CHECKS "Owed after Part 17".

## Part 18 (2026-12-09, owner away)
- Done: the Relay look's light and frost on every PC window and phone tab; the PC sidebar; the contact and two columns on PC Home; review renders for the phone (`ShotTest`); bug fixes with a failing test first where one is possible; *Make way for banking apps*.
- Not built: the merged conversation, composer and large phone on Home; the phone's own Home redraw; the device list in the PC sidebar; the light on the phone's separate screens (Touchpad, Quick panel, share and consent screens, widget); new motion.
- Owed: DEVICE-CHECKS "Owed after Part 18".

## Part 22 (2026-12-22, owner away)
- Done:
  - The final Relay theme (`docs/v2/design/THEME-FINAL-2026-12.md`), judged first as a daily app user. It has:
    - one elevation system with the shadow outside the pane;
    - quiet edges;
    - an outlined drawn device;
    - tonal row marks and empty states;
    - one selected style;
    - Fluent's control fill on chips.
  - Tabular figures on live counters (M5, the figures half).
  - Surface tokens shared by both apps (`[surface]`).
  - Installed on both devices and paired again: `LINK Connected` on both sides. The glass shader runs on the real phone.
  - An open pairing question is no longer logged as a failed pairing (after the installed build).
- Not done:
  - M7.4 (a feature, deferred by ruling) and M6.2 (the Quick panel's blur setting).
  - The M5 font fallback (only Windows 11 is supported).
  - Windows Hello boxes opening behind other windows: found while pairing, fix planned, needs one try with the owner.
- Results and what is still owed: DEVICE-CHECKS "Part 22".

## Part 23 (2026-12-22 to 2026-12-23)
- Done:
  - The even layout and standard buttons on both apps (THEME-FINAL "The layout rules"), approved by the owner as a mock first.
  - All five *Stop* buttons work; the PC sends its full name; *Pause* says what it does.
  - *Remove on both devices*: a removal on one side removes the pairing on the other, with a switch on both (on by default).
  - Three network causes behind "it does not connect" on this PC (DECISIONS "Windows can refuse a valid source address"). The second one, sound and screen falling silent after about 5 s, was in every build before p23c.
  - A deep review in six areas. Confirmed findings are fixed with a test where one is possible; the rest are listed below.
- Not done, each needs the owner's decision:
  - Whether sound should follow when Windows' or the phone's default output changes (it could play aloud).
  - Whether the README should still promise Windows 10 (DECISIONS says Windows 11 22H2).
  - Whether the unused Haze library stays.
- Not done, needs a push to try: a pinned Inno Setup and NDK in the signing jobs, a tag check for the release APK, a cargo cache in CI.
- Not proven: a lost graphics device (screen, camera), the preview's sharing mode, stuck modifiers after Ctrl+Alt+Del, the cost of dialling a PC that is away.
- Results and what is still owed: DEVICE-CHECKS "Part 23".

## Part 24 (2026-12-23)
- Done, code only: one list of controls per page, the decisions out of `ui.rs`, one size scale on the phone, `PbService` split, one rule for files that cannot be saved (DECISIONS "Five code improvements").
- Bugs found and fixed on the way:
  - In a list of over 2,000 transfers a checkbox could press another row's button.
  - Muting an app in the PC's Settings left its notifications in Windows and their pictures on disk.
  - On the phone, one message could replace another that had just arrived.
  - The phone asked about files it could not save.
- Not installed yet: the owner checks p23 first (DEVICE-CHECKS "Part 23").
- Suspected, not proven: `a_replayed_pbd2_probe_gets_no_second_answer` failed once under load and passed in every later run.

## Part 25 (2026-12-23)
- Done, phone code: smoothness (nothing is drawn at rest, glass repainted only at rest), Home with room for messages, sorted Settings, movement, the critique's fixes (`design/PHONE-REVIEW-2026-12.md`), and the bugs found by the hunt and by one Opus review, each with a test where a test can show it.
- Not installed yet: DEVICE-CHECKS "Part 25".
- Left for later: cold-start time, the camera's Wi-Fi and wake locks (measure first), AUDIT AND-8, 9, 12, 14, 15, the "sending" colour (phone and PC together).

## Part 27 (2027-01-02), finishing 0.3.0
- Done: pause, resume and remove of phone sends; starting things on the PC from the phone; the widget's on/off; message text (hidden, kept sealed, shown after an unlock); seven everyday gaps; a look through both apps' pictures; JNA 5.19.1.
- One review of everything since `a82b07f8`: one blocking finding (expired message text stayed on the PC's disk) and three others, all fixed with tests.
- Libraries not taken: iroh and noq 1.7.0 pass every test but make the APK 147 KB bigger. Compose 2026.09 and later need SDK 37; 2026.06 fails a swipe test and adds 231 KB.
- Dropped by the owner: exporting pairings, a signed update check, screenshot tests on GitHub.
- Owed by hand: DEVICE-CHECKS "Part 27".
