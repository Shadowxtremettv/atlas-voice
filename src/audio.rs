//! Device I/O: ring buffers, resampling, and cpal (WASAPI) capture/playback streams.

use crate::config::SourceKind;
use anyhow::{anyhow, bail, Result};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, Sample, SampleFormat, SizedSample, StreamConfig};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

/// Internal sample rate. Everything is converted to 48 kHz stereo.
pub const SR: u32 = 48_000;
/// Engine block size in frames (5 ms).
pub const BLOCK: usize = 240;

/// Low-latency mode: smaller jitter buffers (set from settings by the engine).
pub static LOW_LATENCY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

pub fn low_latency() -> bool {
    LOW_LATENCY.load(std::sync::atomic::Ordering::Relaxed)
}

/// Jitter buffer for a local recording device: (target ms, max ms). Audio
/// can drift up to `max` before it is trimmed, so a smaller max = less delay.
pub fn capture_buffer_ms() -> (f32, f32) {
    // Low latency starts at one engine block; adapt() grows it to fit the device.
    if low_latency() { (5.0, 10.0) } else { (10.0, 40.0) }
}

/// Buffer size asked of Windows in low-latency mode (frames). Windows rounds
/// it up to what the device can do.
const LOW_DEVICE_FRAMES: u32 = 128;

/// Extra cushion on top of the device's chunk size, in frames at 48 kHz.
const SAFETY_FRAMES: usize = 120; // 2.5 ms

pub fn ms_to_frames(ms: f32, rate: u32) -> usize {
    (ms * rate as f32 / 1000.0) as usize
}

/// Stereo-interleaved jitter buffer, tuned for low latency without crackles:
/// - waits until `target` is buffered before playing;
/// - if it ever runs dry (the PC was late), it fades out instead of clicking,
///   grows the target by 1 ms and fades back in; after 30 s without a gap it
///   gives 0.5 ms back, so each PC settles at the lowest delay it can handle;
/// - if too much builds up (clock drift), it skips ahead with a short
///   crossfade instead of a hard cut.
pub struct Ring {
    inner: Mutex<RingInner>,
    // Samples (not frames). Atomic so the device callback can adapt them.
    target: std::sync::atomic::AtomicUsize,
    max: std::sync::atomic::AtomicUsize,
    /// The target before any growth from gaps.
    base: std::sync::atomic::AtomicUsize,
    /// Set when Windows says the device went away (unplugged, USB reset):
    /// the engine then waits for it to come back and reopens it.
    pub dead: std::sync::atomic::AtomicBool,
}

struct RingInner {
    q: VecDeque<f32>,
    primed: bool,
    /// Frames of fade-in left after (re)starting.
    fade_in: usize,
    last_gap: std::time::Instant,
}

/// Fade length around gaps and skips (frames): ~0.7 ms, inaudible as a fade.
const FADE: usize = 32;
/// Growth per gap (frames, 1 ms) and the most it may grow (frames, 40 ms).
const GROW: usize = 48;
const GROW_CAP: usize = 1920;
/// Calm time before giving latency back, and how much (frames).
const SHRINK_AFTER: std::time::Duration = std::time::Duration::from_secs(30);
const SHRINK: usize = 24;

impl Ring {
    pub fn new(target_frames: usize, max_frames: usize) -> Self {
        Self {
            inner: Mutex::new(RingInner {
                q: VecDeque::with_capacity(max_frames * 4),
                primed: false,
                fade_in: 0,
                last_gap: std::time::Instant::now(),
            }),
            target: std::sync::atomic::AtomicUsize::new(target_frames * 2),
            max: std::sync::atomic::AtomicUsize::new(max_frames * 2),
            base: std::sync::atomic::AtomicUsize::new(target_frames * 2),
            dead: std::sync::atomic::AtomicBool::new(false),
        }
    }

    fn target(&self) -> usize {
        self.target.load(std::sync::atomic::Ordering::Relaxed)
    }
    fn max(&self) -> usize {
        self.max.load(std::sync::atomic::Ordering::Relaxed)
    }
    fn set_target(&self, t: usize) {
        use std::sync::atomic::Ordering::Relaxed;
        let gap = self.max().saturating_sub(self.target()).max(BLOCK * 2);
        self.target.store(t, Relaxed);
        self.max.store(t + gap, Relaxed);
    }

