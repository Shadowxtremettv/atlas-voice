# Atlas Voice Mic driver

A Windows audio driver that gives Atlas Voice its own virtual microphone, so
no third-party cable (VB-Cable) is needed.

It adds two audio devices:

| Device (as Windows names it) | Type | What it's for |
|---|---|---|
| **Microphone (Atlas Voice Mic)** | Recording | Pick this as your mic in Discord, games, OBS. |
| **Speakers (Atlas Voice Mic (feed))** | Playback | Atlas Voice plays your Mic mix into it. Don't pick it as your normal speakers. |

Whatever plays into the feed comes straight out of the mic, through a small
ring buffer inside the driver (`Source/Utilities/cable.cpp`). Both devices are
clocked by the same system timer, so they never drift, and the buffer is held
at about 10 ms (it skips ahead if more than ~50 ms builds up).

Atlas Voice finds the feed by itself: when the driver is installed and no
virtual mic is chosen, it uses "Atlas Voice Mic (feed)" automatically.

## Status

- Builds with `build-driver.ps1` and passes Microsoft's INF checks (`infverif /w`).
- Uses only kernel functions available on **Windows 10 version 2004 and newer**.
- **Not signed yet, and not tested on real hardware.** Windows won't load it
  until Microsoft signs it. See [SIGNING.md](SIGNING.md).

## Based on

Microsoft's `audio/simpleaudiosample` from
[Windows-driver-samples](https://github.com/microsoft/Windows-driver-samples),
used under the Microsoft Public License (`LICENSE-Microsoft-samples.txt`).
Changes for Atlas Voice:

- `Source/Utilities/cable.cpp/.h` (new): the feed → mic ring buffer.
- `Source/Main/minwavertstream.cpp`: the speaker writes into the cable and the
  mic reads from it (the sample saved to a file and played a test tone);
  the mic starts fresh each time it opens; no registry reads.
- `Source/Main/adapter.cpp`: sets up the cable; no registry reads (keeps
  Windows 10 support); test tone off.
- `Source/Filters/*toptable.h`: the mic is a plain "Microphone" (was a mic array).
- `Source/Main/AtlasVoiceMic.inx`: Atlas names, hardware ID `ROOT\AtlasVoiceMic`,
  service `AtlasVoiceMic`, Windows 10 2004+.
- `Source/Main/AtlasVoiceMic.rc`: Atlas version info.

## Building

You need Visual Studio Build Tools with C++, and the Windows Driver Kit as
NuGet packages (no Visual Studio extension needed). Download these three from
nuget.org (version 10.0.26100.6584, same for all) and unzip each `.nupkg`
into a folder named after the package:

- `microsoft.windows.wdk.x64`
- `microsoft.windows.sdk.cpp`
- `microsoft.windows.sdk.cpp.x64`

Then:

```powershell
.\build-driver.ps1 -Wdk C:\path\to\that\folder
```

Output: `out\package\` with `AtlasVoiceMic.sys`, `AtlasVoiceMic.inf` and
`atlasvoicemic.cat` (unsigned). Tip: build from a short path; very long
folder paths can break the Windows build tools.
