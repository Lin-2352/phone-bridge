# Changelog

## 0.3.0 (not released yet)

### Added
- **Start things on the PC from the phone.** Under the PC's name on the phone's Home: *Phone audio*, *PC audio*, *Screen*, *Camera* and *Lock PC*. A button is lit while its share runs and a second tap stops it. A start you tapped skips only Relay's own question on the phone; *Never*, a locked phone, the unlock and Android's prompts stay. While PC audio plays, its line has *Play/Pause* (needs *Let my phone control this PC*). The PC needs this version too.
- **Message text is hidden until you ask.** With *Show message text* off (the default), a message reads its length with an eye; Windows Hello or your fingerprint shows it. *Keep message text for* picks until closed, 7 days (default), 30 days or forever; it is saved only if the device has a lock, always encrypted. Copy buttons say *Copied*. Long messages open with *Show more*, History searches shown text, and Home has *Go to the newest*. Over Remote Desktop the eye is refused. Messages from before this version have only their length.
- **Pause, resume or remove sends on the phone**, one file or all. Paused files are still there after Relay closes, and removing a PC deletes its paused files.
- **The widget turns Relay on and off.**
- **Things move instead of jumping.** On the PC, switches slide across, the side bar's mark glides to where you go, a Settings page and the undo bar come in, History days open and close and rows close up after a delete, and menus and the tray window slide out of where you clicked. On the phone, rows a switch brings in open instead of appearing. With Windows' or Android's animations off, nothing moves.
- **Even shapes.** The tray window's six tiles are one grid without headings, and the phone's *Notifications on PC* switch is on only while Android actually lets Relay send them. In the phone's Relay look cards and panes share one round corner, and in *Native* the *Fix* button can be seen and no tile is left alone at half width.
- **Buttons answer the pointer everywhere.** The screen-mirror and camera windows' buttons now show when the pointer is on them and when they are held, holding any button shows in the dark too, and in *View only* the screen window's *Back*, *Home* and *Recents* are greyed because they do nothing. The send icon is only on what sends, and the pairing code has the same margin above it as beside it. The pointer now only tints a button, so it no longer turns from glass to flat under it, and filled buttons on the PC (*Send*, the chosen option in Settings) show hover and press, which the old wash did not.
- **Rows line up.** On the phone, *History* and *Transfers* rows have the same margins as Settings and their dividers start where the words do. On the PC, a *Native* History day keeps its card while it opens and closes, the *Native* “…” button's dots sit in its middle, and a failed file's reason takes only the lines it needs.
- **The small transfer window** can be used from the keyboard (Tab and the arrows), its buttons answer the pointer like the dialogs' do, and each file's words, bar and buttons sit together.
- **A cleaner Relay look.** The dock and the phone's tab bar have a quiet edge and a shadow that stays outside them (it used to show through the glass as a grey smear). The drawn phone and PC on Home are light outlines instead of dark slabs. History, Transfers and Devices rows open with a tinted icon mark, empty screens say what to do at a readable size, a selection looks the same everywhere, and on the PC sizes and percentages no longer jitter as they count. Native is unchanged.
- **A calmer Relay look.** Floating layers (the Home dock, the phone's tab bar) cast one soft shadow with no banding; cards and sheets have a hairline and no shadow. The coloured light is quieter. On the PC, Settings and Devices group their rows into one card. Native look is unchanged.
- **A new Relay look.** With Look set to *Relay*, both apps sit on a soft light whose colour says what the connection is doing (connected, sending, connecting, paused, off), with frosted cards on top. On the PC a wide window names its pages in a sidebar, and Home draws the line between PC and phone and puts what passed beside it. *Native* is unchanged.
- **Make way for banking apps** (phone, Settings, General). One tap switches off what Relay has on that banking apps often refuse to run beside, and names what only you can switch off. It cannot promise a particular bank will open.
- **Fixed:** Accept on a file's notification now works when *Ask to unlock before accepting a file* is on; a "Tap to open" note stays until you use it; a clipboard note you dismiss is forgotten; the PC no longer redraws on a timer while minimised, shared-text notices no longer pile up, and the transfer window is resized after being dragged to a screen with another scale.
- **Notifications that go by themselves.** The phone has a new switch, off by default, that removes Relay's information notifications (received files, links, clipboard and "did not start" notes) after a time you pick, from 10 seconds to 60 minutes. Questions, running shares and anything that needs you stay. Their text now expands. On the PC, Settings, Notifications, picks how long Relay's own notifications stay (30 seconds, 2 minutes as before, 10 minutes) or keeps them until you dismiss them.
- **"Last seen" is on Home only.** The phone's PC picker now says *Connected* or *Not connected*.
- **Ask to unlock before accepting a file** (phone, off by default, Settings under Security). With it on, Accept on a file's notification asks for your fingerprint or screen lock first.
- **Files that stop part-way continue.** If the link drops during a transfer, the receiving device keeps what arrived (up to a day, within a size limit) and the sender sends only the rest. After a dropped link the PC retries by itself while each attempt gets somewhere (up to three times); on the phone the *Retry* button on the notification continues the transfer. Relay 0.2.0 devices still work; they just start over.
- **Send queue.** Files wait in line per device (up to 64). *Pause queue* on the PC's Transfers page stops the file being sent and keeps its place, so *Resume* sends only the rest; waiting files are listed with a *Remove* button, and after a restart they come back paused.
- **Drag and drop.** Drop files on the PC's quick panel, main window or screen window; with several phones paired Relay asks which one. On a tablet, foldable or other wide window, drop files from another app onto Relay to send them to the default PC.
- **The unlock gate and *Disconnect everything*.** Sensitive switches ask for your fingerprint or Windows Hello first; one action closes every connection and turns every "always allow" off.
- **Per-device permissions.** Each paired device has its own "always allow" answers and a default device; the phone can also rename a PC and set *Never*, which refuses without asking; sends ask which device when several are paired.
- **Keyed discovery.** Paired devices find each other without anyone else on the network being able to tell them apart or plant an address.
- **A Windows installer** (per user; an administrator install also adds a firewall rule for Private networks only) next to the portable zip, and a Windows on ARM build that has not been run.
- **Release integrity tooling.** A signing step for Windows files is in the build. It is not switched on: no certificate is set up yet.
- Redesigned PC windows and a Transfers screen on the phone.
- **Pause for an hour.** In the tray menu, beside Pause. Relay resumes by itself, and a restart keeps the time that is left.
- **Open links from the phone right away** (off by default; Windows Hello to turn on). Web links only, public sites only, never while the PC is locked or nobody is at it, at most one every 10 seconds.
- **Always accept from this phone.** A third answer on an incoming ordinary file. Programs, scripts, libraries and shortcuts still ask or are refused, and the answer covers that phone only.
- **Ctrl+V on Home or Transfers sends the clipboard.** The tray menu also gains *Pair a phone* and *Open received files*.
- **Android:** long-press the app icon for Send clipboard, Send file, Touchpad and Pair a PC; Home lists what the PC starts instead of tiles that only showed a message.
- **Get the phone's clipboard from the PC.** With clipboard sharing on, press Ctrl+Alt+V. The PC also asks by itself when you come back to it. The phone must be unlocked, and Relay needs *Display over other apps* there.
- ***Send to PC* in the phone's text-selection menu**, and ***Send copies right away*** (off by default).
- **Transfers on the PC:** pause, resume or cancel one file, tick several, or *Cancel all*.
- **Keep Control on between sessions** (off by default).
- **32-bit ARM code (armeabi-v7a)** is in the Android build.
- **Lite mode** on the phone, and a **Look** choice on both apps.
- **Reset and pair again** when the phone can no longer open its own keys.
- **Each paired PC is its own entry in Android's share sheet.** A new switch, *Send without confirming* (off by default, asks for the unlock), skips the confirm question. *Disconnect everything* turns it off.

### Fixed
- **PC, Relay look:** the flyout's tiles and drop zone centre their icon and label as one group; Home's second column starts level with the phone card, and a short last row of Quick actions shares the whole width instead of leaving an empty slot. The Native look is unchanged.
- **Phone:** nothing new is asked once Relay is being turned off. A consent question survives a dark-mode switch or an unfold instead of declining or asking again. After a crash, a volume you have set since is left alone. A notification button no longer answers past an unlock gate turned on after it appeared. The camera notice says when it is reconnecting, and the widget finishes redrawing before Android can drop it.
- A screen or camera view that ends because the link went quiet is treated as a dropped link, so it can resume without asking again. Pairing no longer gets cut off while every step is still within its own time limit. When logs run out of space, folders dated in the future go before real days.
- **PC:** a second unreadable history no longer replaces the first one that was kept aside. A transfer window you move stays where you put it, and a button no longer stays pressed after Alt+Tab. Two quick clicks on the Windows Hello switch no longer cancel each other out, and the switch's text says when it can still be turned off. A device list or default phone that cannot be saved is now noted in the log. The identity key's temporary copy is wiped from memory.
- Pausing Relay also refuses a pairing question left open.
- Removing one phone no longer stops another phone's audio or reconnects, and deletes the removed phone's half-received files.
- A transfer window button acts on the file it was drawn on, even if the rows moved.
- The virtual camera turns black when Relay on the PC stops, instead of keeping the last picture.
- Phone audio on the PC ends with a message when the playback device is removed.
- Keys and buttons held by remote control are released when the other device goes silent.
- **Android:** *Allow once* on the control notification respects the unlock gate; allowing the camera no longer leaves PC input paused after the screen goes off and on; *Turn on* with unreadable keys leads to the reset.

### Changed
- **The Relay look has its own blue-ink colours** (paper, sheet and ink for light and dark) on both apps; the Native look keeps today's colours. The widget follows the chosen look.
- The wire protocol's draft label is gone; new fields are optional, so 0.2.0 devices ignore them.
- **"Connected" means the phone and the PC can reach each other.** While the phone's screen is on it keeps one quiet link to its PCs, so both sides show Connected, Connecting… or Not connected with the reason (for example "A VPN on this phone is blocking Relay" or "This phone isn't on Wi-Fi"), and a state never stays wrong after a missed event.
- **Questions offer a one-time yes, an "always" and a no** (*Allow once*, *Always allow*, *Deny*; on the PC, audio says *Play once*, *Always play*, *Cancel*). The microphone has no "always"; "Always" is kept per device and can be set back to asking in Settings. Back, Esc, or closing the question without an answer means Deny.
- **Playing PC audio on the phone mutes the PC's own speakers** and restores them however the share ends.
- **The phone's screen on the PC:** *View only* blocks every key and click, and the window says why touch is unavailable when Relay control is off on the phone.
- **Audio from the phone survives a dropped link:** the PC retries for 2 minutes and the phone keeps its capture for 150 s, without asking again.
- **Relay control switches itself off** after a session, and after 2 minutes if no PC used it, because payment apps refuse to run while an accessibility service is on.
- **Received files are announced with their count** ("Pixel sent 3 files"), with a setting to turn the announcement off. A long Relay toast opens in full when clicked.
- **Pause keeps its place:** a paused file continues from where it stopped.
- **Check for updates** in Settings on both apps asks GitHub's release list once, when pressed, and opens the release page of a newer version; nothing is downloaded or installed, and nothing is checked in the background.
- **The phone asks before it sends** what you share to Relay, or send from selected text (*Send to <PC>?*).
- **Received files are marked as downloaded** on the PC. Programs and scripts ask even when files are accepted automatically.
- **"Always allow" does not apply while the phone is locked.**
- **Relay's Windows notifications clear themselves** from the notification centre: its own after 2 minutes, a phone notification after 10, a call after 1.
- **The PC says why it is blocked:** when Windows calls the network *Public*, or when Windows camera access stops the webcam.
- **Alarms and ringtones are never silenced** during an audio share.
- **Shared text stays out of Windows notifications** unless *Show shared text in notifications* is on. *Copy shared text automatically* is a new switch; both start off.
- **Windows Hello can be switched per area:** saving incoming files, audio sharing and phone control.
- **Volume keys in every app** (off by default): Relay control holds the keys while a share runs.
- ***Your phone's background settings*** in the phone's Settings links to the maker's options that keep Relay running.

### Fixed (December UI audit)
- **The PC's search field shows what you type**, also on glass: Relay draws the text, caret, selection and placeholder itself. History's field scrolls with its page.
- **History rows use Relay's own menu and Details** on both apps instead of the plain Windows menu, the Windows message box or the stock Android bar. A row that is not a file opens its Details, which say first why it cannot open.
- **"Send to PC?", "Change PC" and the widget's PC list** on the phone are Relay's own dialog and sheet, in the theme you chose, and ignore taps made through another app's overlay. On Android 12 and later they hide other apps' overlays while open, so a screen dimmer does not make their buttons dead.
- **One look on the PC:** one focus ring, corner radii and hover from the design tokens, 32 px buttons, Relay glass at its full tint, and with transparency off the Relay look keeps its own colour.
- **Windows open where you are:** dialogs, the camera window and the transfers card open on the monitor under the pointer, and every window follows a move to a monitor with another scale. Enter no longer cancels pairing in the QR window.
- **One word for one thing:** History (not Timeline), Deny, No phone paired on the PC and No PC paired on the phone, Accept for a file offer, Pair a phone for the PC's pairing control (the phone's hints name it the same) and Stop camera; the phone's Home words the link the same way as its notification. Sizes read the same on both apps ("820 B", "20 KB", "9.5 MB").
- **Relay.exe names itself Relay** in Explorer and Task Manager, and the Start with Windows entry is called Relay (an old "Phone Bridge" entry is moved over, never doubled).
- **The phone asks for the unlock wherever protection is lowered:** the Quick panel and Settings follow one rule (Share clipboard, Passwords and codes, Accept files automatically, control, screen and audio without asking); *Disconnect everything* asks first; a switch changed while Relay is off keeps its value.
- **Phone dialogs and History:** a lone Cancel is drawn as text, per-PC permissions show Ask, Always and Never, open dialogs and typed text survive rotation, History times follow the 12/24-hour setting, and the settings that changed nothing (*Reduce transparency*) are gone.
- The screen window sends Dim again when Relay control comes back on the phone; a share question on the phone gives up before the PC does.

