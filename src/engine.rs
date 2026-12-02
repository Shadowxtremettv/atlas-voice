//! The audio engine: pulls every local source, applies effects, sends local
//! channels to the other PC, and builds the Monitor / Stream / Voice mixes.

use crate::audio::{self, ms_to_frames, Resampler, Ring, BLOCK, SR};
use crate::config::{ChannelConfig, Masters, MicInput, NodeConfig, Role, SOUNDBOARD_DEV};
use crate::crypto::Key32;
use crate::sounds::{self, Player, SoundCmd};
use crate::dsp::{db_to_lin, soft_clip, FxChain};
use crate::protocol::{encode_audio, encode_audio_opus};
use crate::shared::{lk, Shared};
use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// cpal is missing devices that a fresh look at Windows finds (its connection went stale).
pub(crate) fn stale_list(cpal: &(Vec<String>, Vec<String>), fresh: &(Vec<String>, Vec<String>)) -> bool {
    let missing = |have: &[String], real: &[String]| real.iter().any(|d| !have.iter().any(|x| audio::same_device(x, d)));
    (!fresh.0.is_empty() || !fresh.1.is_empty()) && (missing(&cpal.0, &fresh.0) || missing(&cpal.1, &fresh.1))
}

pub fn spawn(shared: Arc<Shared>) {
    std::thread::Builder::new()
        .name("audio-engine".into())
        .spawn(move || Engine::new(shared).run())
        .expect("spawn engine");
}

struct LocalChan {
    cfg: ChannelConfig,
    ring: Arc<Ring>,
    _stream: Option<cpal::Stream>,
    _app: Option<crate::appcapture::AppCapture>,
    /// Low-latency capture (capture cards), when Windows granted it.
    _lowcap: Option<crate::lowcap::LowCap>,
    app_status: Option<Arc<std::sync::Mutex<Option<String>>>>,
    fx: FxChain,
    seq: u32,
    gain: f32,
    /// Last applied level in the Monitor / Stream / Voice mixes (for smooth fades).
    mix_g: [f32; 3],
    /// Opus encoder for sending this channel to the other PC (made on first use).
    enc: Option<Option<crate::codec::Encoder>>,
    buf: Vec<f32>,
    /// After a failed reopen of a device that is plugged in, wait before retrying.
    retry_after: Option<Instant>,
}

struct OutSink {
    device: String,
    ring: Arc<Ring>,
    rate: u32,
    rs: Resampler,
    tmp: Vec<f32>,
    _stream: cpal::Stream,
}

impl OutSink {
    fn push(&mut self, block: &[f32]) {
        if self.rate == SR {
            self.ring.push(block);
        } else {
            self.tmp.clear();
            self.rs.process(block, &mut self.tmp);
            self.ring.push(&self.tmp);
        }
    }
}

struct Engine {
    sh: Arc<Shared>,
    host: cpal::Host,
    chans: Vec<LocalChan>,
    monitor: Option<OutSink>,
    stream: Option<OutSink>,
    voice: Option<OutSink>,
    last_version: u64,
    my_id: u64,
    meters: HashMap<(u64, u32), f32>,
    mono: Vec<f32>,
    tmp: Vec<f32>,
    mon: Vec<f32>,
    st: Vec<f32>,
    vo: Vec<f32>,
    allow_mic: bool,
    masters: Masters,
    master_g: [f32; 3],
    players: Vec<Player>,
    sound_gain: HashMap<u32, f32>,
    remote_g: HashMap<u32, [f32; 3]>,
    key: Option<Key32>,
    peer_allow: bool,
    /// The other PC decodes Opus, and the chosen quality (0 = uncompressed).
    peer_opus: bool,
    net_kbps: u32,
    opus_buf: [u8; crate::codec::MAX_PACKET],
    /// Mixes the user created, each with its own output.
    extra: Vec<ExtraMix>,
    /// Outputs the user chose for Monitor / Stream / Mic (kept so an unplugged
    /// one can be reopened when it comes back).
    want_out: [Option<String>; 3],
    /// Recording / playback device names, refreshed every 2 s by a helper
    /// thread (listing devices is too slow to do on the audio thread).
    present: Arc<std::sync::Mutex<(Vec<String>, Vec<String>)>>,
    /// Back-off for outputs that are plugged in but failed to open.
    out_retry: HashMap<String, Instant>,
    /// The PC audio virtual speaker, when on (never played into).
    pc_sink: Option<String>,
    /// Since when the Monitor output hasn't been playing (PC audio safety net).
    mon_down: Option<Instant>,
    /// Windows was given its speakers back because the Monitor output couldn't play.
    gave_back: bool,
}

