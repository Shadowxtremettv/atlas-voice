//! Local control API for the Stream Deck plugin (and anything else on this PC).
//!
//! HTTP on 127.0.0.1 only. Every request must carry an `X-Atlas-Voice` header: a
//! web page can't add custom headers to a cross-origin request without a CORS
//! preflight (which we never approve), so websites can't poke the mixer.
//!
//!   GET /api/state
//!   GET /api/channel?key=<node:id>&field=muted|monitor|stream|voice&op=toggle|on|off
//!   GET /api/effect?name=<Effect>&key=all|<node:id>
//!   GET /api/effect?step=1|-1&key=all|<node:id>      (next / previous effect)
//!   GET /api/gain?key=<node:id>&delta=<dB>  or  &set=<dB>
//!   GET /api/amount?key=all|<node:id>&delta=<0..1>  or  &set=<0..1>

use crate::config::{ChannelSettings, EffectKind, Role};
use crate::shared::{lk, Shared};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

pub const CONTROL_PORT: u16 = 47830;

pub fn spawn(sh: Arc<Shared>) {
    std::thread::Builder::new()
        .name("control-api".into())
        .spawn(move || {
            // Debug builds can move the port so two copies can be tested on one PC.
            let port = if cfg!(debug_assertions) { std::env::var("ATLAS_CONTROL_PORT").ok().and_then(|p| p.parse().ok()).unwrap_or(CONTROL_PORT) } else { CONTROL_PORT };
            let listener = match TcpListener::bind(("127.0.0.1", port)) {
                Ok(l) => l,
                Err(e) => {
                    eprintln!("[control] port {port} unavailable ({e}); Stream Deck control is off in this copy");
                    return;
                }
            };
            sh.control_ok.store(true, Ordering::SeqCst);
            for stream in listener.incoming().flatten() {
                let sh = sh.clone();
                std::thread::spawn(move || {
                    let _ = handle(&sh, stream);
                });
            }
        })
        .expect("spawn control");
}

fn handle(sh: &Shared, mut s: TcpStream) -> std::io::Result<()> {
    s.set_read_timeout(Some(Duration::from_secs(2)))?;
    let mut reader = BufReader::new(s.try_clone()?);
    let mut line = String::new();
    reader.read_line(&mut line)?;
    let mut parts = line.split_whitespace();
    let method = parts.next().unwrap_or("").to_string();
    let target = parts.next().unwrap_or("/").to_string();

    let mut authed = false;
    loop {
        let mut h = String::new();
        if reader.read_line(&mut h)? == 0 {
            break;
        }
        let h = h.trim_end();
        if h.is_empty() {
            break;
        }
        if let Some((k, _)) = h.split_once(':') {
            if k.trim().eq_ignore_ascii_case("x-atlas-voice") {
                authed = true;
            }
        }
    }

    let (status, body) = if method != "GET" {
        (405, json!({"ok": false, "error": "GET only"}))
    } else if !authed {
        (403, json!({"ok": false, "error": "missing X-Atlas-Voice header"}))
    } else {
        route(sh, &target)
    };
    let body = body.to_string();
    let reason = match status {
        200 => "OK",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        _ => "Method Not Allowed",
    };
    write!(
        s,
        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )?;
    s.flush()
}

