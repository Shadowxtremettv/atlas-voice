/*++
Atlas Voice Mic: the "cable" between the two endpoints.

Audio rendered to "Atlas Voice Mic (feed)" is written into a small ring
buffer; the "Atlas Voice Mic" capture endpoint reads it back. Both streams are
paced by the same system clock (QPC), so they never drift apart, and the ring
is kept short (about 10 ms) for low latency.

The ring stores 48 kHz, 16-bit, stereo PCM (the feed's format). Captured audio
is converted to the mic's format (16- or 32-bit) on the way out.
--*/
#pragma once

#include <ntddk.h>

namespace AtlasCable
{
    // Call once from DriverEntry.
    VOID Init();

    // Render side: `Bytes` of 16-bit stereo PCM. Safe at DISPATCH_LEVEL.
    VOID Write(_In_reads_bytes_(Bytes) const UCHAR* Data, _In_ ULONG Bytes);

    // Capture side: fill `Bytes` of stereo PCM with `BitsPerSample` (16 or 32).
    // Plays silence when nothing is feeding the cable. Safe at DISPATCH_LEVEL.
    VOID Read(_Out_writes_bytes_(Bytes) UCHAR* Out, _In_ ULONG Bytes, _In_ USHORT BitsPerSample);

    // Forget buffered audio (when the mic stream starts, so it starts fresh).
    VOID Reset();
}
