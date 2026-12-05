//! Updater tests, and a CPU renderer that screenshots the real window
//! (this build server has no GPU).

use base64::Engine;
use eframe::egui::{self, Color32, TextureId};
use std::collections::HashMap;

// ------------------------------------------------------------- updater

fn test_release(key: &ed25519_dalek::SigningKey, version: &str, sha: &str) -> crate::updater::Release {
    use ed25519_dalek::Signer;
    let sig = key.sign(crate::updater::signed_message(version, sha).as_bytes());
    crate::updater::Release {
        version: version.into(),
        url: format!("https://app.innovativeatlas.pro/downloads/atlas-voice/AtlasVoice-Setup-{version}.exe"),
        sha256: sha.into(),
        sig: base64::engine::general_purpose::STANDARD.encode(sig.to_bytes()),
        notes: String::new(),
    }
}

#[test]
fn update_versions_compare() {
    use crate::updater::is_newer;
    assert!(is_newer("0.2.1", "0.2.0"));
    assert!(is_newer("0.10.0", "0.9.9"));
    assert!(is_newer("1.0", "0.99.99"));
    assert!(!is_newer("0.2.0", "0.2.0"));
    assert!(!is_newer("0.1.9", "0.2.0"));
    assert!(!is_newer("garbage", "0.2.0"));
    assert!(!is_newer("0.2.0-beta", "0.2.0"));
}

#[test]
fn update_signature_rules() {
    use crate::updater::validate;
    let key = ed25519_dalek::SigningKey::from_bytes(&[7u8; 32]);
    let vk = key.verifying_key();
    let sha = "2193aa93".repeat(8);
    let good = test_release(&key, "9.0.0", &sha);
    assert_eq!(validate(&good, "0.2.0", &vk).unwrap().unwrap().version, "9.0.0");
    // Same version: nothing to install.
    assert_eq!(validate(&test_release(&key, "0.2.0", &sha), "0.2.0", &vk).unwrap(), None);
    // Tampered checksum: the signature no longer matches.
    let mut bad = good.clone();
    bad.sha256 = "0".repeat(64);
    assert!(validate(&bad, "0.2.0", &vk).is_err());
    // Tampered version.
    let mut bad = good.clone();
    bad.version = "9.0.1".into();
    assert!(validate(&bad, "0.2.0", &vk).is_err());
    // Signed with a different key.
    let other = ed25519_dalek::SigningKey::from_bytes(&[9u8; 32]);
    assert!(validate(&test_release(&other, "9.0.0", &sha), "0.2.0", &vk).is_err());
    // Plain http download.
    let mut bad = good.clone();
    bad.url = "http://app.innovativeatlas.pro/x.exe".into();
    assert!(validate(&bad, "0.2.0", &vk).is_err());
    // Uppercase or short checksum.
    assert!(validate(&test_release(&key, "9.0.0", &sha.to_uppercase()), "0.2.0", &vk).is_err());
    assert!(validate(&test_release(&key, "9.0.0", "abc"), "0.2.0", &vk).is_err());
    // Garbage signature.
    let mut bad = good.clone();
    bad.sig = "not base64!".into();
    assert!(validate(&bad, "0.2.0", &vk).is_err());
}