    /// Low-latency mode: size the buffer to the device's real chunk size plus a
    /// small cushion, instead of a fixed guess. It only ever grows.
    pub fn adapt(&self, chunk_frames: usize) {
        if !low_latency() {
            return;
        }
        let want = (chunk_frames + SAFETY_FRAMES) * 2;
        if want > self.base.load(std::sync::atomic::Ordering::Relaxed) {
            self.base.store(want, std::sync::atomic::Ordering::Relaxed);
            if want > self.target() {
                self.target.store(want, std::sync::atomic::Ordering::Relaxed);
                self.max.store(want + BLOCK * 2, std::sync::atomic::Ordering::Relaxed);
            }
        }
    }

    /// How much is buffered right now, in frames.
    pub fn len_frames(&self) -> usize {
        self.inner.lock().unwrap_or_else(|e| e.into_inner()).q.len() / 2
    }

    /// Current target, in frames (grows after gaps, shrinks when calm).
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn target_frames(&self) -> usize {
        self.target() / 2
    }

    pub fn push(&self, data: &[f32]) {
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        g.q.extend(data.iter().copied());
        // Hard cap so a stalled consumer can't grow memory forever.
        let hard = self.max() * 2;
        if g.q.len() > hard {
            let excess = g.q.len() - self.target();
            let excess = excess - excess % 2;
            g.q.drain(..excess);
        }
    }

    /// Fill `out` (stereo interleaved). Returns false if it played silence.
    pub fn pull(&self, out: &mut [f32]) -> bool {
        let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if !g.primed {
            if g.q.len() >= self.target() {
                g.primed = true;
                g.fade_in = FADE;
            } else {
                out.fill(0.0);
                return false;
            }
        }
        // Too much buffered (drift): jump back to the target, crossfading the
        // old and new positions so there's no click.
        if g.q.len() > self.max() {
            let excess = g.q.len() - self.target();
            let excess = excess - excess % 2;
            if g.q.len() >= excess + FADE * 2 {
                let old: Vec<f32> = g.q.iter().take(FADE * 2).copied().collect();
                g.q.drain(..excess);
                for i in 0..FADE {
                    let t = (i + 1) as f32 / FADE as f32;
                    for c in 0..2 {
                        let k = i * 2 + c;
                        g.q[k] = old[k] * (1.0 - t) + g.q[k] * t;
                    }
                }
            } else {
                g.q.drain(..excess);
            }
        }
        let n = out.len().min(g.q.len());
        for (o, s) in out.iter_mut().zip(g.q.drain(..n)) {
            *o = s;
        }
        // Fade in after a (re)start.
        if g.fade_in > 0 {
            let frames = (n / 2).min(g.fade_in);
            let done = FADE - g.fade_in;
            for f in 0..frames {
                let t = (done + f + 1) as f32 / FADE as f32;
                out[f * 2] *= t;
                out[f * 2 + 1] *= t;
            }
            g.fade_in -= frames;
        }
        if n < out.len() {
            // Ran dry: fade out what we have instead of a hard cut, then grow
            // the buffer a little so it doesn't happen again.
            let frames = n / 2;
            let fade = frames.min(FADE);
            for f in 0..fade {
                let t = (fade - f) as f32 / (fade as f32 + 1.0);
                let k = (frames - fade + f) * 2;
                out[k] *= t;
                out[k + 1] *= t;
            }
            out[n..].fill(0.0);
            g.primed = false;
            g.last_gap = std::time::Instant::now();
            let base = self.base.load(std::sync::atomic::Ordering::Relaxed);
            let t = (self.target() + GROW * 2).min(base + GROW_CAP * 2);
            drop(g);
            self.set_target(t);
            return false;
        }
        // Calm for a while: give a little latency back.
        if g.last_gap.elapsed() > SHRINK_AFTER {
            g.last_gap = std::time::Instant::now();
            let base = self.base.load(std::sync::atomic::Ordering::Relaxed);
            let t = self.target();
            if t > base {
                drop(g);
                self.set_target(t.saturating_sub(SHRINK * 2).max(base));
            }
        }
        true
    }
}

/// Streaming resampler for stereo-interleaved audio. Cubic (Catmull-Rom)
/// interpolation: noticeably cleaner than linear (less high-frequency fizz)
/// for very little CPU.
pub struct Resampler {
    ratio: f64,
    /// Position in the "history + input" frame array.
    pos: f64,
    /// The last 3 frames of the previous chunk.
    hist: [[f32; 2]; 3],
    /// Set after the first chunk (the history starts as copies of its first frame,
    /// not silence, so there's no click at the start).
    started: bool,
}

