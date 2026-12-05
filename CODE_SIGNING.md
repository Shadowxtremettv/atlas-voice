# Code signing policy

> Atlas Voice releases aren't signed yet. Signing starts once SignPath Foundation accepts the project.

Windows releases of Atlas Voice (the app and its installer) are to be signed so Windows Smart App Control and
SmartScreen accept them.

Free code signing provided by [SignPath.io](https://about.signpath.io), certificate by [SignPath Foundation](https://signpath.org)

## What gets signed

Only files built from this repository by its public build workflow (GitHub Actions). Nothing built on a personal
PC is signed, and nothing from other projects is signed as ours.

## How releases are built and signed

`.github/workflows/build.yml` runs on GitHub's Windows machines for every change: the tests, then `AtlasVoice.exe`
and `AtlasVoice-Setup-X.Y.Z.exe` (Inno Setup). A release is a tag like `v0.7.12` that matches the version in
`Cargo.toml` and `installer/atlas.iss`. For a release tag the workflow sends two signing requests to SignPath, each
approved by hand: the app first (so the installer carries the signed app), then the installer.

The signing steps only run once the repository has the SignPath settings (variables `SIGNPATH_ORGANIZATION_ID`,
`SIGNPATH_PROJECT_SLUG`, `SIGNPATH_POLICY_SLUG`, secret `SIGNPATH_API_TOKEN`). Until then it only builds.

Not covered: the AtlasVoiceMic driver (`driver/`) isn't part of the installer and isn't signed by this workflow;
Windows drivers need Microsoft's own driver signing. Open question for SignPath: Inno Setup's uninstaller
(`unins000.exe`), which the installer writes at install time, isn't signed yet.

## Team

- Committers and reviewers: [Shadowxtremettv](https://github.com/Shadowxtremettv)
- Approvers (each release is approved by hand before it's signed): [Shadowxtremettv](https://github.com/Shadowxtremettv)

Everyone on the team uses multi-factor authentication on GitHub and SignPath.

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