#[test]
fn update_builtin_key_and_sha256() {
    let raw = base64::engine::general_purpose::STANDARD.decode("WClU9AFhMMBCGEmxvgFWoeHTIzT3mmE6HyTEhPU/X/M=").unwrap();
    let arr: [u8; 32] = raw.try_into().unwrap();
    assert!(ed25519_dalek::VerifyingKey::from_bytes(&arr).is_ok());
    let p = std::env::temp_dir().join("atlas-sha-test.txt");
    std::fs::write(&p, b"abc").unwrap();
    assert_eq!(crate::updater::sha256_file(&p).unwrap(), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    let _ = std::fs::remove_file(p);
}

// ---------------------------------------------------------- screenshots
// Run with:  ATLAS_SHOT_DIR=<folder> cargo test render_screenshots -- --ignored

type Tex = (usize, usize, Vec<Color32>);

struct Canvas {
    w: usize,
    h: usize,
    px: Vec<[f32; 3]>,
}

fn sample(tex: &Tex, u: f32, v: f32) -> [f32; 4] {
    let (tw, th, data) = tex;
    let x = (u * *tw as f32 - 0.5).max(0.0);
    let y = (v * *th as f32 - 0.5).max(0.0);
    let (x0, y0) = ((x as usize).min(tw - 1), (y as usize).min(th - 1));
    let (x1, y1) = ((x0 + 1).min(tw - 1), (y0 + 1).min(th - 1));
    let (fx, fy) = (x - x0 as f32, y - y0 as f32);
    let g = |xx: usize, yy: usize| {
        let c = data[yy * tw + xx];
        [c.r() as f32, c.g() as f32, c.b() as f32, c.a() as f32]
    };
    let (a, b, c, d) = (g(x0, y0), g(x1, y0), g(x0, y1), g(x1, y1));
    let mut o = [0.0; 4];
    for i in 0..4 {
        o[i] = (a[i] * (1.0 - fx) + b[i] * fx) * (1.0 - fy) + (c[i] * (1.0 - fx) + d[i] * fx) * fy;
    }
    o
}

fn raster(canvas: &mut Canvas, prims: &[eframe::epaint::ClippedPrimitive], textures: &HashMap<TextureId, Tex>) {
    use eframe::epaint::Primitive;
    for cp in prims {
        let Primitive::Mesh(mesh) = &cp.primitive else { continue };
        let Some(tex) = textures.get(&mesh.texture_id) else { continue };
        let clip = cp.clip_rect;
        for tri in mesh.indices.chunks_exact(3) {
            let v = [&mesh.vertices[tri[0] as usize], &mesh.vertices[tri[1] as usize], &mesh.vertices[tri[2] as usize]];
            let (p0, p1, p2) = (v[0].pos, v[1].pos, v[2].pos);
            let area = (p1.x - p0.x) * (p2.y - p0.y) - (p2.x - p0.x) * (p1.y - p0.y);
            if area.abs() < 1e-6 {
                continue;
            }
            let minx = p0.x.min(p1.x).min(p2.x).max(clip.min.x).max(0.0).floor() as usize;
            let maxx = (p0.x.max(p1.x).max(p2.x).min(clip.max.x).min(canvas.w as f32)).ceil().max(0.0) as usize;
            let miny = p0.y.min(p1.y).min(p2.y).max(clip.min.y).max(0.0).floor() as usize;
            let maxy = (p0.y.max(p1.y).max(p2.y).min(clip.max.y).min(canvas.h as f32)).ceil().max(0.0) as usize;
            for y in miny..maxy {
                for x in minx..maxx {
                    let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
                    let w0 = ((p1.x - px) * (p2.y - py) - (p2.x - px) * (p1.y - py)) / area;
                    let w1 = ((p2.x - px) * (p0.y - py) - (p0.x - px) * (p2.y - py)) / area;
                    let w2 = 1.0 - w0 - w1;
                    if w0 < -1e-4 || w1 < -1e-4 || w2 < -1e-4 {
                        continue;
                    }
                    let u = w0 * v[0].uv.x + w1 * v[1].uv.x + w2 * v[2].uv.x;
                    let vv = w0 * v[0].uv.y + w1 * v[1].uv.y + w2 * v[2].uv.y;
                    let t = sample(tex, u, vv);
                    let mut src = [0.0f32; 4];
                    for (i, s) in src.iter_mut().enumerate() {
                        let c = |k: usize| v[k].color.to_array()[i] as f32;
                        *s = (w0 * c(0) + w1 * c(1) + w2 * c(2)) * t[i] / 255.0 / 255.0;
                    }
                    let dst = &mut canvas.px[y * canvas.w + x];
                    for i in 0..3 {
                        dst[i] = src[i] + dst[i] * (1.0 - src[3]);
                    }
                }
            }
        }
    }
}

fn write_bmp(path: &std::path::Path, c: &Canvas) {
    let row = (c.w * 3 + 3) & !3;
    let size = 54 + row * c.h;
    let mut b = Vec::with_capacity(size);
    b.extend_from_slice(b"BM");
    b.extend_from_slice(&(size as u32).to_le_bytes());
    b.extend_from_slice(&[0; 4]);
    b.extend_from_slice(&54u32.to_le_bytes());
    b.extend_from_slice(&40u32.to_le_bytes());
    b.extend_from_slice(&(c.w as i32).to_le_bytes());
    b.extend_from_slice(&(c.h as i32).to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&24u16.to_le_bytes());
    b.extend_from_slice(&[0; 24]);
    for y in (0..c.h).rev() {
        let start = b.len();
        for x in 0..c.w {
            let p = c.px[y * c.w + x];
            let q = |f: f32| (f * 255.0).clamp(0.0, 255.0) as u8;
            b.extend_from_slice(&[q(p[2]), q(p[1]), q(p[0])]);
        }
        b.resize(start + row, 0);
    }
    std::fs::write(path, b).unwrap();
}

#[test]
#[ignore]
fn render_screenshots() {
    use crate::app::{DuoApp, Page};
    use crate::config::*;
    use crate::shared::{lk, PeerState, Shared};
    use std::sync::Arc;

    let dir = std::path::PathBuf::from(std::env::var("ATLAS_SHOT_DIR").expect("set ATLAS_SHOT_DIR"));
    let empty = std::env::var("ATLAS_SHOT_EMPTY").is_ok();
    let mic = |id, name: &str, effect| ChannelConfig {
        id,
        name: name.into(),
        device: "Mic".into(),
        kind: SourceKind::Input,
        settings: ChannelSettings { is_mic: true, to_voice: true, to_stream: true, gate_on: true, effect, ..Default::default() },
    };
    let src = |id, name: &str, s: bool, m: bool| ChannelConfig {
        id,
        name: name.into(),
        device: "Cable".into(),
        kind: SourceKind::Loopback,
        settings: ChannelSettings { to_stream: s, to_monitor: m, gain_db: -6.0, ..Default::default() },
    };
    let mut cfg = NodeConfig { node_id: 1, node_name: "GamePC".into(), ..Default::default() };
    if !empty {
        cfg.channels = vec![mic(1, "Mic", EffectKind::Robot), src(2, "Game", true, true)];
        cfg.channels[0].settings.to_monitor = false;
        cfg.channels.push(ChannelConfig { id: 3, name: "Spotify".into(), device: "@app:Spotify.exe".into(), kind: SourceKind::Input, settings: ChannelSettings { to_monitor: false, stream_db: -14.0, ..Default::default() } });
        cfg.channels.push(ChannelConfig { id: 4, name: "Chrome".into(), device: "@app:chrome.exe".into(), kind: SourceKind::Input, settings: ChannelSettings { to_monitor: false, ..Default::default() } });
        cfg.channels.push(ChannelConfig { id: 5, name: "Game (capture card)".into(), device: "Digital Audio Interface (Game Capture HD60 X)".into(), kind: SourceKind::Input, settings: ChannelSettings { to_monitor: false, ..Default::default() } });
        cfg.outputs.monitor = Some("Headphones (USB Audio)".into());
        cfg.outputs.voice = Some("CABLE-A Input (VB-Audio)".into());
        cfg.allow_into_mic = Some(true);
        cfg.internet = true;
        cfg.pc_audio_sink = Some("Atlas Voice PC Audio (VB-Audio Hi-Fi Cable)".into());
        cfg.pc_audio_prev = Some("Headphones (USB Audio)".into());
        cfg.sounds = vec![
            Sound { id: 1, name: "Air horn".into(), path: "C:/sfx/airhorn.mp3".into(), volume_db: 0.0 },
            Sound { id: 2, name: "Bruh".into(), path: "C:/sfx/bruh.wav".into(), volume_db: 0.0 },
            Sound { id: 3, name: "Drum roll".into(), path: "C:/sfx/drum.ogg".into(), volume_db: 0.0 },
        ];
        cfg.migrate();
        if let Some(c) = cfg.channels.iter_mut().find(|c| c.device == SOUNDBOARD_DEV) {
            c.settings.to_voice = true;
            c.settings.mon_db = -8.0;
        }
        cfg.channels[1].settings.stream_db = -12.0;
        let mut rec = CustomMix { id: 1, name: "Recording".into(), device: Some("Speakers (Realtek Audio)".into()), ..Default::default() };
        rec.sends.insert(send_key(1, 1), MixSend { on: true, db: 0.0 });
        rec.sends.insert(send_key(1, 2), MixSend { on: true, db: -10.0 });
        cfg.mixes.push(rec);
        cfg.next_mix_id = 2;
        cfg.mix_order = vec![MixSlot::Monitor, MixSlot::Custom(1), MixSlot::Stream, MixSlot::Mic]; // moved "Recording" left
    }
    let sock = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let sh = Arc::new(Shared::new("__screenshot__".into(), cfg, sock, 47801));
    if !empty {
        *lk(&sh.peer) = Some(PeerState {
            addr: "192.168.1.20:47801".parse().unwrap(),
            node_id: 2,
            name: "StreamPC".into(),
            role: Role::Streaming,
            channels: vec![src(1, "Discord", true, true), src(2, "Music", true, false)],
            last_seen: std::time::Instant::now(),
            secure: true,
            allow_into_mic: false,
            opus: true,
        });
        *lk(&sh.public_addr) = Some("203.0.113.7:51820".parse().unwrap());
        *lk(&sh.upnp) = (Some(47801), "Router opened UDP port 47801".into());
        lk(&sh.sounds.playing).insert(2);
        lk(&sh.meters).insert((1, 3), 0.3);
        lk(&sh.meters).insert((0, 1), 0.5);
        lk(&sh.meters).insert((0, 2), 0.3);
        lk(&sh.meters).insert((0, 3), 0.25);
        {
            let mut m = lk(&sh.meters);
            m.insert((1, 1), 0.35);
            m.insert((1, 2), 0.6);
            m.insert((2, 1), 0.2);
            m.insert((2, 2), 0.05);
        }
        lk(&sh.update).status = crate::updater::Status::Available(crate::updater::Release {
            version: "0.6.0".into(),
            url: String::new(),
            sha256: String::new(),
            sig: String::new(),
            notes: "New Cave and Echo presets, and faster pairing.".into(),
        });
        lk(&sh.hotkey_errors).insert(2, "taken by another app (retrying)".into());
        sh.control_ok.store(true, std::sync::atomic::Ordering::SeqCst);
    }

    let mut app = DuoApp::new(sh.clone());
    let ctx = egui::Context::default();
    let w: usize = std::env::var("ATLAS_SHOT_W").ok().and_then(|v| v.parse().ok()).unwrap_or(1360);
    let h = 1450usize;
    let mut textures: HashMap<TextureId, Tex> = HashMap::new();
    let pages: Vec<Page> = if empty {
        vec![Page::Mixer]
    } else {
        vec![Page::Mixer, Page::Mic, Page::SoundPads, Page::VirtualCable, Page::Setup, Page::Pairing, Page::Hotkeys, Page::StreamDeck, Page::Updates]
    };
    let mut shots: Vec<(Page, bool)> = pages.into_iter().map(|p| (p, false)).collect();
    if !empty {
        shots.push((Page::Mixer, true)); // the "New mix" window
    }
    for (page, dialog) in shots {
        let mut last = None;
        for _ in 0..4 {
            app.page = page;
            if (page == Page::Mic || page == Page::VirtualCable) && !dialog {
                app.inputs = vec!["Microphone (USB Audio)".into(), "CABLE Output (VB-Audio Virtual Cable)".into(), "Hi-Fi Cable Output (VB-Audio Hi-Fi Cable)".into()];
                app.outputs = vec!["Headphones (USB Audio)".into(), "CABLE Input (VB-Audio Virtual Cable)".into(), "Atlas Voice PC Audio (VB-Audio Hi-Fi Cable)".into()];
            }
            if dialog {
                app.new_mix = Some(("Mix 2".into(), Some("Speakers (USB Audio)".into())));
            }
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(w as f32, h as f32))),
                ..Default::default()
            };
            let out = ctx.run(input, |ctx| app.frame(ctx));
            for (id, delta) in &out.textures_delta.set {
                let (iw, ih, pixels): Tex = match &delta.image {
                    egui::ImageData::Color(c) => (c.size[0], c.size[1], c.pixels.clone()),
                    egui::ImageData::Font(f) => (f.size[0], f.size[1], f.srgba_pixels(None).collect()),
                };
                match delta.pos {
                    None => {
                        textures.insert(*id, (iw, ih, pixels));
                    }
                    Some([px, py]) => {
                        let t = textures.get_mut(id).unwrap();
                        for yy in 0..ih {
                            for xx in 0..iw {
                                t.2[(py + yy) * t.0 + px + xx] = pixels[yy * iw + xx];
                            }
                        }
                    }
                }
            }
            last = Some(out);
        }
        let out = last.unwrap();
        let prims = ctx.tessellate(out.shapes, out.pixels_per_point);
        let mut canvas = Canvas { w, h, px: vec![[0.0; 3]; w * h] };
        raster(&mut canvas, &prims, &textures);
        let name = if empty { "empty".to_string() } else if dialog { "newmix".to_string() } else { format!("{page:?}").to_lowercase() };
        write_bmp(&dir.join(format!("{name}.bmp")), &canvas);
    }
    let _ = std::fs::remove_file(crate::config::config_path("__screenshot__"));
}

