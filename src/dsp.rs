//! Voice effects. All processing is mono at 48 kHz.

use crate::audio::SR;
use crate::config::{ChannelSettings, EffectKind};
use std::f32::consts::PI;

const FS: f32 = SR as f32;

pub fn db_to_lin(db: f32) -> f32 {
    10f32.powf(db / 20.0)
}

/// Gentle limiter so mixes never hard-clip.
pub fn soft_clip(x: f32) -> f32 {
    let a = x.abs();
    if a < 0.8 {
        x
    } else {
        x.signum() * (0.8 + 0.2 * ((a - 0.8) / 0.2).tanh())
    }
}

#[derive(Clone, Copy, Default)]
struct Biquad {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    z1: f32,
    z2: f32,
}

impl Biquad {
    fn coeffs(fc: f32, q: f32, high: bool) -> Self {
        let w0 = 2.0 * PI * fc / FS;
        let (s, c) = w0.sin_cos();
        let alpha = s / (2.0 * q);
        let a0 = 1.0 + alpha;
        let (b0, b1, b2) = if high {
            ((1.0 + c) / 2.0, -(1.0 + c), (1.0 + c) / 2.0)
        } else {
            ((1.0 - c) / 2.0, 1.0 - c, (1.0 - c) / 2.0)
        };
        Self {
            b0: b0 / a0,
            b1: b1 / a0,
            b2: b2 / a0,
            a1: -2.0 * c / a0,
            a2: (1.0 - alpha) / a0,
            z1: 0.0,
            z2: 0.0,
        }
    }
    fn lowpass(fc: f32) -> Self {
        Self::coeffs(fc, 0.707, false)
    }
    fn highpass(fc: f32) -> Self {
        Self::coeffs(fc, 0.707, true)
    }
    fn process(&mut self, x: f32) -> f32 {
        let y = self.b0 * x + self.z1;
        self.z1 = self.b1 * x - self.a1 * y + self.z2;
        self.z2 = self.b2 * x - self.a2 * y;
        y
    }
}

struct Delay {
    buf: Vec<f32>,
    i: usize,
}

impl Delay {
    fn new(n: usize) -> Self {
        Self {
            buf: vec![0.0; n.max(1)],
            i: 0,
        }
    }
    fn read(&self) -> f32 {
        self.buf[self.i]
    }
    fn write(&mut self, x: f32) {
        self.buf[self.i] = x;
        self.i = (self.i + 1) % self.buf.len();
    }
}

/// Two-tap delay-line pitch shifter with sine crossfades.
struct PitchShifter {
    buf: Vec<f32>,
    w: usize,
    phase: f32,
}

const PS_N: usize = 8192;
const PS_WIN: f32 = 1800.0;

impl PitchShifter {
    fn new() -> Self {
        Self {
            buf: vec![0.0; PS_N],
            w: 0,
            phase: 0.0,
        }
    }
    fn tap(&self, d: f32) -> f32 {
        let pos = self.w as f32 - d + PS_N as f32;
        let i = pos.floor();
        let f = pos - i;
        let i0 = (i as usize) % PS_N;
        let i1 = (i0 + 1) % PS_N;
        self.buf[i0] * (1.0 - f) + self.buf[i1] * f
    }
    fn process(&mut self, x: f32, ratio: f32) -> f32 {
        self.buf[self.w] = x;
        self.phase += (1.0 - ratio) / PS_WIN;
        self.phase -= self.phase.floor();
        let p2 = (self.phase + 0.5).fract();
        let y = self.tap(self.phase * PS_WIN) * (PI * self.phase).sin()
            + self.tap(p2 * PS_WIN) * (PI * p2).sin();
        self.w = (self.w + 1) % PS_N;
        y
    }
}

/// Small Schroeder/Freeverb-style reverb.
struct Reverb {
    combs: Vec<(Delay, f32)>,
    allpasses: Vec<Delay>,
}

impl Reverb {
    fn new() -> Self {
        let scale = FS / 44_100.0;
        let combs = [1116, 1188, 1277, 1356, 1422, 1491]
            .iter()
            .map(|&n| (Delay::new((n as f32 * scale) as usize), 0.0))
            .collect();
        let allpasses = [556, 441]
            .iter()
            .map(|&n| Delay::new((n as f32 * scale) as usize))
            .collect();
        Self { combs, allpasses }
    }
    fn process(&mut self, x: f32, feedback: f32) -> f32 {
        let damp = 0.25;
        let input = x * 0.015;
        let mut out = 0.0;
        for (d, store) in self.combs.iter_mut() {
            let y = d.read();
            *store = y * (1.0 - damp) + *store * damp;
            d.write(input + *store * feedback);
            out += y;
        }
        for ap in self.allpasses.iter_mut() {
            let b = ap.read();
            let y = -out + b;
            ap.write(out + b * 0.5);
            out = y;
        }
        out * 4.0
    }
}

