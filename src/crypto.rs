//! Encrypted link for PCs on different networks, and connection codes.
//!
//! Secure packet: "AVX1" | nonce (12) | ChaCha20-Poly1305( time_ms u64 | inner packet )
//! The inner packet is a normal protocol packet. The key is the 32-byte secret
//! from one PC's connection code, so only someone holding that code can talk.

use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use base64::Engine;
use chacha20poly1305::aead::{Aead, KeyInit};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4};
use std::time::{SystemTime, UNIX_EPOCH};

pub const SECURE_MAGIC: &[u8; 4] = b"AVX1";
/// Packets older or newer than this are dropped (stops replays).
const MAX_SKEW_MS: u64 = 10 * 60 * 1000;
const CODE_PREFIX: &str = "AV1-";

pub type Key32 = [u8; 32];

pub fn random_bytes<const N: usize>() -> [u8; N] {
    let mut b = [0u8; N];
    if getrandom::getrandom(&mut b).is_err() {
        // Extremely unlikely; fall back to the hash-based generator.
        for chunk in b.chunks_mut(8) {
            let r = crate::config::random_u64().to_le_bytes();
            chunk.copy_from_slice(&r[..chunk.len()]);
        }
    }
    b
}

pub fn new_secret_b64() -> String {
    STANDARD.encode(random_bytes::<32>())
}

pub fn secret_from_b64(s: &str) -> Option<Key32> {
    STANDARD.decode(s.trim()).ok()?.try_into().ok()
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

pub fn seal(key: &Key32, inner: &[u8]) -> Vec<u8> {
    let cipher = ChaCha20Poly1305::new(Key::from_slice(key));
    let nonce = random_bytes::<12>();
    let mut plain = Vec::with_capacity(8 + inner.len());
    plain.extend_from_slice(&now_ms().to_le_bytes());
    plain.extend_from_slice(inner);
    let ct = cipher.encrypt(Nonce::from_slice(&nonce), plain.as_slice()).unwrap_or_default();
    let mut out = Vec::with_capacity(16 + ct.len());
    out.extend_from_slice(SECURE_MAGIC);
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&ct);
    out
}

/// Returns the inner packet if `pkt` was sealed with `key` recently.
pub fn open(key: &Key32, pkt: &[u8]) -> Option<Vec<u8>> {
    if pkt.len() < 16 + 16 + 8 || &pkt[..4] != SECURE_MAGIC {
        return None;
    }
    let cipher = ChaCha20Poly1305::new(Key::from_slice(key));
    let plain = cipher.decrypt(Nonce::from_slice(&pkt[4..16]), &pkt[16..]).ok()?;
    let ts = u64::from_le_bytes(plain[..8].try_into().ok()?);
    if now_ms().abs_diff(ts) > MAX_SKEW_MS {
        return None;
    }
    Some(plain[8..].to_vec())
}

/// What one PC shares so the other can reach it across the internet.
#[derive(Clone, Debug, PartialEq)]
pub struct ConnCode {
    /// Internet address as seen from outside (from STUN). Port 0 = unknown.
    pub public: SocketAddrV4,
    /// Port opened on the router with UPnP, 0 = none.
    pub upnp_port: u16,
    /// Address on its own network (works when both PCs share a network).
    pub lan: SocketAddrV4,
    pub secret: Key32,
}

impl ConnCode {
    pub fn encode(&self) -> String {
        let mut b = Vec::with_capacity(47);
        b.push(1u8);
        b.extend_from_slice(&self.public.ip().octets());
        b.extend_from_slice(&self.public.port().to_be_bytes());
        b.extend_from_slice(&self.upnp_port.to_be_bytes());
        b.extend_from_slice(&self.lan.ip().octets());
        b.extend_from_slice(&self.lan.port().to_be_bytes());
        b.extend_from_slice(&self.secret);
        format!("{CODE_PREFIX}{}", URL_SAFE_NO_PAD.encode(b))
    }

    pub fn decode(s: &str) -> Result<Self, String> {
        let s: String = s.chars().filter(|c| !c.is_whitespace()).collect();
        let body = s.strip_prefix(CODE_PREFIX).ok_or("That isn't an Atlas Voice connection code (it starts with AV1-).")?;
        let b = URL_SAFE_NO_PAD.decode(body).map_err(|_| "The code is damaged. Copy it again.")?;
        if b.len() != 47 || b[0] != 1 {
            return Err("The code is incomplete. Copy all of it again.".into());
        }
        let ip = |o: usize| Ipv4Addr::new(b[o], b[o + 1], b[o + 2], b[o + 3]);
        let port = |o: usize| u16::from_be_bytes([b[o], b[o + 1]]);
        Ok(Self {
            public: SocketAddrV4::new(ip(1), port(5)),
            upnp_port: port(7),
            lan: SocketAddrV4::new(ip(9), port(13)),
            secret: b[15..47].try_into().unwrap(),
        })
    }

    /// Every address worth trying, best first.
    pub fn candidates(&self) -> Vec<SocketAddr> {
        let mut v: Vec<SocketAddr> = Vec::new();
        let pub_ip = *self.public.ip();
        if !pub_ip.is_unspecified() {
            if self.upnp_port != 0 {
                v.push(SocketAddrV4::new(pub_ip, self.upnp_port).into());
            }
            if self.public.port() != 0 {
                v.push(self.public.into());
            }
        }
        if !self.lan.ip().is_unspecified() && self.lan.port() != 0 {
            v.push(self.lan.into());
        }
        v.dedup();
        v
    }
}

/// Private, loopback or link-local address (same building, low delay).
pub fn is_local(a: &SocketAddr) -> bool {
    match a {
        SocketAddr::V4(v) => {
            let ip = v.ip();
            ip.is_private() || ip.is_loopback() || ip.is_link_local()
        }
        SocketAddr::V6(v) => v.ip().is_loopback(),
    }
}