### Fixed (found on the phone and by review, Part 12)
- **A see-through notification picture no longer arrives with a black square.** The phone sends it as PNG (JPEG when it has no see-through parts); a PC older than this build shows no picture for a PNG.
- **Files Windows runs or reads by itself are no longer saved without a question** when "Accept files automatically" is on: libraries, drivers, more script types, `desktop.ini` and `.search-ms` now ask or are refused.
- **The PC no longer asks an idle phone for its clipboard:** an automatic request goes only to a phone whose screen is on, or was a moment ago.
- **A large batch is no longer refused part-way:** the sender waits for a free slot instead of having the 31st file in a minute declined.
- **Files for a phone that went away wait** in the queue, which pauses, instead of all failing within seconds; Retry sends only to the phone the file was meant for; a queue file that cannot be read is set aside, not overwritten.
- **A copied picture that cannot be sent is not retried after every touch**, goes only to PCs whose clipboard sharing is on, and a retry goes only to the PCs that missed it.
- **A received file that cannot be saved to Downloads is kept** in Relay's own files, announced once and tried again at the next start.
- **Text a PC sent to the phone is no longer sent back to it**, and blocking an app also withdraws its notifications from the PC.
- **A late answer starts nothing:** answering Android's capture or permission question after the PC gave up no longer starts a share or saves *Always allow*. Confirming a pairing on the phone asks for the unlock.
- **Home stops redrawing at full speed** while connected; reduced motion follows Android's animation setting.
- **A new setting, *Sharp phone screen*,** shows the phone's screen at full resolution.
- A link that was lost and replaced no longer reads *Can't reach*; the status pill follows a change of display scale; the PC's text log is capped.
- **A received file is on the disk before the sender is told "saved".** The PC's settings, the list of half-received files and the remembered addresses are written the same way, so a power cut does not bring one back empty.
- **"Pause for an hour" cannot last longer** when the PC's clock is set back during the pause: it ends an hour from now at most.
- **More installer and theme types ask first:** `.msixbundle`, `.appxbundle`, `.appinstaller`, `.theme`, `.themepack` and `.deskthemepack`.
- **The phone keeps a history it cannot read** as a `.bad` file beside it, as the PC does, instead of deleting it. *Clear history* removes that copy too, on both.
- **A crash in the phone's native code leaves a note** in the log's `crash.txt`: where it happened, never what was being sent.
- **The sender waits longer, up to 30 minutes, for a big file to be saved** on a slow disk or another drive, and a retry after a lost answer does not save the file twice.
- **`Relay.exe --send` with a relative path works** while Relay is running.
- **On Android 10 and 11, a tap made through another app's overlay** can press only Cancel, Deny or No.
- **Narrator can read the quick panel**, and wrong pairing codes are limited (3 per address in 10 minutes; 10 from anyone cancel the code). Both were 0.2.0 known issues; the second is reduced, not removed.
- **A phone that is locked refuses notification actions that need an unlock**, and a copy another app marked private is not sent.
- **A one-time code is no longer stored in the Windows notification** that offers to copy it.
- **A busy Windows Hello refuses** instead of letting the question through.
- **Turning phone control off ends every control session**, not only the newest.
- **A click on a Windows pop-up can no longer act on an older link or file**, and "Always" is saved only when the answer was in time.
- **One pairing attempt per network address at a time.**