struct Gate {
    env: f32,
    gain: f32,
}

impl Gate {
    fn process(&mut self, x: f32, thresh: f32) -> f32 {
        let a = x.abs();
        let env_rel = 0.999_58; // ~50 ms
        self.env = if a > self.env { a } else { self.env * env_rel };
        let target = if self.env > thresh { 1.0 } else { 0.0 };
        let coef = if target > self.gain { 0.01 } else { 0.0002 };
        self.gain += (target - self.gain) * coef;
        x * self.gain
    }
}

struct Osc {
    phase: f32,
}

impl Osc {
    fn next(&mut self, hz: f32) -> f32 {
        let v = (2.0 * PI * self.phase).sin();
        self.phase = (self.phase + hz / FS).fract();
        v
    }
}

/// Full per-mic processing chain: gate -> effect -> wet/dry.
pub struct FxChain {
    gate: Gate,
    ps1: PitchShifter,
    ps2: PitchShifter,
    hp: Biquad,
    lp: Biquad,
    lp_demon: Biquad,
    comb: Delay,
    echo: Delay,
    reverb: Reverb,
    osc_a: Osc,
    osc_b: Osc,
    last_effect: EffectKind,
    denoise: Option<Denoiser>,
    eq: Eq,
}

impl FxChain {
    pub fn new() -> Self {
        Self {
            gate: Gate { env: 0.0, gain: 0.0 },
            ps1: PitchShifter::new(),
            ps2: PitchShifter::new(),
            hp: Biquad::highpass(400.0),
            lp: Biquad::lowpass(3200.0),
            lp_demon: Biquad::lowpass(4000.0),
            comb: Delay::new((0.008 * FS) as usize),
            echo: Delay::new((0.32 * FS) as usize),
            reverb: Reverb::new(),
            osc_a: Osc { phase: 0.0 },
            osc_b: Osc { phase: 0.0 },
            last_effect: EffectKind::None,
            denoise: None,
            eq: Eq::new(),
        }
    }

    pub fn process(&mut self, buf: &mut [f32], s: &ChannelSettings) {
        if s.effect != self.last_effect {
            // Fresh state so tails from the old effect don't leak in.
            let gate = std::mem::replace(&mut self.gate, Gate { env: 0.0, gain: 0.0 });
            let denoise = self.denoise.take();
            let eq = std::mem::replace(&mut self.eq, Eq::new());
            *self = FxChain::new();
            self.gate = gate;
            self.denoise = denoise;
            self.eq = eq;
            self.last_effect = s.effect;
        }
        // Noise cancellation first, so the gate and effects get a clean voice.
        if s.denoise {
            self.denoise.get_or_insert_with(Denoiser::new).process(buf);
        } else {
            self.denoise = None;
        }
        let thresh = db_to_lin(s.gate_db);
        let mix = s.effect_mix.clamp(0.0, 1.0);
        for x in buf.iter_mut() {
            let dry = if s.gate_on { self.gate.process(*x, thresh) } else { *x };
            let wet = self.effect(dry, s.effect);
            *x = dry * (1.0 - mix) + wet * mix;
        }
        self.eq.process(buf, s.eq_bass, s.eq_mid, s.eq_treble);
    }

    fn effect(&mut self, x: f32, e: EffectKind) -> f32 {
        match e {
            EffectKind::None => x,
            EffectKind::Deep => self.ps1.process(x, 0.75),
            EffectKind::Chipmunk => self.ps1.process(x, 1.6),
            EffectKind::Robot => {
                let c = self.comb.read();
                self.comb.write(x + c * 0.55);
                (x + c) * self.osc_a.next(55.0) * 1.2
            }
            EffectKind::Radio => {
                let y = self.lp.process(self.hp.process(x));
                (y * 5.0).tanh() * 0.45
            }
            EffectKind::Demon => {
                let a = self.ps1.process(x, 0.62);
                let b = self.ps2.process(x, 0.5);
                let y = self.lp_demon.process(a * 0.75 + b * 0.55);
                let y = (y * 1.6).tanh();
                y + self.reverb.process(y, 0.8) * 0.25
            }
            EffectKind::Alien => {
                let ratio = 1.35 + 0.08 * self.osc_b.next(5.0);
                let y = self.ps1.process(x, ratio);
                y * (0.7 + 0.3 * self.osc_a.next(300.0))
            }
            EffectKind::Echo => {
                let d = self.echo.read();
                self.echo.write(x + d * 0.45);
                x + d * 0.6
            }
            EffectKind::Cave => x * 0.8 + self.reverb.process(x, 0.86),
        }
    }
}

// ------------------------------------------------- noise cancellation + EQ

