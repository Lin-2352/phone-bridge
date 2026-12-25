# Phone app: design review, December 2026

Judged from 128 test renders of every screen in light and dark. "Done" means built, tested and looked at again in the
new renders; what only a phone can show is in `docs/v2/DEVICE-CHECKS.md`.

## Home

| What is wrong | Fix | State |
|---|---|---|
| A fifth of the screen draws a PC to say "Ready", and the state is said up to three times | One pane: a small drawing, the PC's name, one state line, *Transfers* | Done |
| *Phone audio* cannot be pressed until audio runs; *Touchpad* repeats the Remote tab | *Send files* and *Send clipboard* only. What runs has its own row with *Stop* | Done |
| Without a PC four buttons look alive and do nothing | One button: *Pair a PC*, or *Turn on Relay* | Done |
| Messages are slabs of text, each with its time, cut in half at the top | An icon or the picture itself, one time for each group, a soft top edge | Done |
| The card that asks for attention is mostly empty | One row: mark, sentence, action | Done |
| "Sharing" is shown while the link is lost | "Reconnecting to …" and what happens next | Done |
| "Sending, 41%" could stay after the link was gone | Said only while something moves | Done |

## Transfers and sending files

| What was wrong | Fix | State |
|---|---|---|
| "Waiting to X", "Done to X"; no icon, percent, speed or *Cancel* | "Waiting for X to accept", "42% · 12 MB/s · 8 s left", "Sent to X · 148 MB"; a mark, *Cancel* and *Retry* on each file | Done |
| Every failure asked "Is Relay running there?" | The real reason: declined, too large, nobody answered, not reachable | Done |
| A batch that failed left up to 20 notifications, most with a dead *Retry* | One message for the batch, *Retry all*, and *Retry* on each row | Done |
| Two files at once shared one progress line that named either | "Sending 3 of 10 · name", "Receiving 2 files" | Done |
| Android's share sheet froze while files were opened | The question shows at once; files open behind it | Done |

## Questions, scanner, touchpad and History

| What was wrong | Fix | State |
|---|---|---|
| *Always allow* was a loose word beside two buttons; three-line bodies | Icon, title, one sentence, three equal buttons | Done |
| The PC picker and the quick panel had their own bare rows | The app's row with the PC's state | Done |
| The scanner had no way back but a stray *Cancel*; the code stood on a beige box | A frame, back, light, *Paste the code instead*; the code in the accent tint | Done |
| The PC's code window named a button the phone does not have | "Open Relay and tap Pair a PC" | Done |
| Remote: title higher than on other tabs, hint off-centre, another look in full screen | The shared bar and surface; momentum, sideways scroll, pointer speed | Done |
| Tabs changed with a jump | The new page slides in from its side and the marker glides; tapping the open tab goes to the top | Done |
| History: bands behind the days, *Keep history* in the best spot, four badge colours in circles, an ISO date | Plain day headings, the switch in the menu (off still asks), the entry mark from Home, the phone's own date format | Done |

## Settings and the first minute after pairing

| What was wrong | Fix | State |
|---|---|---|
| *General* held everything left over, with Clipboard hidden in it | Pages for Clipboard, Appearance, Security, Background and About; a page for each PC | Done |
| Circles here, squares elsewhere; amber marked what is no warning | One mark; amber only warns | Done |
| Always allow and Never were spread over several pages | One place: the PC's page, *Ask*, *Always* or *Never* for each thing it may ask | Done |
| Switches looked on before the first pairing and were off after it | "Pair a PC first", off and not pressable | Done |
| A search hit opened a page and left you looking for the row | The row comes into view and glows once | Done |
| A new PC shared nothing, and only a notification said so | One sheet after pairing asks what to share; closing it leaves everything off | Done |

## The light

| What was wrong | Fix | State |
|---|---|---|
| Round spots with a white middle showed behind the lists | They keep their own colour and fade softly | Done |
| Sending in the dark reads as brown | A dusky rose looked better, but both apps share these colours, so phone and PC must change together | Next PC round |

## The review of the finished work

One Opus review of the whole change found 1 blocking, 11 other and 8 minor points; all blocking and should-fix ones are fixed (`4f62e37`), and the missing Transfers parts are built (`eddd515`): "3 of 10", Open, Share, thumbnail and Save again on a received file's row.
