# Relay components, states and words

The second half of the design standard. [PRINCIPLES.md](PRINCIPLES.md) holds the tokens, the contrast floors and the anti-AI-look checklist; this file holds what each kind of control is, how it behaves in every state, and the words both apps use. Where the code and this file disagree, this file wins and the code is changed (ruling R11.1, 2026-12-03). Findings in [AUDIT-2026-12.md](AUDIT-2026-12.md) cite the rule they break by its number (C1.2 and so on).

Each rule is checked by a test where a test can see it; the test is named in brackets.

## C1 Popups: every popup is Relay's own
1. Every dialog, menu, notice and picker is drawn by Relay in its own style, in the look and theme the person chose.
2. Banned on the PC: `MessageBoxW`, `TaskDialog*`, `CreatePopupMenu`, `TrackPopupMenu*` (scan test `no_win32_popup_menus_or_message_boxes_left`). The PC's own parts are `menu.rs` (menus, at the tray or at a point in a window) and `dialog_window` (questions, notices, details).
3. Banned on Android: `android.app.AlertDialog`, a bare `SnackbarHost`, `DropdownMenu` and `AlertDialog` outside the Relay wrappers (scan tests `no_platform_alert_dialog`, `no_stock_snackbar_host_outside_the_relay_one`, `no_stock_dropdown_menu_outside_the_relay_one`). Android's own parts are `RelayDialog`, `ConsentDialog`, `RelayMenu`, `RelaySnackbarHost` and `DevicePickerSheet`.
4. Things Windows or Android draw themselves and Relay cannot restyle: Windows toasts, Windows Hello, the UAC prompt, Android's capture prompt, the biometric prompt, system notifications, the share sheet. Relay only chooses their words.
5. A popup opened for one item (a History row, a device) closes when that item goes away, and never acts on an item that is no longer there.

## C2 Dialogs
1. Title in sentence case, a question or a name. Body says what happens, in one or two sentences.
2. Buttons, right to left: the main action (filled), then the other answers as text buttons. On Android the confirm button sits on the right, dismiss on its left (Material). On the PC the main action is the rightmost button.
3. A blank or missing label draws no button (test `a_blank_label_draws_no_button`). A dialog whose only action is to stop waiting shows "Cancel" as a text button, never as the filled main action (test `a_progress_dialog_has_no_filled_cancel`).
4. A destructive action (disconnect, remove, delete, forget) is always confirmed first; its button is red (`danger`) and names the action ("Disconnect", not "OK").
5. Consent questions: Enter never answers them; Esc, Back and any close without an answer mean Deny (ruling R10.1).
6. Content longer than the window scrolls inside the dialog; the buttons stay visible.
7. Radius: PC 8, Android 28 (PRINCIPLES).

## C3 Notices: when to use a bar, a toast, a dialog or the row itself
1. A timed bar (Android `RelaySnackbarHost`: 16 dp corners, `surfaceContainerHigh`, `onSurface` text, at most two lines, 4 s, 10 s when it has an action) only confirms something the person just did ("Copied", "Sent to ROG"). It never carries an explanation the person needs to act on.
2. An explanation ("This file was not kept", "Turn on Relay control on the phone") lives where the person is looking: in the row's Details, in a dialog, or on the screen as a line of text.
3. An Android toast only from a place with no Relay window (a tile, a widget, the share target finishing, a notification action); one line, at most 60 characters (the scan test `toasts_only_where_allowed_and_short` is not written yet: audit row AND-8).
4. A Windows toast for things that happen while no Relay window is open (a file arrived, a phone asked for something). Clicking it opens what it is about (ruling R10.2).

## C4 Text field
1. One kind per platform: the PC search field (own-drawn, 32 px high, radius 4) and Android `PillSearch`.
2. It shows a placeholder while empty ("Search settings", "Search history"), the typed text, a caret while focused, the selection, and a clear button while it has text.
3. On the PC the field's text, caret and selection are drawn by Relay over every backdrop (glass or solid); nothing in it may depend on Windows drawing a child window (tests in `search_box.rs`, `a_typed_query_is_visible_in_the_render`).
4. On Android the keyboard shows the Search key, and Enter does the search.
5. A field belongs to its page: it scrolls with the page, and nothing under it takes clicks.

## C5 Rows, empty states, banners
1. One History row per platform: icon, title (one line, cut with an ellipsis), one line of detail, time. History and Home's "Recent" use the same row and the same tap rule (R11.5).
2. Tapping or clicking a row does the one obvious thing: opens the file if it is a file Relay kept, otherwise opens Details. "…", right-click or long-press opens the row's menu with the same items and words on both apps (tests `a_click_on_a_row_that_is_not_a_file_opens_details`, `a_row_that_cannot_open_asks_for_details`).
3. A tooltip appears on a row only when its text is cut (test `a_row_that_fits_has_no_tooltip`).
4. One empty state per platform (`EmptyState`): a title, one line of hint, an optional action. Search with no results uses the same part ("No results for “x”").
5. One "live now" banner per platform for a share in progress: what is shared, with whom, and Stop.
6. Android touch targets 48 dp or more; PC click targets 32 px or more.
7. In the Relay look a row's leading icon sits in a tonal square: accent at 0.10 with the icon in the accent, red for a failure (PC 28 px around the 20 px icon box, so rows keep their height and click targets; `widgets::lead_icon`). The empty state opens with a 40 px tonal square and puts its sentence at Title 20 (`widgets::empty_state`; the phone's `EmptyState`). Rules 4 and 5 of `THEME-FINAL-2026-12.md`.
8. One selected style per platform in the Relay look: a tonal accent fill (0.12) with the label and icon in the accent, for the PC side bar, the Settings sub-nav and the chosen phone (`widgets::selected_style`, test `one_selected_style_in_the_relay_look`) and for the phone's tab bar. A tile is solid only while its action is on.

