use crate::audio::Ring;
use crate::config::{self, ChannelConfig, ChannelSettings, NodeConfig, Role};
use std::sync::atomic::AtomicBool;
use crate::protocol::{encode_control, ControlMsg};
use std::collections::HashMap;
use crate::crypto::{self, ConnCode, Key32};
use std::net::{SocketAddr, SocketAddrV4, UdpSocket};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Instant;

/// Lock that ignores poisoning: an audio app should keep running.
pub fn lk<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

#[derive(Clone)]
pub struct PeerState {
    pub addr: SocketAddr,
    pub node_id: u64,
    pub name: String,
    pub role: Role,
    pub channels: Vec<ChannelConfig>,
    pub last_seen: Instant,
    /// Linked with an encrypted connection code (internet mode).
    pub secure: bool,
    /// The other PC lets non-mic sources into the virtual mic.
    pub allow_into_mic: bool,
    /// The other PC can decode Opus audio.
    pub opus: bool,
}

pub struct Shared {
    pub profile: String,
    pub cfg: Mutex<NodeConfig>,
    version: AtomicU64,
    pub peer: Mutex<Option<PeerState>>,
    /// Incoming audio from the other PC, keyed by its channel id.
    pub remote_rings: Mutex<HashMap<u32, Arc<Ring>>>,
    /// Peak level per (node id, channel id), 0..1.
    pub meters: Mutex<HashMap<(u64, u32), f32>>,
    pub chan_errors: Mutex<HashMap<u32, String>>,
    pub output_errors: Mutex<HashMap<String, String>>,
    pub socket: Arc<UdpSocket>,
    pub bound_port: u16,
    /// True once the Stream Deck control API is listening.
    pub control_ok: AtomicBool,
    /// Why a hotkey couldn't be registered, by its index in cfg.hotkeys.
    pub hotkey_errors: Mutex<HashMap<usize, String>>,
    /// The window sets this while it's recording a new key combo.
    pub hotkeys_paused: AtomicBool,
    /// Last hotkey action that fired, for the window to show.
    pub last_hotkey: Mutex<Option<(String, Instant)>>,
    pub update: Mutex<crate::updater::UpdateState>,
    /// Pending updater command (see updater::Cmd), 0 = none.
    pub update_cmd: std::sync::atomic::AtomicU8,
    /// Set when the app should close (an update is installing). The window and
    /// the headless loop watch it and shut down cleanly.
    pub quit: AtomicBool,
    /// Opus decoders for audio from the other PC, by its channel id.
    pub remote_decoders: Mutex<HashMap<u32, crate::codec::Decoder>>,
    /// Bytes sent / received on the PC-to-PC link (for the bandwidth readout).
    pub tx_bytes: AtomicU64,
    pub rx_bytes: AtomicU64,
    /// Estimated delay through Atlas Voice (mic or input to headphones), in 0.1 ms.
    pub latency_tenths: AtomicU64,
    // ---- internet link ----
    pub own_key: Mutex<Key32>,
    pub remote_code: Mutex<Option<ConnCode>>,
    /// This PC as seen from the internet (STUN).
    pub public_addr: Mutex<Option<SocketAddrV4>>,
    pub stun_txid: Mutex<[u8; 12]>,
    /// Router port opened with UPnP, and a status line for the window.
    pub upnp: Mutex<(Option<u16>, String)>,
    // ---- sound pads ----
    pub sounds: crate::sounds::SoundBank,
    /// The settings as last written to disk (to skip saving when nothing changed).
    saved_text: Mutex<String>,
}

impl Shared {
    pub fn new(profile: String, cfg: NodeConfig, socket: UdpSocket, bound_port: u16) -> Self {
        Self {
            profile,
            cfg: Mutex::new(cfg),
            version: AtomicU64::new(1),
            peer: Mutex::new(None),
            remote_rings: Mutex::new(HashMap::new()),
            meters: Mutex::new(HashMap::new()),
            chan_errors: Mutex::new(HashMap::new()),
            output_errors: Mutex::new(HashMap::new()),
            socket: Arc::new(socket),
            bound_port,
            control_ok: AtomicBool::new(false),
            hotkey_errors: Mutex::new(HashMap::new()),
            hotkeys_paused: AtomicBool::new(false),
            last_hotkey: Mutex::new(None),
            update: Mutex::new(Default::default()),
            update_cmd: std::sync::atomic::AtomicU8::new(0),
            latency_tenths: AtomicU64::new(0),
            quit: AtomicBool::new(false),
            remote_decoders: Mutex::new(HashMap::new()),
            tx_bytes: AtomicU64::new(0),
            rx_bytes: AtomicU64::new(0),
            own_key: Mutex::new([0; 32]),
            remote_code: Mutex::new(None),
            public_addr: Mutex::new(None),
            stun_txid: Mutex::new([0; 12]),
            upnp: Mutex::new((None, String::new())),
            sounds: Default::default(),
            saved_text: Mutex::new(String::new()),
        }
    }

