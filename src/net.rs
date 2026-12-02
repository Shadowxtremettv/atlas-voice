//! Pairing and packet handling.
//!
//! Same network: LAN broadcast with a room code, or a typed address.
//! Different networks: each PC makes a connection code (internet address from
//! STUN, a router port from UPnP, its LAN address and a secret). Pasting the
//! other PC's code makes both sides send to each other, which opens a path
//! through most home routers ("hole punching"). Those packets are encrypted
//! and authenticated with the code's secret.

use crate::audio::{ms_to_frames, Ring, SR};
use crate::crypto::{self, ConnCode};
use crate::nat;
use crate::protocol::{decode, ControlMsg, Packet, DISCOVERY_PORT};
use crate::shared::{lk, PeerState, Shared};
use anyhow::{bail, Result};
use socket2::{Domain, Protocol, Socket, Type};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, SocketAddrV4, ToSocketAddrs, UdpSocket};
use std::sync::Arc;
use std::time::{Duration, Instant};

const PEER_TIMEOUT: Duration = Duration::from_secs(4);
const STUN_EVERY: Duration = Duration::from_secs(25);
const UPNP_EVERY: Duration = Duration::from_secs(20 * 60);

/// Bind the audio/control socket, trying the next ports if one is taken
/// (so two copies can run on one PC for testing).
pub fn bind_data_socket(start: u16) -> Result<(UdpSocket, u16)> {
    for p in start..start.saturating_add(20) {
        if let Ok(s) = UdpSocket::bind(("0.0.0.0", p)) {
            s.set_broadcast(true)?;
            return Ok((s, p));
        }
    }
    bail!("No free UDP port near {start}")
}

/// Best guess at this PC's LAN IP (UDP connect sends no packets).
pub fn local_ip() -> Option<IpAddr> {
    let s = UdpSocket::bind("0.0.0.0:0").ok()?;
    s.connect("8.8.8.8:80").ok()?;
    s.local_addr().ok().map(|a| a.ip())
}

fn local_v4() -> Ipv4Addr {
    match local_ip() {
        Some(IpAddr::V4(v)) => v,
        _ => Ipv4Addr::UNSPECIFIED,
    }
}

/// This PC's connection code for internet pairing, once STUN has answered.
pub fn my_code(sh: &Shared) -> Option<String> {
    let public = (*lk(&sh.public_addr))?;
    let upnp_port = lk(&sh.upnp).0.unwrap_or(0);
    Some(
        ConnCode {
            public,
            upnp_port,
            lan: SocketAddrV4::new(local_v4(), sh.bound_port),
            secret: *lk(&sh.own_key),
        }
        .encode(),
    )
}

pub fn spawn(sh: Arc<Shared>) {
    let a = sh.clone();
    std::thread::Builder::new().name("net-recv".into()).spawn(move || recv_loop(a)).expect("spawn net");
    let b = sh.clone();
    std::thread::Builder::new().name("net-discovery".into()).spawn(move || discovery_loop(b)).expect("spawn net");
    let c = sh.clone();
    std::thread::Builder::new().name("net-upnp".into()).spawn(move || upnp_loop(c)).expect("spawn net");
    std::thread::Builder::new().name("net-tick".into()).spawn(move || tick_loop(sh)).expect("spawn net");
}

fn recv_loop(sh: Arc<Shared>) {
    let sock = sh.socket.clone();
    let mut buf = vec![0u8; 65536];
    loop {
        match sock.recv_from(&mut buf) {
            Ok((n, src)) => {
                sh.rx_bytes.fetch_add(n as u64 + 28, std::sync::atomic::Ordering::Relaxed);
                handle(&sh, &buf[..n], src, false)
            }
            // Windows reports ICMP "port unreachable" as ConnectionReset on UDP; ignore.
            Err(_) => std::thread::sleep(Duration::from_millis(1)),
        }
    }
}

fn discovery_loop(sh: Arc<Shared>) {
    let sock = match (|| -> std::io::Result<UdpSocket> {
        let s = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
        s.set_reuse_address(true)?;
        s.set_broadcast(true)?;
        s.bind(&SocketAddr::from(([0, 0, 0, 0], DISCOVERY_PORT)).into())?;
        Ok(s.into())
    })() {
        Ok(s) => s,
        Err(e) => {
            eprintln!("Auto-discovery unavailable ({e}); use manual connect.");
            return;
        }
    };
    let mut buf = vec![0u8; 4096];
    loop {
        if let Ok((n, src)) = sock.recv_from(&mut buf) {
            handle(&sh, &buf[..n], src, true);
        }
    }
}

pub fn handle(sh: &Arc<Shared>, data: &[u8], src: SocketAddr, from_discovery: bool) {
    // STUN answer: our address as the internet sees it.
    if nat::is_stun(data) {
        if let Some((txid, addr)) = nat::stun_parse(data) {
            if txid == *lk(&sh.stun_txid) {
                *lk(&sh.public_addr) = Some(addr);
            }
        }
        return;
    }
    // Encrypted packet: try our own secret, then the one from the pasted code.
    if data.starts_with(crypto::SECURE_MAGIC) {
        if from_discovery {
            return;
        }
        let own = *lk(&sh.own_key);
        let remote = lk(&sh.remote_code).as_ref().map(|c| c.secret);
        let inner = crypto::open(&own, data).or_else(|| remote.and_then(|k| crypto::open(&k, data)));
        if let Some(inner) = inner {
            handle_packet(sh, &inner, src, false, true);
        }
        return;
    }
    handle_packet(sh, data, src, from_discovery, false);
}