/// Drag an input up or down in the mixer with the mouse: it lands where it's
/// dropped, and the Sound pads input isn't a row in the mixer at all.
#[test]
fn mixer_drag_reorders_inputs() {
    use crate::app::{DuoApp, Page};
    use crate::config::*;
    use crate::shared::{lk, Shared};
    use std::sync::Arc;

    let ch = |id, name: &str| ChannelConfig { id, name: name.into(), device: format!("Dev {id}"), kind: SourceKind::Input, settings: ChannelSettings::default() };
    let mut cfg = NodeConfig { node_id: 1, node_name: "DragPC".into(), ..Default::default() };
    cfg.channels = vec![ch(1, "Mic"), ch(2, "Game"), ch(3, "All PC sound")];
    cfg.sounds = vec![Sound { id: 1, name: "Air horn".into(), path: "x.mp3".into(), volume_db: 0.0 }];
    cfg.migrate(); // adds the Sound pads input
    assert!(cfg.channels.iter().any(|c| c.device == SOUNDBOARD_DEV));
    let sock = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let sh = Arc::new(Shared::new("__dragtest__".into(), cfg, sock, 47802));
    let mut app = DuoApp::new(sh.clone());
    app.page = Page::Mixer;
    let ctx = egui::Context::default();
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1360.0, 1200.0));
    let mut t = 0.0;
    let mut frame = |app: &mut DuoApp, events: Vec<egui::Event>| {
        t += 0.05;
        let input = egui::RawInput { screen_rect: Some(screen), time: Some(t), events, ..Default::default() };
        let _ = ctx.run(input, |ctx| app.frame(ctx));
    };
    for _ in 0..4 {
        frame(&mut app, vec![]);
    }
    let order = |sh: &Shared| lk(&sh.cfg).channels.iter().filter(|c| c.device != SOUNDBOARD_DEV).map(|c| c.id).collect::<Vec<_>>();
    let ids: Vec<u32> = app.mixer_rows.iter().map(|(id, _)| *id).collect();
    assert_eq!(ids, vec![1, 2, 3], "mixer rows (no Sound pads row)");

    let drag = |app: &mut DuoApp, frame: &mut dyn FnMut(&mut DuoApp, Vec<egui::Event>), id: u32, to_y: f32| {
        let r = app.mixer_rows.iter().find(|(i, _)| *i == id).unwrap().1;
        let start = egui::pos2(r.left() + 120.0, r.center().y);
        let btn = |pressed| egui::Event::PointerButton { pos: start, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        frame(app, vec![egui::Event::PointerMoved(start), btn(true)]);
        let steps = 12;
        let mut last = start;
        for k in 1..=steps {
            last = egui::pos2(start.x, start.y + (to_y - start.y) * k as f32 / steps as f32);
            frame(app, vec![egui::Event::PointerMoved(last)]);
        }
        frame(app, vec![egui::Event::PointerButton { pos: last, button: egui::PointerButton::Primary, pressed: false, modifiers: Default::default() }]);
        frame(app, vec![]);
        frame(app, vec![]);
    };

    // Grab "All PC sound" and drop it above Mic.
    let top = app.mixer_rows[0].1.top() + 5.0;
    drag(&mut app, &mut frame, 3, top);
    assert_eq!(order(&sh), vec![3, 1, 2], "All PC sound moved to the top");
    // Drag Mic to the bottom.
    let bottom = app.mixer_rows.last().unwrap().1.bottom() + 20.0;
    drag(&mut app, &mut frame, 1, bottom);
    assert_eq!(order(&sh), vec![3, 2, 1], "Mic moved to the bottom");
    // A plain click still opens the input's settings and doesn't move it.
    let r = app.mixer_rows[0].1;
    let p = egui::pos2(r.left() + 120.0, r.center().y);
    frame(&mut app, vec![egui::Event::PointerMoved(p), egui::Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed: true, modifiers: Default::default() }]);
    frame(&mut app, vec![egui::Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed: false, modifiers: Default::default() }]);
    frame(&mut app, vec![]);
    assert_eq!(order(&sh), vec![3, 2, 1], "click doesn't reorder");
    let _ = std::fs::remove_file(crate::config::config_path("__dragtest__"));
}

