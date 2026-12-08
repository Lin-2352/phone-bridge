# Combined direction: Control glass, the device on your desk, the line

Owner, 2026-12-09: one design with every feature of mockups A, B and C; A's colour with deeper, frosted, icy glass; in every button the icon and the text are centred together. Mockup: `local/design-mockups/d-combined.html` (local, not committed). He approves it before any app screen changes.

## The idea
Home is **this device joined to the other one by a relay contact**. The other device is drawn large (B) and says what it is doing. What passed between them is a conversation (C) beside it on the PC and under it on the phone. The light behind the glass is the connection's state (A).

## Layout
PC, three columns:

| Sidebar (glass) | Stage | Line (glass) |
|---|---|---|
| devices, Pair a phone, Home, History, Devices, Settings | head bar; this PC, the contact, the phone drawn large; dock of things to start | conversation; composer with Send files and Send clipboard |

Phone, top to bottom: head bar; the PC drawn as a screen on its stand with the wire; the conversation; composer dock (Send files, Send clipboard, Touchpad, Audio); tab bar.

## Every feature, and where it is
Ids are the `data-f` attributes the check script looks for.

| Id | From | Feature | In the combined design |
|---|---|---|---|
| A1 | A | Light that follows the state: blue linked, amber passing, grey not | behind everything; paused and connecting have their own tones |
| A2 | A | Glass panes | every surface: deeper blur, cool tint, bright rim, inner light, grain, two shadows |
| A3 | A | The state as a sentence | head bar, under the name |
| A4 | A | Wire between the two devices | the contact: closed, open, half while connecting, a travelling dot while sending |
| A5 | A | Big Send files, with "or drop them anywhere" | composer, left button, and the drop line above it |
| A6 | A | Big Send clipboard, with "Ctrl+V works too" | composer, right button |
| A7 | A | Start tiles with their state word | dock: each button has its name and state |
| A8 | A | A running thing fills solid | dock |
| A9 | A | Icon side bar (PC) | sidebar |
| A10 | A | Recent | the line |
| A11 | A | Tab bar with labels (phone) | tab bar |
| A12 | A | Touchpad action with its sentence (phone) | composer dock |
| A13 | A | Phone audio action with stop (phone) | composer dock |
| A14 | A | Lift on hover, press on touch | every button |
| B1 | B | The device's name as the biggest word | head bar |
| B2 | B | State dot, filled or hollow | head bar |
| B3 | B | The other device drawn, saying what it does | stage |
| B4 | B | Progress ring while sending | drawn device |
| B5 | B | "Out of reach" on the drawn device | drawn device |
| B6 | B | The PC's stand (phone) | stage |
| B7 | B | Floating dock of round buttons with labels | stage (PC), composer dock (phone) |
| B8 | B | One emphasised action and a separator | only Send files is filled; the dock separates watching and listening from controlling; a running thing is ringed and says Stop |
| B9 | B | Right-hand list with a scrollbar | the line |
| B10 | B | Sidebar with words | sidebar |
| C1 | C | Conversation: yours right, theirs left | the line |
| C2 | C | Day separators | the line |
| C3 | C | Text, link, notification, file and photo messages | the line |
| C4 | C | System events | the line |
| C5 | C | A message with a progress bar | the line, while sending |
| C6 | C | Chips for starting things | the dock (PC) and the composer dock's second row (phone) |
| C7 | C | Composer: add a file, a hint, send | composer |
| C8 | C | Head bar with avatar, state, and Pause (PC) or Settings (phone) | head bar; on the phone Settings is the tab only, not repeated |
| C9 | C | Several devices in the sidebar, Pair a phone | sidebar |
| C10 | C | Open and Show in folder on a received file or photo; an icon for notification and clipboard messages | inside the message |

Merged, not dropped: A's and B's Recent lists and C's thread are one thread; A's big send tiles, B's two dock send buttons and C's composer buttons are one composer; A's and C's state lines and B's name are one head bar.

## What this replaces
In `REDESIGN-2026-12.md` the state sentence is the largest text on Home (`hero`). Here the other device's name is largest (B) and the state sits under it with its dot (A, C); the drawn device repeats what is happening. The build follows this file for Home.

## Large text (phone)
From font scale 1.3 only Send files and Send clipboard stay pinned; Touchpad, Phone audio and the conversation scroll under them, with every sentence kept.

## Rules
- A button's icon and words are one group, centred both ways.
- Text on glass is at least 4.5:1, icons and edges that carry meaning 3:1.
- Targets are at least 44 px (PC) and 48 dp (phone).
- Paused: sending and starting are greyed and take no input. Not connected: they stay usable, as today; the PC says that files wait for the phone, its start buttons say Try, and the phone says a failed send can be retried. "Last seen" shows here, on Home, only.
- Reduced motion shows end states. Transparency off turns every pane solid.
- Every surface is frosted. Panes fill with a blurred copy of the app's own painted light (Windows: made when the state or size changes; Android: Haze); messages, buttons and the drawn devices are painted frost (tint, sheen, lit rim, grain). Only the phone's floating bars blur content that scrolls. Windows cannot frost the desktop per pane.

## Motion
| What | How |
|---|---|
| State change | the light's colour and drops glide (0.9 to 1.2 s); a changed sentence slides in (0.4 s) |
| Contact | the arm springs shut or open; it swings while connecting; one ripple when it closes |
| Sending | ring, bar, arrow on the wire and words move together, at the real progress |
| Message | rises and settles (0.55 s); the line scrolls to it |
| Buttons | rise on hover, settle on press (spring) |
| Pages | old one leaves (0.15 s), new one slides in from the side of its tab (0.46 s); the selected pill glides |
| Running audio | its icon breathes slowly |

Reduced motion: every one of these jumps to its end state, and nothing loops.