impl Engine {
    fn new(sh: Arc<Shared>) -> Self {
        let my_id = lk(&sh.cfg).node_id;
        let sh_for_watch = sh.clone();
        Self {
            sh,
            host: cpal::default_host(),
            chans: Vec::new(),
            monitor: None,
            stream: None,
            voice: None,
            last_version: 0,
            my_id,
            meters: HashMap::new(),
            mono: vec![0.0; BLOCK],
            tmp: vec![0.0; BLOCK * 2],
            mon: vec![0.0; BLOCK * 2],
            st: vec![0.0; BLOCK * 2],
            vo: vec![0.0; BLOCK * 2],
            allow_mic: false,
            masters: Masters::default(),
            master_g: [1.0; 3],
            players: Vec::new(),
            sound_gain: HashMap::new(),
            remote_g: HashMap::new(),
            key: None,
            peer_allow: false,
            peer_opus: false,
            net_kbps: 128,
            opus_buf: [0; crate::codec::MAX_PACKET],
            extra: Vec::new(),
            want_out: [None, None, None],
            present: Self::watch_devices(sh_for_watch),
            out_retry: HashMap::new(),
            pc_sink: None,
            mon_down: None,
            gave_back: false,
        }
    }

    fn watch_devices(sh: Arc<Shared>) -> Arc<std::sync::Mutex<(Vec<String>, Vec<String>)>> {
        let present = Arc::new(std::sync::Mutex::new(audio::list_devices()));
        let p = present.clone();
        let _ = std::thread::Builder::new().name("device-watch".into()).spawn(move || {
            let mut stale = 0u32;
            let mut asked = Instant::now() - Duration::from_secs(60);
            // While devices stay missing, the check with a brand-new copy of Atlas Voice backs off (10 s, 20 s,
            // 40 s ... up to 5 minutes), so a long Windows audio outage doesn't mean a new process every 10 s.
            let mut ask_every = Duration::from_secs(10);
            let mut tick = 0u64;
            loop {
                std::thread::sleep(Duration::from_secs(2));
                tick += 1;
                let now = audio::list_devices();
                // A device you picked is "waiting to be plugged in": ask a brand-new process (its own view of
                // Windows audio). If it sees the device, this process's view is stale: restart.
                let (wi, wo) = crate::selfheal::wanted_devices(&lk(&sh.cfg));
                let gone = |want: &[String], have: &[String]| want.iter().any(|d| !have.iter().any(|x| audio::same_device(x, d)));
                let missing = gone(&wi, &now.0) || gone(&wo, &now.1);
                if !missing { ask_every = Duration::from_secs(10); }
                if missing && asked.elapsed() >= ask_every {
                    asked = Instant::now();
                    ask_every = (ask_every * 2).min(Duration::from_secs(300));
                    if let Some(fresh) = crate::selfheal::fresh_process_devices() {
                        if stale_list(&now, &fresh) {
                            crate::selfheal::STALE.store(true, std::sync::atomic::Ordering::Relaxed);
                        }
                    }
                }
                // The audio library keeps one connection to Windows audio for the whole run. If Windows Audio
                // restarted, that connection can stop seeing devices that are plugged in. A fresh look tells.
                if tick % 5 == 0 {
                if let Some(fresh) = crate::winvol::list_fresh() {
                    if stale_list(&now, &fresh) { stale += 1; } else { stale = 0; }
                    // Don't restart by itself (that was annoying): the window offers "Reconnect".
                    crate::selfheal::STALE.store(stale >= 3, std::sync::atomic::Ordering::Relaxed);
                }
                }
                *lk(&p) = now;
            }
        });
        present
    }

