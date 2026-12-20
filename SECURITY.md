# Security policy

## Supported versions

Only the latest release, and the current `main` branch, get security fixes.

## Reporting a vulnerability

Please **don't open a public issue** for a security problem. Report it privately instead:

1. Open the repository's **Security** tab.
2. Choose **Report a vulnerability** and describe the problem.

Only the maintainer can see the report. If the button isn't there, open an issue that just
asks for a private way to get in touch, without any details of the problem.

Helpful details:

- The Audious version (shown under **Help → About Audious…**, or **Audious → About Audious**
  on macOS) and your operating system.
- Steps to reproduce, and a sample file if the problem is triggered by one (an audio file,
  playlist, lyrics file or theme).
- What an attacker could do with it.

## What to expect

Audious is a hobby project maintained by one person, so there is no guaranteed response
time. You'll get an answer as soon as possible, and once a fix is released, you'll be
credited in its release notes unless you'd rather not be.

## Scope

Audious is a local music player: it has no server and no accounts, and it doesn't connect to
the internet itself (links in the About popup open in your web browser). Problems that matter most are ones where opening an untrusted file (audio,
playlist, lyrics, cover art or theme) could crash the player in a way that can be
exploited, run code, or read or change files it shouldn't.