impl Resampler {
    pub fn new(in_rate: u32, out_rate: u32) -> Self {
        Self { ratio: in_rate as f64 / out_rate as f64, pos: 2.0, hist: [[0.0; 2]; 3], started: false }
    }

    pub fn process(&mut self, input: &[f32], out: &mut Vec<f32>) {
        let n = input.len() / 2;
        if n == 0 {
            return;
        }
        if !self.started {
            self.started = true;
            self.hist = [[input[0], input[1]]; 3];
        }
        // Frames 0..3 are history, 3.. are `input`.
        let total = 3 + n;
        let hist = self.hist;
        let frame = |i: usize, c: usize| -> f32 {
            if i < 3 {
                hist[i][c]
            } else {
                input[(i - 3) * 2 + c]
            }
        };
        while (self.pos.floor() as usize) + 2 < total {
            let i = self.pos.floor() as usize;
            let t = (self.pos - i as f64) as f32;
            for c in 0..2 {
                let (p0, p1, p2, p3) = (frame(i - 1, c), frame(i, c), frame(i + 1, c), frame(i + 2, c));
                let a = -0.5 * p0 + 1.5 * p1 - 1.5 * p2 + 0.5 * p3;
                let b = p0 - 2.5 * p1 + 2.0 * p2 - 0.5 * p3;
                let cc = -0.5 * p0 + 0.5 * p2;
                out.push(((a * t + b) * t + cc) * t + p1);
            }
            self.pos += self.ratio;
        }
        self.pos -= n as f64;
        for k in 0..3 {
            let src = total - 3 + k;
            self.hist[k] = [frame(src, 0), frame(src, 1)];
        }
    }
}

pub fn list_devices() -> (Vec<String>, Vec<String>) {
    crate::crash::guarded((Vec::new(), Vec::new()), list_devices_inner)
}

fn list_devices_inner() -> (Vec<String>, Vec<String>) {
    let host = cpal::default_host();
    let inputs = host
        .input_devices()
        .map(|it| it.filter_map(|d| d.name().ok()).collect())
        .unwrap_or_default();
    let outputs = host
        .output_devices()
        .map(|it| it.filter_map(|d| d.name().ok()).collect())
        .unwrap_or_default();
    (inputs, outputs)
}

fn find_device(host: &cpal::Host, name: &str, output: bool) -> Result<cpal::Device> {
    crate::crash::guarded(Err(anyhow!("Windows audio isn't answering right now")), || find_device_inner(host, name, output))
}

fn find_device_inner(host: &cpal::Host, name: &str, output: bool) -> Result<cpal::Device> {
    let devs: Box<dyn Iterator<Item = cpal::Device>> = if output {
        Box::new(host.output_devices()?)
    } else {
        Box::new(host.input_devices()?)
    };
    let devs: Vec<cpal::Device> = devs.collect();
    // Exact name first; else the same device under a new Windows name
    // ("Microphone (2- FIFINE K669)" after it was unplugged and plugged back in).
    let pos = devs
        .iter()
        .position(|d| d.name().map(|n| n == name).unwrap_or(false))
        .or_else(|| devs.iter().position(|d| d.name().map(|n| same_device(&n, name)).unwrap_or(false)));
    pos.map(|i| devs.into_iter().nth(i).unwrap()).ok_or_else(|| anyhow!("Device not found: {name}"))
}

/// A device name without the "2- " / "3- " numbers Windows adds when a USB
/// device is plugged back in (often into another port), lowercased.
fn norm_dev(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    let mut rest = name.trim();
    loop {
        // Skip "<digits>- " at the start of the name or right after "(".
        let digits = rest.chars().take_while(|c| c.is_ascii_digit()).count();
        if digits > 0 && rest[digits..].starts_with("- ") {
            rest = &rest[digits + 2..];
        }
        match rest.find('(') {
            Some(i) => {
                out.push_str(&rest[..=i]);
                rest = &rest[i + 1..];
            }
            None => {
                out.push_str(rest);
                break;
            }
        }
    }
    out.to_lowercase()
}

/// True if `a` and `b` name the same device, allowing for Windows' renumbering.
pub fn same_device(a: &str, b: &str) -> bool {
    a == b || norm_dev(a) == norm_dev(b)
}

