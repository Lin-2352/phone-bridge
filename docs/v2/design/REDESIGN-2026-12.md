# Relay redesign, December 2026

The written design for Part 12, Phase 5. Code follows this document. [PRINCIPLES.md](PRINCIPLES.md) and [COMPONENTS.md](COMPONENTS.md) stay the standard; section 9 lists the edits they need. The owner was away, so every open point below is a ruling, not a question.

## 1. Intent

**Subject:** two devices in one room passing things over a private line.
**Job of every screen:** say whether the line is open, and let one move pass something.

- **One bold thing: the contact.** A wire between this device and the other one, with a switch contact in the middle. It is the symbol of an electrical relay.
- **The state is a sentence** in the largest size on the screen.
- **Everything else stays quiet:** type and rows.

Fixed by ruling:
- R12.3: the new colours live in the Relay look. Native keeps today's colours and materials. Layout, type scale, motion and the contact are the same in both looks.
- R12.4: skin before screens. Literals go through tokens with identical renders, then values change, then screens are redrawn in order of daily use.
- R12.5: no toolchain upgrade. Compose BOM, Kotlin and SDK stay.
- R12.6: platform fonts. A bundled display font is the last, optional step, in its own commit.
- R12.14: reduced motion is a short fade with no travel, and markers jump.

## 2. Approaches weighed

| | Approach | For | Against |
|---|---|---|---|
| A | New colours and type on today's layouts | Cheap, low risk | The flyout and both Homes stay grids of identical tiles (PRINCIPLES 1). The state stays a small grey line |
| B | **The contact: one sentence, one drawing, rows (chosen)** | Answers "is the line open" first. The drawing comes from the product's name, so it is Relay's own. One component serves Home, flyout, transfers, widget and tray | One new component on each app. Home and the flyout are redrawn |
| C | Stock Windows 11 and Material 3 Expressive | Least own drawing | Needs the toolchain upgrade R12.5 rules out. Looks like every other app |

A is where the work stops if it must stop early (after 5.2b). C survives as the Native look's colours.

**Also rejected:** a second accent for direction (position and words already say it); plain black with one bright colour; cream with a serif; a new icon family; shadows as decoration; gradients, glows and card grids.

## 3. Colour

Token names are those of `design/tokens.toml`. `[relay.light]` and `[relay.dark]` get every key below. The seven container keys are new and replace the 13 literals in `ui/Theme.kt` (13, plus light `onError`, which is `Color.White`).

### 3.1 Values

"Native" is today's value and does not change.

| Token | Role | Native light | Native dark | Relay light | Relay dark |
|---|---|---|---|---|---|
| `surface` | page ("paper", "night") | #F3F3F3 | #202020 | **#F4F6FC** | **#0F1222** |
| `surface_variant` | sheet | #FBFBFB | #2D2D2D | **#FCFDFF** | **#181C33** |
| `outline` | divider only | #E5E5E5 | #3F3F3F | #DCE0EF | #2B3052 |
| `outline_strong` | control edge, open wire | #767676 | #8A8A8A | #6B7294 | #7F87AE |
| `text` | ink | #1A1A1A | #FFFFFF | **#10142A** | **#F2F4FF** |
| `text_muted` | muted ink | #5F5F5F | #C5C5C5 | **#4D5473** | #B9BFDD |
| `primary` | line blue, the one accent | #3651C5 | #B9C3FF | **#2446C9** | **#B4C0FF** |
| `on_primary` | | #FFFFFF | #082587 | #FFFFFF | #0A1660 |
| `primary_container` | wash: selected, live now | #DDE1FF | #233CA9 | **#E1E7FF** | #273468 |
| `on_primary_container` | | #001257 | #DDE1FF | #0B1B66 | #E1E7FF |
| `secondary_container` | neutral notice | #E0E2F2 | #42455A | #E8EAF4 | #303554 |
| `on_secondary_container` | | #191B28 | #E0E2F2 | #1A1E36 | #E3E6F7 |
| `error_container` | | #FFDAD6 | #93000A | #FFDAD6 | #93000A |
| `on_error_container` | | #410002 | #FFDAD6 | #410002 | #FFDAD6 |
| `on_error` | | #FFFFFF | #690005 | #FFFFFF | #690005 |
| `attention`, `success`, `warning`, `danger` | status | #955700 #0F7B0F #9D5D00 #C42B1C | #E8A93A #6CCB5F #E8A93A #FF998B | as Native | as Native |
| `success_text`, `warning_text`, `danger_text` | status words on a tint | #0B6A0B #8A5100 #A82316 | #6CCB5F #E8A93A #FF998B | as Native | as Native |