/// RNNoise noise cancellation for one mic. Works on 10 ms frames, so it adds
/// 10 ms of delay while it's on.
pub struct Denoiser {
    st: Box<nnnoiseless::DenoiseState<'static>>,
    inbuf: Vec<f32>,
    outbuf: std::collections::VecDeque<f32>,
    frame_in: Vec<f32>,
    frame_out: Vec<f32>,
}

impl Denoiser {
    const N: usize = nnnoiseless::DenoiseState::FRAME_SIZE;

    pub fn new() -> Self {
        let mut outbuf = std::collections::VecDeque::with_capacity(Self::N * 3);
        outbuf.extend(std::iter::repeat(0.0).take(Self::N)); // one frame of lookahead
        Self { st: nnnoiseless::DenoiseState::new(), inbuf: Vec::with_capacity(Self::N * 2), outbuf, frame_in: vec![0.0; Self::N], frame_out: vec![0.0; Self::N] }
    }

    /// Clean `buf` in place (mono, 48 kHz, -1..1).
    pub fn process(&mut self, buf: &mut [f32]) {
        self.inbuf.extend_from_slice(buf);
        while self.inbuf.len() >= Self::N {
            for (d, s) in self.frame_in.iter_mut().zip(&self.inbuf[..Self::N]) {
                *d = *s * 32768.0; // RNNoise expects 16-bit range
            }
            self.inbuf.drain(..Self::N);
            self.st.process_frame(&mut self.frame_out, &self.frame_in);
            self.outbuf.extend(self.frame_out.iter().map(|v| v / 32768.0));
        }
        for x in buf.iter_mut() {
            *x = self.outbuf.pop_front().unwrap_or(0.0);
        }
    }
}

/// RBJ shelf / peaking biquad.
fn eq_biquad(kind: u8, fc: f32, gain_db: f32) -> Biquad {
    let a = 10f32.powf(gain_db / 40.0);
    let w0 = 2.0 * PI * fc / FS;
    let (s, c) = w0.sin_cos();
    let (b0, b1, b2, a0, a1, a2) = match kind {
        0 => {
            // low shelf, S = 1
            let alpha = s / 2.0 * (2.0f32).sqrt();
            let k = 2.0 * a.sqrt() * alpha;
            (a * ((a + 1.0) - (a - 1.0) * c + k), 2.0 * a * ((a - 1.0) - (a + 1.0) * c), a * ((a + 1.0) - (a - 1.0) * c - k), (a + 1.0) + (a - 1.0) * c + k, -2.0 * ((a - 1.0) + (a + 1.0) * c), (a + 1.0) + (a - 1.0) * c - k)
        }
        2 => {
            // high shelf, S = 1
            let alpha = s / 2.0 * (2.0f32).sqrt();
            let k = 2.0 * a.sqrt() * alpha;
            (a * ((a + 1.0) + (a - 1.0) * c + k), -2.0 * a * ((a - 1.0) + (a + 1.0) * c), a * ((a + 1.0) + (a - 1.0) * c - k), (a + 1.0) - (a - 1.0) * c + k, 2.0 * ((a - 1.0) - (a + 1.0) * c), (a + 1.0) - (a - 1.0) * c - k)
        }
        _ => {
            // peaking, Q = 0.9
            let alpha = s / (2.0 * 0.9);
            (1.0 + alpha * a, -2.0 * c, 1.0 - alpha * a, 1.0 + alpha / a, -2.0 * c, 1.0 - alpha / a)
        }
    };
    Biquad { b0: b0 / a0, b1: b1 / a0, b2: b2 / a0, a1: a1 / a0, a2: a2 / a0, z1: 0.0, z2: 0.0 }
}

/// Bass (120 Hz shelf), Mid (1 kHz peak), Treble (6 kHz shelf).
pub struct Eq {
    bands: [Biquad; 3],
    gains: [f32; 3],
}

impl Eq {
    pub fn new() -> Self {
        Self { bands: [Biquad::default(); 3], gains: [f32::NAN; 3] }
    }

    pub fn process(&mut self, buf: &mut [f32], bass: f32, mid: f32, treble: f32) {
        let want = [bass.clamp(-12.0, 12.0), mid.clamp(-12.0, 12.0), treble.clamp(-12.0, 12.0)];
        if want.iter().all(|g| g.abs() < 0.05) {
            self.gains = [f32::NAN; 3];
            return;
        }
        for (i, (fc, kind)) in [(120.0, 0u8), (1000.0, 1), (6000.0, 2)].into_iter().enumerate() {
            if self.gains[i] != want[i] {
                let (z1, z2) = (self.bands[i].z1, self.bands[i].z2);
                self.bands[i] = eq_biquad(kind, fc, want[i]);
                self.bands[i].z1 = z1;
                self.bands[i].z2 = z2;
                self.gains[i] = want[i];
            }
        }
        for x in buf.iter_mut() {
            let a = self.bands[0].process(*x);
            let b = self.bands[1].process(a);
            *x = self.bands[2].process(b);
        }
    }
}
