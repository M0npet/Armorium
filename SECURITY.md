# Security

Armorium runs as Administrator on Windows, installs a kernel driver service
(Realtek's RtsUapx, from files already on the PC) and an audio processing
object inside Windows' audio service, and can write device firmware. Bugs in
those paths can matter, so please report them privately.

## Reporting a vulnerability

Use GitHub's private reporting: the repository's **Security** tab →
**Report a vulnerability**. Please don't open a public issue for it.

Include what you found, how to reproduce it, and the Armorium version
(Settings → About, or `armorium-installer.exe` / release name). You will get
an answer within a week. Fixes go into the next release, and the report is
credited unless you ask otherwise.

## Supported versions

Only the latest release gets fixes. The app updates itself on Windows
(Settings → Updates).

## What Armorium does to keep you safe

- It ships no vendor binaries. RtsUapx is installed only after Windows
  confirms its Microsoft signature; Armorium removes only the copy it
  installed itself.
- Firmware is written only from an official ASUS package the user picks,
  after a backup of the flash and an explicit confirmation.
- Updates are downloaded from this repository's GitHub releases over HTTPS
  and checked against the release's `SHA256SUMS.txt` before they run.
- The sound engine keeps a backup of every device's own effects and puts
  them back when it is removed or Armorium is uninstalled.