/// Delete a mix from its header: 🗑, then "Delete". Keep cancels; clicking the
/// title still opens the mix instead of deleting it.
#[test]
fn mixer_header_deletes_mix() {
    use crate::app::{DuoApp, Page};
    use crate::config::*;
    use crate::shared::{lk, Shared};
    use std::sync::Arc;

    let mut cfg = NodeConfig { node_id: 1, node_name: "DelPC".into(), ..Default::default() };
    cfg.mixes.push(CustomMix { id: 1, name: "Recording".into(), ..Default::default() });
    cfg.next_mix_id = 2;
    let sock = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let sh = Arc::new(Shared::new("__deltest__".into(), cfg, sock, 47803));
    let mut app = DuoApp::new(sh.clone());
    app.page = Page::Mixer;
    let ctx = egui::Context::default();
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1360.0, 1200.0));
    let mut t = 0.0;
    let mut frame = |app: &mut DuoApp, events: Vec<egui::Event>| {
        t += 0.05;
        let input = egui::RawInput { screen_rect: Some(screen), time: Some(t), events, ..Default::default() };
        let _ = ctx.run(input, |ctx| app.frame(ctx));
    };
    let click = |app: &mut DuoApp, frame: &mut dyn FnMut(&mut DuoApp, Vec<egui::Event>), p: egui::Pos2| {
        let b = |pressed| egui::Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        frame(app, vec![egui::Event::PointerMoved(p)]);
        frame(app, vec![b(true)]);
        frame(app, vec![b(false)]);
        frame(app, vec![]);
        frame(app, vec![]);
    };
    for _ in 0..4 {
        frame(&mut app, vec![]);
    }
    let cols = |sh: &Shared| lk(&sh.cfg).mix_columns();
    let header = |app: &DuoApp, slot: MixSlot| app.mixer_headers.iter().find(|(s, _)| *s == slot).unwrap().1;
    assert_eq!(cols(&sh), vec![MixSlot::Monitor, MixSlot::Stream, MixSlot::Mic, MixSlot::Custom(1)]);
    let bin = |r: egui::Rect| egui::pos2(r.right() - 29.0, r.top() + 58.0);
    // Delete the user's mix: 🗑 then Delete (left button of the question).
    let r = header(&app, MixSlot::Custom(1));
    click(&mut app, &mut frame, bin(r));
    click(&mut app, &mut frame, r.left_top() + egui::vec2(10.0 + 35.0, 36.0 + (r.height() - 42.0) / 2.0));
    assert_eq!(cols(&sh), vec![MixSlot::Monitor, MixSlot::Stream, MixSlot::Mic], "Recording deleted");
    assert!(lk(&sh.cfg).mixes.is_empty());
    // 🗑 on Stream, then Keep: nothing changes.
    let r = header(&app, MixSlot::Stream);
    click(&mut app, &mut frame, bin(r));
    click(&mut app, &mut frame, r.left_top() + egui::vec2(10.0 + 70.0 + 6.0 + 28.0, 36.0 + (r.height() - 42.0) / 2.0));
    assert_eq!(cols(&sh).len(), 3, "Keep cancels");
    // Clicking the Monitor title opens it, doesn't delete it.
    let r = header(&app, MixSlot::Monitor);
    click(&mut app, &mut frame, r.left_top() + egui::vec2(80.0, 20.0));
    assert_eq!(cols(&sh).len(), 3, "title click doesn't delete");
    // Delete the built-in Monitor mix: hidden, output kept.
    let r = header(&app, MixSlot::Monitor);
    click(&mut app, &mut frame, bin(r));
    click(&mut app, &mut frame, r.left_top() + egui::vec2(10.0 + 35.0, 36.0 + (r.height() - 42.0) / 2.0));
    assert_eq!(cols(&sh), vec![MixSlot::Stream, MixSlot::Mic], "Monitor deleted");
    assert_eq!(lk(&sh.cfg).hidden_mixes, vec![MixSlot::Monitor]);
    let _ = std::fs::remove_file(crate::config::config_path("__deltest__"));
}