    /// Once a second: if a device was unplugged (or wasn't there at start),
    /// keep looking for that same device and reopen it as soon as it's back.
    fn heal(&mut self) {
        let (ins, outs) = lk(&self.present).clone();
        let here = |list: &[String], want: &str| list.iter().any(|d| audio::same_device(d, want));
        for i in 0..self.chans.len() {
            let c = &self.chans[i];
            if c.cfg.device == SOUNDBOARD_DEV || c._app.is_some() {
                continue;
            }
            let dead = c.ring.dead.load(std::sync::atomic::Ordering::SeqCst);
            let missing = c._stream.is_none() && c._lowcap.is_none();
            if (!dead && !missing) || c.retry_after.map(|t| Instant::now() < t).unwrap_or(false) {
                continue;
            }
            let list = if c.cfg.kind == crate::config::SourceKind::Loopback { &outs } else { &ins };
            if here(list, &c.cfg.device) {
                let cfg = c.cfg.clone();
                eprintln!("[engine] {} is back: reopening", cfg.name);
                let fresh = self.open_chan(&cfg);
                let old = std::mem::replace(&mut self.chans[i], fresh);
                // Keep its effect state and send sequence going.
                self.chans[i].fx = old.fx;
                self.chans[i].seq = old.seq;
                self.chans[i].enc = old.enc;
                let n = &mut self.chans[i];
                if n._stream.is_none() && n._lowcap.is_none() {
                    n.retry_after = Some(Instant::now() + Duration::from_secs(30));
                }
            } else {
                let c = &mut self.chans[i];
                c._stream = None; // close the dead stream
                c._lowcap = None;
                lk(&self.sh.chan_errors).insert(c.cfg.id, format!("Waiting for {} to be plugged in", short(&c.cfg.device)));
            }
        }
        // Outputs (headphones, speakers, virtual mic, your own mixes).
        let keys = ["monitor", "stream", "voice"];
        for k in 0..3 {
            let want = self.want_out[k].clone();
            let cur = match k {
                0 => self.monitor.take(),
                1 => self.stream.take(),
                _ => self.voice.take(),
            };
            let fixed = self.heal_out(cur, want, keys[k], &outs);
            match k {
                0 => self.monitor = fixed,
                1 => self.stream = fixed,
                _ => self.voice = fixed,
            }
        }
        for i in 0..self.extra.len() {
            let want = self.extra[i].device.clone();
            let cur = self.extra[i].sink.take();
            let key = format!("mix{}", self.extra[i].id);
            self.extra[i].sink = self.heal_out(cur, want, &key, &outs);
        }
        self.pc_audio_safety();
    }

    /// PC audio on and your Monitor output (headphones) can't play for 8 s: Windows goes back to your real
    /// speakers so the PC isn't silent. When the Monitor output plays again, PC sound goes back through Atlas Voice.
    fn pc_audio_safety(&mut self) {
        let cfg = lk(&self.sh.cfg).clone();
        if cfg.pc_audio_sink.is_none() || self.want_out[0].is_none() {
            self.mon_down = None;
            return;
        }
        let playing = self.monitor.as_ref().map(|s| !s.ring.dead.load(std::sync::atomic::Ordering::SeqCst)).unwrap_or(false);
        if playing {
            self.mon_down = None;
            if self.gave_back {
                self.gave_back = false;
                if crate::pcaudio::take_over(&cfg) { eprintln!("[engine] monitor is back: PC sound goes through Atlas Voice again"); }
            }
            return;
        }
        let since = *self.mon_down.get_or_insert_with(Instant::now);
        if !self.gave_back && since.elapsed() >= Duration::from_secs(8) {
            self.gave_back = true;
            if crate::pcaudio::give_back(&cfg) {
                eprintln!("[engine] monitor can't play: Windows plays PC sound on your speakers directly for now");
                lk(&self.sh.output_errors).insert("monitor".into(), "Your Monitor output isn't playing, so Windows plays PC sound on your speakers directly until it's back".into());
            }
        }
    }

    fn heal_out(&mut self, cur: Option<OutSink>, want: Option<String>, key: &str, outs: &[String]) -> Option<OutSink> {
        let Some(w) = want else { return cur };
        if let Some(s) = &cur {
            if !s.ring.dead.load(std::sync::atomic::Ordering::SeqCst) {
                return cur;
            }
        }
        drop(cur); // dead or never opened
        if self.out_retry.get(key).map(|t| Instant::now() < *t).unwrap_or(false) {
            return None;
        }
        if outs.iter().any(|d| audio::same_device(d, &w)) {
            eprintln!("[engine] output {w} is back: reopening");
            let s = self.reconcile_out(None, Some(w), key);
            if s.is_none() {
                self.out_retry.insert(key.to_string(), Instant::now() + Duration::from_secs(30));
            }
            s
        } else {
            lk(&self.sh.output_errors).insert(key.to_string(), format!("Waiting for {} to be plugged in", short(&w)));
            None
        }
    }

