//! Lowest-latency capture for capture cards (a PS5 or Xbox through an HDMI
//! capture card): Windows' low-latency shared mode (IAudioClient3), which asks
//! the device for its smallest audio chunk, often ~3 ms instead of the usual
//! 10 ms. Woken by Windows the moment each chunk is ready. If the device or
//! driver doesn't support it, the caller falls back to the normal path.

use crate::audio::{Resampler, Ring, SR};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

pub struct LowCap {
    stop: Arc<AtomicBool>,
}

impl Drop for LowCap {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

/// Start low-latency capture of the recording device `name` into `ring`.
/// Returns the chunk size in ms that Windows granted.
#[cfg(windows)]
pub fn start(name: &str, ring: Arc<Ring>) -> Result<(LowCap, f32), String> {
    let (tx, rx) = std::sync::mpsc::channel();
    let stop = Arc::new(AtomicBool::new(false));
    let s = stop.clone();
    let name = name.to_string();
    std::thread::Builder::new()
        .name("lowcap".into())
        .spawn(move || imp::run(&name, &ring, &s, tx))
        .map_err(|e| e.to_string())?;
    match rx.recv_timeout(std::time::Duration::from_secs(3)) {
        Ok(Ok(ms)) => Ok((LowCap { stop }, ms)),
        Ok(Err(e)) => Err(e),
        Err(_) => {
            stop.store(true, Ordering::SeqCst);
            Err("timed out".into())
        }
    }
}

#[cfg(not(windows))]
pub fn start(_: &str, _: Arc<Ring>) -> Result<(LowCap, f32), String> {
    Err("Windows only".into())
}

#[cfg(windows)]
mod imp {
    use super::*;
    use windows::Win32::Foundation::{CloseHandle, WAIT_OBJECT_0};
    use windows::Win32::Media::Audio::*;
    use windows::Win32::System::Com::{CoInitializeEx, CoTaskMemFree, CLSCTX_ALL, COINIT_MULTITHREADED};
    use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};

    enum Fmt {
        F32,
        I16,
        I32,
    }

    pub fn run(name: &str, ring: &Ring, stop: &AtomicBool, ready: std::sync::mpsc::Sender<Result<f32, String>>) {
        crate::audio::boost_thread();
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        let fail = |m: String| {
            let _ = ready.send(Err(m));
        };
        let Some(dev) = crate::winvol::device(name, true) else { return fail("device not found".into()) };
        unsafe {
            let client: IAudioClient3 = match dev.Activate(CLSCTX_ALL, None) {
                Ok(c) => c,
                Err(e) => return fail(e.message().to_string()),
            };
            let fmt = match client.GetMixFormat() {
                Ok(f) => f,
                Err(e) => return fail(e.message().to_string()),
            };
            let wf = *fmt;
            let tag = if wf.wFormatTag == 0xFFFE { (*(fmt as *const WAVEFORMATEXTENSIBLE)).SubFormat.data1 as u16 } else { wf.wFormatTag };
            let bits = wf.wBitsPerSample;
            let kind = match (tag, bits) {
                (3, 32) => Fmt::F32,
                (1, 16) => Fmt::I16,
                (1, 32) => Fmt::I32,
                _ => {
                    CoTaskMemFree(Some(fmt as _));
                    return fail(format!("unusual format ({tag}, {bits} bit)"));
                }
            };
            let (ch, rate) = (wf.nChannels as usize, wf.nSamplesPerSec);
            let (mut def, mut fund, mut min, mut max) = (0u32, 0u32, 0u32, 0u32);
            if let Err(e) = client.GetSharedModeEnginePeriod(fmt, &mut def, &mut fund, &mut min, &mut max) {
                CoTaskMemFree(Some(fmt as _));
                return fail(e.message().to_string());
            }
            let r = client.InitializeSharedAudioStream(AUDCLNT_STREAMFLAGS_EVENTCALLBACK, min, fmt, None);
            CoTaskMemFree(Some(fmt as _));
            if let Err(e) = r {
                return fail(e.message().to_string());
            }
            let Ok(event) = CreateEventW(None, false, false, None) else { return fail("no event".into()) };
            let cap: IAudioCaptureClient = match (|| {
                client.SetEventHandle(event)?;
                let c = client.GetService()?;
                client.Start()?;
                Ok::<_, windows::core::Error>(c)
            })() {
                Ok(c) => c,
                Err(e) => {
                    let _ = CloseHandle(event);
                    return fail(e.message().to_string());
                }
            };
            let _ = ready.send(Ok(min as f32 * 1000.0 / rate as f32));

            let mut rs = Resampler::new(rate, SR);
            let (mut stereo, mut out) = (Vec::<f32>::new(), Vec::<f32>::new());
            'run: while !stop.load(Ordering::SeqCst) {
                let woke = WaitForSingleObject(event, 200) == WAIT_OBJECT_0;
                loop {
                    // An error here means the device went away (unplugged).
                    let n = match cap.GetNextPacketSize() {
                        Ok(n) => n,
                        Err(_) => {
                            ring.dead.store(true, Ordering::SeqCst);
                            break 'run;
                        }
                    };
                    if n == 0 || !woke {
                        break;
                    }
                    let (mut data, mut frames, mut flags) = (std::ptr::null_mut(), 0u32, 0u32);
                    if cap.GetBuffer(&mut data, &mut frames, &mut flags, None, None).is_err() {
                        break;
                    }
                    let frames_u = frames as usize;
                    stereo.clear();
                    if flags & (AUDCLNT_BUFFERFLAGS_SILENT.0 as u32) != 0 || data.is_null() {
                        stereo.resize(frames_u * 2, 0.0);
                    } else {
                        for f in 0..frames_u {
                            let sample = |c: usize| -> f32 {
                                let i = f * ch + c.min(ch - 1);
                                match kind {
                                    Fmt::F32 => *(data as *const f32).add(i),
                                    Fmt::I16 => *(data as *const i16).add(i) as f32 / 32768.0,
                                    Fmt::I32 => *(data as *const i32).add(i) as f32 / 2147483648.0,
                                }
                            };
                            stereo.push(sample(0));
                            stereo.push(sample(1));
                        }
                    }
                    let _ = cap.ReleaseBuffer(frames);
                    if rate == SR {
                        ring.push(&stereo);
                        ring.adapt(frames_u);
                    } else {
                        out.clear();
                        rs.process(&stereo, &mut out);
                        ring.push(&out);
                        ring.adapt(out.len() / 2);
                    }
                }
            }
            let _ = client.Stop();
            let _ = CloseHandle(event);
        }
    }
}
