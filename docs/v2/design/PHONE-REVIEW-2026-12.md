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

## Still to do

| Where | What is wrong | Fix |
|---|---|---|
| Questions | *Always allow* is a loose word beside two buttons; three-line bodies | Icon, title, one sentence, stacked buttons |
| Share and PC picker | Bare text rows, no state; choosing the default PC is titled "Send to" | The shared row with the PC's state |
| Scanner and pairing | No bar or way back, stray *Cancel*, the code on a beige box | The shared bar, frame, light, *Paste code* |
| Quick panel | A lighter band, "MORE" in capitals, switches out of line | The app's rows |
| Remote | Title higher than on other tabs, hint off-centre, another look in full screen | The shared bar and surface |
| History | Bands behind the days, *Keep history* in the best spot, four badge colours in circles | Plain day headings, the switch in the menu, the entry mark from Home |
| Settings | *General* holds everything left over, with Clipboard hidden in it; circles here, squares elsewhere; amber marks what is no warning | Pages for Clipboard, Appearance, Security, Background and About; one mark; amber only warns |