fn route(sh: &Shared, target: &str) -> (u16, Value) {
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let q = parse_query(query);
    let get = |k: &str| q.iter().find(|(a, _)| a == k).map(|(_, b)| b.as_str());

    match path {
        "/api/state" => (200, state_json(sh)),
        "/api/update" => {
            // Only signed updates can ever be installed, so this is safe to expose locally.
            match get("action") {
                Some("check") => crate::updater::request(sh, crate::updater::Cmd::Check),
                Some("install") => crate::updater::request(sh, crate::updater::Cmd::Install),
                _ => {}
            }
            let st = lk(&sh.update).clone();
            let (status, version, error) = match &st.status {
                crate::updater::Status::Idle => ("idle", None, None),
                crate::updater::Status::Checking => ("checking", None, None),
                crate::updater::Status::UpToDate => ("up_to_date", None, None),
                crate::updater::Status::NoInfo => ("no_info", None, None),
                crate::updater::Status::Available(r) => ("available", Some(r.version.clone()), None),
                crate::updater::Status::Downloading => ("downloading", None, None),
                crate::updater::Status::Installing => ("installing", None, None),
                crate::updater::Status::Failed(e) => ("failed", None, Some(e.clone())),
            };
            (200, json!({"ok": true, "current": crate::updater::CURRENT, "status": status, "version": version, "error": error}))
        }
        "/api/sound" => {
            // Play / stop a sound pad on this PC: ?id=N toggles it, ?action=stop stops all.
            if get("action") == Some("stop") {
                sh.sounds.send(crate::sounds::SoundCmd::StopAll);
                return (200, json!({"ok": true}));
            }
            let Some(id) = get("id").and_then(|s| s.parse::<u32>().ok()) else {
                return (400, json!({"ok": false, "error": "bad id"}));
            };
            if !lk(&sh.cfg).sounds.iter().any(|s| s.id == id) {
                return (404, json!({"ok": false, "error": "no such sound"}));
            }
            sh.sounds.send(crate::sounds::SoundCmd::Toggle(id));
            (200, json!({"ok": true}))
        }
        "/api/channel" => {
            let Some((node, id)) = get("key").and_then(parse_key) else {
                return (400, json!({"ok": false, "error": "bad key"}));
            };
            let field = get("field").unwrap_or("muted");
            let op = get("op").unwrap_or("toggle");
            let field_ref: fn(&mut ChannelSettings) -> &mut bool = match field {
                "muted" => |s| &mut s.muted,
                "monitor" => |s| &mut s.to_monitor,
                "stream" => |s| &mut s.to_stream,
                "voice" => |s| &mut s.to_voice,
                _ => return (400, json!({"ok": false, "error": "bad field"})),
            };
            let result = sh.edit_channel(node, id, |s| {
                let v = field_ref(s);
                *v = match op {
                    "on" => true,
                    "off" => false,
                    _ => !*v,
                };
            });
            match result {
                Some(mut s) => (200, json!({"ok": true, "value": *field_ref(&mut s)})),
                None => (404, json!({"ok": false, "error": "channel not found (is the other PC connected?)"})),
            }
        }
        "/api/effect" => {
            let targets = mic_targets(sh, get("key"));
            let effect = if let Some(step) = get("step").and_then(|v| v.parse::<i32>().ok()) {
                // Step from the first target's current effect, so every target lands on the same one.
                let current = targets.first().and_then(|&(n, i)| channel_settings(sh, n, i)).map(|s| s.effect);
                let all = EffectKind::ALL;
                let idx = current.and_then(|c| all.iter().position(|&e| e == c)).unwrap_or(0) as i32;
                all[(idx + step).rem_euclid(all.len() as i32) as usize]
            } else {
                let name = get("name").unwrap_or("");
                match EffectKind::ALL.iter().copied().find(|e| e.label().eq_ignore_ascii_case(name)) {
                    Some(e) => e,
                    None => return (400, json!({"ok": false, "error": "unknown effect"})),
                }
            };
            let changed = targets
                .into_iter()
                .filter(|&(n, i)| sh.edit_channel(n, i, |s| s.effect = effect).is_some())
                .count();
            (200, json!({"ok": changed > 0, "changed": changed, "effect": effect.label()}))
        }
        "/api/gain" => {
            let Some((node, id)) = get("key").and_then(parse_key) else {
                return (400, json!({"ok": false, "error": "bad key"}));
            };
            let Some(op) = num_op(get("delta"), get("set")) else {
                return (400, json!({"ok": false, "error": "need delta or set"}));
            };
            match sh.edit_channel(node, id, |s| s.gain_db = op.apply(s.gain_db).clamp(GAIN_MIN, GAIN_MAX)) {
                Some(s) => (200, json!({"ok": true, "value": s.gain_db})),
                None => (404, json!({"ok": false, "error": "channel not found (is the other PC connected?)"})),
            }
        }
        "/api/amount" => {
            let Some(op) = num_op(get("delta"), get("set")) else {
                return (400, json!({"ok": false, "error": "need delta or set"}));
            };
            let mut last = None;
            for (n, i) in mic_targets(sh, get("key")) {
                if let Some(s) = sh.edit_channel(n, i, |s| s.effect_mix = op.apply(s.effect_mix).clamp(0.0, 1.0)) {
                    last = Some(s.effect_mix);
                }
            }
            match last {
                Some(v) => (200, json!({"ok": true, "value": v})),
                None => (404, json!({"ok": false, "error": "no matching mic"})),
            }
        }
        _ => (404, json!({"ok": false, "error": "not found"})),
    }
}

/// Same range as the gain slider in the mixer window.
const GAIN_MIN: f32 = -60.0;
const GAIN_MAX: f32 = crate::config::VOL_MAX_DB;

#[derive(Clone, Copy)]
enum NumOp {
    Delta(f32),
    Set(f32),
}

impl NumOp {
    fn apply(self, v: f32) -> f32 {
        match self {
            NumOp::Delta(d) => v + d,
            NumOp::Set(x) => x,
        }
    }
}

fn num_op(delta: Option<&str>, set: Option<&str>) -> Option<NumOp> {
    let ok = |v: f32| v.is_finite().then_some(v);
    if let Some(x) = set.and_then(|v| v.parse().ok()).and_then(ok) {
        return Some(NumOp::Set(x));
    }
    delta.and_then(|v| v.parse().ok()).and_then(ok).map(NumOp::Delta)
}