/// The mixer used by the memory tests: a mic, All PC sound, two apps, a game, and a paired Streaming PC.
fn soak_setup(profile: &str) -> (crate::app::DuoApp, std::sync::Arc<crate::shared::Shared>) {
    use crate::app::{DuoApp, Page};
    use crate::config::*;
    use crate::shared::{lk, PeerState, Shared};
    use std::sync::Arc;
    let src = |id, name: &str, dev: &str, kind| ChannelConfig { id, name: name.into(), device: dev.into(), kind, settings: ChannelSettings::default() };
    let mut cfg = NodeConfig { node_id: 1, node_name: "GamePC".into(), ..Default::default() };
    cfg.channels = vec![
        ChannelConfig { settings: ChannelSettings { is_mic: true, to_voice: true, ..Default::default() }, ..src(1, "Mic", "Microphone (fifine)", SourceKind::Input) },
        src(2, "All PC sound", "@app:*", SourceKind::Input),
        src(3, "Spotify", "@app:Spotify.exe", SourceKind::Input),
        src(4, "Discord", "@app:Discord.exe", SourceKind::Input),
        src(5, "Game", "Speakers (Realtek Audio)", SourceKind::Loopback),
    ];
    cfg.outputs.monitor = Some("Headphones (USB Audio)".into());
    cfg.outputs.voice = Some("CABLE-A Input (VB-Audio)".into());
    cfg.migrate();
    let sock = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let sh = Arc::new(Shared::new(profile.into(), cfg, sock, 47802));
    *lk(&sh.peer) = Some(PeerState {
        addr: "192.168.1.20:47801".parse().unwrap(),
        node_id: 2,
        name: "StreamPC".into(),
        role: Role::Streaming,
        channels: vec![src(1, "Discord", "x", SourceKind::Loopback), src(2, "Music", "y", SourceKind::Loopback)],
        last_seen: std::time::Instant::now(),
        secure: true,
        allow_into_mic: false,
        opus: true,
    });
    let mut app = DuoApp::new(sh.clone());
    app.page = Page::Mixer;
    (app, sh)
}

