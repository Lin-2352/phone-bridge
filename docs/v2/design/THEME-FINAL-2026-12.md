# The final Relay theme (Part 22, 2026-12-22; layout rules Part 23, 2026-12-23; wallpaper and glass Part 26, 2026-12-24)

Relay look only. Native keeps the system's look, byte for byte. The research behind each value is in `local/wiki/theme/raw/2026-12-22-windows.md` and `2026-12-22-android-reactbits.md`.

## The verdict that started this
This is how the Part 21 renders read to a daily user of Windows and Android apps.
- They are calmer than before, the contrast is fixed, and phone Settings is the best screen.
- They are not yet professional, for five reasons:
  1. **The stage says almost nothing.** The biggest thing on Home is a drawn device in a heavy bezel whose only word is "Ready".
  2. **Edges and shadows follow four recipes.** There are thick bezels, a bright white rim on the dark dock and tab bar, and a grey smear under the dock. The smear comes from the dock's shadow being painted under its glass, which then copies it in: the middle of the bar was 17 levels darker.
  3. **The secondary pages look like another product.** Transfers, History, Devices and the phone's empty History and Remote screens are small text rows with plain buttons.
  4. **There are four selected styles.** On top of that, a solid flyout tile reads as "on".
  5. **Dark device chips are near-black holes.**