/// How good a pick a recording device is as "your mic" (0 = not a mic).
/// Only devices Windows calls a microphone count; name-brand mics (Elgato,
/// FIFINE, HyperX, Blue, Shure, RØDE...) come first, then other USB mics, then
/// headset / webcam / built-in mics. Virtual devices never count.
pub fn mic_rank(dev: &str) -> u8 {
    let d = dev.to_lowercase();
    if !d.contains("microphone") || is_capture_card(dev) {
        return 0;
    }
    const NOT_MICS: [&str; 13] = ["cable", "atlas voice", "voicemod", "sound capture", "wave link", "virtual", "nvidia broadcast", "steam streaming", "krisp", "vb-audio", "voicemeeter", "obs", "discord"];
    if NOT_MICS.iter().any(|k| d.contains(k)) {
        return 0;
    }
    const BRANDS: [&str; 30] = [
        "elgato", "fifine", "hyperx", "yeti", "blue snowball", "shure", "rode", "røde", "razer", "audio-technica", "at2020", "atr2100", "samson", "maono", "tonor", "akg", "beacn", "neat", "sennheiser", "boya", "tc-helicon", "goxlr", "focusrite", "scarlett", "steinberg", "behringer", "motu", "audient", "fifine", "zealsound",
    ];
    if BRANDS.iter().any(|k| d.contains(k)) {
        return 3;
    }
    const BASIC: [&str; 9] = ["headset", "webcam", "camera", "c920", "c922", "brio", "array", "realtek", "high definition audio"];
    if BASIC.iter().any(|k| d.contains(k)) {
        return 1;
    }
    2
}

/// The best "your mic" pick among recording devices (see `mic_rank`).
pub fn best_mic(inputs: &[String]) -> Option<String> {
    inputs.iter().filter(|d| mic_rank(d) > 0).max_by_key(|d| mic_rank(d)).cloned()
}

/// Open a capture stream that pushes 48 kHz stereo into `ring`.
pub fn open_capture(
    host: &cpal::Host,
    name: &str,
    kind: SourceKind,
    ring: Arc<Ring>,
) -> Result<cpal::Stream> {
    let (dev, sc) = match kind {
        SourceKind::Input => {
            let d = find_device(host, name, false)?;
            let c = d.default_input_config()?;
            (d, c)
        }
        SourceKind::Loopback => {
            // On WASAPI, building an input stream on an output device = loopback.
            let d = find_device(host, name, true)?;
            let c = d.default_output_config()?;
            (d, c)
        }
    };
    let fmt = sc.sample_format();
    let config: StreamConfig = sc.into();
    let build = |config: &StreamConfig, ring: Arc<Ring>| -> Result<cpal::Stream> {
        let s = match fmt {
            SampleFormat::F32 => build_capture::<f32>(&dev, config, ring)?,
            SampleFormat::I16 => build_capture::<i16>(&dev, config, ring)?,
            SampleFormat::U16 => build_capture::<u16>(&dev, config, ring)?,
            SampleFormat::I32 => build_capture::<i32>(&dev, config, ring)?,
            other => bail!("Unsupported sample format {other:?}"),
        };
        s.play()?;
        Ok(s)
    };
    // VB-Cable crackles with tiny buffers on some PCs: give it normal ones.
    with_small_buffer(&config, ring, build, !crate::winvol::is_vb_cable(name))
}

fn build_capture<T>(dev: &cpal::Device, config: &StreamConfig, ring: Arc<Ring>) -> Result<cpal::Stream>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    let ch = config.channels as usize;
    let rate = config.sample_rate.0;
    let mut rs = Resampler::new(rate, SR);
    let mut stereo: Vec<f32> = Vec::new();
    let mut resampled: Vec<f32> = Vec::new();
    let gone = ring.clone();
    let stream = dev.build_input_stream(
        config,
        move |data: &[T], _: &cpal::InputCallbackInfo| {
            boost_once();
            stereo.clear();
            for frame in data.chunks(ch) {
                let l = f32::from_sample(frame[0]);
                let r = if ch > 1 { f32::from_sample(frame[1]) } else { l };
                stereo.push(l);
                stereo.push(r);
            }
            if rate == SR {
                ring.push(&stereo);
                ring.adapt(stereo.len() / 2);
            } else {
                resampled.clear();
                rs.process(&stereo, &mut resampled);
                ring.push(&resampled);
                ring.adapt(resampled.len() / 2);
            }
        },
        move |e| {
            eprintln!("capture error: {e}");
            // After an error Windows' audio thread for this stream has stopped.
            gone.dead.store(true, std::sync::atomic::Ordering::SeqCst);
        },
        None,
    )?;
    Ok(stream)
}

