//! Opus audio compression for the link between the two PCs.
//!
//! Uses Opus's "restricted low delay" mode (CELT only): 5 ms frames, which is
//! exactly one engine block, plus 2.5 ms of codec look-ahead. At 128 kbps a
//! stereo input costs about 0.15 Mbps on the network instead of ~1.6 Mbps
//! uncompressed, so many inputs fit through a 20 Mbps connection.

use crate::audio::{BLOCK, SR};
use unsafe_libopus::*;

/// Largest Opus packet we produce for one 5 ms frame.
pub const MAX_PACKET: usize = 1275;

pub struct Encoder {
    st: *mut OpusEncoder,
    kbps: u32,
}

// The encoder is only used from the audio engine thread.
unsafe impl Send for Encoder {}

impl Encoder {
    pub fn new(kbps: u32) -> Option<Self> {
        let mut err = 0;
        let st = unsafe { opus_encoder_create(SR as i32, 2, OPUS_APPLICATION_RESTRICTED_LOWDELAY, &mut err) };
        if st.is_null() || err != OPUS_OK {
            return None;
        }
        unsafe {
            opus_encoder_ctl!(st, OPUS_SET_VBR_REQUEST, 1); // quiet passages cost almost nothing
            opus_encoder_ctl!(st, OPUS_SET_COMPLEXITY_REQUEST, 3); // light on CPU (low-end PCs), still clean at 128 kbps
            opus_encoder_ctl!(st, OPUS_SET_MAX_BANDWIDTH_REQUEST, OPUS_BANDWIDTH_FULLBAND);
        }
        let mut e = Self { st, kbps: 0 };
        e.set_kbps(kbps);
        Some(e)
    }

    pub fn set_kbps(&mut self, kbps: u32) {
        if kbps != self.kbps {
            unsafe {
                opus_encoder_ctl!(self.st, OPUS_SET_BITRATE_REQUEST, (kbps.clamp(32, 510) * 1000) as i32);
            }
            self.kbps = kbps;
        }
    }

    /// Encode one 5 ms stereo block (BLOCK frames, interleaved). Returns the packet length.
    pub fn encode(&mut self, pcm: &[f32], out: &mut [u8; MAX_PACKET]) -> usize {
        debug_assert_eq!(pcm.len(), BLOCK * 2);
        let n = unsafe { opus_encode_float(self.st, pcm.as_ptr(), BLOCK as i32, out.as_mut_ptr(), MAX_PACKET as i32) };
        if n < 0 { 0 } else { n as usize }
    }
}

impl Drop for Encoder {
    fn drop(&mut self) {
        unsafe { opus_encoder_destroy(self.st) }
    }
}

pub struct Decoder {
    st: *mut OpusDecoder,
    /// Sequence number of the last packet decoded.
    last_seq: Option<u32>,
}

// Each decoder belongs to one remote channel and is used under a lock.
unsafe impl Send for Decoder {}

impl Decoder {
    pub fn new() -> Option<Self> {
        let mut err = 0;
        let st = unsafe { opus_decoder_create(SR as i32, 2, &mut err) };
        if st.is_null() || err != OPUS_OK {
            return None;
        }
        Some(Self { st, last_seq: None })
    }

    fn run(&mut self, data: Option<&[u8]>, out: &mut Vec<f32>) {
        let start = out.len();
        out.resize(start + BLOCK * 2, 0.0);
        let (ptr, len) = match data {
            Some(d) => (d.as_ptr(), d.len() as i32),
            None => (std::ptr::null(), 0), // packet lost: Opus fills in a smooth guess
        };
        let n = unsafe { opus_decode_float(self.st, ptr, len, out[start..].as_mut_ptr(), BLOCK as i32, 0) };
        if n <= 0 {
            out[start..].fill(0.0);
        }
    }

    /// Decode a packet with sequence number `seq` into `out` (appends stereo
    /// samples). Lost packets just before it are concealed so the audio keeps
    /// its timing; late or repeated packets are dropped.
    pub fn decode(&mut self, seq: u32, data: &[u8], out: &mut Vec<f32>) {
        if let Some(last) = self.last_seq {
            let gap = seq.wrapping_sub(last);
            if gap == 0 || gap > u32::MAX / 2 {
                return; // repeated or older than what we've played
            }
            // Up to 4 missing packets (20 ms): conceal them. A longer gap is a
            // restart (the other side paused): just carry on.
            if (2..=5).contains(&gap) {
                for _ in 1..gap {
                    self.run(None, out);
                }
            }
        }
        self.last_seq = Some(seq);
        self.run(Some(data), out);
    }
}

impl Drop for Decoder {
    fn drop(&mut self) {
        unsafe { opus_decoder_destroy(self.st) }
    }
}
