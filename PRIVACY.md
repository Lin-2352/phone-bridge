# Privacy

Relay connects your phone and your PC directly. It has no account and no server of its own, and it sends nothing
to us: no statistics, no crash reports.

## What stays on your devices

- **Keys and pairing.** Each device has its own key, sealed with Windows data protection on the PC and the Android
  Keystore on the phone, and a list of the devices it is paired with.
- **Settings.**
- **History.** What moved between the devices: file names and sizes, device names, the app a notification came from,
  and counts for text and pictures. Not the copied text, links, picture or file contents, or notification titles or
  text. It keeps at most 1,000 entries for 30 days, sealed on the PC and in the app's private storage on the phone.
- **Files you received**, in `Downloads\Relay` or the folder you chose.
- **Working copies** the apps need, such as files waiting to be sent and pictures shown in notifications. Windows
  keeps the notifications it has shown in its own notification list.
- **Logs**, described below.

## What crosses the local network

- What you share: clipboard, files and links, notifications, the phone's screen and camera, audio, and control input.
  It travels between paired devices, encrypted (QUIC with TLS 1.3), with each device's key pinned at pairing.
- Small search messages, sent when a paired device's address changed, so the two can find each other. They carry a
  port number and a tag that changes every 30 minutes, and no names or keys; the answer also carries the device's local
  network addresses. None of this is encrypted, so someone on the same network can see it.

## What goes to a server

Nothing, with one exception you start yourself: *Check for updates* asks GitHub for the list of releases when you
press it, on the PC or on the phone. GitHub then sees your network address, as with any web page. No relay server is
used to connect your devices.

## What a paired device learns

- The other device's name and Relay version.
- What you share with it, and what you allow it to see: screen, camera, notifications, audio.
- Over the encrypted link the two can tell each other their battery level, the PC can tell the phone the Wi-Fi's
  name, and the phone says whether it passes notifications to that PC. This is not logged or saved.

## What the logs contain

No log holds clipboard text, the words of a notification or what is inside a file.

- **PC, `tray.log`:** plain text for finding faults. It can contain folder paths, local network addresses and error
  texts from Windows. Device and file names appear only as an extension and rough length, and the six-digit pairing
  code is never written. *Keep logs* does not turn it off. A file over 5 MB is set aside when Relay next starts, and
  one old file is kept.
- **PC, daily logs, and phone logs:** technical events. A file name appears only as its extension and rough length.
  *Keep logs* turns them off and *Clear all logs* deletes them. They are limited to 30 days and to 100 MB on the PC and 30 MB
  on the phone.

Logs leave a device only if you send them to someone. Read them first.

## How to delete everything

- **Installed PC app:** uninstall it and answer *Yes* to "Also delete Relay's settings, keys and history?". The
  uninstaller cleans up only the Windows account it runs under.
- **Portable PC app:** turn off *Start with Windows* and *Explorer "Send to"*, remove the camera if you set it up,
  quit Relay, delete its folder and delete the *Relay* shortcut from the Start menu. One small registry entry for
  notifications stays behind, and so does any firewall rule Windows added when you allowed Relay.
- **Phone:** uninstall the app, or clear its storage in Android's settings.

Received files and a log folder you chose yourself are yours and are never deleted by these steps. Removing a paired
device in either app stops it connecting.