/// Open a playback stream. Returns the stream, the ring to feed (at the
/// device's own rate), and that rate.
pub fn open_playback(host: &cpal::Host, name: &str) -> Result<(cpal::Stream, Arc<Ring>, u32)> {
    let dev = find_device(host, name, true)?;
    let sc = dev.default_output_config()?;
    let fmt = sc.sample_format();
    let config: StreamConfig = sc.into();
    let rate = config.sample_rate.0;
    let cable = crate::winvol::is_vb_cable(name);
    let (t, m) = if low_latency() && !cable { (5.0, 10.0) } else { (15.0, 50.0) };
    let ring = Arc::new(Ring::new(ms_to_frames(t, rate), ms_to_frames(m, rate)));
    let build = |config: &StreamConfig, ring: Arc<Ring>| -> Result<cpal::Stream> {
        let s = match fmt {
            SampleFormat::F32 => build_playback::<f32>(&dev, config, ring)?,
            SampleFormat::I16 => build_playback::<i16>(&dev, config, ring)?,
            SampleFormat::U16 => build_playback::<u16>(&dev, config, ring)?,
            SampleFormat::I32 => build_playback::<i32>(&dev, config, ring)?,
            other => bail!("Unsupported sample format {other:?}"),
        };
        s.play()?;
        Ok(s)
    };
    let stream = with_small_buffer(&config, ring.clone(), build, !cable)?;
    Ok((stream, ring, rate))
}

fn build_playback<T>(dev: &cpal::Device, config: &StreamConfig, ring: Arc<Ring>) -> Result<cpal::Stream>
where
    T: SizedSample + FromSample<f32>,
{
    let ch = config.channels as usize;
    let mut tmp: Vec<f32> = Vec::new();
    let gone = ring.clone();
    let stream = dev.build_output_stream(
        config,
        move |data: &mut [T], _: &cpal::OutputCallbackInfo| {
            boost_once();
            let frames = data.len() / ch;
            ring.adapt(frames);
            tmp.resize(frames * 2, 0.0);
            ring.pull(&mut tmp);
            for (i, frame) in data.chunks_mut(ch).enumerate() {
                let l = tmp[i * 2];
                let r = tmp[i * 2 + 1];
                if ch == 1 {
                    frame[0] = T::from_sample((l + r) * 0.5);
                    continue;
                }
                for (c, s) in frame.iter_mut().enumerate() {
                    let v = match c {
                        0 => l,
                        1 => r,
                        _ => 0.0,
                    };
                    *s = T::from_sample(v);
                }
            }
        },
        move |e| {
            eprintln!("playback error: {e}");
            // After an error Windows' audio thread for this stream has stopped.
            gone.dead.store(true, std::sync::atomic::Ordering::SeqCst);
        },
        None,
    )?;
    Ok(stream)
}

/// In low-latency mode, first ask Windows for a small device buffer; if the
/// device refuses, open it normally.
fn with_small_buffer(
    config: &StreamConfig,
    ring: Arc<Ring>,
    build: impl Fn(&StreamConfig, Arc<Ring>) -> Result<cpal::Stream>,
    allow_small: bool,
) -> Result<cpal::Stream> {
    if low_latency() && allow_small {
        let mut small = config.clone();
        small.buffer_size = cpal::BufferSize::Fixed(LOW_DEVICE_FRAMES);
        if let Ok(s) = build(&small, ring.clone()) {
            return Ok(s);
        }
    }
    build(config, ring)
}

/// A device's native sample rate in Windows (its "Default Format").
pub fn device_rate(name: &str, output: bool) -> Option<u32> {
    let host = cpal::default_host();
    let dev = find_device(&host, name, output).ok()?;
    let cfg = if output { dev.default_output_config().ok()? } else { dev.default_input_config().ok()? };
    Some(cfg.sample_rate().0)
}

/// Capture cards (Elgato, AVerMedia, Razer, Magewell, generic HDMI/USB video)
/// show up as recording devices with names like these.
pub fn is_capture_card(dev: &str) -> bool {
    let d = dev.to_lowercase();
    // Virtual / software devices that happen to say "capture" or "Elgato"
    // (Elgato Sound Capture, Wave Link, Elgato mics) are not capture cards.
    if ["sound capture", "wave link", "wave:", "wave neo", "virtual", "stream deck", "voicemod", "vb-audio", "cable", "atlas voice", "screen capture", "nvidia broadcast"]
        .iter()
        .any(|k| d.contains(k))
    {
        return false;
    }
    ["hd60", "4k60", "4k x", "4k pro", "4k s", "4k mini", "cam link", "game capture", "avermedia", "live gamer", "razer ripsaw", "magewell", "usb video", "digital audio interface", "hdmi capture", "video capture", "usb capture"]
        .iter()
        .any(|k| d.contains(k))
}