/// Memory soak: runs the real window (Mixer page, with a peer, app inputs, meters moving and the mouse sweeping
/// over the faders) for ATLAS_SOAK_SECS seconds at full speed, the way eframe drives it (run + tessellate +
/// apply texture changes). Prints private memory, egui's stored state and live textures every few seconds; all
/// should stay flat. Run: ATLAS_SOAK_SECS=120 cargo test --release ui_memory_soak -- --ignored --nocapture
#[test]
#[ignore]
fn ui_memory_soak() {
    use crate::app::{DuoApp, Page};
    use crate::config::*;
    use crate::shared::{lk, PeerState, Shared};
    use std::sync::Arc;

    let secs: u64 = std::env::var("ATLAS_SOAK_SECS").ok().and_then(|v| v.parse().ok()).unwrap_or(60);
    let (mut app, sh) = soak_setup("__soak__");
    let ctx = egui::Context::default();
    let (w, h) = (1360.0f32, 860.0f32);
    let mut live_tex: std::collections::HashSet<TextureId> = Default::default();
    let mut tex_bytes: HashMap<TextureId, usize> = HashMap::new();
    let t0 = std::time::Instant::now();
    let mut next_report = std::time::Instant::now();
    let mut frame: u64 = 0;
    let mut rng: u32 = 1;
    let mut rnd = || { rng ^= rng << 13; rng ^= rng >> 17; rng ^= rng << 5; (rng % 1000) as f32 / 1000.0 };
    println!("secs,frames,private_mb,egui_data_entries,live_textures,texture_mb,shapes");
    while t0.elapsed().as_secs() < secs {
        frame += 1;
        {
            let mut m = lk(&sh.meters);
            for k in [(0u64, 1u32), (0, 2), (0, 3), (0, 4), (0, 5), (1, 1), (1, 2), (1, 3), (1, 4), (1, 5), (2, 1), (2, 2)] {
                m.insert(k, rnd());
            }
        }
        // The pointer sweeps back and forth across the window, with a wheel notch now and then.
        let x = (frame as f32 * 7.0) % (2.0 * w);
        let x = if x > w { 2.0 * w - x } else { x };
        let y = 120.0 + ((frame as f32 * 3.0) % (h - 160.0));
        let mut events = vec![egui::Event::PointerMoved(egui::pos2(x, y))];
        if frame % 37 == 0 {
            events.push(egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Line, delta: egui::vec2(0.0, 1.0), modifiers: Default::default() });
        }
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(w, h))),
            time: Some(t0.elapsed().as_secs_f64()),
            events,
            ..Default::default()
        };
        let out = ctx.run(input, |ctx| app.frame(ctx));
        for (id, delta) in &out.textures_delta.set {
            if delta.pos.is_none() {
                live_tex.insert(*id);
                tex_bytes.insert(*id, delta.image.width() * delta.image.height() * 4);
            }
        }
        for id in &out.textures_delta.free {
            live_tex.remove(id);
            tex_bytes.remove(id);
        }
        let n_shapes = out.shapes.len();
        let _prims = ctx.tessellate(out.shapes, out.pixels_per_point);
        if std::time::Instant::now() >= next_report {
            next_report += std::time::Duration::from_secs(5);
            let mem = crate::memwatch::read().map(|m| m.private_mb).unwrap_or(0);
            let data = ctx.memory(|m| m.data.len());
            let tmb = tex_bytes.values().sum::<usize>() as f64 / 1048576.0;
            println!("{},{},{},{},{},{:.1},{}", t0.elapsed().as_secs(), frame, mem, data, live_tex.len(), tmb, n_shapes);
        }
    }
    let _ = std::fs::remove_file(crate::config::config_path("__soak__"));
}