## The rules
1. **Elevation: two tiers, one shadow.**
   - **Content** (groups, rows, bubbles, cards) has a fill and a 1 px hairline, and casts no shadow. Fluent gives every surface a 1 px stroke, and an M3 outlined card has a 1 dp outline and no shadow.
     - Hairline: black at 0.08 in light, white at 0.10 in dark.
   - **Floating** (the phone's dock and tab bar) casts the one shadow: offset y 4, blur 24.
     - Light: `#102068` at 0.12. Dark: black at 0.35.
     - It is painted only outside the pane. Fluent and M3 keep shadows for floating things only, and the M3 floating toolbar has a shadow and no border.
   - **The edge of a floating pane** is the hairline. A 1 px highlight sits along the top only, fading out by 45 % of the height: white at 0.70 in light, 0.14 in dark. That is in line with React Bits' Dock edge, white at 0.08.
   - Nothing is brighter than that.
   - Part 23: the PC's start bar is a content pane like its neighbours. It has no shadow, so all panes read as one grid.
2. **The drawn devices are outlines, not slabs.**
   - The phone on the PC and the PC on the phone are drawn as a 1.5 px outline in the text colour at 0.35, over the page tint. There is no bezel and no dark screen.
   - The state words sit inside, straight on the tint (Part 23: no inner card).
   - The drawing ends above the dock, and its height is capped so the actions keep the focus.
3. **One type ramp,** the tokens' own: Caption 12, Body 14, Subtitle 16, Title 20, Display 28. The flyout already uses the same tokens; its "larger" look in the review sheet was the sheet's scaling.
4. **One list row** (PC Transfers, History, Devices; the phone's rows are unchanged this round):
   - a 28 px tonal square (accent at 0.10) around the 20 px icon, with the icon in the accent (red for a failure);
   - the title at Body 14;
   - a second line at Caption 12 in the muted colour;
   - actions as quiet buttons on the right;
   - a 4 px progress bar under the text while a file moves.
   - Rows keep their height (56 px in History, 76 px in Transfers with its bar), so click targets do not move. For comparison, M3 two-line rows are 72 dp and Fluent's SettingsCard is 68.
   - Rows sit in one content card.
5. **Empty and off states:**
   - a 40 px tonal icon square;
   - the sentence at Title 20 (the phone's `titleLarge`);
   - one muted line at Body 14;
   - at most one button.

   They sit centred in the free space. Inside *Recent* on the PC, a pane among others, the sentence is BodyStrong 14 (Part 23).
6. **One selected style per platform.** It is a tonal fill (accent at 0.12) with the text and icon in the accent: the M3 nav pill on the phone, and the Fluent fill plus left bar on the PC. A tile is solid only while its action runs.
7. **Device chips have no fill of their own** (Part 23): the dot shows the state, and with two phones a check mark shows the chosen one.
8. **React Bits is the model for parts, not code** (Relay is native):
   - **Dock:** a 1 px quiet edge. There is no magnification, because it is not a pointer-only surface on the phone.
   - **Counter:** tabular figures on sizes and progress on the PC (`fluent::text_figures`); the phone's own face is not measured yet.
   - **GlassSurface:** stands for our lens on the floating bars only.

   Rejected as noise: refraction everywhere, magnification, the 0.8 scale pop, the spring bounce, the cursor spotlight, and the animated backgrounds (Aurora, Silk, Particles).

## The layout rules (Part 23)
The owner's screenshot of 2026-12-22 showed panes that did not line up and buttons that looked bloated. The alignment tests in `pages/combined.rs` and `main_window.rs` (0, 1 and 2 phones at 100, 125 and 150 %) fail if any of these drifts.
1. **One frame.** 12 px at the sides and the bottom, and 12 px between panes. The side bar and the page start and end on the same lines, on every Relay page.
2. **PC Home is an even grid** of two equal columns: name and state across the top, the drawing beside *Recent*, the start bar beside the message bar, every bar 64 px high. The head carries a word only where there is something to do (*Pair a phone*, *Resume*, *Restart*). *Pause* is a switch in Settings, Devices, and in the tray menu.
3. **Phone Home is one even column** with a 16 dp margin. The dock and the tab bar have the same width, and the drawing's wire crosses nothing.
4. **Buttons are standard:** 32 px high and one line on the PC, 48 dp on the phone. One painter draws them all (`fluent::button_of`). An icon stands where its drawn shape, not its advance box, is in the middle (`fluent::icon_sized`).
5. **A start tile is one icon over one word.** A running one is solid and says *Stop*.
6. **One family of corners** (the owner, 2026-12-24: no boxy beside round). Relay look: what is pressed or typed in is a capsule, a circle when square; panes are 20; the rows, tiles and bubbles on them are 12; a hover or focus shape follows what it covers. The Native look keeps Windows' corners (4 for buttons and fields, 8 for rows and cards, 12 for panes).
7. **Headings are left-aligned.**
8. **The side bar slides** between 64 and 192 px in 200 ms; the fold button is a 36 px circle round its glyph, and every icon stays where it stands.
9. **Nothing jumps.** A switch's knob crosses, the mark glides to the page chosen, and a Settings page's rows rise into place, all in 200 ms; under reduced motion they are simply there. Only the place you are is filled.

The Native look keeps its own pictures.

## Glass (Part 26, 2026-12-24)
The owner: "there is still no ios style frosted glass look in both phone's and pc's ui as well and no eye pleasing background pattern at all". This section replaces rule 1's "content casts no shadow", rule 8's "glass on the floating bars only" and its rejection of animated backgrounds as a reason to have no background, the calm light of Part 21 and the corner sizes of layout rule 6 on the phone. Relay look only.

- **The wallpaper.** Behind every window and screen lie a ground colour, two ripples of five round sheets each (one from the PC at the top left, one from the phone at the bottom right) and one small warm ball between them. Each sheet has more of its ripple's colour than the one below, throws a soft shadow on it and catches light on its rim. Nothing moves by itself.
- **The colours are the state.** Connected: blue and teal. While a file moves only the phone's ripple turns amber. Connecting: paler. Paused: grey-blue. Off: grey. The phone brings a new state's wallpaper in over 900 ms; the PC changes at once.
- **Frost.** A pane shows the wallpaper behind it blurred (26 px on the PC, 26 dp on the phone) with its colour gathered 1.7 times, under one tint: white at 0.70, or #161C38 at 0.58. The PC's side bar and message bar are clearer (0.63 and 0.52): their words are few. The phone's floating bar blurs what scrolls under it and tints that at 0.55 (light) or 0.72 (dark).
- **Edge and shadow.** A 1 px light edge, brightest at two opposite corners (0.95 and 0.40 light, 0.34 and 0.08 dark), a faint gloss along the top, and the one `[surface]` shadow: on the PC under every pane of the main window (half in small windows), on the phone full under the floating bar and half under cards.
- **Words stand on panes only.** Short section headings in full ink are the exception. Text holds 4.5:1 on a pane over every state's wallpaper (`frost::` tests on the PC, `FrostTest` on the phone).
- **Without glass.** With Windows' transparency off, the PC keeps the wallpaper and paints panes and bars solid. On the phone, "reduce transparency" and Lite mode (its row says "No blur") give the plain look. High contrast paints neither on both.
- **One floating bar on the phone.** It holds Home's message box and the tabs; rows run on under it on every tab. Heads, the bottom panel, the search field and the cards have one corner of 28 dp. The message field holds the clipboard button, so the bar has one button on each side (the PC's too).
- **Code.** PC: `frost.rs` (wallpaper and glass values), `still.rs` (painted once and kept), `fluent::pane`, `lens.rs`. Phone: `ui/components/Wallpaper.kt`, `Glass.kt`, `Lens.kt`, `UnderBar.kt`.

## Values in code
- The values are generated from `design/tokens.toml` `[surface]` into `tokens.rs` and `Tokens.kt`, so the PC and the phone cannot drift apart. The phone already used `#102068` for the light shadow while the PC used black.
- Radii: the tokens' 4, 8, 12 and 20, used as layout rule 6 says.

## Not in this round
- New screens or features.
- A new font.
- Motion: AnimatedList's fade (300 ms, a 4 px rise, nothing under reduced motion) is the model for a later round.
- The phone's Transfers and History rows.