    fn run(mut self) {
        audio::boost_thread();
        audio::flush_denormals();
        let start = Instant::now();
        let block_dur = BLOCK as f64 / SR as f64;
        let mut done: u64 = 0;
        loop {
            // Sleep until the next 5 ms block is due (instead of waking 1000x a
            // second): much lighter on CPU, same timing.
            let due = (start.elapsed().as_secs_f64() / block_dur) as u64;
            if due <= done {
                let next = start + Duration::from_secs_f64((done + 1) as f64 * block_dur);
                let wait = next.saturating_duration_since(Instant::now());
                audio::precise_sleep(wait.saturating_sub(Duration::from_micros(300)).max(Duration::from_micros(500)));
                continue;
            }
            let v = self.sh.version();
            if v != self.last_version {
                self.last_version = v;
                let cfg = lk(&self.sh.cfg).clone();
                self.reconcile(&cfg);
            }

            let peer = lk(&self.sh.peer)
                .as_ref()
                .map(|p| (p.addr, p.node_id, p.channels.clone()));
            self.peer_allow = lk(&self.sh.peer).as_ref().map(|p| p.allow_into_mic).unwrap_or(false);
            self.peer_opus = lk(&self.sh.peer).as_ref().map(|p| p.opus).unwrap_or(false);
            self.key = self.sh.peer_key();
            self.sound_commands();

            if due > done + 40 {
                done = due - 1; // fell far behind (e.g. a device reopen): skip ahead
            }
            let first = done;
            while done < due {
                self.process_block(peer.as_ref());
                done += 1;
            }

            // Meters for the window: 20 times a second is smooth enough.
            if first / 10 != done / 10 {
                let mut m = lk(&self.sh.meters);
                m.clone_from(&self.meters);
            }
            // Once a second: reconnect unplugged devices when they come back.
            if first / 200 != done / 200 {
                self.heal();
            }
            // Status every 250 ms: app captures report "waiting for Discord" etc.
            if first / 50 != done / 50 {
                // Delay Atlas Voice adds (input buffer + one block + output buffer + noise cancellation).
                let mics: Vec<&LocalChan> = self.chans.iter().filter(|c| c.cfg.settings.is_mic).collect();
                let pool: Vec<&LocalChan> = if mics.is_empty() { self.chans.iter().collect() } else { mics };
                let cap = pool.iter().map(|c| c.ring.len_frames()).max().unwrap_or(0) as f64 / SR as f64 * 1000.0;
                let out = self.monitor.as_ref().map(|s| s.ring.len_frames() as f64 / s.rate as f64 * 1000.0).unwrap_or(0.0);
                let dn = if pool.iter().any(|c| c.cfg.settings.is_mic && c.cfg.settings.denoise) { 10.0 } else { 0.0 };
                let block = BLOCK as f64 / SR as f64 * 1000.0;
                let ms = if pool.is_empty() { 0.0 } else { cap + block + out + dn };
                self.sh.latency_tenths.store((ms * 10.0) as u64, std::sync::atomic::Ordering::Relaxed);
                let mut errs = lk(&self.sh.chan_errors);
                for ch in &self.chans {
                    if let Some(st) = &ch.app_status {
                        match lk(st).clone() {
                            Some(m) => errs.insert(ch.cfg.id, m),
                            None => errs.remove(&ch.cfg.id),
                        };
                    }
                }
            }
        }
    }