## C6 Focus, hover, pressed, keys (PC)
1. Every control that takes the keyboard shows one focus ring: 2 px, `primary`, radius of the control plus 2, drawn only after keyboard use (Tab, arrows), never after a click.
2. Hover is the text colour at 0.06 over the control's fill; pressed 0.12; disabled is the control at 0.40 with no hover.
3. Buttons and fields are 32 px high, radius 4; windows, flyouts, menus and dialogs radius 8 (`RADIUS` tokens, scan test `every_corner_radius_comes_from_the_tokens`).
4. Every window: Tab and Shift+Tab move focus in reading order; Enter and Space press the focused control; Esc closes a popup or dialog (but never answers a consent question with Allow); arrow keys move inside lists and menus.
5. Every window opens on the monitor of the window or the click that opened it, at that monitor's scale, and follows a scale change (`WM_DPICHANGED`).

## C7 Glass
1. Glass only where it solves layering (PRINCIPLES rule 10). On the PC: the tray flyout and the main window's title bar and navigation rail. Menus, dialogs, the QR window, the transfers card, the camera and screen windows, and the main window's content pane are solid (menus: ruling R11.12, they are drawn on an opaque surface).
2. Text on glass sits on a tint drawn at 0.70 opacity or more (the alpha drawn, not the token's: test `chrome_tint_alpha`), over any backdrop.
3. Solid surfaces use the look's own page colour, its `surface`: Relay paper or night, Native its neutral grey (test `relay_solid_is_the_relay_page_not_native_grey`). The Relay tint is only the glass wash.
4. The main window follows the Windows transparency switch while it is open, as the flyout does.
5. Android ships no glass at present: no setting may promise it.
6. Elevation in the Relay look has two tiers, from `design/tokens.toml` `[surface]` on both apps. Content (groups, rows, bubbles) is a fill and a hairline with no shadow. A floating layer (the PC dock, the phone dock and tab bar) casts the one shadow, painted outside the pane only, because under glass it would show through as a smear (test `a_floating_shadow_never_darkens_its_bar`). Its edge is the hairline plus a top highlight, nothing brighter (test `a_dark_bar_has_no_bright_rim`).
7. Drawn devices (the phone on PC Home, the PC on phone Home) are outlines in the text colour at 0.35, with their words on a content card and a capped size (test `the_drawn_phone_stays_on_its_stage_and_keeps_a_modest_size`).

## C8 Numbers and time
1. One size formatter per app, decimal units: "820 B", "20 KB", "9.5 MB", "1.2 GB" (one decimal under 10, none above).
2. Times follow the device's 12/24-hour setting; "Today", "Yesterday", then the date in the device's format.
3. Counts in words people use: "3 files", "1 file".
4. On the PC, live counters (a size or a percentage that changes while you watch) use tabular figures in the Relay look, so the line does not jitter: Segoe UI Variable's figures are proportional by default (`fluent::text_figures`, test `live_figures_keep_one_width`).

## C9 Words
1. **History** is the name of the record of what passed between the devices, on both apps (navigation, page title, settings, menus); Home's short list is **Recent** (ruling R11.4).
2. Consent answers: **Deny / Allow once / Always allow**. Playing PC audio on the phone: **Cancel / Play once / Always play**.
3. A file offer: **Decline / Accept**.
4. Nothing paired: the PC says **No phone paired**, the phone says **No PC paired**, with the action **Pair a phone** / **Pair a PC**.
5. Link state words come only from the one formatter on each side (`link_text.rs` on the PC, `LinkText.kt` on the phone): **Connected**, **Connecting…**, **Not connected** plus the reason.
6. Stop actions name what stops: **Stop camera**, **Stop screen**, **Stop phone audio**, **Stop PC audio**.
7. Sentence case everywhere; no full stop at the end of a label or button; "Relay" only from `APP_NAME` / `app_name`; "Couldn't", not "Could not", in messages.
8. Never show an internal name (an enum, a key, a code) to a person (test `the_unlock_prompt_never_shows_an_internal_name`).

## C10 Settings
1. A row does what its words say; a row that changes nothing is removed, not kept "for later".
2. A switch shows the state in effect. When something else forces it (battery saver forces Lite mode), the switch shows the forced state, is disabled, and its second line says why (test `the_lite_switch_shows_the_effective_state`).
3. Every row that is drawn can be found by Settings search, and a hit scrolls to its row (test `every_drawn_row_is_searchable`).
4. A switch that lowers protection (share clipboard, accept files automatically, always allow) asks for the unlock wherever it is flipped, in Settings or the Quick panel (test `the_panel_and_settings_use_one_rule`).