/// Proof for the 14 GB report: what egui-wgpu does on a frame Windows refuses (a minimized window gets
/// SurfaceError::Outdated). It uploads the frame (update_texture + update_buffers), then skips it without a
/// queue submit, so wgpu keeps every upload's staging memory waiting for a submit that never comes.
/// ATLAS_WGPU_MODE=skip does exactly that; =fixed then sends an empty submit and polls after each skipped frame, the
/// way main.rs's on_surface_error does now. Needs a graphics adapter (not this build server over Remote
/// Desktop). Run with --ignored --nocapture.
#[test]
#[ignore]
fn wgpu_skipped_frames() {
    use eframe::egui_wgpu::{Renderer, ScreenDescriptor};
    use eframe::wgpu;
    fn block_on<F: std::future::Future>(f: F) -> F::Output {
        let mut f = std::pin::pin!(f);
        let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
        loop {
            if let std::task::Poll::Ready(v) = f.as_mut().poll(&mut cx) {
                return v;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }
    let fixed = std::env::var("ATLAS_WGPU_MODE").map(|m| m == "fixed").unwrap_or(false);
    let frames: u32 = std::env::var("ATLAS_WGPU_FRAMES").ok().and_then(|v| v.parse().ok()).unwrap_or(600);
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor { backends: wgpu::Backends::all(), ..Default::default() });
    for a in instance.enumerate_adapters(wgpu::Backends::all()) {
        println!("found: {:?}", a.get_info());
    }
    let adapter = [false, true]
        .into_iter()
        .find_map(|fallback| block_on(instance.request_adapter(&wgpu::RequestAdapterOptions { power_preference: wgpu::PowerPreference::LowPower, force_fallback_adapter: fallback, compatible_surface: None })))
        .expect("no graphics adapter at all");
    println!("adapter: {:?}", adapter.get_info());
    let (device, queue) = block_on(adapter.request_device(
        &wgpu::DeviceDescriptor { label: None, required_features: wgpu::Features::empty(), required_limits: wgpu::Limits::default(), memory_hints: wgpu::MemoryHints::MemoryUsage },
        None,
    ))
    .unwrap();
    let mut renderer = Renderer::new(&device, wgpu::TextureFormat::Bgra8Unorm, None, 1, false);
    let (mut app, _sh) = soak_setup("__wgpu__");
    let ctx = egui::Context::default();
    let screen = ScreenDescriptor { size_in_pixels: [1360, 860], pixels_per_point: 1.0 };
    println!("mode: {}", if fixed { "fixed" } else { "skip (egui-wgpu 0.29 on a refused frame)" });
    println!("frame,private_mb,upload_kb");
    for frame in 1..=frames {
        let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1360.0, 860.0))), time: Some(frame as f64), ..Default::default() };
        let out = ctx.run(input, |ctx| app.frame(ctx));
        let prims = ctx.tessellate(out.shapes, out.pixels_per_point);
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
        for (id, delta) in &out.textures_delta.set {
            renderer.update_texture(&device, &queue, *id, delta);
        }
        let _ = renderer.update_buffers(&device, &queue, &mut encoder, &prims, &screen);
        drop(encoder); // get_current_texture failed: egui-wgpu returns here
        if fixed {
            queue.submit(std::iter::empty());
            device.poll(wgpu::Maintain::Poll);
        }
        if frame % 60 == 0 || frame == 1 {
            let kb: usize = prims.iter().map(|p| match &p.primitive {
                eframe::epaint::Primitive::Mesh(m) => m.vertices.len() * 20 + m.indices.len() * 4,
                _ => 0,
            }).sum::<usize>() / 1024;
            println!("{frame},{},{kb}", crate::memwatch::read().map(|m| m.private_mb).unwrap_or(0));
        }
    }
    let _ = std::fs::remove_file(crate::config::config_path("__wgpu__"));
}

