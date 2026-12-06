# Code signing policy

> Atlas Voice releases aren't code-signed, so Windows SmartScreen may warn about them and Smart App Control may
> block them.

Each release is listed with its SHA-256 on the [download page](https://app.innovativeatlas.pro/download), so you can check that a download arrived intact.

## How releases are built

`.github/workflows/build.yml` runs on GitHub's Windows machines for every change: the tests, then `AtlasVoice.exe`
and `AtlasVoice-Setup-X.Y.Z.exe` (Inno Setup). A release is a tag like `v0.7.12` that matches the version in
`Cargo.toml` and `installer/atlas.iss`. The workflow also has code-signing steps, but they're
switched off (they need signing-service settings the repository doesn't have), so it only builds.

The AtlasVoiceMic driver (`driver/`) isn't part of the installer or this workflow.

## Team

- Maintainer (writes, reviews and releases): [Shadowxtremettv](https://github.com/Shadowxtremettv)

Everyone on the team uses multi-factor authentication on GitHub.

## Privacy

Atlas Voice contacts other computers only for these:

- **Your other PC**, when you pair them (audio and settings, encrypted). With "PCs on different networks" on, it
  also asks Google's and Cloudflare's public STUN servers for this PC's internet address, and may ask your router to
  open a port (UPnP).
- **Update check**: while it runs, every 30 minutes, it reads
  `https://app.innovativeatlas.pro/downloads/atlas-voice/latest.json` and downloads the new installer from the same
  place when you choose to update. Nothing about you or your PC is sent. Turn it off under Updates → "Check
  automatically".
- **VB-Audio Virtual Cable**: downloaded from `download.vb-audio.com` only when you click to install it.

It doesn't send usage data, crash reports or anything else. The installer shows this list before it installs
([installer/privacy.txt](installer/privacy.txt)).