Bold values are the direction's. The rest complete the set.

Rulings:
- **The Relay light sheet is #FCFDFF, not #FFFFFF.** Android's surface ladder needs two lighter steps above the sheet (`ladder_is_monotonic_lighter_than_page`). Cost: none the eye can see.
- **Status colours are not changed.** Relay paper is lighter than Native's and Relay night is darker, so every status ratio goes up.
- **`material.relay.*` tints and opacities stay, as the glass wash only** (#E6ECFF at 0.92, #14172A at 0.88). They pass with the new ink.
- **A solid Relay surface on the PC is cleared with the Relay `surface`, not the tint.** Today `fluent::solid_fill` returns the tint, so paper and night would never show. With this ruling it would give the page colour in every case, so it goes and `begin_frame` clears with `f.bg`. This lands with the Relay palette (5.2b), not before: until then Relay's `surface` is Native's grey. Cost: in light with no glass, the two grounds are close (#F4F6FC, #F3F3F3); ink, blue and edges tell the looks apart. Rejected: tints equal to the page colours. Light Relay glass would then be 12 channel steps from Native's, and `relay_light_glass_is_visibly_cooler_than_native_light` needs 28.
- **The PC main window's content pane stays `surface_variant`** (the sheet), as `main_window::draw` fills it today. Paper and night are the ground around it and of the solid windows.
- **The app icon's #2446C9 is Relay light `primary`.** `crates/pb-tray/build.rs` already draws it.
- **Android Native below Android 12, or with no dynamic colour, uses the Native tables.** Today `colorSchemeFor` (`ui/Appearance.kt`) falls back to the Relay scheme, which would hand Native the new colours.
- **The PC palette takes the look:** `fluent::palette_for(look, dark)`. High contrast stays `hc_palette`.

### 3.2 Contrast

Computed with the formula in `tools/gen-tokens/src/lib.rs` (`contrast`, `over`). Floors: text 4.5:1, icons and boundaries 3:1. A pair "a / b" is on `surface` / on `surface_variant`.

| Pair | Native light | Native dark | Relay light | Relay dark |
|---|---|---|---|---|
| `text` | 15.68 / 16.82 | 16.29 / 13.77 | 16.82 / 17.86 | 16.96 / 15.29 |
| `text_muted` | 5.75 / 6.17 | 9.44 / 7.98 | 6.86 / 7.29 | 10.23 / 9.23 |
| `primary` (text, closed wire) | 6.03 / 6.46 | 9.55 / 8.07 | 6.95 / 7.38 | 10.55 / 9.52 |
| `outline_strong` (edge, open wire) | 4.09 / 4.39 | 4.72 / 3.99 | 4.36 / 4.63 | 5.29 / 4.77 |
| `attention` | 5.20 / 5.57 | 7.89 / 6.67 | 5.34 / 5.67 | 9.00 / 8.12 |
| `success` | 4.90 / 5.26 | 8.03 / 6.78 | 5.03 / 5.34 | 9.16 / 8.26 |
| `warning` | 4.73 / 5.07 | 7.89 / 6.67 | 4.86 / 5.16 | 9.00 / 8.12 |
| `danger` | 5.10 / 5.47 | 7.90 / 6.68 | 5.24 / 5.56 | 9.01 / 8.13 |
| `success_text` on 15% tint | 5.00 / 5.34 | 5.95 / 5.02 | 5.14 / 5.39 | 7.00 / 6.20 |
| `warning_text` on 15% tint | 4.76 / 5.08 | 5.84 / 4.94 | 4.89 / 5.17 | 6.91 / 6.16 |
| `danger_text` on 15% tint | 5.15 / 5.51 | 5.91 / 4.98 | 5.29 / 5.57 | 6.95 / 6.11 |
| `on_primary` on `primary` | 6.69 | 7.58 | 7.51 | 9.20 |
| `on_primary_container` | 13.31 | 7.11 | 12.53 | 9.61 |
| `on_secondary_container` | 13.29 | 7.32 | 13.65 | 9.60 |
| `on_error_container` | 13.26 | 7.24 | 13.26 | 7.24 |
| `on_error` on `danger` | 5.66 | 6.35 | 5.66 | 6.35 |

Where the pairs land on the PC:
- `surface_variant`: the main window's content pane (Home and its wire, every page) and the flyout's header card.
- `surface`: the transfers card and its small wires, dialogs, menus and the other solid windows; with no glass, also the ground of the main window and the flyout.
- The glass wash: with glass on, the title bar, the rail and the flyout's ground.

Glass, over a white backdrop / a black backdrop / the tint alone (the opaque case `gen-tokens` checks; the PC stops drawing it after 5.2b):

| Pair | Native light | Native dark | Relay light | Relay dark |
|---|---|---|---|---|
| `text` | 15.82 / 13.18 / 15.68 | 9.15 / 17.40 / 16.29 | 15.67 / 12.92 / 15.41 | 11.39 / 16.62 / 16.16 |
| `text_muted` | 5.81 / 4.84 / 5.75 | 5.30 / 10.08 / 9.44 | 6.39 / 5.27 / 6.29 | 6.87 / 10.03 / 9.75 |
| `primary` | 6.08 / 5.07 / 6.03 | 5.36 / 10.20 / 9.55 | 6.48 / 5.34 / 6.37 | 7.09 / 10.35 / 10.06 |

Not text pairs:
- `outline` is 1.14 to 1.55. It is a divider and never carries meaning.
- `outline_strong` is 2.65 on Native dark glass and 2.66 on Native dark `primary_container`. **Ruling:** the wire and control edges sit only on `surface` or `surface_variant`. In the flyout the wire is on the opaque header card.
- Android's derived roles pass in both Relay modes: M3 `outline` is at least 4.27 (light) and 3.48 (dark) on the whole ladder; muted text at least 6.86 and 6.44.

`gen-tokens` tests run every row for both looks. Where a test and this table disagree, the test wins and the table is corrected.

## 4. Type

Faces: PC "Segoe UI Variable Display" (hero, display, title) and "Segoe UI Variable Text" (the rest). Android: the system face. Weights: Regular and Semibold.

| Role | PC px, weight | Android sp, M3 style | Used for |
|---|---|---|---|
| `hero` (new) | 36 semibold | 32, `headlineLarge` | The state sentence on Home, nothing else |
| `display` | 28 semibold | 28, `headlineMedium` | Pairing and scan page titles |
| `title` | 20 semibold | 20, `titleLarge` | Page titles; the state sentence in the flyout, Quick panel and Remote |
| `subtitle` | 16 semibold | 16, `titleMedium` | Section heads, device names |
| `body` | 14 | 14, `bodyMedium` | Rows, buttons, the line under the sentence |
| `caption` | 12 | 12, `bodySmall`, `labelSmall` | Meta, state words, times |

- `Font::spec` (`fluent.rs`) and `RelayTypography` (`ui/Theme.kt`) read the tokens. `Font` gains `Hero`.
- `[type]` gets `hero = 36` and `hero_android = 32`.
- Sizes, times, speeds and percentages use tabular figures (`tnum`).
- **The sentence wraps.** PC: two lines, then an ellipsis. Android: three lines, then an ellipsis. The device name is last in the sentence, so it is what gets cut. Check at 640 by 480, every PC scale, and Android font scale 1.3 and 2.0.

## 5. The contact

One pure model and one painter on each app: `crates/pb-tray/src/contact_line.rs` and `ui/components/ContactLine.kt` (replaces `LinkIndicator.kt`). **This device is always on the left.**

### 5.1 Drawing

| Part | PC px (flyout) | Android dp |
|---|---|---|
| Row height | 40 (32) | 48 |
| End icons, bare outline glyphs, no tile | 24 (20) | 28 |
| Wire stroke: closed / open | 3 / 2 | 3 / 2 |
| Contact gap, centre of the wire | 28 (24) | 32 |
| Terminals: filled circles | 8 | 8 |
| Passing dot, with a 2 px ring in the colour behind it | 12 (10) | 12 |

- **Open:** wire and terminals in `outline_strong`. The arm pivots on the left terminal and stands at 30 degrees.
- **Half:** the arm stands at 15 degrees. It does not move or loop.
- **Closed:** one unbroken line in `primary`. No terminals.
- **Paused:** open, with two small bars under the gap.
- **Nothing paired:** open, and the right icon is a dashed outline.

PC glyphs: this PC `U+E7F4`, phone `glyph::PHONE`. Android: Material outlined phone and computer icons.

### 5.2 Passing

- **A transfer moves the dot.** Its position is the progress. Sending goes left to right, receiving right to left.
- **Transfer rows** use a small wire (12 px high, no icons): 4 px `primary` behind the dot, 2 px `outline_strong` ahead. This shows direction in a still frame. It replaces the progress bar.
- **Home hero:** at most one dot per direction, each at done bytes over total bytes of all running transfers that way with the shown device. One caption line under the wire says it in words.
- **Clipboard or text sent:** one pass of the dot after success, then it goes.
- **Screen, camera, audio, control:** no progress exists, so the dot is parked at the receiving end and the live row names the session. Control and PC audio started on the PC park at the phone end.
- **Waiting for accept:** dot at the start, still.
- **Done:** dot at the end in `success`, with the word. **Failed or cancelled:** wire opens at the dot; the words are in `danger` (failed) or `text_muted` (cancelled).

The wire reports itself to Narrator and TalkBack as the sentence plus the percentage: "Connected to Pixel 8. Sending, 64 percent".

### 5.3 States and words

**One value decides both the wire and the sentence.** Today Android's wire follows `live` and its text follows the link state, so they can disagree.

There is no `link_text.rs` yet, although COMPONENTS C9.5 names one. The PC words are in `pages/home.rs` (`status_line`, `status_text`, `warning`). **Ruling:** 5.3 creates `crates/pb-tray/src/link_text.rs`, moves those words there, and adds `link_title(link, name)` matching Android's `linkTitle`. `status_line` keeps its output where one line is needed, so its tests stand.

**PC** (the first row that applies wins):

| State | Sentence | Line under it | Wire |
|---|---|---|---|
| Nothing paired | No phone paired | Pair your phone to send files, share the clipboard and more. | nothing paired |
| Core stopped | Relay stopped | the error | open |
| Paused | Relay is paused | "Until 14:30" for a timed pause, else none | paused |
| Reinstalled or reset | Not connected to Pixel 8 | warning bar: `settings_rows::device_note` | open |
| Connected | Connected to Pixel 8 | Same Wi-Fi, Over USB, Over the network, or none | closed |
| `Connecting` | Connecting to Pixel 8… | none | half |
| `Away` | Not connected to Pixel 8 | Relay is off on the phone | open |
| `CantReach`, VPN on this PC | Not connected to Pixel 8 | A VPN on this PC routes the phone's address away. Bar: Allow LAN connections in the VPN app on this PC, or turn that VPN off | open |
| `CantReach`, phone seen here | Not connected to Pixel 8 | The phone is on this network, but Relay on it isn't answering. Bar: Relay may be off on the phone, or a VPN on the phone may be blocking it | open |
| `CantReach` | Not connected to Pixel 8 | Can't reach it, last seen 5 min ago | open |
| `Unknown`, `Ready`, none | Not connected to Pixel 8 | Last seen 5 min ago, or Not seen since Relay started | open |

With two phones, the sentence names the one shown (`home::shown_phone`).

**Android** (`LinkText.kt`: `linkTitle`, `linkReason`; `StatusLine.kt`: `relayStatus`):

| State | Sentence | Lines under it | Wire |
|---|---|---|---|
| Keys unreadable | Relay can't open its keys | the "Needs attention" row | open |
| Off | Relay is off | Your PC cannot reach this phone. Button: Turn on | open |
| Starting | Starting… | none | half |
| No PC | No PC paired | On your PC, open Relay and choose Pair a phone, then tap Pair a PC. Button: Pair a PC | nothing paired |
| `Connected` | Connected to DESKTOP-4K2 | none | closed |
| `Connecting` | Connecting to DESKTOP-4K2… | none | half |
| `Away`, `CantReach`, `Ready`, `Unknown` | Not connected to DESKTOP-4K2 | Last seen 5 min ago, then the reason | open |

Reasons, in `linkReason`'s order: A VPN on this phone is blocking Relay; This phone isn't on Wi-Fi; Relay on the PC is paused or closed; The PC is off or on another network. `DISCOVERY_OFF_TEXT` takes the reason's place as it does today.

The phone has no paused state of its own.

### 5.4 Outside the two Homes

- **Pairing, the one staged moment:** the first time Home shows a newly paired device, the contact starts open, then closes, then the sentence arrives.
- **Tray icon:** a white contact on the #2446C9 tile (7.51:1): closed, open, or two pause bars. Same tooltip words as today (`pause::current_tooltip`). The app and launcher icons do not change.
- **Widget:** a 14 dp contact (open, half, closed) before today's state line. Its words stay `relayStatus(...).line`.
- **Quick Settings tile:** open and closed contact icons.

## 6. Screens on the PC

Fixture names only. `[ x ]` is a button, `>` opens something.

### 6.1 Main window

The rail (80 px: Home, Devices, Transfers, History, Settings) and title bar stay, with glass as in C7. Content is solid, on the sheet. 24 px page padding.

### 6.2 Home

The "Home" title goes: the sentence is the heading and the rail marks the page.

```
Connected to Pixel 8                                        [ Pause ]
Same Wi-Fi

 [PC]──────────────────────────────────────────────────────────[ph]
 Sending IMG_2041.jpg, 64%

 Live now                                  (only while something runs)
 Phone screen        Showing in a window                    [ Stop ]

 Send                          Start
 [ Send files          ]       Phone screen                      >
 [ Send clipboard      ]       Phone as camera       Cancel start >
 Drop or paste here            Phone audio here             Live  >
                               PC audio on phone                 >
                               Control phone                     >

 Recent                                                     See all
 (History rows: IMG_2041.jpg  From Pixel 8  07:35  [Open] [Show in folder])

 Recent notifications
 (today's rows and empty words)
```

- The top-right button is Pause, Resume or Restart. With nothing paired it is gone and "Pair a phone" sits under the line.
- "Live now" keeps the one Stop per session (C5.5). A live Start row shows "Live" and is not a second Stop, as today.
- Start rows are 40 px rows with dividers, not tiles.
- Recent uses the History row (C5.1).

### 6.3 Flyout (360 wide, about 424 high)

```
┌──────────────────────────────────────┐
│ Connected to Pixel 8        [⚙] [✕]  │  title size, on an opaque card
│ Same Wi-Fi                           │
│ [PC]──────────────────────────[ph]   │
│                                      │
│ [ Send files    ] [ Send clipboard ] │  both take dropped files
│ Share clipboard                 (on) │
│                                      │
│ ┌────────┬────────┬────────┬───────┐ │
│ │ Screen │Camera >│ Phone  │  PC   │ │
│ │        │        │ audio  │ audio │ │
│ │  Off   │  Off   │  Live  │  Off  │ │
│ └────────┴────────┴────────┴───────┘ │
│ Control phone                      > │
│ ──────────────────────────────────── │
│ IMG_2041.jpg                [ Open ] │
│ ──────────────────────────────────── │
│ [ Open Relay ]            [ Pause ]  │
└──────────────────────────────────────┘
```

- The four Start buttons are one segmented row, each with a name and a state word: Off, Cancel start, Live, Reconnecting…. A click starts, cancels or stops, as the tiles do today.
- The chevron on Camera still opens the camera status window.
- "Share clipboard" is today's Clipboard tile as a switch. "Send clipboard" is the one-off send.
- **Nothing paired:** "No phone paired", "Pair a phone to start", one button "Pair a phone", then the footer.
- **Paused:** Send and Start are disabled (a running session can still be stopped), and the footer button is Resume.
- **Stopped:** "Relay stopped. Restart it from Home." and Open Relay.
- Drop zone box, group captions and the status footer line go. The Send buttons, the state words and the last item replace them.

### 6.4 Other PC surfaces

```
History                                   Transfers
 History                [ Expand all ]     Transfers   [Select all] [Pause queue] [Cancel all]
 [ Search history                    ]     [ ] IMG_2041.jpg              [Pause] [Cancel]
 Today                                         9.5 MB of 20 MB · 3 MB/s
  IMG_2041.jpg  From Pixel 8  07:35 …          ━━━━━━━●──────────────
 Yesterday >                               (empty: No transfers yet + hint)

Devices                                   Settings
 Devices                                   Settings   [ Search settings ]
 Pixel 8     Default · note     [Remove]   Devices       | Share clipboard      (on)
 DESKTOP-4K2 note [Make default][Remove]   Clipboard     | Share images         (on)
 (permissions and Rename once 4.5 is in)   Notifications | Passwords and codes (off)
 [ Pair a phone ]                          Camera … General

Transfers card (440 wide)                 Dialog (400 wide)
 ↓ IMG_2041.jpg               1 of 3       Title
 4 MB of 20 MB · 3 MB/s                    One or two sentences.
 ──────●━━━━━━━━━━━━━━━                     [Always allow] [Deny] [Allow once]
                       [Cancel]            (button order per C2.2, unchanged)

Pairing QR window                         Pairing code dialog
 [ QR ]                                    Title, body, code in 32 px Consolas
 Scan with Relay on your phone             unchanged, new skin
 New code in 30 s • pairing closes in 2:05

Screen window                             Camera window (520 x 688)
 top 44:  [Pin] [Dim] [Touch]              Phone camera, status line, preview,
 video                                     check rows, [Start camera]
 bottom 52: [Back] [Home] [Recents]        [Switch lens] [Camera privacy]

Status pill (440 x 52)                    Tray menu
 one or two lines of text                  today's items, new skin
```

History, Devices, Settings, dialogs, windows, pill and menu keep their layout and words. They get the new skin and the shared type. Toasts, tooltips and Hello are drawn by Windows.

## 7. Screens on Android

### 7.1 Home

No top bar: the sentence is the heading. The hero is not a card. 16 dp gutters.

```
 Connected to
 DESKTOP-4K2                        hero, 32 sp

 [phone]────────────────────[PC]    this phone left

 Needs attention                    only when needed, as today

 Playing audio from DESKTOP-4K2     live sessions, as today
 Your PC's sound plays …   [Stop]

 [  Send file  ] [ Send clipboard ] two wide buttons, 56 dp
 Touchpad                         >
 Start these from your PC         ⌄
 Screen, camera, phone audio and PC audio
 Pair another PC                  >

 Recent              Transfers  See all
 IMG_2041.jpg
 ↓ DESKTOP-4K2                 07:35
```

- "Start these from your PC" opens in place to the four rows of `startFromPcRows()`. No toast.
- Off, starting and no PC: the sentence and button of 5.3. Send and Touchpad stay dimmed and answer with `tileDisabledReason`, as today. "Pair another PC" shows only when paired.
- The 2 by 2 quick grid and its icon tiles go.

### 7.2 Other Android screens

```
History                     Transfers                    Remote
 History              ⋮      ← Transfers                  Remote
 Keep history      (on)      IMG_2041.jpg                 (touchpad fills the page)
 Today (3)           ⌄       Sending to DESKTOP-4K2 64%   off or unpaired: EmptyState,
  History rows               ━━━━━━━●────────             as today

Settings                    Settings > Connection        Send question
 Settings                    ← Connection                 Send to DESKTOP-4K2?
 [ Search settings ]         Paired PCs                   what is sent
 Your PC                      DESKTOP-4K2             ⋮   [Change PC]  [Cancel] [Send]
  Connection             >    Default · state
 Share with your PC          Pair a new PC            >  PC list sheet
  Camera, Screen, Audio,     Status notification          Send to
  Notifications, Files                                    DESKTOP-4K2 (default)
 This phone                                               status
  General                >

Consent dialog              Pairing                      Quick panel
 Title                       camera, "Or paste the        state sentence (title size)
 Body                        pairing code", then          contact
 [Always allow]              the code dialog:             Share clipboard          (on)
      [Deny] [Allow once]    "Check that your PC          Send clipboard now
                             shows this code."            Passwords and codes     (off)
                                                          Accept files automatically
                                                          Touchpad and keyboard
                                                          More
```

- Transfers: the small wire replaces `LinearProgressIndicator`; rows use the History row's spacing (AND-12). Words come from `statusText` unchanged.
- Settings: layout unchanged. A search hit scrolls to its row (AND-15).
- Dialogs, sheets and consent: unchanged behaviour, new skin. The covered-tap rules (`safeTapArea`, `IgnoreObscuredTouches`) stay.
- Touchpad screen and the widget's PC chooser: new skin only.
- Notification channels and tile icons: AND-14, words unchanged.

Widget (the contact is a small drawing before today's line):

```
 (contact) Connected to DESKTOP-4K2 · 07:35
 [ Send clipboard ] [ Send file ] [PC ▾]
```

## 8. Motion

Motion answers a real change. Nothing loops. Durations are the tokens: fast 120, normal 200, emphasised 300 ms.

| Change | PC | Android | Reduced, PC | Reduced, Android |
|---|---|---|---|---|
| Contact opens or closes | 300 | `emphasised` spring | 120 fade | end state |
| Contact to half | 200 | `standard` spring | 120 fade | end state |
| State sentence changes | cross-fade 200 | `AnimatedContent`, effects spring | 120 fade | end state |
| Dot follows progress | 200 | `standard` spring | jumps | jumps |
| One-off send pass | 300 | 300 | none; the notice says it | none |
| Row arrives | 200, fade and 8 px rise | `animateItem` | 120 fade | end state |
| Page or tab change | cross-fade 120 | fade-through 200 | 120 fade | end state |
| Flyout opens | 200, fade and 8 px rise, decelerate | n/a | 120 fade | n/a |
| Dialog in | 200 | platform | 120 fade | platform |
| Menu in | 120 | platform | 120 fade | platform |
| Switch moves | 120 | Material | jumps | jumps |
| Hover, press | today's 90 ms approach | ripple | instant | ripple |
| Pairing success | close 300, then sentence 200 | the same, springs | 120 fade | end state |

- PC curves: `easing.standard`; `decelerate` for entrances.
- R12.14 changes the PC from 0 ms to a 120 ms fade for entrances and swaps. Hover and press stay instant.
- Android's reduced motion is the system animator scale at 0 (`reducedMotionFrom`). **Ruling:** the end state, no own 120 ms fade, because the person turned animations off.
- Click targets never move. A tap during a transition lands. No timer or frame loop runs once things are still.
- The infinite dash flow in `LinkIndicator.kt` goes. `linkFlows` and `LinkFlowTest` go with it, replaced by the contact's tests.
- **Haptics (Android):** send `TextHandleMove` (today's), a switch `ToggleOn` / `ToggleOff`, success `Confirm`. All three exist in compose-ui 1.8.3. What older Android versions do with them was not checked.

Proposed tests (plan 5.3, 5.4): `open_when_not_connected`, `closed_when_connected`, `the_dot_sits_at_the_progress_and_points_the_way_it_goes`, `every_link_state_has_one_drawing`, `reduced_motion_shows_the_end_state`, `the_marker_reports_its_progress_to_assistive_tech`, `no_timer_runs_once_everything_is_still`, `a_click_during_a_page_change_lands_on_the_new_page`.

### New words

Everything else quotes today's strings. New: "Same Wi-Fi", "Over USB", "Over the network"; "Until 14:30" (system time format); the headings "Send" and "Start"; "Drop or paste here"; "Phone as camera", "Phone audio here", "PC audio on phone" (PC Start rows); "Off" and "Live" (state words); "Sending {file}, 64%", "Receiving {file}, 64%", and "Sending 2 files, 40%" for more than one; "Last seen 5 min ago" on the phone's second line; "Screen, camera, phone audio and PC audio"; "More" in place of "MORE" (`Quick.kt`).

## 9. Proposed edits to the standard

Make these in the commits that change the code, not before: tests read these files.

### PRINCIPLES.md

- **Colour, first bullet,** becomes: "**One accent: `primary`.** It marks actions, selection and the closed contact. In the Relay look it is line blue (#2446C9 light, #B4C0FF dark), the app icon's blue. The Native look keeps cobalt, and on Android 12 and later the wallpaper's colour. Each look has its own light and dark palette in `design/tokens.toml`." Keep the sources.
- **Type bullet:** add `hero` (PC 36, Android 32) above `display`: "the state sentence on Home, one per screen". Add "Sizes, times and percentages use tabular figures."
- **Motion bullet:** add "Motion map: REDESIGN-2026-12 section 8. Nothing loops."
- **"Reduced motion" under Glass and modes** becomes: "Reduced motion removes travel and springs. The PC cross-fades in 120 ms; markers jump. Android shows the end state."

### COMPONENTS.md

- **C7.3** becomes: "Solid surfaces use the look's own page colour, its `surface`: Relay paper or night, Native its neutral grey (test `relay_solid_is_the_relay_page_not_native_grey`). The Relay tint is only the glass wash." (Apply with the code, in 5.2b.)
- **C5.5** becomes: "One live row per share in progress: what is shared, with whom, and Stop. It is the only Stop for that share on the screen it is on; the flyout's Start button is its stop there."
- **C9.5** becomes: "Link state words come only from the one formatter on each side (`link_text.rs` on the PC, `LinkText.kt` on the phone): **Connected to X**, **Connecting to X…**, **Not connected to X**, and the reason on the line under it." (Apply when `link_text.rs` exists.)
- **New C11 The contact:**
  1. One component per app draws the link: `contact_line.rs`, `ContactLine.kt`. This device is on the left.
  2. Each link state has one drawing, and the same value gives the wire and the words.
  3. Only a transfer or a one-off send moves the dot; its position is the progress. A live stream parks it at the receiving end.
  4. The wire sits on an opaque surface: open in `outline_strong`, closed in `primary`.
  5. It reports its state in words and its progress as a percentage to Narrator and TalkBack.
- **New C12 Motion:** 1. Motion answers a real change. 2. Nothing loops. 3. Click targets do not move and input is never blocked. 4. No timer runs once things are still. 5. Reduced motion as PRINCIPLES says.

### ADR text for docs/DECISIONS.md

```
## A look of Relay's own: a palette per look and the contact (2026-12, Part 12)
Design: `docs/v2/design/REDESIGN-2026-12.md`.
- **Each look has its own palette** (`[relay.light]`, `[relay.dark]` beside `[light]`, `[dark]`). Relay gets blue-ink
  colours; Native keeps today's, so choosing Native undoes the colours. Layout, type and motion are shared.
  Considered: one new palette for both looks (no way back by a switch); a third look (one more switch and a third set
  to test). Cost: four palettes under the contrast tests, and the way back for layouts is the branch `part11-final`.
- **The link is drawn as an electrical contact** with a state sentence, in place of the card and tile grids.
  Considered: new colours on the old layouts; stock Windows 11 and Material 3 Expressive (needs a toolchain upgrade).
  Cost: a component of our own to keep working with Narrator and TalkBack on both apps.
- **A solid Relay surface shows the Relay page colour;** the Relay tint is only the glass wash. Considered: tints equal
  to the page colours (light Relay glass would look like Native's). Cost: in light with no glass the two grounds are close.
- **No toolchain upgrade and platform fonts.** Cost: no stock Expressive parts.
- **Reduced motion:** the PC fades in 120 ms without travel; Android shows the end state.
```

## 10. Left to the builder

- Order: tokens (5.1), literals (5.2), values (5.2b), contact (5.3), motion (5.4), gate (5.5), screens (5.6), optional font (5.7).
- Pixel tuning inside the sizes of section 5.1, kept as named constants in the contact's file.
- `with_fx` needs a Direct2D layer. If it is missing or changes text rendering after two attempts, entrances fade without travel.
- How DirectWrite gets `tnum`, and how `gen-tokens` spells the second hero size.
- Tray icon states as `build.rs` resources or at run time.
- Widget and tile vector drawables.
- Two tests change with rulings above, on purpose: the Native fallback in `AppearanceTest` (3.1), and any PC test that pins a 0 ms entrance under reduced motion (8). `primary_is_cobalt` becomes one test per look.
- `relay_solid_is_the_tint_not_neutral_grey` (`fluent.rs`) becomes `relay_solid_is_the_relay_page_not_native_grey`, written first, on the palette: in both modes `palette_for(Look::Relay, dark).bg` is the Relay `surface` and differs from Native's, and `hc_palette().bg` is still the system background. The dialog review render (`dialog_window.rs`) drops its `solid_fill` call and clears with `p.bg`.
- Whether the PC loading skeleton moves; if it does, it becomes still.
- Existing mismatch to settle when the QR window is redrawn: it says “Scan QR”, and the phone's buttons say "Pair a PC" and "Scan code".

**Not verified:** nothing here has been rendered or built. Sizes and fit are by arithmetic until the 5.5 renders and captures.
