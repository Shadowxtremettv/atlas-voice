# Atlas Voice

A dual-PC streaming audio mixer with a built-in voice changer, written in Rust.

You run the same app on both PCs and give each one a role: **Gaming PC** or **Streaming PC**. The two pair over your home network, or over the internet when they are on different networks. Every input on either PC shows up in one shared mixer, and the mic can be plugged into either PC.

## What it does

- **One mixer for both PCs**, as a grid: each input (mic, game, Discord, music, sound pads) is a row, each mix is a column. Every cell has its own mute and fader with a live level; muted cells turn red. Each mix has a master fader in its column header. Click ⚙ on an input for voice effects and Hear myself.
- **Mic page.** Everything for your microphone on one page: input level (turn your mic down if it's too loud), Hear myself, your voice and sound pads in your headphones and virtual mic, output levels, voice effects with Bass / Mid / Treble, and a bottom bar with mic mute, voice changer on/off, Hear myself and **noise cancellation** (RNNoise, mic only, adds 10 ms; off by default).
- **Virtual Audio Cable Setup** (its own tab). One button downloads the free VB-Audio Virtual Cable from VB-Audio's official site, checks it's genuinely signed by VB-Audio, and opens its installer (you click "Install Driver" once). VB-Cable's license doesn't allow bundling it inside the Atlas Voice installer, so it's fetched when you ask. Then Atlas Voice connects to it by itself, and can rename it to "Atlas Voice Mic" so that's what Discord shows (one admin prompt). It also shows and sets the Windows level, mute and live meter of your real mic and of the virtual mic, gives VB-Cable roomier buffers (it crackles with tiny ones on some PCs) and warns, with the exact fix, when VB-Cable's two ends run at different sample rates.
- **Arrange it like Wave Link.** Click any mix's header to edit it: move it left or right, pick its output, and for your own mixes rename or delete it. Click an input to open its settings, where you can also move it up or down. Sound pads have their own tab.
- **No static at low latency.** Buffers tune themselves: they grow by 1 ms if the PC was ever late, shrink back after 30 s without gaps, and fade or crossfade instead of cutting. Audio threads run with Windows' "Pro Audio" priority, and sample-rate conversion uses cubic interpolation.
- **Works over 20 Mbps and Wi-Fi.** Audio between the PCs is compressed with Opus (the codec Discord uses) in its low-delay mode: 5 ms frames, 2.5 ms extra delay, about 0.24 Mbps per input instead of about 1.65 Mbps uncompressed (measured). Lost packets are filled in smoothly. Pick Light, Standard, High or Uncompressed on the Pairing page, which also shows the live bandwidth. A PC that hasn't updated yet gets uncompressed audio automatically.
- **Capture cards.** Plug in a capture card (Elgato, AVerMedia, Razer, Magewell, generic HDMI) and Atlas Voice adds it by itself as "Game (capture card)". It's read with Windows' low-latency mode when the device supports it (often ~3 ms chunks instead of 10 ms).
- **App icons.** Apps in the mixer show their real icon.
- **Light on low-end PCs.** The window only redraws when something on it changes: up to 20 times a second while the meters move and it's in front, 10 behind a game, 4 when everything's quiet, once a second when minimized. It uses the power-saving graphics chip.
- **Lowest latency by default** for every input and output: Atlas Voice asks Windows for the smallest buffers and sizes its own buffers to each device. The Mic page and Sources & outputs show the delay it adds. Tip for rhythm games: let the game play straight to your headphones (apps start muted in the Monitor mix), so Atlas Voice adds no delay to what you hear.
- **Your own mixes.** Press **+** after the mix columns, name the mix and pick its output (speakers, a second headset, a recorder or a virtual cable). Every input from either PC gets its own mute and level in it. Click a mix's name to rename it, change its output or delete it.
- **Remove inputs in two clicks.** Click 🗑 on an input, then **Remove**. It works for inputs on either PC.
- **Apps without cables.** Add Discord, a game, Spotify or all PC sound straight from the app (Windows per-app capture), so no virtual cables are needed for them or for OBS. **All PC sound** leaves out every app that already has its own input, and with **PC audio** on those apps are kept out of the PC audio cable (they play straight to your headphones), so nothing is ever heard twice.
- **Quick add** buttons for your mic, Discord, a capture card and all PC sound, and a **Low latency** mode for capture-card setups.
- **Three mixes:**
  - **Monitor.** What you hear. Built on whichever PC has a Monitor output set.
  - **Stream.** What OBS gets. Always built on the Streaming PC.
  - **Mic.** Your virtual mic for Discord or games.
- **Voice effects** run on the PC the mic is plugged into: Clean, Deep, Chipmunk, Robot, Radio, Demon, Alien, Echo, Cave. Each has an Amount slider, plus a noise gate.
- **Sound pads.** Add MP3, WAV, OGG or FLAC clips (button or drag and drop) and play them from the Mixer page or Stream Deck. They go through a "Sound pads" input with its own faders.
- **Your permission for your mic.** Only your microphone goes into your virtual mic until you turn on **Let sounds play through my mic** (Mixer page, under Sound pads). After that, sound pads, music or game audio can go to voice chat with their Mic fader. Until then their Mic button shows a lock.
- **Global hotkeys** that work in games and other apps (see below).
- **Updates itself.** Checks Atlas for new versions while it runs and installs them with one click.
- **Pairing:** type the same room code on both PCs. If auto-discovery is blocked, type the other PC's address into "Connect manually". For PCs on **different networks**, see below.

## Installing

Run **AtlasVoice-Setup-0.6.6.exe** on both PCs. It installs just for your Windows user, so no admin prompt. It adds:

- Atlas Voice, with a Start menu shortcut (and a desktop shortcut if you tick it)
- The Stream Deck plugin, if you leave that box ticked. On the last page it can restart Stream Deck so the plugin loads.

To uninstall, use Windows Settings → Apps. Your settings in `%APPDATA%\AtlasVoice` are kept.

**Old versions are always removed first.** Every install, manual or automatic, closes Atlas Voice, runs the previous version's uninstaller, and deletes anything older builds left behind (the DuoMix and Atlas Audio Mixer folders, Stream Deck plugins and shortcuts). If any old file can't be removed, the installer stops and says so instead of leaving two versions. It always installs to `%LOCALAPPDATA%\Programs\Atlas Voice`. Settings from older builds are carried over.

## Updates

Atlas Voice checks for a new version when it starts and every 30 minutes after that. When one is out, an **Update** button appears in the top bar. Click it, then **Install and restart**: Atlas Voice downloads the update, closes, installs it and opens again. Your settings are kept. You can turn automatic checks off on the Updates page.

Updates come from `app.innovativeatlas.pro` over https and are signed by Atlas. Atlas Voice installs one only if the signature is valid, the version is newer, and the file matches its SHA-256 checksum, so a tampered download is never run.

## PCs on different networks

On both PCs open **Pairing** and turn on **PCs on different networks**.

1. Each PC shows a connection code (starts with `AV1-`). Press **Copy code** on one PC and send it to yourself, for example in a private DM.
2. On the other PC, paste it into **Paste your other PC's code** and press **Connect**.
3. If they haven't connected after about 15 seconds, also paste the second PC's code into the first one, so both sides reach out at the same time.

How it works: each PC asks a public STUN server (Google or Cloudflare) for its internet address and asks your router to open its UDP port with UPnP. The code holds those addresses plus a random secret. Everything sent between the PCs over the internet is encrypted and authenticated with that secret (ChaCha20-Poly1305), so only someone with the code can connect. **Make a new code** cuts off old ones. Don't post your code publicly.

Some networks (many mobile hotspots, strict school or office networks) block direct links. If yours does, install Tailscale on both PCs and use the normal **Connect by address** with the Tailscale address, or forward UDP port 47801 on the router. Internet audio uses about 1.5 Mbps of upload per input and adds a small buffer (about 70 ms) to absorb internet jitter.

## Hotkeys

These work anywhere, even while you're in a game, and on whichever PC you press them. Mic actions change every mic on both PCs.

| Default | Action |
|---|---|
| Ctrl+Alt+M | Mute / unmute mic |
| Ctrl+Alt+→ / ← | Next / previous effect |
| Ctrl+Alt+1 … 9 | Clean, Deep, Chipmunk, Robot, Radio, Demon, Alien, Echo, Cave |

To change one, click its combo under **Hotkeys** in the left panel and press the new keys. Backspace clears it; Esc cancels. A combo needs Ctrl, Alt, Shift or Win, except F1–F24, which work alone (handy for macro pads). If another app already uses a combo, a red ⚠ appears next to it and Atlas Voice keeps retrying. Untick **Global hotkeys** to turn them all off. While the window is focused, 1–9 also pick an effect.

## Stream Deck

Install the plugin on whichever PC your Stream Deck is plugged into. Keys on that PC can control channels on **either** PC. Atlas Voice has to be running on the PC with the Stream Deck.

The plugin adds five keys (and two Stream Deck+ dials, below) under **Atlas Voice** in the Stream Deck actions list:

| Key | What it does | Lit up when |
|---|---|---|
| **Mute** | Mutes or unmutes a channel everywhere | The channel is muted (red) |
| **Monitor (M)** | Adds or removes a channel from your headphones mix | It's in the Monitor mix |
| **Stream (S)** | Puts a channel on stream or takes it off | It's in the Stream mix |
| **Voice out (V)** | Adds or removes a channel from the virtual mic (Discord) | It's in the Voice mix |
| **Voice Effect** | Switches to an effect; pressing again goes back to Clean | That effect is on |

When you drag a key onto your Stream Deck, it picks your mic automatically. Click the key to choose a different channel or effect; channels from both PCs are listed. Keys show the channel name and update live, so they stay correct if you change things in Atlas Voice or on the other PC. If Atlas Voice isn't running, keys show **offline**.

### Stream Deck+ dials

Two more actions go on the dials of a **Stream Deck+**. The screen above each dial shows what it controls and its current value.

| Dial | Turn | Push and turn | Push or tap the screen | Long touch |
|---|---|---|---|---|
| **Volume Dial** | Channel volume (1 dB per click, adjustable) | Fine steps (0.25 dB) | Mute / unmute | Reset to 0 dB |
| **Voice Effect Dial** | Next / previous effect | Effect amount (5% per click) | Clean, then back to your last effect | Amount to 100% |

Like the keys, a Volume Dial picks your mic when you first place it, and can be set to any channel on either PC. The Voice Effect Dial changes every mic on both PCs, or one mic you choose.

How it connects: Atlas Voice runs a small control server on `127.0.0.1:47830`. Only programs on the same PC can reach it, and websites can't use it.

## What you need

- Windows 10 (version 2004 or newer) or Windows 11 on both PCs. Wired is best.
- **No virtual cable for game audio, Discord or OBS.** Atlas Voice records apps directly.
- **One free virtual cable only if** your Discord friends should hear your voice effects or sound pads. Discord can only use a microphone as input, so it needs a virtual mic: [VB-Audio Virtual Cable](https://vb-audio.com/Cable/).
- Allow Atlas Voice through Windows Firewall the first time it asks. It uses UDP ports 47800–47820.

## Setup (Discord on the Gaming PC, OBS on the Streaming PC)

**Gaming PC** (role: Gaming PC). Open **Sources & outputs**:
1. **Headphones:** your headphones.
2. **Quick add:** click **My mic** and **Discord** (open Discord first). For the game, choose **Add an input → An app →** your game, or click **All PC sound**.
3. Optional, for effects in Discord: set **Virtual mic** to CABLE Input, and in Discord set the input device to **CABLE Output**. Without it, keep your real mic in Discord. Viewers still hear your effects.

**Streaming PC** (role: Streaming PC):
1. **Stream:** pick any output on this PC (leave **Headphones** as Not set).
2. In OBS add **Application Audio Capture → AtlasVoice.exe**. Disable OBS's Desktop Audio and Mic so nothing is doubled.

Then on the **Mixer** page each input is a row and each mix is a column. Click 🔊 in a cell to mute that input in that mix (the cell turns red), and drag the slider for its level. Apps and capture cards start muted in the Monitor column because you already hear them directly.

**Hear myself:** off by default. Click a mic's ⚙ to turn on **Hear myself**, or click 🔊 in its Monitor cell.

### With a capture card

If the game comes to the Streaming PC through a capture card, Sources & outputs shows **Quick add → Capture card**. Its audio goes straight into the Stream mix on that PC with no network in the way. **Low latency** (on by default) keeps the audio buffers as small as possible; turn it off only if you hear crackles. For perfect lip-sync with the capture card's video you can also leave the game audio in OBS's Video Capture Device and keep it out of Atlas Voice.

### Mic on the Streaming PC

Add the mic as an input **on the Streaming PC**. Effects run there and the mic goes straight into the Stream mix with no network delay. The processed mic is sent back to the Gaming PC for Discord automatically.

### Avoiding feedback

Don't record your headphones device as "A whole device" and also send it to the Monitor mix. That plays your monitor mix back into itself. The app shows a red warning if you set this up.

## Building

You need:
- [Rust](https://rustup.rs)
- Visual Studio Build Tools with **Desktop development with C++**

Then run:

```bat
build.bat          :: release build -> target\release\AtlasVoice.exe
build.bat debug    :: debug build, with a console window showing logs
```

To build the installer, you also need [Inno Setup 6](https://jrsoftware.org/isinfo.php) (`winget install JRSoftware.InnoSetup`). Then run:

```bat
installer\build-installer.bat   :: writes dist\AtlasVoice-Setup-0.1.0.exe
```

`--headless` runs Atlas Voice with no window: audio, network and Stream Deck control only.

To test on one PC, run two copies with different profiles. Each picks its own port automatically.

```bat
AtlasVoice.exe --profile a
AtlasVoice.exe --profile b
```

Settings are saved to `%APPDATA%\AtlasVoice\<profile>.json`.

## How it works

| File | Purpose |
|---|---|
| `src/audio.rs` | WASAPI capture and playback through cpal, including loopback. Jitter buffers and resampling to 48 kHz stereo. |
| `src/engine.rs` | 5 ms processing blocks. Pulls the local sources, runs effects, sends each channel to the other PC, and builds the Monitor, Stream and Mic mixes. |
| `src/dsp.rs` | Pitch shifter, filters, reverb, echo, ring modulator, noise gate, soft limiter. |
| `src/net.rs`, `src/protocol.rs` | UDP: LAN broadcast discovery, a control channel (JSON), and an audio channel (16-bit PCM, about 1.5 Mbps per channel). |
| `src/crypto.rs`, `src/nat.rs` | Internet pairing: connection codes, ChaCha20-Poly1305 packet encryption, STUN and UPnP. |
| `src/sounds.rs` | Sound pads: decodes clips (symphonia) to 48 kHz for the engine. |
| `src/appcapture.rs` | Records one app (or all PC sound except Atlas Voice and the apps already in the mixer) with Windows process loopback, so no cable is needed. |
| `src/approute.rs` | With PC audio on, sends apps that have their own input to your headphones instead of into the PC audio cable (Windows per-app output), so they aren't doubled. |
| `src/app.rs` | The egui mixer window. |
| `src/control.rs` | Local HTTP control API used by the Stream Deck plugin. |
| `src/hotkeys.rs` | Global hotkeys (Win32 RegisterHotKey on its own thread). |
| `src/updater.rs` | Self-updater: Ed25519 signature + SHA-256 check, downloads with Windows' curl.exe. |
| `src/theme.rs` | The Atlas look: colors, fonts and card / pill widgets. |
| `streamdeck/com.atlas.voice.sdPlugin/` | The Stream Deck plugin: plain Node.js with no dependencies, plus an HTML settings panel. |
| `installer/` | The Inno Setup script, app icon, and `build-installer.bat`. |

Each PC owns the settings for its own devices. Edits made from the other PC are sent across and applied by the owner, then shared back.

## Known limits

- Each PC's audio clock runs at a slightly different speed. The app corrects for this by occasionally dropping or adding a few milliseconds, which can cause a rare tiny click.
- Atlas Voice's own virtual mic driver (`driver/AtlasVoiceMic`, "Microphone (Atlas Voice Mic)") is built but not signed yet, so it can't be installed on normal PCs. See `driver/AtlasVoiceMic/SIGNING.md`. Until then the virtual mic uses VB-Cable. Atlas Voice switches to the driver by itself once it's installed.

## License

Atlas Voice is free software under the [GNU General Public License v3.0](LICENSE) (GPL-3.0-only).

Not covered by that license:

- `driver/AtlasVoiceMic` is based on Microsoft's Windows driver samples and stays under the Microsoft Public License ([driver/AtlasVoiceMic/LICENSE-Microsoft-samples.txt](driver/AtlasVoiceMic/LICENSE-Microsoft-samples.txt)). It is a separate program and isn't part of the installer yet.
- VB-Audio Virtual Cable isn't included. Atlas Voice downloads it from VB-Audio's site only when you ask, under VB-Audio's own license.

## Code signing policy

Free code signing provided by [SignPath.io](https://about.signpath.io), certificate by [SignPath Foundation](https://signpath.org)

Windows releases are to be signed once SignPath Foundation accepts the project. The full policy, the team and the
privacy policy: [Code signing policy](CODE_SIGNING.md).
