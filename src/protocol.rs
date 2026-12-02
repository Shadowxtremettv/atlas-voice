//! Wire format. Everything is UDP. Across the internet each packet is wrapped
//! in an encrypted envelope (see crypto.rs).
//!
//! Packet: "DMX1" | type u8 | payload
//!   Audio   (1): node_id u64 | channel u32 | seq u32 | i16 stereo interleaved samples
//!   Control (2): JSON-encoded ControlMsg

use crate::config::{ChannelConfig, ChannelSettings, Role};
use serde::{Deserialize, Serialize};

pub const MAGIC: &[u8; 4] = b"DMX1";
const T_AUDIO: u8 = 1;
const T_CONTROL: u8 = 2;
/// Opus-compressed audio (0.6.2+): node_id u64 | channel u32 | seq u32 | Opus packet
const T_AUDIO_OPUS: u8 = 3;
pub const DISCOVERY_PORT: u16 = 47800;

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(tag = "t")]
pub enum ControlMsg {
    Hello {
        node_id: u64,
        name: String,
        role: Role,
        room: String,
        data_port: u16,
        /// Sender can decode Opus audio (added in 0.6.2; older PCs leave it out).
        #[serde(default)]
        opus: bool,
    },
    State {
        node_id: u64,
        name: String,
        role: Role,
        channels: Vec<ChannelConfig>,
        /// Sender lets non-mic sources into the virtual mic (added in 0.3).
        #[serde(default)]
        allow_into_mic: bool,
    },
    SetChannel {
        target: u64,
        chan_id: u32,
        settings: ChannelSettings,
    },
    /// Remove one of the target PC's inputs (added in 0.5; older PCs ignore it).
    RemoveChannel {
        target: u64,
        chan_id: u32,
    },
}

pub enum Packet {
    Audio {
        node_id: u64,
        chan: u32,
        samples: Vec<f32>,
    },
    /// Opus-compressed audio, decoded by the receiver.
    AudioOpus {
        node_id: u64,
        chan: u32,
        seq: u32,
        data: Vec<u8>,
    },
    Control(ControlMsg),
}

pub fn encode_control(msg: &ControlMsg) -> Vec<u8> {
    let mut v = Vec::with_capacity(256);
    v.extend_from_slice(MAGIC);
    v.push(T_CONTROL);
    v.extend_from_slice(&serde_json::to_vec(msg).unwrap_or_default());
    v
}

pub fn encode_audio(node_id: u64, chan: u32, seq: u32, samples: &[f32]) -> Vec<u8> {
    let mut v = Vec::with_capacity(21 + samples.len() * 2);
    v.extend_from_slice(MAGIC);
    v.push(T_AUDIO);
    v.extend_from_slice(&node_id.to_le_bytes());
    v.extend_from_slice(&chan.to_le_bytes());
    v.extend_from_slice(&seq.to_le_bytes());
    for &s in samples {
        let i = (s.clamp(-1.0, 1.0) * 32767.0) as i16;
        v.extend_from_slice(&i.to_le_bytes());
    }
    v
}

pub fn encode_audio_opus(node_id: u64, chan: u32, seq: u32, data: &[u8]) -> Vec<u8> {
    let mut v = Vec::with_capacity(21 + data.len());
    v.extend_from_slice(MAGIC);
    v.push(T_AUDIO_OPUS);
    v.extend_from_slice(&node_id.to_le_bytes());
    v.extend_from_slice(&chan.to_le_bytes());
    v.extend_from_slice(&seq.to_le_bytes());
    v.extend_from_slice(data);
    v
}

pub fn decode(buf: &[u8]) -> Option<Packet> {
    if buf.len() < 5 || &buf[0..4] != MAGIC {
        return None;
    }
    match buf[4] {
        T_AUDIO => {
            if buf.len() < 21 {
                return None;
            }
            let node_id = u64::from_le_bytes(buf[5..13].try_into().ok()?);
            let chan = u32::from_le_bytes(buf[13..17].try_into().ok()?);
            let samples = buf[21..]
                .chunks_exact(2)
                .map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0)
                .collect();
            Some(Packet::Audio {
                node_id,
                chan,
                samples,
            })
        }
        T_AUDIO_OPUS => {
            if buf.len() < 21 {
                return None;
            }
            Some(Packet::AudioOpus {
                node_id: u64::from_le_bytes(buf[5..13].try_into().ok()?),
                chan: u32::from_le_bytes(buf[13..17].try_into().ok()?),
                seq: u32::from_le_bytes(buf[17..21].try_into().ok()?),
                data: buf[21..].to_vec(),
            })
        }
        T_CONTROL => serde_json::from_slice(&buf[5..]).ok().map(Packet::Control),
        _ => None,
    }
}