fn new_ring(addr: &SocketAddr) -> Arc<Ring> {
    // The internet has more jitter than a home network: buffer a bit more.
    if crypto::is_local(addr) {
        // Home network: small buffer in low-latency mode (wired LAN jitter is tiny).
        let (t, m) = if crate::audio::low_latency() { (8.0, 25.0) } else { (15.0, 60.0) };
        Arc::new(Ring::new(ms_to_frames(t, SR), ms_to_frames(m, SR)))
    } else {
        Arc::new(Ring::new(ms_to_frames(70.0, SR), ms_to_frames(220.0, SR)))
    }
}

fn handle_packet(sh: &Arc<Shared>, data: &[u8], src: SocketAddr, from_discovery: bool, secure: bool) {
    // Once linked securely, plain packets claiming to be that PC are ignored.
    let peer_secure = lk(&sh.peer).as_ref().map(|p| p.secure).unwrap_or(false);
    let trusted = |node: u64| {
        let p = lk(&sh.peer);
        match p.as_ref() {
            Some(p) => p.node_id == node && (secure || !p.secure),
            None => false,
        }
    };
    match decode(data) {
        Some(Packet::Audio { node_id, chan, samples }) => {
            if !trusted(node_id) {
                return;
            }
            let addr = lk(&sh.peer).as_ref().map(|p| p.addr).unwrap_or(src);
            let ring = lk(&sh.remote_rings).entry(chan).or_insert_with(|| new_ring(&addr)).clone();
            ring.push(&samples);
        }
        Some(Packet::Control(ControlMsg::Hello { node_id, name, role, room, data_port, opus })) => {
            let (my_id, my_room) = {
                let c = lk(&sh.cfg);
                (c.node_id, c.room_code.clone())
            };
            if node_id == my_id {
                return;
            }
            // The secret proves who it is; the room code is only for plain LAN pairing.
            if !secure && (peer_secure || !room.trim().eq_ignore_ascii_case(my_room.trim())) {
                return;
            }
            let addr = if from_discovery { SocketAddr::new(src.ip(), data_port) } else { src };
            let mut peer = lk(&sh.peer);
            match peer.as_mut() {
                Some(p) if p.node_id == node_id => {
                    // Prefer a local path when one works (both PCs on one network).
                    let better = crypto::is_local(&addr) || !crypto::is_local(&p.addr) || p.last_seen.elapsed() > Duration::from_secs(1);
                    if secure == p.secure && better {
                        p.addr = addr;
                    }
                    if secure && !p.secure {
                        p.addr = addr;
                        p.secure = true;
                    }
                    p.name = name;
                    p.role = role;
                    p.opus = opus;
                    p.last_seen = Instant::now();
                }
                // A different PC: only take over if nobody is linked, or it's a
                // secure link replacing a plain one.
                Some(p) if !(secure && !p.secure) => {}
                _ => {
                    eprintln!("[net] paired with {name} ({}) at {addr}{}", role.label(), if secure { " (encrypted)" } else { "" });
                    *peer = Some(PeerState {
                        addr,
                        node_id,
                        name,
                        role,
                        channels: Vec::new(),
                        last_seen: Instant::now(),
                        secure,
                        allow_into_mic: false,
                        opus,
                    });
                    lk(&sh.remote_rings).clear();
                    lk(&sh.remote_decoders).clear();
                }
            }
        }
        Some(Packet::AudioOpus { node_id, chan, seq, data }) => {
            if !trusted(node_id) {
                return;
            }
            let addr = lk(&sh.peer).as_ref().map(|p| p.addr).unwrap_or(src);
            let ring = lk(&sh.remote_rings).entry(chan).or_insert_with(|| new_ring(&addr)).clone();
            let mut pcm = Vec::with_capacity(crate::audio::BLOCK * 2);
            {
                let mut decs = lk(&sh.remote_decoders);
                if !decs.contains_key(&chan) {
                    match crate::codec::Decoder::new() {
                        Some(d) => {
                            decs.insert(chan, d);
                        }
                        None => return,
                    }
                }
                if let Some(d) = decs.get_mut(&chan) {
                    d.decode(seq, &data, &mut pcm);
                }
            }
            if !pcm.is_empty() {
                ring.push(&pcm);
            }
        }
        Some(Packet::Control(ControlMsg::State { node_id, name, role, channels, allow_into_mic })) => {
            if !trusted(node_id) {
                return;
            }
            let mut peer = lk(&sh.peer);
            if let Some(p) = peer.as_mut() {
                p.name = name;
                p.role = role;
                p.channels = channels;
                p.allow_into_mic = allow_into_mic;
                p.last_seen = Instant::now();
            }
        }
        Some(Packet::Control(ControlMsg::SetChannel { target, chan_id, settings })) => {
            if target != lk(&sh.cfg).node_id || (peer_secure && !secure) {
                return;
            }
            // Only a linked PC may change our channels.
            if lk(&sh.peer).is_none() {
                return;
            }
            sh.update_cfg(|c| {
                if let Some(ch) = c.channels.iter_mut().find(|c| c.id == chan_id) {
                    ch.settings = settings;
                }
            });
        }
        Some(Packet::Control(ControlMsg::RemoveChannel { target, chan_id })) => {
            if target != lk(&sh.cfg).node_id || (peer_secure && !secure) || lk(&sh.peer).is_none() {
                return;
            }
            sh.update_cfg(|c| c.channels.retain(|ch| ch.id != chan_id || ch.device == crate::config::SOUNDBOARD_DEV));
        }
        None => {}
    }
}