    fn reconcile(&mut self, cfg: &NodeConfig) {
        // Switching low-latency mode reopens every device with the new buffer sizes.
        if cfg.low_latency != audio::low_latency() {
            audio::LOW_LATENCY.store(cfg.low_latency, std::sync::atomic::Ordering::Relaxed);
            self.chans.clear();
            self.monitor = None;
            self.stream = None;
            self.voice = None;
            self.extra.clear();
        }
        // "All PC sound" leaves out the apps that have their own input here (no doubled Discord on stream).
        crate::appcapture::set_mixer_apps(crate::appcapture::app_exes(&cfg.channels));
        self.allow_mic = cfg.into_mic_allowed();
        self.pc_sink = cfg.pc_audio_sink.clone();
        self.net_kbps = cfg.net_kbps;
        self.masters = cfg.masters.clone();
        self.sound_gain = cfg.sounds.iter().map(|s| (s.id, vol(s.volume_db))).collect();
        for p in self.players.iter_mut() {
            p.gain = self.sound_gain.get(&p.id).copied().unwrap_or(1.0);
        }
        sounds::load_missing(&self.sh, &cfg.sounds);
        let mut old = std::mem::take(&mut self.chans);
        for c in &cfg.channels {
            if let Some(pos) = old.iter().position(|l| l.cfg.id == c.id) {
                let mut l = old.remove(pos);
                if l.cfg.device != c.device || l.cfg.kind != c.kind {
                    l = self.open_chan(c);
                } else {
                    l.cfg = c.clone();
                }
                self.chans.push(l);
            } else {
                let l = self.open_chan(c);
                self.chans.push(l);
            }
        }
        // Anything left in `old` was removed; dropping closes its stream.
        drop(old);

        use crate::config::MixSlot;
        let stream_dev = if cfg.role == Role::Streaming && cfg.mix_on(MixSlot::Stream) {
            cfg.outputs.stream.clone()
        } else {
            None
        };
        // A deleted built-in mix doesn't play (its output choice is kept for later).
        let mon_dev = cfg.outputs.monitor.clone().filter(|_| cfg.mix_on(MixSlot::Monitor));
        let voice_dev = cfg.outputs.voice.clone().filter(|_| cfg.mix_on(MixSlot::Mic));
        let (m, s, v) = (self.monitor.take(), self.stream.take(), self.voice.take());
        self.want_out = [mon_dev.clone(), stream_dev.clone(), voice_dev.clone()];
        self.monitor = self.reconcile_out(m, mon_dev, "monitor");
        self.stream = self.reconcile_out(s, stream_dev, "stream");
        self.voice = self.reconcile_out(v, voice_dev, "voice");

        // Custom mixes: keep the open output when the device didn't change.
        let mut old = std::mem::take(&mut self.extra);
        for m in &cfg.mixes {
            let prev = old.iter().position(|x| x.id == m.id).map(|i| old.remove(i));
            let (sink, g, master_g) = match prev {
                Some(p) => (p.sink, p.g, p.master_g),
                None => (None, HashMap::new(), 1.0),
            };
            let sink = self.reconcile_out(sink, m.device.clone(), &format!("mix{}", m.id));
            let sends = m
                .sends
                .iter()
                .filter(|(_, s)| s.on)
                .filter_map(|(k, s)| {
                    let (a, b) = k.split_once(':')?;
                    Some(((a.parse().ok()?, b.parse().ok()?), vol(s.db)))
                })
                .collect();
            let master = if m.mute { 0.0 } else { vol(m.db) };
            self.extra.push(ExtraMix { id: m.id, device: m.device.clone(), sink, buf: vec![0.0; BLOCK * 2], sends, g, master, master_g });
        }
        for x in old {
            lk(&self.sh.output_errors).remove(&format!("mix{}", x.id));
        }
    }

    fn open_chan(&self, c: &ChannelConfig) -> LocalChan {
        // VB-Cable gets a roomier buffer: it crackles with tiny ones on some PCs.
        let (t, m) = if crate::winvol::is_vb_cable(&c.device) { (10.0, 40.0) } else { audio::capture_buffer_ms() };
        let ring = Arc::new(Ring::new(ms_to_frames(t, SR), ms_to_frames(m, SR)));
        let mut app = None;
        let mut lowcap = None;
        let mut app_status = None;
        let stream = if c.device == SOUNDBOARD_DEV {
            None // fed by the sound pads, not a device
        } else if c.kind == crate::config::SourceKind::Input && crate::audio::is_capture_card(&c.device) && audio::low_latency() && {
            // Capture card (PS5, Xbox...): try Windows' smallest audio chunks first.
            match crate::lowcap::start(&c.device, ring.clone()) {
                Ok((cap, ms)) => {
                    eprintln!("[engine] {}: low-latency capture, {ms:.1} ms chunks", c.name);
                    lowcap = Some(cap);
                    true
                }
                Err(e) => {
                    eprintln!("[engine] {}: low-latency capture unavailable ({e}), using normal capture", c.name);
                    false
                }
            }
        } {
            lk(&self.sh.chan_errors).remove(&c.id);
            None
        } else if crate::appcapture::is_app_device(&c.device) {
            let st = Arc::new(std::sync::Mutex::new(None));
            app = Some(crate::appcapture::start(&c.device, ring.clone(), st.clone()));
            app_status = Some(st);
            lk(&self.sh.chan_errors).remove(&c.id);
            None
        } else {
        match audio::open_capture(&self.host, &c.device, c.kind, ring.clone()) {
            Ok(s) => {
                lk(&self.sh.chan_errors).remove(&c.id);
                Some(s)
            }
            Err(e) => {
                lk(&self.sh.chan_errors).insert(c.id, e.to_string());
                None
            }
        }
        };
        LocalChan {
            cfg: c.clone(),
            ring,
            _stream: stream,
            _app: app,
            _lowcap: lowcap,
            app_status,
            fx: FxChain::new(),
            seq: 0,
            gain: 0.0,
            mix_g: [0.0; 3],
            enc: None,
            buf: vec![0.0; BLOCK * 2],
            retry_after: None,
        }
    }