    pub fn version(&self) -> u64 {
        self.version.load(Ordering::SeqCst)
    }

    pub fn bump(&self) {
        self.version.fetch_add(1, Ordering::SeqCst);
    }

    pub fn update_cfg(&self, f: impl FnOnce(&mut NodeConfig)) {
        f(&mut lk(&self.cfg));
        self.bump();
    }

    /// Saves the settings if they changed since the last save (the headless loop calls this every second, and
    /// rewriting an unchanged file every second only wears the disk and widens the window for a bad write).
    pub fn save(&self) {
        let text = serde_json::to_string_pretty(&*lk(&self.cfg)).ok();
        let Some(text) = text else { return };
        let mut last = lk(&self.saved_text);
        if *last == text {
            return;
        }
        if config::save_text(&config::config_path(&self.profile), &text) {
            *last = text;
        }
    }

    /// Saving from the crash handler: never waits for a lock (the thread that crashed may be holding one, and
    /// waiting for it would freeze Atlas Voice instead of letting it reopen).
    pub fn save_if_free(&self) {
        let cfg = match self.cfg.try_lock() {
            Ok(g) => g.clone(),
            Err(std::sync::TryLockError::Poisoned(p)) => p.into_inner().clone(),
            Err(std::sync::TryLockError::WouldBlock) => return,
        };
        config::save(&self.profile, &cfg);
    }

    /// Send a packet, encrypted with `key` when given.
    pub fn send_raw(&self, bytes: &[u8], addr: SocketAddr, key: Option<&Key32>) {
        let sent = match key {
            Some(k) => self.socket.send_to(&crypto::seal(k, bytes), addr),
            None => self.socket.send_to(bytes, addr),
        };
        if let Ok(n) = sent {
            self.tx_bytes.fetch_add(n as u64 + 28, Ordering::Relaxed); // + IP/UDP headers
        }
    }

    /// The key for talking to the current peer, if the link is encrypted. We use
    /// the secret from the code we pasted, else our own (they pasted ours).
    pub fn peer_key(&self) -> Option<Key32> {
        let secure = lk(&self.peer).as_ref().map(|p| p.secure).unwrap_or(false);
        if !secure {
            return None;
        }
        Some(lk(&self.remote_code).as_ref().map(|c| c.secret).unwrap_or(*lk(&self.own_key)))
    }

    /// Send a control message; encrypted automatically when it goes to a secure peer.
    pub fn send_control(&self, addr: SocketAddr, msg: &ControlMsg) {
        let to_peer = lk(&self.peer).as_ref().map(|p| p.addr == addr).unwrap_or(false);
        let key = if to_peer { self.peer_key() } else { None };
        self.send_raw(&encode_control(msg), addr, key.as_ref());
    }

    /// Change a channel's settings on whichever PC owns it. Returns the new
    /// settings, or None if the channel doesn't exist / the PC isn't connected.
    pub fn edit_channel(
        &self,
        node: u64,
        id: u32,
        f: impl FnOnce(&mut ChannelSettings),
    ) -> Option<ChannelSettings> {
        let my_id = lk(&self.cfg).node_id;
        if node == my_id {
            let mut out = None;
            self.update_cfg(|c| {
                if let Some(ch) = c.channels.iter_mut().find(|c| c.id == id) {
                    f(&mut ch.settings);
                    out = Some(ch.settings.clone());
                }
            });
            return out;
        }
        let (addr, new) = {
            let mut peer = lk(&self.peer);
            let p = peer.as_mut()?;
            if p.node_id != node {
                return None;
            }
            let ch = p.channels.iter_mut().find(|c| c.id == id)?;
            f(&mut ch.settings);
            (p.addr, ch.settings.clone())
        };
        self.send_control(
            addr,
            &ControlMsg::SetChannel {
                target: node,
                chan_id: id,
                settings: new.clone(),
            },
        );
        Some(new)
    }
}
