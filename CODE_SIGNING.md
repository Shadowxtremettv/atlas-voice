# Code signing policy

> Draft. Atlas Voice isn't signed yet. This page is ready for the SignPath Foundation application and must be
> finished (the names below) before it's sent.

Windows releases of Atlas Voice (the app and its installer) are to be signed so Windows Smart App Control and
SmartScreen accept them.

Free code signing provided by [SignPath.io](https://signpath.io), certificate by [SignPath Foundation](https://signpath.org).

## What gets signed

Only files built from this repository by its public build workflow (GitHub Actions). Nothing built on a personal
PC is signed, and nothing from other projects is signed as ours.

## Team

- Committers and reviewers: _to fill in (GitHub accounts)_
- Approvers (each release is approved by hand before it's signed): _to fill in_

Everyone on the team uses multi-factor authentication on GitHub and SignPath.

## Privacy

Atlas Voice contacts other computers only for these:

- **Your other PC**, when you pair them (audio and settings, encrypted). With "PCs on different networks" on, it
  also asks Google's and Cloudflare's public STUN servers for this PC's internet address, and may ask your router to
  open a port (UPnP).
- **Update check**: it reads `https://app.innovativeatlas.pro/downloads/atlas-voice/latest.json` and downloads the new
  installer from the same place when you choose to update. Nothing about you or your PC is sent.
- **VB-Audio Virtual Cable**: downloaded from `download.vb-audio.com` only when you click to install it.

It doesn't send usage data, crash reports or anything else.
