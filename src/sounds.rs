//! Sound pads: audio files decoded to 48 kHz stereo and played by the engine
//! into the "Sound pads" channel. Whether that channel may reach the virtual
//! mic is the user's choice (NodeConfig::allow_into_mic).

use crate::audio::{Resampler, SR};
use crate::config::Sound;
use crate::shared::{lk, Shared};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

/// Longest clip we keep in memory.
pub const MAX_SECONDS: usize = 180;

pub enum SoundCmd {
    /// Start the pad, or stop it if it's already playing.
    Toggle(u32),
    StopAll,
}

#[derive(Default)]
pub struct SoundBank {
    /// id -> (path it was decoded from, 48 kHz stereo i16 samples)
    pub decoded: Mutex<HashMap<u32, (String, Arc<Vec<i16>>)>>,
    pub errors: Mutex<HashMap<u32, String>>,
    pub loading: Mutex<HashSet<u32>>,
    pub cmds: Mutex<Vec<SoundCmd>>,
    /// Pads playing right now (the engine keeps this current).
    pub playing: Mutex<HashSet<u32>>,
}

impl SoundBank {
    pub fn send(&self, c: SoundCmd) {
        lk(&self.cmds).push(c);
    }
    pub fn get(&self, id: u32) -> Option<Arc<Vec<i16>>> {
        lk(&self.decoded).get(&id).map(|(_, d)| d.clone())
    }
}

/// Decode any pads that aren't loaded yet (in the background).
pub fn load_missing(sh: &Arc<Shared>, sounds: &[Sound]) {
    let bank = &sh.sounds;
    let wanted: HashSet<u32> = sounds.iter().map(|s| s.id).collect();
    lk(&bank.decoded).retain(|id, _| wanted.contains(id));
    for s in sounds {
        let have = lk(&bank.decoded).get(&s.id).map(|(p, _)| p == &s.path).unwrap_or(false);
        if have || lk(&bank.loading).contains(&s.id) || lk(&bank.errors).contains_key(&s.id) {
            continue;
        }
        lk(&bank.loading).insert(s.id);
        let (sh, id, path) = (sh.clone(), s.id, s.path.clone());
        std::thread::spawn(move || {
            let r = decode_file(&path);
            lk(&sh.sounds.loading).remove(&id);
            match r {
                Ok(d) => {
                    lk(&sh.sounds.decoded).insert(id, (path, Arc::new(d)));
                }
                Err(e) => {
                    lk(&sh.sounds.errors).insert(id, e);
                }
            }
        });
    }
}

/// Decode an audio file to 48 kHz stereo interleaved i16.
pub fn decode_file(path: &str) -> Result<Vec<i16>, String> {
    use symphonia::core::audio::SampleBuffer;
    use symphonia::core::codecs::DecoderOptions;
    use symphonia::core::formats::FormatOptions;
    use symphonia::core::io::MediaSourceStream;
    use symphonia::core::meta::MetadataOptions;
    use symphonia::core::probe::Hint;

    let file = std::fs::File::open(path).map_err(|e| format!("Can't open the file: {e}"))?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = std::path::Path::new(path).extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }
    let probed = symphonia::default::get_probe()
        .format(&hint, mss, &FormatOptions::default(), &MetadataOptions::default())
        .map_err(|_| "Not a supported audio file (use MP3, WAV, OGG or FLAC)".to_string())?;
    let mut format = probed.format;
    let track = format.default_track().ok_or("The file has no audio")?;
    let track_id = track.id;
    let rate = track.codec_params.sample_rate.unwrap_or(SR);
    let mut decoder = symphonia::default::get_codecs()
        .make(&track.codec_params, &DecoderOptions::default())
        .map_err(|_| "This audio format isn't supported".to_string())?;

    let max = MAX_SECONDS * rate as usize * 2;
    let mut stereo: Vec<f32> = Vec::new();
    let mut sbuf: Option<SampleBuffer<f32>> = None;
    while let Ok(packet) = format.next_packet() {
        if packet.track_id() != track_id {
            continue;
        }
        let Ok(decoded) = decoder.decode(&packet) else { continue };
        let spec = *decoded.spec();
        let ch = spec.channels.count().max(1);
        let buf = sbuf.get_or_insert_with(|| SampleBuffer::new(decoded.capacity() as u64, spec));
        if buf.capacity() < decoded.capacity() * ch {
            *buf = SampleBuffer::new(decoded.capacity() as u64, spec);
        }
        buf.copy_interleaved_ref(decoded);
        for f in buf.samples().chunks(ch) {
            let l = f[0];
            let r = if ch > 1 { f[1] } else { l };
            stereo.push(l);
            stereo.push(r);
        }
        if stereo.len() >= max {
            stereo.truncate(max);
            break;
        }
    }
    if stereo.is_empty() {
        return Err("The file has no audio".into());
    }
    let out = if rate == SR {
        stereo
    } else {
        let mut rs = Resampler::new(rate, SR);
        let mut o = Vec::with_capacity(stereo.len() * SR as usize / rate as usize + 4);
        rs.process(&stereo, &mut o);
        o
    };
    Ok(out.iter().map(|s| (s.clamp(-1.0, 1.0) * 32767.0) as i16).collect())
}

/// One pad being played by the engine.
pub struct Player {
    pub id: u32,
    pub data: Arc<Vec<i16>>,
    pub pos: usize,
    pub gain: f32,
}