/// Ask STUN servers what our internet address is. The answer arrives on the
/// data socket and is picked up in handle().
fn stun_query(sh: &Shared) {
    let txid = crypto::random_bytes::<12>();
    *lk(&sh.stun_txid) = txid;
    let req = nat::stun_request(&txid);
    for host in nat::STUN_SERVERS {
        if let Some(a) = nat::resolve_v4(host) {
            let _ = sh.socket.send_to(&req, a);
        }
    }
}

fn upnp_loop(sh: Arc<Shared>) {
    let mut last: Option<Instant> = None;
    loop {
        let on = lk(&sh.cfg).internet;
        if on && last.map(|t| t.elapsed() > UPNP_EVERY).unwrap_or(true) {
            let prev = lk(&sh.upnp).0;
            *lk(&sh.upnp) = (prev, "Asking your router to open a port…".into());
            let r = nat::upnp_map(local_v4(), sh.bound_port);
            *lk(&sh.upnp) = match r {
                Ok(msg) => (Some(sh.bound_port), msg),
                Err(e) => (None, format!("Router port not opened: {e}")),
            };
            last = Some(Instant::now());
        }
        if !on {
            last = None;
            *lk(&sh.upnp) = (None, String::new());
        }
        std::thread::sleep(Duration::from_secs(2));
    }
}

fn tick_loop(sh: Arc<Shared>) {
    let broadcast = SocketAddr::new(IpAddr::V4(Ipv4Addr::BROADCAST), DISCOVERY_PORT);
    let mut last_stun: Option<Instant> = None;
    loop {
        let cfg = lk(&sh.cfg).clone();

        // Keys and the pasted code, kept current from settings.
        if let Some(k) = crypto::secret_from_b64(&cfg.net_secret) {
            *lk(&sh.own_key) = k;
        }
        let remote = if cfg.internet { ConnCode::decode(&cfg.remote_code).ok() } else { None };
        *lk(&sh.remote_code) = remote.clone();

        if cfg.internet {
            let since = last_stun.map(|t| t.elapsed());
            let unknown = lk(&sh.public_addr).is_none();
            if since.map(|d| d > STUN_EVERY || (unknown && d > Duration::from_secs(3))).unwrap_or(true) {
                stun_query(&sh);
                last_stun = Some(Instant::now());
            }
        } else {
            last_stun = None;
            *lk(&sh.public_addr) = None;
        }

        let hello = ControlMsg::Hello {
            node_id: cfg.node_id,
            name: cfg.node_name.clone(),
            role: cfg.role,
            room: cfg.room_code.clone(),
            data_port: sh.bound_port,
            opus: true,
        };
        let hello_bytes = crate::protocol::encode_control(&hello);
        sh.send_raw(&hello_bytes, broadcast, None);

        let manual = cfg.manual_peer.trim();
        if !manual.is_empty() {
            let with_port = if manual.contains(':') { manual.to_string() } else { format!("{manual}:47801") };
            if let Ok(addrs) = with_port.to_socket_addrs() {
                for a in addrs.filter(|a| a.is_ipv4()) {
                    sh.send_raw(&hello_bytes, a, None);
                }
            }
        }

        // Internet: keep knocking on every address in their code. Both sides
        // doing this opens the path through the routers.
        if let Some(code) = &remote {
            for a in code.candidates() {
                sh.send_raw(&hello_bytes, a, Some(&code.secret));
            }
        }

        let peer_addr = {
            let mut peer = lk(&sh.peer);
            if peer.as_ref().map(|p| p.last_seen.elapsed() > PEER_TIMEOUT).unwrap_or(false) {
                eprintln!("[net] lost connection to the other PC");
                *peer = None;
                lk(&sh.remote_rings).clear();
                lk(&sh.remote_decoders).clear();
            }
            peer.as_ref().map(|p| p.addr)
        };
        if let Some(addr) = peer_addr {
            sh.send_control(addr, &hello);
            sh.send_control(
                addr,
                &ControlMsg::State {
                    node_id: cfg.node_id,
                    name: cfg.node_name.clone(),
                    role: cfg.role,
                    channels: cfg.channels.clone(),
                    allow_into_mic: cfg.into_mic_allowed(),
                },
            );
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}