### Not done yet
- The update check does not verify a signature: it only says that a newer version is listed and opens its release page.
- The phone does not retry a dropped link by itself. The PC's *Retry* button on a failed row sends outside the queue.
- Most of this version has been tested by automatic tests only. The checklist of what still needs a person with a phone is `docs/DEVICE-TEST-CHECKLIST.md`.

### Added (since 0.2.0, earlier work)
- A PC asking for control while *Relay control* is off now sends you to Accessibility settings, or posts a notification that does if Android won't let Relay open them from the background. The request waits up to 40 seconds for you to turn it on, instead of being refused on the spot.

- *Silence earphones too*, on by default. Turned off, connected earphones keep playing during a share, and the audio also goes to the PC.

### Fixed
- Notification access and PC control: on Android 13 and later, an APK from outside Google Play can find these switches locked. *Grant* and *Fix* now explain how to unlock them and open the right pages, instead of leaving you at a greyed-out switch.
- Turning Relay off and on again could leave it unable to start until the phone killed it. A finished camera, screen, audio or touchpad session kept the network port busy. Those sessions now let go of it, a failed start is retried, and if it still fails you're told and the reason is logged.
- The status said "<PC> not reachable" whenever no session was open, even right after a transfer worked. It now says that only after an attempt really failed.
- Sound could be heard from the phone during an audio share: games stayed loud, because Android applies the silencing effect to only one audio output, and opening one played sound before the phone went quiet. With *Silence this phone while streaming* on, the phone is now muted from the start of a share.
- The volume keys now set the PC's level in every app. Apps that keep the keys for themselves, like YouTube and Instagram, get the normal volume bar, already at the PC's level. Games on the low-latency output get a cast-style bar.
- Audio lag: the PC held 170 to 340 ms of sound, and now holds what the network needs, usually about 100 to 120 ms.
- Audio crackling and skips: a bug in the audio library left playback at normal priority, so a busy PC could run the sound device dry. Small drifts are now played off by a change of speed too slight to hear, instead of a skip.
- An audio share could end by itself with "the app does not allow capture" when nothing was playing but an app held a silent player open, as YouTube's home screen does. Silence never ends a share now. If an app seems to be playing and no sound arrives for 10 seconds, the share's notification says so.
- A stray tap beside a screen, camera or control question no longer counts as Deny.
- Turning on "Let my PC control this phone" while Relay control was off also gave every paired PC permission to skip the question. It now only leads to the Accessibility page.
- The PC no longer says a phone "declined" control when Relay control was simply off.

