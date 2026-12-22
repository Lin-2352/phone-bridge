# The final Relay theme (Part 22, 2026-12-22; layout rules added in Part 23, 2026-12-23)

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
2. **PC Home is an even grid** of two equal columns: name, state and *Pause* across the top; the drawing beside *Recent*; the start bar beside the send box, both 80 px high. Two columns appear only where they fit beside the side bar.
3. **Phone Home is one even column** with a 16 dp margin. The dock and the tab bar have the same width, and the drawing's wire crosses nothing.
4. **Buttons are standard:** 32 px high with 4 px corners and one line on the PC, 48 dp on the phone. One painter draws them all (`fluent::button_of`).
5. **A start tile is one icon over one word.** A running one is solid and says *Stop*.
6. **Corners:** 12 for panes, 8 for tiles and rows, 4 for buttons; the hover shape follows what it covers.
7. **Headings are left-aligned.**

The Native look keeps its own pictures.

## Values in code
- The values are generated from `design/tokens.toml` `[surface]` into `tokens.rs` and `Tokens.kt`, so the PC and the phone cannot drift apart. The phone already used `#102068` for the light shadow while the PC used black.
- Radii stay as they are: 4 for controls, 8 for overlays, and the cards' own radius.

## Not in this round
- New screens or features.
- A new font.
- Motion: AnimatedList's fade (300 ms, a 4 px rise, nothing under reduced motion) is the model for a later round.
- The phone's Transfers and History rows.
