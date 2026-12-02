/*++
Atlas Voice Mic cable: see cable.h.
--*/
#include "cable.h"

namespace
{
    // 48 kHz * 2 channels * 2 bytes = 192000 bytes per second.
    const ULONG kBytesPerFrame = 4;
    const ULONG kRingBytes = 192000;          // 1 second of headroom
    const ULONG kTargetBytes = 480 * 4;       // aim for ~10 ms buffered
    const ULONG kMaxBytes = 2400 * 4;         // above ~50 ms, catch up

    // Lives in the driver's non-paged data section, so it's usable at DPC level.
    UCHAR g_Ring[kRingBytes];
    ULONGLONG g_Written = 0;                  // total bytes ever written
    ULONGLONG g_Read = 0;                     // total bytes ever read
    KSPIN_LOCK g_Lock;
}

VOID AtlasCable::Init()
{
    KeInitializeSpinLock(&g_Lock);
    g_Written = 0;
    g_Read = 0;
}

VOID AtlasCable::Reset()
{
    KIRQL irql;
    KeAcquireSpinLock(&g_Lock, &irql);
    g_Read = g_Written;
    KeReleaseSpinLock(&g_Lock, irql);
}

VOID AtlasCable::Write(const UCHAR* Data, ULONG Bytes)
{
    Bytes -= Bytes % kBytesPerFrame;
    KIRQL irql;
    KeAcquireSpinLock(&g_Lock, &irql);
    while (Bytes > 0)
    {
        ULONG pos = (ULONG)(g_Written % kRingBytes);
        ULONG run = min(Bytes, kRingBytes - pos);
        RtlCopyMemory(g_Ring + pos, Data, run);
        g_Written += run;
        Data += run;
        Bytes -= run;
    }
    // Never let the reader fall more than a full ring behind.
    if (g_Written - g_Read > kRingBytes)
    {
        g_Read = g_Written - kTargetBytes;
    }
    KeReleaseSpinLock(&g_Lock, irql);
}

VOID AtlasCable::Read(UCHAR* Out, ULONG Bytes, USHORT BitsPerSample)
{
    const ULONG outSample = (BitsPerSample == 32) ? 4 : 2;
    const ULONG outFrame = outSample * 2;
    ULONG frames = Bytes / outFrame;

    KIRQL irql;
    KeAcquireSpinLock(&g_Lock, &irql);

    ULONGLONG avail = g_Written - g_Read;
    // Too much queued (the mic started late, or a hiccup): skip ahead so the
    // delay stays low instead of growing.
    if (avail > kMaxBytes)
    {
        g_Read = g_Written - kTargetBytes;
        avail = kTargetBytes;
    }

    for (ULONG f = 0; f < frames; f++)
    {
        SHORT l = 0, r = 0;
        if (avail >= kBytesPerFrame)
        {
            ULONG pos = (ULONG)(g_Read % kRingBytes);
            l = *(SHORT*)(g_Ring + pos);
            r = *(SHORT*)(g_Ring + pos + 2);
            g_Read += kBytesPerFrame;
            avail -= kBytesPerFrame;
        }
        if (outSample == 4)
        {
            ((LONG*)Out)[f * 2] = ((LONG)l) << 16;
            ((LONG*)Out)[f * 2 + 1] = ((LONG)r) << 16;
        }
        else
        {
            ((SHORT*)Out)[f * 2] = l;
            ((SHORT*)Out)[f * 2 + 1] = r;
        }
    }
    KeReleaseSpinLock(&g_Lock, irql);

    // Any odd leftover bytes: silence.
    ULONG done = frames * outFrame;
    if (done < Bytes)
    {
        RtlZeroMemory(Out + done, Bytes - done);
    }
}