    fn reconcile_out(
        &self,
        cur: Option<OutSink>,
        want: Option<String>,
        key: &str,
    ) -> Option<OutSink> {
        // Playing a mix into the PC audio speaker would loop it back in forever.
        if let (Some(w), Some(pc)) = (&want, &self.pc_sink) {
            if audio::same_device(w, pc) {
                lk(&self.sh.output_errors).insert(key.to_string(), "This is Atlas Voice PC Audio (where your PC sound comes in). Pick your headphones or speakers instead.".into());
                return None;
            }
        }
        match (cur, want) {
            (Some(s), Some(w)) if s.device == w => Some(s),
            (_, None) => {
                lk(&self.sh.output_errors).remove(key);
                None
            }
            (_, Some(w)) => match audio::open_playback(&self.host, &w) {
                Ok((stream, ring, rate)) => {
                    lk(&self.sh.output_errors).remove(key);
                    Some(OutSink {
                        device: w,
                        ring,
                        rate,
                        rs: Resampler::new(SR, rate),
                        tmp: Vec::new(),
                        _stream: stream,
                    })
                }
                Err(e) => {
                    lk(&self.sh.output_errors).insert(key.to_string(), e.to_string());
                    None
                }
            },
        }
    }


    /// Start / stop sound pads asked for by the window, hotkeys or Stream Deck.
    fn sound_commands(&mut self) {
        let cmds: Vec<SoundCmd> = std::mem::take(&mut *lk(&self.sh.sounds.cmds));
        let mut later = Vec::new();
        for c in cmds {
            match c {
                SoundCmd::StopAll => {
                    self.players.clear();
                    later.clear();
                }
                SoundCmd::Toggle(id) => {
                    if let Some(i) = self.players.iter().position(|p| p.id == id) {
                        self.players.remove(i);
                    } else if let Some(data) = self.sh.sounds.get(id) {
                        let gain = self.sound_gain.get(&id).copied().unwrap_or(1.0);
                        self.players.push(Player { id, data, pos: 0, gain });
                    } else if lk(&self.sh.sounds.loading).contains(&id) {
                        // Pressed while the file is still being read (just added, or right after opening): it used
                        // to do nothing. Now it starts as soon as it's ready.
                        later.push(SoundCmd::Toggle(id));
                    }
                }
            }
        }
        if !later.is_empty() {
            let mut q = lk(&self.sh.sounds.cmds);
            later.append(&mut q);
            *q = later;
        }
        let playing = self.players.iter().map(|p| p.id).collect();
        *lk(&self.sh.sounds.playing) = playing;
    }

    /// Mix every playing pad into `out` (stereo, one block).
    fn render_pads(players: &mut Vec<Player>, out: &mut [f32]) {
        out.fill(0.0);
        for p in players.iter_mut() {
            let n = out.len().min(p.data.len().saturating_sub(p.pos));
            for i in 0..n {
                out[i] += p.data[p.pos + i] as f32 / 32768.0 * p.gain;
            }
            p.pos += n;
        }
        players.retain(|p| p.pos < p.data.len());
    }