fn mic_targets(sh: &Shared, key: Option<&str>) -> Vec<(u64, u32)> {
    match key {
        None | Some("all") | Some("") => all_mics(sh),
        Some(k) => parse_key(k).into_iter().collect(),
    }
}

pub fn channel_settings(sh: &Shared, node: u64, id: u32) -> Option<ChannelSettings> {
    {
        let cfg = lk(&sh.cfg);
        if cfg.node_id == node {
            return cfg.channels.iter().find(|c| c.id == id).map(|c| c.settings.clone());
        }
    }
    let peer = lk(&sh.peer);
    let p = peer.as_ref().filter(|p| p.node_id == node)?;
    p.channels.iter().find(|c| c.id == id).map(|c| c.settings.clone())
}

pub fn all_mics(sh: &Shared) -> Vec<(u64, u32)> {
    let mut v = Vec::new();
    {
        let cfg = lk(&sh.cfg);
        v.extend(cfg.channels.iter().filter(|c| c.settings.is_mic).map(|c| (cfg.node_id, c.id)));
    }
    if let Some(p) = lk(&sh.peer).as_ref() {
        v.extend(p.channels.iter().filter(|c| c.settings.is_mic).map(|c| (p.node_id, c.id)));
    }
    v
}

fn state_json(sh: &Shared) -> Value {
    let cfg = lk(&sh.cfg).clone();
    let peer = lk(&sh.peer).clone();
    let meters = lk(&sh.meters).clone();
    let errors = lk(&sh.chan_errors).clone();
    let chan = |node: u64, c: &crate::config::ChannelConfig, pc: &str, role: Role, local: bool| {
        json!({
            "level": meters.get(&(node, c.id)).copied().unwrap_or(0.0),
            "key": format!("{node}:{}", c.id),
            "name": c.name,
            "pc": pc,
            "role": role.label(),
            "local": local,
            "muted": c.settings.muted,
            "monitor": c.settings.to_monitor,
            "stream": c.settings.to_stream,
            "voice": c.settings.to_voice,
            "is_mic": c.settings.is_mic,
            "effect": c.settings.effect.label(),
            "gain_db": c.settings.gain_db,
            "effect_mix": c.settings.effect_mix,
            "status": if local { errors.get(&c.id).cloned() } else { None },
        })
    };
    let mut channels: Vec<Value> = cfg
        .channels
        .iter()
        .map(|c| chan(cfg.node_id, c, &cfg.node_name, cfg.role, true))
        .collect();
    if let Some(p) = &peer {
        channels.extend(p.channels.iter().map(|c| chan(p.node_id, c, &p.name, p.role, false)));
    }
    json!({
        "app": "Atlas Voice",
        "this_pc": {"name": cfg.node_name, "role": cfg.role.label()},
        "connected": peer.is_some(),
        "secure": peer.as_ref().map(|p| p.secure).unwrap_or(false),
        "net": {"tx_bytes": sh.tx_bytes.load(std::sync::atomic::Ordering::Relaxed), "rx_bytes": sh.rx_bytes.load(std::sync::atomic::Ordering::Relaxed), "peer_opus": peer.as_ref().map(|p| p.opus).unwrap_or(false), "kbps": cfg.net_kbps},
        "internet": {"on": cfg.internet, "public": lk(&sh.public_addr).map(|a| a.to_string()), "upnp": lk(&sh.upnp).1.clone()},
        "peer": peer.as_ref().map(|p| p.name.clone()),
        "channels": channels,
        "effects": EffectKind::ALL.iter().map(|e| e.label()).collect::<Vec<_>>(),
        "sounds": cfg.sounds.iter().map(|s| json!({"id": s.id, "name": s.name})).collect::<Vec<_>>(),
        "allow_into_mic": cfg.into_mic_allowed(),
    })
}

fn parse_key(k: &str) -> Option<(u64, u32)> {
    let (a, b) = k.split_once(':')?;
    Some((a.parse().ok()?, b.parse().ok()?))
}

fn parse_query(q: &str) -> Vec<(String, String)> {
    q.split('&')
        .filter(|p| !p.is_empty())
        .map(|p| {
            let (k, v) = p.split_once('=').unwrap_or((p, ""));
            (percent_decode(k), percent_decode(v))
        })
        .collect()
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < b.len() => {
                match u8::from_str_radix(std::str::from_utf8(&b[i + 1..i + 3]).unwrap_or(""), 16) {
                    Ok(v) => {
                        out.push(v);
                        i += 2;
                    }
                    Err(_) => out.push(b'%'),
                }
            }
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}