### Known issues
- Play Protect can block installing the APK from a browser, messaging app or file manager in regions with enhanced fraud protection, including India, because Relay declares a notification listener and an accessibility service. No code change avoids this while both features stay in the APK. See [If Android blocks the app](../README.md#if-android-blocks-the-app).

## 0.2.0 (2026-11-04, pre-release)

### Added
- Audio sharing in both directions: hear the phone on the PC, or the PC on the phone, including from the tray's quick panel.
- While sharing, the phone stays silent and its real volume bar sets the level on the PC. Your own volume comes back when you stop.
- Redesigned Windows and Android interfaces, with a quick panel on the PC and a widget and quick tile on the phone.
- Clipboard pictures.

### Changed
- The portable PC build no longer needs a launcher script or the Visual C++ runtime: run `Relay.exe`, and everything stays in the `data` folder beside it, logs included.

### Fixed
- A paired PC could send a "link" such as `upi:` or `tel:` that opened on one tap. Only `http` and `https` addresses open now; anything else arrives as plain text.
- Removing a PC left its "always allow" for control and screen in place, so pairing it again skipped the question.
- The Allow button for PC control can no longer be used from a locked screen.
- Android's share sheet could be pointed at Relay's own files with a `0@` address.
- Home described a microphone share as "what this phone plays".
- Sharing notifications stayed up after turning Relay off.
- A forced stop mid-share left the phone's volume wrong until Relay next started.
- Restart in the tray could fail to come back when the install path has spaces.
- Notifications showed as working in Settings even when Android hadn't connected the listener.

### Known issues
See the [README](../README.md#known-issues). Also not fixed yet:
- If the PC's audio device disappears during a share, the session keeps showing as running with no sound.
- Settings shows *Send to* and *Start with Windows* as on even after the folder moves. Turn them off and on to repair them.
- The single-instance pipe doesn't check who owns it, so on a PC shared between users, another local user could receive items sent to Relay.
- If the tray's core fails to start, *Send to* can silently lose files while the tray is up.
- A paired PC that floods screen or camera control messages could exhaust the phone's memory.
- The quick panel can't be read by Narrator.
- If a PC closes at the moment you accept an audio request, capture can keep running with nothing being sent.
- If saving fails when re-pairing a PC, the host drops the working pairing while the other side keeps it.
- If the joining device dies right after the host confirms, pairing can end up on one side only.
- After the host declines a pairing, the other device can keep waiting for up to 2 minutes.
- Anyone on the same network can use up pairing attempts by sending bad codes.
- A host on the same network that plants a false address for a paired device can make connections from the device being targeted fail, repeatedly if it answers first. It got through every time in tests on Windows and failed every time on Linux; Android hasn't been tested. The wrong device is still refused and never gets a session.

## 0.1.0

First version: pairing, clipboard, file transfer, notifications, phone screen and control, and the phone as a webcam.