    fn process_block(&mut self, peer: Option<&(SocketAddr, u64, Vec<ChannelConfig>)>) {
        self.mon.fill(0.0);
        self.st.fill(0.0);
        self.vo.fill(0.0);
        for x in self.extra.iter_mut() {
            x.buf.fill(0.0);
        }
        let had_players = !self.players.is_empty();

        // ---- Local channels ----
        for ch in self.chans.iter_mut() {
            if ch.cfg.device == SOUNDBOARD_DEV {
                Self::render_pads(&mut self.players, &mut ch.buf);
            } else if let Some(rings) = ch._app.as_ref().and_then(|a| a.rings.as_ref()) {
                // "All PC sound": one recording per program (the mixer's own apps left out), added up here.
                ch.buf.fill(0.0);
                for r in lk(rings).iter() {
                    r.pull(&mut self.tmp);
                    for (d, s) in ch.buf.iter_mut().zip(self.tmp.iter()) {
                        *d += *s;
                    }
                }
            } else {
                ch.ring.pull(&mut ch.buf);
            }
            let s = &ch.cfg.settings;

            if s.is_mic {
                for i in 0..BLOCK {
                    let (l, r) = (ch.buf[i * 2], ch.buf[i * 2 + 1]);
                    self.mono[i] = match s.mic_input {
                        MicInput::First => l,
                        MicInput::Second => r,
                        MicInput::Mix => (l + r) * 0.5,
                    };
                }
                ch.fx.process(&mut self.mono, s);
                for i in 0..BLOCK {
                    ch.buf[i * 2] = self.mono[i];
                    ch.buf[i * 2 + 1] = self.mono[i];
                }
            }

            // Gain with a per-block ramp (avoids zipper noise).
            let target = if s.muted { 0.0 } else { vol(s.gain_db) };
            let g0 = ch.gain;
            let mut peak = 0.0f32;
            for i in 0..BLOCK {
                let g = g0 + (target - g0) * (i as f32 / BLOCK as f32);
                ch.buf[i * 2] *= g;
                ch.buf[i * 2 + 1] *= g;
                peak = peak.max(ch.buf[i * 2].abs()).max(ch.buf[i * 2 + 1].abs());
            }
            ch.gain = target;

            let m = self.meters.entry((self.my_id, ch.cfg.id)).or_insert(0.0);
            *m = peak.max(*m * 0.9);

            if let Some((addr, _, _)) = peer {
                // Opus when the other PC understands it and quality isn't "uncompressed":
                // ~10x less bandwidth for 2.5 ms extra delay.
                let pkt = if self.peer_opus && self.net_kbps > 0 {
                    let enc = ch.enc.get_or_insert_with(|| crate::codec::Encoder::new(self.net_kbps));
                    match enc {
                        Some(e) => {
                            e.set_kbps(self.net_kbps);
                            let n = e.encode(&ch.buf, &mut self.opus_buf);
                            encode_audio_opus(self.my_id, ch.cfg.id, ch.seq, &self.opus_buf[..n])
                        }
                        None => encode_audio(self.my_id, ch.cfg.id, ch.seq, &ch.buf),
                    }
                } else {
                    encode_audio(self.my_id, ch.cfg.id, ch.seq, &ch.buf)
                };
                self.sh.send_raw(&pkt, *addr, self.key.as_ref());
                ch.seq = ch.seq.wrapping_add(1);
            }

            let to = mix_targets(s, s.is_mic || self.allow_mic || self.peer_allow);
            mix_ramp(&mut self.mon, &ch.buf, ch.mix_g[0], to[0]);
            mix_ramp(&mut self.st, &ch.buf, ch.mix_g[1], to[1]);
            mix_ramp(&mut self.vo, &ch.buf, ch.mix_g[2], to[2]);
            ch.mix_g = to;
            for x in self.extra.iter_mut() {
                x.feed(self.my_id, ch.cfg.id, &ch.buf);
            }
        }
        if had_players && self.players.is_empty() {
            lk(&self.sh.sounds.playing).clear();
        }

        // ---- Channels from the other PC (already processed over there) ----
        if let Some((_, peer_id, chans)) = peer {
            let rings = lk(&self.sh.remote_rings).clone();
            let allow = self.allow_mic || self.peer_allow;
            for rc in chans {
                let Some(ring) = rings.get(&rc.id) else { continue };
                ring.pull(&mut self.tmp);
                let peak = self.tmp.iter().fold(0.0f32, |a, &b| a.max(b.abs()));
                let m = self.meters.entry((*peer_id, rc.id)).or_insert(0.0);
                *m = peak.max(*m * 0.9);
                let s = &rc.settings;
                let to = mix_targets(s, s.is_mic || allow);
                let g = self.remote_g.entry(rc.id).or_insert([0.0; 3]);
                mix_ramp(&mut self.mon, &self.tmp, g[0], to[0]);
                mix_ramp(&mut self.st, &self.tmp, g[1], to[1]);
                mix_ramp(&mut self.vo, &self.tmp, g[2], to[2]);
                *g = to;
                for x in self.extra.iter_mut() {
                    x.feed(*peer_id, rc.id, &self.tmp);
                }
            }
        }

        // ---- Masters and outputs ----
        let m = &self.masters;
        let want = [
            if m.mon_mute { 0.0 } else { vol(m.mon_db) },
            if m.stream_mute { 0.0 } else { vol(m.stream_db) },
            if m.voice_mute { 0.0 } else { vol(m.voice_db) },
        ];
        for (k, (buf, sink)) in [
            (&mut self.mon, &mut self.monitor),
            (&mut self.st, &mut self.stream),
            (&mut self.vo, &mut self.voice),
        ]
        .into_iter()
        .enumerate()
        {
            let (g0, g1) = (self.master_g[k], want[k]);
            let mut peak = 0.0f32;
            let frames = buf.len() / 2;
            for i in 0..frames {
                let g = g0 + (g1 - g0) * (i as f32 / frames as f32);
                for c in 0..2 {
                    let x = soft_clip(buf[i * 2 + c] * g);
                    buf[i * 2 + c] = x;
                    peak = peak.max(x.abs());
                }
            }
            self.master_g[k] = g1;
            let mt = self.meters.entry((0, k as u32 + 1)).or_insert(0.0);
            *mt = peak.max(*mt * 0.9);
            if let Some(sink) = sink {
                sink.push(buf);
            }
        }
        for x in self.extra.iter_mut() {
            let peak = x.finish();
            let mt = self.meters.entry((0, 100 + x.id)).or_insert(0.0);
            *mt = peak.max(*mt * 0.9);
        }
    }
}