/// Sleep for `d` with sub-millisecond accuracy. Plain sleeps on Windows can
/// stretch to ~16 ms once the window is in the background (Windows 11 then
/// ignores the app's timer-resolution request), which made audio lag and
/// stutter when you clicked off the window. A high-resolution waitable timer
/// doesn't depend on that setting.
pub fn precise_sleep(d: std::time::Duration) {
    #[cfg(windows)]
    {
        use windows::Win32::Foundation::{CloseHandle, HANDLE};
        use windows::Win32::System::Threading::{CreateWaitableTimerExW, SetWaitableTimer, WaitForSingleObject, CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, INFINITE, TIMER_ALL_ACCESS};
        struct Timer(isize);
        impl Drop for Timer {
            fn drop(&mut self) {
                if self.0 > 0 {
                    unsafe {
                        let _ = CloseHandle(HANDLE(self.0 as _));
                    }
                }
            }
        }
        std::thread_local! {
            static TIMER: Timer = Timer(unsafe {
                CreateWaitableTimerExW(None, windows::core::PCWSTR::null(), CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, TIMER_ALL_ACCESS.0)
                    .map(|h| h.0 as isize)
                    .unwrap_or(-1)
            });
        }
        let done = TIMER.with(|t| {
            if t.0 <= 0 {
                return false;
            }
            let h = HANDLE(t.0 as _);
            let due = -((d.as_nanos() / 100).max(1) as i64); // relative, in 100 ns units
            unsafe { SetWaitableTimer(h, &due, 0, None, None, false).is_ok() && WaitForSingleObject(h, INFINITE) == windows::Win32::Foundation::WAIT_OBJECT_0 }
        });
        if done {
            return;
        }
    }
    std::thread::sleep(d)
}

/// Stop Windows from slowing Atlas Voice down when its window isn't in front
/// (EcoQoS / power throttling, and ignoring our 1 ms timer request).
pub fn no_background_throttle() {
    #[cfg(windows)]
    unsafe {
        use windows::Win32::System::Threading::*;
        let s = PROCESS_POWER_THROTTLING_STATE {
            Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
            ControlMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED | PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION,
            StateMask: 0,
        };
        let _ = SetProcessInformation(GetCurrentProcess(), ProcessPowerThrottling, &s as *const _ as *const _, std::mem::size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32);
        let _ = SetPriorityClass(GetCurrentProcess(), ABOVE_NORMAL_PRIORITY_CLASS);
    }
}

/// Ask Windows to schedule the calling thread as "Pro Audio" (MMCSS): woken
/// on time even when the PC is busy, which avoids crackles at low latency.
/// Safe to call more than once; does nothing if Windows refuses.
pub fn boost_thread() {
    #[cfg(windows)]
    unsafe {
        use windows::core::w;
        use windows::Win32::System::Threading::{AvSetMmThreadCharacteristicsW, GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_TIME_CRITICAL};
        let mut task = 0u32;
        if AvSetMmThreadCharacteristicsW(w!("Pro Audio"), &mut task).is_err() {
            let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL);
        }
    }
}

/// Treat tiny numbers as zero on this thread. Effect tails (reverb, echo, filters) fade towards zero through
/// "denormal" numbers, which the CPU handles up to 100x slower; on the audio thread that can mean a CPU spike and
/// a crackle a few seconds after you stop talking with an effect on. The difference in sound is far below hearing.
pub fn flush_denormals() {
    #[cfg(target_arch = "x86_64")]
    #[allow(deprecated)]
    unsafe {
        use std::arch::x86_64::{_mm_getcsr, _mm_setcsr};
        _mm_setcsr(_mm_getcsr() | 0x8040); // flush-to-zero (bit 15) + denormals-are-zero (bit 6)
    }
}

std::thread_local! {
    static BOOSTED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// boost_thread() once per thread (for device callbacks, which run on
/// threads we don't create).
pub fn boost_once() {
    BOOSTED.with(|b| {
        if !b.get() {
            b.set(true);
            boost_thread();
        }
    });
}