/// Redraws per second, old way vs new (redraw.rs), with the real window and a fake audio engine publishing meters 20
/// times a second like engine.rs. Copies eframe 0.29's loop: a frame runs when a repaint request comes due (the
/// callback's requests, with its "still current" frame-number check, and the frame's own repaint_delay).
/// Run: cargo test --release redraw_rate -- --ignored --nocapture
#[test]
#[ignore]
fn redraw_rate() {
    use crate::shared::lk;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{mpsc, Arc};
    use std::time::{Duration, Instant};

    fn measure(scene: &str, music: bool, focused: bool, old: bool, secs: f64) -> f64 {
        let (mut app, sh) = soak_setup(&format!("redraw-{scene}"));
        let ctx = egui::Context::default();
        let (tx, rx) = mpsc::channel::<(Instant, u64)>();
        ctx.set_request_repaint_callback(move |info| {
            let _ = tx.send((Instant::now() + info.delay, info.current_cumulative_pass_nr));
        });
        // Fake engine: 20 meter updates a second.
        let stop = Arc::new(AtomicBool::new(false));
        let (sh2, stop2) = (sh.clone(), stop.clone());
        let engine = std::thread::spawn(move || {
            let mut n = 0u32;
            while !stop2.load(Ordering::Relaxed) {
                n = n.wrapping_mul(1664525).wrapping_add(1013904223);
                let mut m = lk(&sh2.meters);
                for (k, id) in [(1u64, 1u32), (1, 2), (1, 3), (1, 4), (1, 5), (2, 1), (2, 2), (0, 1), (0, 2), (0, 3)] {
                    let v = if music { 0.05 + ((n >> (id * 3)) % 1000) as f32 / 1300.0 } else { 0.0 };
                    m.insert((k, id), v);
                }
                drop(m);
                std::thread::sleep(Duration::from_millis(50));
            }
        });
        let t0 = Instant::now();
        let mut due: Option<Instant> = Some(t0);
        let mut frames = 0u32;
        let mut verts = 0usize;
        let mut counted_from: Option<(Instant, u32)> = None;
        loop {
            let now = Instant::now();
            if now.duration_since(t0).as_secs_f64() > secs + 1.0 {
                break;
            }
            // Measure after one second, once the first frames (fonts, sizing) are out of the way.
            if counted_from.is_none() && now.duration_since(t0) > Duration::from_secs(1) {
                counted_from = Some((now, frames));
            }
            while let Ok((when, pass)) = rx.try_recv() {
                let cur = ctx.cumulative_pass_nr_for(egui::ViewportId::ROOT);
                if !old && (cur == pass || cur == pass + 1) {
                    due = Some(due.map_or(when, |d| d.min(when)));
                }
            }
            if due.is_some_and(|d| d <= now) {
                let mut input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1360.0, 860.0))),
                    time: Some(now.duration_since(t0).as_secs_f64()),
                    focused,
                    ..Default::default()
                };
                input.viewports.insert(egui::ViewportId::ROOT, egui::ViewportInfo { focused: Some(focused), minimized: Some(false), ..Default::default() });
                let out = ctx.run(input, |ctx| app.frame(ctx));
                let prims = ctx.tessellate(out.shapes, out.pixels_per_point);
                verts = prims.iter().map(|p| match &p.primitive { egui::epaint::Primitive::Mesh(m) => m.vertices.len(), _ => 0 }).sum();
                frames += 1;
                let after = Instant::now();
                due = if old {
                    // 0.7.11: request_repaint_after(33 ms), which egui shortens by its 1/60 s frame estimate.
                    Some(after + Duration::from_millis(33).saturating_sub(Duration::from_secs_f32(1.0 / 60.0)))
                } else {
                    out.viewport_output.get(&egui::ViewportId::ROOT).map(|v| v.repaint_delay).filter(|d| *d < Duration::from_secs(3600)).map(|d| after + d)
                };
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        stop.store(true, Ordering::Relaxed);
        let _ = engine.join();
        let (from, f0) = counted_from.unwrap();
        let fps = (frames - f0) as f64 / Instant::now().duration_since(from).as_secs_f64();
        println!("{scene:<36} {fps:5.1} redraws/s  ({verts} vertices a frame)");
        fps
    }

    let secs: f64 = std::env::var("ATLAS_REDRAW_SECS").ok().and_then(|v| v.parse().ok()).unwrap_or(6.0);
    let old_music = measure("0.7.11, music, window in front", true, true, true, secs);
    let old_quiet = measure("0.7.11, silence, window in front", false, true, true, secs);
    let new_music = measure("new, music, window in front", true, true, false, secs);
    let new_behind = measure("new, music, behind a game", true, false, false, secs);
    let new_quiet = measure("new, silence, window in front", false, true, false, secs);
    assert!(new_music <= 22.0 && new_music >= 15.0, "meters should redraw with each engine update: {new_music}");
    assert!(new_behind <= 11.5 && new_behind >= 7.0, "behind a game: every other update: {new_behind}");
    assert!(new_quiet <= 5.5, "silence: only the slow check: {new_quiet}");
    let _ = (old_music, old_quiet);
}