/// Level of a source in the Monitor / Stream / Voice mixes. `voice_ok` is false
/// when the user hasn't allowed this kind of source into their mic.
pub fn mix_targets(s: &crate::config::ChannelSettings, voice_ok: bool) -> [f32; 3] {
    [
        if s.to_monitor { vol(s.mon_db) } else { 0.0 },
        if s.to_stream { vol(s.stream_db) } else { 0.0 },
        if s.to_voice && voice_ok { vol(s.voice_db) } else { 0.0 },
    ]
}

/// Add `src` into `dst`, fading the level from `g0` to `g1` over the block.
fn mix_ramp(dst: &mut [f32], src: &[f32], g0: f32, g1: f32) {
    if g0 == 0.0 && g1 == 0.0 {
        return;
    }
    let frames = (dst.len() / 2).max(1);
    for (i, (d, s)) in dst.iter_mut().zip(src).enumerate() {
        let g = g0 + (g1 - g0) * ((i / 2) as f32 / frames as f32);
        *d += *s * g;
    }
}

/// A mix the user created: its own buffer, output and per-input levels.
struct ExtraMix {
    id: u32,
    /// The output the user chose for this mix.
    device: Option<String>,
    sink: Option<OutSink>,
    buf: Vec<f32>,
    /// (node, channel) -> level, only for inputs switched on in this mix.
    sends: HashMap<(u64, u32), f32>,
    /// Last applied level per input (for smooth fades).
    g: HashMap<(u64, u32), f32>,
    master: f32,
    master_g: f32,
}

impl ExtraMix {
    fn feed(&mut self, node: u64, chan: u32, src: &[f32]) {
        let k = (node, chan);
        let g1 = self.sends.get(&k).copied().unwrap_or(0.0);
        let g0 = self.g.get(&k).copied().unwrap_or(0.0);
        mix_ramp(&mut self.buf, src, g0, g1);
        if g0 != g1 {
            self.g.insert(k, g1);
        }
    }

    /// Apply the master level, send to the output, return the peak.
    fn finish(&mut self) -> f32 {
        let (g0, g1) = (self.master_g, self.master);
        let frames = self.buf.len() / 2;
        let mut peak = 0.0f32;
        for i in 0..frames {
            let g = g0 + (g1 - g0) * (i as f32 / frames as f32);
            for c in 0..2 {
                let x = soft_clip(self.buf[i * 2 + c] * g);
                self.buf[i * 2 + c] = x;
                peak = peak.max(x.abs());
            }
        }
        self.master_g = g1;
        if let Some(s) = self.sink.as_mut() {
            s.push(&self.buf);
        }
        peak
    }
}

/// "Microphone (FIFINE K669)" -> "FIFINE K669", for short status messages.
fn short(dev: &str) -> String {
    match (dev.find('('), dev.rfind(')')) {
        (Some(a), Some(b)) if b > a + 1 => dev[a + 1..b].trim().to_string(),
        _ => dev.to_string(),
    }
}

/// A volume setting (dB) as a gain, never above the normal level: Atlas Voice
/// can turn sound down but never makes it louder than Windows plays it.
fn vol(db: f32) -> f32 {
    db_to_lin(db.min(crate::config::VOL_MAX_DB))
}
