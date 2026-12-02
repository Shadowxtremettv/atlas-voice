use crate::audio::{Resampler, Ring, BLOCK, SR};
use crate::config::{ChannelConfig, ChannelSettings, EffectKind, NodeConfig, Role, SourceKind, SOUNDBOARD_DEV};
use crate::dsp::FxChain;
use crate::protocol::{decode, encode_audio, encode_control, ControlMsg, Packet};

#[test]
fn resampler_44k_to_48k_keeps_rate() {
    let mut rs = Resampler::new(44_100, SR);
    let mut out = Vec::new();
    let input = vec![0.5f32; 441 * 2]; // 10 ms stereo
    for _ in 0..100 {
        rs.process(&input, &mut out);
    }
    let frames = out.len() / 2;
    assert!((frames as i64 - 48_000).abs() <= 2, "got {frames} frames for 1 s");
    // After the first frame (which ramps up from silence) a constant stays constant.
    assert!(out[4..].iter().all(|&s| (s - 0.5).abs() < 1e-4));
}

#[test]
fn audio_packet_roundtrip() {
    let samples: Vec<f32> = (0..BLOCK * 2).map(|i| ((i as f32) / 480.0) - 0.5).collect();
    let pkt = encode_audio(42, 7, 3, &samples);
    match decode(&pkt) {
        Some(Packet::Audio { node_id, chan, samples: s }) => {
            assert_eq!((node_id, chan), (42, 7));
            assert_eq!(s.len(), samples.len());
            for (a, b) in s.iter().zip(&samples) {
                assert!((a - b).abs() < 1e-3);
            }
        }
        _ => panic!("bad decode"),
    }
}

#[test]
fn control_packet_roundtrip() {
    let msg = ControlMsg::SetChannel {
        target: 9,
        chan_id: 2,
        settings: ChannelSettings { effect: EffectKind::Robot, ..Default::default() },
    };
    match decode(&encode_control(&msg)) {
        Some(Packet::Control(ControlMsg::SetChannel { target, chan_id, settings })) => {
            assert_eq!((target, chan_id, settings.effect), (9, 2, EffectKind::Robot));
        }
        _ => panic!("bad decode"),
    }
    let hello = ControlMsg::Hello { node_id: 1, name: "A".into(), role: Role::Streaming, room: "x".into(), data_port: 1, opus: true };
    assert!(matches!(decode(&encode_control(&hello)), Some(Packet::Control(ControlMsg::Hello { .. }))));
    assert!(decode(b"junk").is_none());
}

#[test]
fn ring_primes_then_trims_drift() {
    let ring = Ring::new(100, 400);
    let mut out = vec![0.0; 100];
    ring.push(&vec![1.0; 100]); // 50 frames: below target
    assert!(!ring.pull(&mut out), "should wait for target before playing");
    ring.push(&vec![1.0; 200]);
    assert!(ring.pull(&mut out));
    // Starts with a short fade-in (32 frames = 64 samples), then full level.
    assert!(out[0] < 1.0 && out[64..].iter().all(|&s| s == 1.0));
    // Flood it (drift): it should trim instead of growing latency.
    ring.push(&vec![1.0; 2000]);
    let mut big = vec![0.0; 2000];
    ring.pull(&mut big);
    let real = big.iter().filter(|&&s| s == 1.0).count();
    assert!(real <= 400, "kept {real} samples, expected trim to ~target");
}

#[test]
fn every_effect_is_stable_and_audible() {
    for e in EffectKind::ALL {
        let mut fx = FxChain::new();
        let s = ChannelSettings { is_mic: true, effect: e, ..Default::default() };
        let mut energy = 0.0f64;
        let mut t = 0usize;
        for _ in 0..400 {
            // 2 s of a 220 Hz tone
            let mut buf: Vec<f32> = (0..BLOCK)
                .map(|i| (2.0 * std::f32::consts::PI * 220.0 * (t + i) as f32 / SR as f32).sin() * 0.5)
                .collect();
            t += BLOCK;
            fx.process(&mut buf, &s);
            for &x in &buf {
                assert!(x.is_finite() && x.abs() < 4.0, "{e:?} blew up: {x}");
                energy += (x * x) as f64;
            }
        }
        assert!(energy > 100.0, "{e:?} is silent (energy {energy})");
    }
}

#[test]
fn gate_silences_quiet_input() {
    let mut fx = FxChain::new();
    let s = ChannelSettings { is_mic: true, gate_on: true, gate_db: -30.0, ..Default::default() };
    let mut last = vec![0.0f32; BLOCK];
    for _ in 0..200 {
        last = vec![0.005; BLOCK]; // about -46 dB
        fx.process(&mut last, &s);
    }
    assert!(last.iter().all(|x| x.abs() < 1e-4));
}

#[test]
fn hotkey_combos_parse() {
    use crate::hotkeys::{parse_combo, MOD_ALT, MOD_CONTROL, MOD_SHIFT, MOD_WIN};
    assert_eq!(parse_combo("Ctrl+Alt+M"), Ok((MOD_CONTROL | MOD_ALT, 'M' as u32)));
    assert_eq!(parse_combo("ctrl + alt + 1"), Ok((MOD_CONTROL | MOD_ALT, '1' as u32)));
    assert_eq!(parse_combo("Shift+Win+Right"), Ok((MOD_SHIFT | MOD_WIN, 0x27)));
    assert_eq!(parse_combo("Ctrl+ArrowLeft"), Ok((MOD_CONTROL, 0x25))); // egui's key name
    assert_eq!(parse_combo("F13"), Ok((0, 0x7C))); // F-keys may stand alone
    assert_eq!(parse_combo("Alt+Num5"), Ok((MOD_ALT, 0x65)));
    assert!(parse_combo("M").is_err()); // a bare letter would block typing
    assert!(parse_combo("Ctrl+A+B").is_err());
    assert!(parse_combo("Ctrl+Banana").is_err());
    assert!(parse_combo("Ctrl+Alt").is_err());
}

#[test]
fn default_hotkeys_all_register() {
    use crate::config::default_hotkeys;
    use crate::hotkeys::plan;
    let keys = default_hotkeys();
    let (want, errs) = plan(true, false, &keys);
    assert!(errs.is_empty(), "{errs:?}");
    assert_eq!(want.len(), keys.len());
    assert!(plan(false, false, &keys).0.is_empty());
    assert!(plan(true, true, &keys).0.is_empty()); // paused while recording a combo
    let mut dup = keys.clone();
    dup[1].combo = dup[0].combo.clone();
    assert_eq!(plan(true, false, &dup).1, vec![(1, "same combo is used twice".to_string())]);
}

// ---------------------------------------------------------------- 0.3 tests

#[test]
fn secure_packets_need_the_right_key() {
    use crate::crypto::*;
    let k1 = random_bytes::<32>();
    let k2 = random_bytes::<32>();
    let pkt = seal(&k1, b"DMX1hello");
    assert_eq!(open(&k1, &pkt).as_deref(), Some(&b"DMX1hello"[..]));
    assert!(open(&k2, &pkt).is_none(), "wrong key must fail");
    let mut bad = pkt.clone();
    let n = bad.len() - 1;
    bad[n] ^= 1;
    assert!(open(&k1, &bad).is_none(), "tampered packet must fail");
    // Two seals of the same data differ (random nonce)
    assert_ne!(seal(&k1, b"x"), seal(&k1, b"x"));
}

#[test]
fn connection_codes_round_trip() {
    use crate::crypto::*;
    let c = ConnCode {
        public: "203.0.113.7:51820".parse().unwrap(),
        upnp_port: 47801,
        lan: "192.168.1.5:47801".parse().unwrap(),
        secret: random_bytes::<32>(),
    };
    let s = c.encode();
    assert!(s.starts_with("AV1-"));
    assert_eq!(ConnCode::decode(&format!("  {s}\n")).unwrap(), c);
    assert!(ConnCode::decode("hello").is_err());
    assert!(ConnCode::decode(&s[..s.len() - 4]).is_err());
    let cands = c.candidates();
    assert_eq!(cands[0], "203.0.113.7:47801".parse().unwrap());
    assert!(cands.contains(&"203.0.113.7:51820".parse().unwrap()));
    assert!(cands.contains(&"192.168.1.5:47801".parse().unwrap()));
}

#[test]
fn stun_response_parses() {
    use crate::nat::*;
    let txid = [7u8; 12];
    // Binding success with XOR-MAPPED-ADDRESS 203.0.113.7:51820
    let mut v = vec![0x01, 0x01, 0x00, 0x0c, 0x21, 0x12, 0xA4, 0x42];
    v.extend_from_slice(&txid);
    let port = 51820u16 ^ 0x2112;
    let ip = [203 ^ 0x21, 0 ^ 0x12, 113 ^ 0xA4, 7 ^ 0x42];
    v.extend_from_slice(&[0x00, 0x20, 0x00, 0x08, 0x00, 0x01]);
    v.extend_from_slice(&port.to_be_bytes());
    v.extend_from_slice(&ip);
    let (t, a) = stun_parse(&v).unwrap();
    assert_eq!(t, txid);
    assert_eq!(a, "203.0.113.7:51820".parse().unwrap());
    assert!(stun_parse(b"DMX1....................").is_none());
}

#[test]
fn non_mic_sources_need_permission_for_the_mic_mix() {
    use crate::engine::mix_targets;
    let s = ChannelSettings { to_voice: true, voice_db: 0.0, ..Default::default() };
    assert_eq!(mix_targets(&s, false)[2], 0.0);
    assert!((mix_targets(&s, true)[2] - 1.0).abs() < 1e-6);
    let quiet = ChannelSettings { mon_db: -6.0, ..Default::default() };
    assert!((mix_targets(&quiet, false)[0] - 0.501).abs() < 0.01);
}

#[test]
fn migrate_keeps_old_choices_and_adds_pads() {
    let mut old = NodeConfig::default();
    old.channels.push(ChannelConfig {
        id: 1,
        name: "Music".into(),
        device: "Cable".into(),
        kind: SourceKind::Input,
        settings: ChannelSettings { to_voice: true, ..Default::default() },
    });
    old.allow_into_mic = None;
    old.migrate();
    assert_eq!(old.allow_into_mic, Some(true), "someone already routing music to Voice keeps it");
    assert!(old.channels.iter().any(|c| c.device == SOUNDBOARD_DEV));
    assert!(crate::crypto::secret_from_b64(&old.net_secret).is_some());

    let mut fresh = NodeConfig::default();
    fresh.migrate();
    assert_eq!(fresh.allow_into_mic, Some(false), "off unless the user allows it");
    let n = fresh.channels.len();
    fresh.migrate();
    assert_eq!(fresh.channels.len(), n, "only one pads channel");
}

#[test]
fn wav_decodes_to_48k_stereo() {
    // 0.1 s of a 22.05 kHz mono 16-bit sine
    let rate = 22_050u32;
    let n = rate / 10;
    let mut data = Vec::new();
    for i in 0..n {
        let s = ((i as f32 / rate as f32 * 440.0 * std::f32::consts::TAU).sin() * 12000.0) as i16;
        data.extend_from_slice(&s.to_le_bytes());
    }
    let mut wav = Vec::new();
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&rate.to_le_bytes());
    wav.extend_from_slice(&(rate * 2).to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&(data.len() as u32).to_le_bytes());
    wav.extend_from_slice(&data);
    let path = std::env::temp_dir().join(format!("atlas-test-{}.wav", std::process::id()));
    std::fs::write(&path, wav).unwrap();
    let out = crate::sounds::decode_file(path.to_str().unwrap()).unwrap();
    let _ = std::fs::remove_file(&path);
    let frames = out.len() / 2;
    assert!((4700..=4900).contains(&frames), "about 0.1 s at 48 kHz, got {frames}");
    assert!(out.iter().any(|&s| s.abs() > 8000), "has signal");
    assert!(crate::sounds::decode_file("C:/nope/missing.mp3").is_err());
}

/// Live check of per-app capture on this PC (needs Windows audio running).
#[test]
#[ignore]
fn app_capture_live() {
    use crate::appcapture::*;
    use std::sync::{Arc, Mutex};
    for dev in ["@app:*", "@app:NoSuchApp123.exe"] {
        let ring = Arc::new(Ring::new(960, 9600));
        let st = Arc::new(Mutex::new(Some("starting".to_string())));
        let cap = start(dev, ring.clone(), st.clone());
        std::thread::sleep(std::time::Duration::from_secs(3));
        println!("{dev}: status = {:?}", st.lock().unwrap());
        drop(cap);
    }
    println!("apps with windows: {:?}", running_apps());
    assert_eq!(display_name("@app:Discord.exe"), "Discord");
}

#[test]
fn custom_mixes_save_and_remove_message_roundtrip() {
    use crate::config::{send_key, CustomMix, MixSend};
    let mut cfg = NodeConfig::default();
    let mut m = CustomMix { id: 1, name: "Recording".into(), device: Some("Speakers".into()), ..Default::default() };
    m.sends.insert(send_key(42, 7), MixSend { on: true, db: -6.0 });
    cfg.mixes.push(m);
    let back: NodeConfig = serde_json::from_str(&serde_json::to_string(&cfg).unwrap()).unwrap();
    assert_eq!(back.mixes, cfg.mixes);
    // Older settings files without mixes still load
    let old: NodeConfig = serde_json::from_str(r#"{"node_name":"Old"}"#).unwrap();
    assert!(old.mixes.is_empty());

    let msg = ControlMsg::RemoveChannel { target: 5, chan_id: 9 };
    match decode(&encode_control(&msg)) {
        Some(Packet::Control(ControlMsg::RemoveChannel { target: 5, chan_id: 9 })) => {}
        _ => panic!("RemoveChannel didn't round-trip"),
    }
}

#[test]
fn noise_cancellation_quiets_noise_and_keeps_length() {
    use crate::dsp::Denoiser;
    let mut d = Denoiser::new();
    let mut seed = 12345u32;
    let mut noise = || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        (seed >> 9) as f32 / (1u32 << 23) as f32 - 0.5
    };
    let mut in_e = 0.0f32;
    let mut out_e = 0.0f32;
    for block in 0..400 {
        let mut buf: Vec<f32> = (0..BLOCK).map(|_| noise() * 0.03).collect(); // quiet fan-like hiss
        let e: f32 = buf.iter().map(|x| x * x).sum();
        d.process(&mut buf);
        assert_eq!(buf.len(), BLOCK);
        if block > 100 {
            in_e += e;
            out_e += buf.iter().map(|x| x * x).sum::<f32>();
        }
    }
    assert!(out_e < in_e * 0.8 && out_e > 0.0, "noise should be reduced (RNNoise is running): in {in_e} out {out_e}");
}

#[test]
fn eq_bass_boost_raises_low_tones_only() {
    use crate::dsp::Eq;
    let tone = |f: f32| -> Vec<f32> { (0..SR as usize / 2).map(|i| (i as f32 / SR as f32 * f * std::f32::consts::TAU).sin() * 0.25).collect() };
    let rms = |v: &[f32]| (v[v.len() / 2..].iter().map(|x| x * x).sum::<f32>() / (v.len() / 2) as f32).sqrt();
    let mut low = tone(80.0);
    let before = rms(&low);
    Eq::new().process(&mut low, 9.0, 0.0, 0.0);
    assert!(rms(&low) > before * 2.0, "80 Hz should be boosted");
    let mut high = tone(8000.0);
    let before = rms(&high);
    Eq::new().process(&mut high, 9.0, 0.0, 0.0);
    assert!((rms(&high) / before - 1.0).abs() < 0.1, "8 kHz should be unchanged");
    let mut flat = tone(1000.0);
    let copy = flat.clone();
    Eq::new().process(&mut flat, 0.0, 0.0, 0.0);
    assert_eq!(flat, copy, "flat EQ is a pass-through");
}

#[test]
fn low_latency_buffers_fit_the_device() {
    crate::audio::LOW_LATENCY.store(true, std::sync::atomic::Ordering::Relaxed);
    let r = Ring::new(240, 480);
    // The device delivers 10 ms chunks: the buffer grows to that plus a small cushion
    r.adapt(480);
    let chunk = vec![0.1f32; 480 * 2];
    r.push(&chunk);
    let mut out = vec![0.0f32; BLOCK * 2];
    assert!(!r.pull(&mut out), "not primed yet (needs chunk + cushion)");
    r.push(&chunk);
    assert!(r.pull(&mut out), "plays once a chunk plus cushion is buffered");
    assert!(r.len_frames() <= 480 + 120 + BLOCK + 480, "stays small");
}

#[test]
fn atlas_voice_mic_driver_is_detected() {
    let outs = vec!["Headphones (USB Audio)".to_string(), "Speakers (Atlas Voice Mic (feed))".to_string()];
    assert_eq!(crate::app::atlas_feed(&outs).as_deref(), Some("Speakers (Atlas Voice Mic (feed))"));
    assert_eq!(crate::app::atlas_feed(&outs[..1]), None);
}

#[test]
fn virtual_mic_detection() {
    use crate::vmic::{detect, VMic};
    let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
    // Nothing
    assert_eq!(detect(&s(&["Microphone (USB)"]), &s(&["Headphones (USB)"])), VMic::None);
    // VB-Cable, not renamed
    let vm = detect(&s(&["Microphone (USB)", "CABLE Output (VB-Audio Virtual Cable)"]), &s(&["CABLE Input (VB-Audio Virtual Cable)", "CABLE In 16ch (VB-Audio Virtual Cable)"]));
    assert_eq!(vm, VMic::Cable { feed: "CABLE Input (VB-Audio Virtual Cable)".into(), mic: "CABLE Output (VB-Audio Virtual Cable)".into(), renamed: false });
    // VB-Cable, renamed by Atlas Voice
    let vm = detect(&s(&["Atlas Voice Mic (VB-Audio Virtual Cable)"]), &s(&["Atlas Voice Mic feed (VB-Audio Virtual Cable)"]));
    assert!(matches!(vm, VMic::Cable { renamed: true, .. }));
    assert_eq!(vm.discord_name(), Some("Atlas Voice Mic (VB-Audio Virtual Cable)"));
    // Our own driver wins over VB-Cable
    let vm = detect(&s(&["Microphone (Atlas Voice Mic)", "CABLE Output (VB-Audio Virtual Cable)"]), &s(&["Speakers (Atlas Voice Mic (feed))", "CABLE Input (VB-Audio Virtual Cable)"]));
    assert!(matches!(vm, VMic::Driver { .. }));
}

/// Live: Windows audio queries on this PC don't crash, and renaming with no
/// VB-Cable present changes nothing.
#[test]
#[ignore]
fn winvol_live() {
    assert!(crate::winvol::state("No Such Device 123", true).is_none());
    println!("rename with no cable: {:?}", crate::winvol::rename_cable());
}

#[test]
fn install_log_reason_is_found() {
    let dir = std::env::temp_dir().join("AtlasVoice-Update");
    let _ = std::fs::create_dir_all(&dir);
    let p = dir.join("install.log");
    let backup = std::fs::read(&p).ok();
    std::fs::write(&p, "2026-11-16 10:00:00.000   Log opened.\r\n2026-11-16 10:00:01.000   PrepareToInstall failed: The previous version of Atlas Voice could not be fully removed\r\n2026-11-16 10:00:01.100   Need to restart Windows? No\r\n").unwrap();
    let why = crate::updater::last_install_error();
    match backup { Some(b) => { let _ = std::fs::write(&p, b); } None => { let _ = std::fs::remove_file(&p); } }
    assert!(why.contains("could not be fully removed"), "got: {why}");
}

#[test]
fn vb_cable_download_link_and_host_check() {
    use crate::vbcable::{allowed, find_zip_url};
    let html = r#"<a href="https://download.vb-audio.com/Download_CABLE/VBCABLE_Driver_Pack43.zip">old</a>
                  <a href="https://download.vb-audio.com/Download_CABLE/VBCABLE_Driver_Pack45.zip">Download</a>"#;
    assert_eq!(find_zip_url(html).as_deref(), Some("https://download.vb-audio.com/Download_CABLE/VBCABLE_Driver_Pack45.zip"));
    // relative link -> full URL on VB-Audio's download host
    assert_eq!(find_zip_url(r#"<a href='/Download_CABLE/VBCABLE_Driver_Pack45.zip'>"#).as_deref(), Some("https://download.vb-audio.com/Download_CABLE/VBCABLE_Driver_Pack45.zip"));
    // never from anywhere else, never over http
    assert_eq!(find_zip_url(r#"<a href="https://evil.example/VBCABLE_Driver_Pack99.zip">"#), None);
    assert!(allowed("https://vb-audio.com/x.zip") && allowed("https://download.vb-audio.com/x.zip"));
    assert!(!allowed("http://download.vb-audio.com/x.zip"));
    assert!(!allowed("https://vb-audio.com.evil.example/x.zip"));
    assert!(!allowed("https://evilvb-audio.com/x.zip"));
}

/// Live: the signature check names a real signer and rejects unsigned files.
#[test]
#[ignore]
fn signature_check_live() {
    let git = std::path::Path::new(r"C:\Program Files\Git\cmd\git.exe");
    println!("git.exe signed by: {:?}", crate::vbcable::signer(git));
    let unsigned = std::env::current_exe().unwrap();
    println!("test exe (unsigned) signer: {:?}", crate::vbcable::signer(&unsigned));
    assert!(crate::vbcable::signer(&unsigned).is_none());
}

#[test]
fn opus_round_trip_is_small_and_close() {
    use crate::codec::{Decoder, Encoder, MAX_PACKET};
    let mut enc = Encoder::new(128).unwrap();
    let mut dec = Decoder::new().unwrap();
    let mut pkt = [0u8; MAX_PACKET];
    let mut total_bytes = 0usize;
    let mut input_all = Vec::new();
    let mut output_all = Vec::new();
    for b in 0..200u32 {
        // 1 s of a 440 Hz tone, stereo
        let block: Vec<f32> = (0..BLOCK).flat_map(|i| {
            let t = (b as usize * BLOCK + i) as f32 / SR as f32;
            let v = (t * 440.0 * std::f32::consts::TAU).sin() * 0.3;
            [v, v]
        }).collect();
        let n = enc.encode(&block, &mut pkt);
        assert!(n > 0 && n < 400, "packet {n} bytes");
        total_bytes += n;
        dec.decode(b, &pkt[..n], &mut output_all);
        input_all.extend_from_slice(&block);
    }
    let kbps = total_bytes as f64 * 8.0 / 1000.0; // over 1 second
    assert!(kbps < 200.0, "about 128 kbps, got {kbps:.0}");
    assert_eq!(output_all.len(), input_all.len());
    let e = |v: &[f32]| v.iter().map(|x| x * x).sum::<f32>();
    let (ein, eout) = (e(&input_all[48000..]), e(&output_all[48000..]));
    assert!((eout / ein - 1.0).abs() < 0.2, "level kept: in {ein} out {eout}");
    // A lost packet is concealed: two blocks come out for the next one
    let before = output_all.len();
    let n = enc.encode(&input_all[..BLOCK * 2], &mut pkt);
    dec.decode(201, &pkt[..n], &mut output_all); // seq 200 was lost
    assert_eq!(output_all.len() - before, BLOCK * 4);
    // Late / repeated packets are ignored
    let before = output_all.len();
    dec.decode(150, &pkt[..n], &mut output_all);
    assert_eq!(output_all.len(), before);
}

#[test]
fn opus_packet_and_old_hello_compat() {
    let pkt = crate::protocol::encode_audio_opus(7, 3, 99, &[1, 2, 3]);
    match decode(&pkt) {
        Some(Packet::AudioOpus { node_id: 7, chan: 3, seq: 99, data }) => assert_eq!(data, vec![1, 2, 3]),
        _ => panic!("opus packet didn't round-trip"),
    }
    // A 0.6.1 PC's hello has no "opus" field: read as "can't decode Opus".
    let old = br#"DMX1{"t":"Hello","node_id":1,"name":"Old","role":"Gaming","room":"stream","data_port":47801}"#;
    let mut v = old[..4].to_vec();
    v.push(2);
    v.extend_from_slice(&old[4..]);
    match decode(&v) {
        Some(Packet::Control(ControlMsg::Hello { opus, .. })) => assert!(!opus),
        _ => panic!("old hello didn't parse"),
    }
}

#[test]
fn capture_cards_are_recognized() {
    use crate::audio::is_capture_card;
    for d in ["Digital Audio Interface (Game Capture HD60 X)", "HD60 S+ (Elgato)", "Cam Link 4K", "AVerMedia Live Gamer Mini", "USB Video (MACROSILICON)", "Game Capture 4K X", "Digital Audio Interface (Game Capture 4K X)", "HDMI (Elgato 4K X)"] {
        assert!(is_capture_card(d), "{d}");
    }
    for d in [
        "Microphone (USB Audio)",
        "Headset Microphone (Arctis 7)",
        "CABLE Output (VB-Audio Virtual Cable)",
        "Elgato Sound Capture",
        "Microphone (Elgato Sound Capture)",
        "Microphone (Elgato Wave:3)",
        "Stream Mix (Elgato Virtual Audio)",
        "Wave Link Stream",
        "Atlas Voice Mic (VB-Audio Virtual Cable)",
    ] {
        assert!(!is_capture_card(d), "{d}");
    }
}

/// Sub-millisecond sleeps stay accurate (the engine relies on this).
#[test]
fn precise_sleep_is_accurate() {
    let t = std::time::Instant::now();
    for _ in 0..100 {
        crate::audio::precise_sleep(std::time::Duration::from_micros(500));
    }
    let avg = t.elapsed().as_secs_f64() * 10.0; // ms per sleep
    println!("average 0.5 ms sleep took {avg:.3} ms");
    assert!(avg < 2.0, "sleeps overshoot: {avg} ms");
}

/// Live: the real icon of an app running on this PC is read.
#[test]
#[ignore]
fn app_icon_live() {
    let apps = crate::appcapture::running_apps();
    let app = apps.first().expect("an app with a window").clone();
    let (w, h, px) = crate::icons::exe_icon(&app).expect("icon");
    let opaque = px.chunks(4).filter(|p| p[3] > 0).count();
    println!("{app}: {w}x{h} icon, {opaque} visible pixels");
    assert!(w == 32 && h == 32 && opaque > 50);
}

#[test]
fn gaps_fade_and_grow_the_buffer() {
    crate::audio::LOW_LATENCY.store(true, std::sync::atomic::Ordering::Relaxed);
    let r = Ring::new(240, 480);
    let full = vec![0.5f32; 240 * 2];
    r.push(&full);
    let mut out = vec![0.0f32; 160 * 2];
    assert!(r.pull(&mut out));
    assert!(out[0] < 0.1, "starts with a fade-in, not a jump");
    assert!((out[100 * 2] - 0.5).abs() < 1e-6);
    // Only 80 frames left: the next pull runs dry -> fade out, no hard cut
    let before = r.target_frames();
    assert!(!r.pull(&mut out));
    let last = out[79 * 2];
    assert!(last < 0.05, "faded out at the gap, got {last}");
    assert!(out[..79 * 2].iter().any(|&s| s > 0.4), "real audio before the fade");
    assert_eq!(r.target_frames(), before + 48, "grew by 1 ms");
}

#[test]
fn cubic_resampler_is_clean() {
    // 1 kHz sine at 44.1 kHz -> 48 kHz; compare with the ideal sine.
    let mut rs = Resampler::new(44_100, 48_000);
    let input: Vec<f32> = (0..44_100).flat_map(|i| {
        let v = (i as f32 / 44_100.0 * 1000.0 * std::f32::consts::TAU).sin() * 0.5;
        [v, v]
    }).collect();
    let mut out = Vec::new();
    for chunk in input.chunks(441 * 2) {
        rs.process(chunk, &mut out);
    }
    let frames = out.len() / 2;
    assert!((47_900..=48_100).contains(&frames), "rate kept: {frames}");
    // The resampler starts one input frame late; compare with that offset.
    let mut err = 0.0f32;
    let mut sig = 0.0f32;
    for k in 1000..frames - 10 {
        let t = (k as f64 * 44_100.0 / 48_000.0 - 1.0) / 44_100.0;
        let ideal = ((t * 1000.0 * std::f64::consts::TAU).sin() * 0.5) as f32;
        err += (out[k * 2] - ideal).powi(2);
        sig += ideal * ideal;
    }
    let snr_db = 10.0 * (sig / err).log10();
    assert!(snr_db > 60.0, "clean conversion, SNR {snr_db:.0} dB");
}

#[test]
fn mix_columns_can_be_reordered() {
    use crate::config::{CustomMix, MixSlot};
    let mut cfg = NodeConfig::default();
    assert_eq!(cfg.mix_columns(), vec![MixSlot::Monitor, MixSlot::Stream, MixSlot::Mic]);
    cfg.mixes.push(CustomMix { id: 7, name: "Recording".into(), ..Default::default() });
    assert_eq!(cfg.mix_columns().last(), Some(&MixSlot::Custom(7)), "new mixes go at the end");
    cfg.move_mix(MixSlot::Custom(7), -1);
    cfg.move_mix(MixSlot::Custom(7), -1);
    cfg.move_mix(MixSlot::Custom(7), -1);
    cfg.move_mix(MixSlot::Custom(7), -1); // already first: stays
    assert_eq!(cfg.mix_columns(), vec![MixSlot::Custom(7), MixSlot::Monitor, MixSlot::Stream, MixSlot::Mic]);
    cfg.mixes.clear();
    assert_eq!(cfg.mix_columns(), vec![MixSlot::Monitor, MixSlot::Stream, MixSlot::Mic], "deleted mixes drop out");
}

/// A mic plugged back in often comes back as "2- ..." in Windows: still the same mic.
#[test]
fn reconnected_device_names_match() {
    use crate::audio::same_device;
    assert!(same_device("Microphone (FIFINE K669)", "Microphone (2- FIFINE K669)"));
    assert!(same_device("Microphone (3- Elgato Wave:3)", "Microphone (Elgato Wave:3)"));
    assert!(same_device("Headphones (2- USB Audio)", "Headphones (USB Audio)"));
    assert!(same_device("2- Game Capture 4K X", "Game Capture 4K X"));
    assert!(!same_device("Microphone (FIFINE K669)", "Microphone (Elgato Wave:3)"));
    assert!(!same_device("Microphone (USB Audio)", "Speakers (USB Audio)"));
}

/// Picking "your mic": real name-brand microphones first, never virtual devices.
#[test]
fn best_mic_prefers_brand_microphones() {
    use crate::audio::{best_mic, mic_rank};
    let list = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    let devs = list(&[
        "Microphone (Realtek(R) Audio)",
        "Microphone (Elgato Sound Capture)",
        "CABLE Output (VB-Audio Virtual Cable)",
        "Headset Microphone (Arctis 7)",
        "Microphone (FIFINE K669)",
        "Digital Audio Interface (Game Capture 4K X)",
    ]);
    assert_eq!(best_mic(&devs).as_deref(), Some("Microphone (FIFINE K669)"));
    assert_eq!(best_mic(&list(&["Microphone (Realtek(R) Audio)", "Microphone (Elgato Wave:3)"])).as_deref(), Some("Microphone (Elgato Wave:3)"));
    // Must say "microphone"
    assert_eq!(mic_rank("Line In (Realtek(R) Audio)"), 0);
    assert_eq!(mic_rank("Stereo Mix (Realtek(R) Audio)"), 0);
    // Virtual / software devices never count, even when called a microphone
    for d in ["Microphone (Elgato Sound Capture)", "Microphone (Voicemod Virtual Audio Device (WDM))", "Microphone (NVIDIA Broadcast)", "Atlas Voice Mic (VB-Audio Virtual Cable)", "Microphone (Steam Streaming Microphone)"] {
        assert_eq!(mic_rank(d), 0, "{d}");
    }
    assert!(mic_rank("Microphone (HyperX QuadCast)") > mic_rank("Microphone (USB PnP Audio Device)"));
    assert!(mic_rank("Microphone (USB PnP Audio Device)") > mic_rank("Headset Microphone (Arctis 7)"));
    assert_eq!(best_mic(&list(&["CABLE Output (VB-Audio Virtual Cable)"])), None);
}

/// Any mix can be deleted: your own for good, built-in ones hidden until brought back.
#[test]
fn mixes_can_be_deleted_and_restored() {
    use crate::config::*;
    let mut cfg = NodeConfig::default();
    cfg.outputs.monitor = Some("Headphones (USB Audio)".into());
    cfg.mixes.push(CustomMix { id: 1, name: "Recording".into(), ..Default::default() });
    cfg.mix_order = vec![MixSlot::Monitor, MixSlot::Custom(1), MixSlot::Stream, MixSlot::Mic];
    cfg.delete_mix(MixSlot::Custom(1));
    assert!(cfg.mixes.is_empty());
    assert_eq!(cfg.mix_columns(), vec![MixSlot::Monitor, MixSlot::Stream, MixSlot::Mic]);
    cfg.delete_mix(MixSlot::Monitor);
    assert_eq!(cfg.mix_columns(), vec![MixSlot::Stream, MixSlot::Mic]);
    assert!(!cfg.mix_on(MixSlot::Monitor));
    assert_eq!(cfg.outputs.monitor.as_deref(), Some("Headphones (USB Audio)"), "output remembered");
    // Survives a save/load
    let back: NodeConfig = serde_json::from_str(&serde_json::to_string(&cfg).unwrap()).unwrap();
    assert_eq!(back.mix_columns(), vec![MixSlot::Stream, MixSlot::Mic]);
    cfg.delete_mix(MixSlot::Stream);
    cfg.delete_mix(MixSlot::Mic);
    assert!(cfg.mix_columns().is_empty());
    cfg.restore_mix(MixSlot::Monitor);
    assert_eq!(cfg.mix_columns(), vec![MixSlot::Monitor]);
    assert!(cfg.mix_on(MixSlot::Monitor));
}

/// The PC audio cable is found (Hi-Fi Cable or VB-CABLE A/B), never the mic cable.
#[test]
fn pc_audio_cable_is_detected() {
    use crate::pcaudio::{detect, is_pc_cable};
    let v = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    let ins = v(&["Microphone (FIFINE K669)", "CABLE Output (VB-Audio Virtual Cable)", "Hi-Fi Cable Output (VB-Audio Hi-Fi Cable)"]);
    let outs = v(&["Headphones (USB Audio)", "CABLE Input (VB-Audio Virtual Cable)", "Hi-Fi Cable Input (VB-Audio Hi-Fi Cable)"]);
    let pc = detect(&ins, &outs).expect("found");
    assert_eq!(pc.sink, "Hi-Fi Cable Input (VB-Audio Hi-Fi Cable)");
    assert_eq!(pc.capture, "Hi-Fi Cable Output (VB-Audio Hi-Fi Cable)");
    assert!(!pc.renamed);
    // After renaming the speaker side
    let outs2 = v(&["Headphones (USB Audio)", "Atlas Voice PC Audio (VB-Audio Hi-Fi Cable)"]);
    let pc = detect(&ins, &outs2).expect("found renamed");
    assert!(pc.renamed);
    assert_eq!(pc.capture, "Hi-Fi Cable Output (VB-Audio Hi-Fi Cable)");
    // VB-CABLE A works too; the mic cable never counts
    let pc = detect(&v(&["CABLE-A Output (VB-Audio Cable A)"]), &v(&["CABLE-A Input (VB-Audio Cable A)"])).expect("cable A");
    assert_eq!(pc.sink, "CABLE-A Input (VB-Audio Cable A)");
    assert!(!is_pc_cable("CABLE Input (VB-Audio Virtual Cable)"));
    assert!(!is_pc_cable("Atlas Voice Mic (VB-Audio Virtual Cable)"));
    assert_eq!(detect(&v(&["CABLE Output (VB-Audio Virtual Cable)"]), &v(&["CABLE Input (VB-Audio Virtual Cable)"])), None);
}

/// Hi-Fi Cable's download link is found on VB-Audio's page, and its installer is picked from the zip.
#[test]
fn hifi_cable_download_and_setup() {
    use crate::vbcable::{find_url, pick_setup, Product};
    let html = r#"<a href="https://download.vb-audio.com/Download_CABLE/VBCABLE_Driver_Pack46.zip">VB-CABLE</a>
        <a href="https://download.vb-audio.com/Download_CABLE/HiFiCableAsioBridgeSetup_v1007.zip">Hi-Fi</a>
        <a href="https://evil.example.com/HiFiCableAsioBridgeSetup_v2000.zip">bad</a>"#;
    assert_eq!(find_url(html, Product::HiFi).as_deref(), Some("https://download.vb-audio.com/Download_CABLE/HiFiCableAsioBridgeSetup_v1007.zip"));
    assert_eq!(find_url(html, Product::Cable).as_deref(), Some("https://download.vb-audio.com/Download_CABLE/VBCABLE_Driver_Pack46.zip"));
    let p = |v: &[&str]| v.iter().map(std::path::PathBuf::from).collect::<Vec<_>>();
    assert_eq!(pick_setup(&p(&["x/readme.txt", "x/HiFiCableAsioBridgeSetup.exe"]), Product::HiFi), Some("x/HiFiCableAsioBridgeSetup.exe".into()));
    assert_eq!(pick_setup(&p(&["x/Setup.exe", "x/Setup_x64.exe"]), Product::HiFi), Some("x/Setup_x64.exe".into()));
    assert_eq!(pick_setup(&p(&["x/VBCABLE_Setup.exe", "x/VBCABLE_Setup_x64.exe"]), Product::Cable), Some("x/VBCABLE_Setup_x64.exe".into()));
    assert_eq!(pick_setup(&p(&["x/readme.txt"]), Product::HiFi), None);
}

/// Turning PC audio on: remembers the old speakers, adds the "PC audio" input
/// (heard in the Monitor mix), or switches an old "All PC sound" input over.
#[test]
fn pc_audio_turn_on_settings() {
    use crate::config::*;
    let pc = crate::pcaudio::PcCable { sink: "Hi-Fi Cable Input (VB-Audio Hi-Fi Cable)".into(), capture: "Hi-Fi Cable Output (VB-Audio Hi-Fi Cable)".into(), renamed: false };
    let mut cfg = NodeConfig::default();
    crate::app::apply_pc_audio(&mut cfg, &pc, Some("Headphones (USB Audio)".into()));
    assert_eq!(cfg.pc_audio_sink.as_deref(), Some(pc.sink.as_str()));
    assert_eq!(cfg.pc_audio_prev.as_deref(), Some("Headphones (USB Audio)"));
    let c = cfg.channels.iter().find(|c| c.device == pc.capture).expect("PC audio input");
    assert_eq!(c.name, "PC audio");
    assert!(c.settings.to_monitor && c.settings.to_stream && !c.settings.to_voice);
    // Again: no duplicate
    crate::app::apply_pc_audio(&mut cfg, &pc, None);
    assert_eq!(cfg.channels.iter().filter(|c| c.device == pc.capture).count(), 1);
    assert_eq!(cfg.pc_audio_prev.as_deref(), Some("Headphones (USB Audio)"), "kept");
    // An old loopback "All PC sound" on the headphones becomes PC audio
    let mut cfg = NodeConfig::default();
    cfg.channels.push(ChannelConfig { id: 9, name: "All PC sound".into(), device: "Headphones (USB Audio)".into(), kind: SourceKind::Loopback, settings: ChannelSettings::default() });
    crate::app::apply_pc_audio(&mut cfg, &pc, Some("Headphones (USB Audio)".into()));
    assert_eq!(cfg.channels.len(), 1);
    assert_eq!(cfg.channels[0].name, "All PC sound");
    assert_eq!(cfg.channels[0].device, pc.capture);
    assert_eq!(cfg.channels[0].kind, SourceKind::Input);
}

/// Live: switching Windows' default speakers works (sets it to the one that's
/// already default, so nothing actually changes).
#[test]
#[ignore]
fn set_default_output_live() {
    let d = crate::winvol::default_output().expect("a default playback device");
    crate::winvol::set_default_output(&d).expect("set default");
    assert_eq!(crate::winvol::default_output(), Some(d.clone()));
    println!("default output is still {d}");
}

/// No volume goes above the normal level (0 dB): boosted levels saved by older
/// versions come down to 0 dB, and quieter ones are kept as they are.
#[test]
fn volumes_never_boost_above_normal() {
    use crate::config::*;
    let mut cfg = NodeConfig::default();
    let mut s = ChannelSettings::default();
    s.gain_db = 9.0;
    s.mon_db = 12.0;
    s.stream_db = -6.0;
    s.voice_db = 3.0;
    cfg.channels.push(ChannelConfig { id: 1, name: "Game".into(), device: "Dev".into(), kind: SourceKind::Input, settings: s });
    cfg.masters.mon_db = 6.0;
    cfg.masters.stream_db = -3.0;
    let mut m = CustomMix { id: 1, name: "Rec".into(), db: 4.0, ..Default::default() };
    m.sends.insert(send_key(1, 1), MixSend { on: true, db: 10.0 });
    cfg.mixes.push(m);
    cfg.sounds.push(Sound { id: 1, name: "Horn".into(), path: "x.mp3".into(), volume_db: 6.0 });
    cfg.migrate();
    let c = &cfg.channels[0].settings;
    assert_eq!((c.gain_db, c.mon_db, c.stream_db, c.voice_db), (0.0, 0.0, -6.0, 0.0));
    assert_eq!((cfg.masters.mon_db, cfg.masters.stream_db), (0.0, -3.0));
    assert_eq!(cfg.mixes[0].db, 0.0);
    assert_eq!(cfg.mixes[0].sends.values().next().unwrap().db, 0.0);
    assert_eq!(cfg.sounds[0].volume_db, 0.0);
    assert_eq!(VOL_MAX_DB, 0.0);
}

#[test]
fn stale_audio_connection_is_noticed() {
    let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
    let fresh = (s(&["Microphone (FIFINE K669)"]), s(&["Headphones (USB Audio)", "Atlas Voice PC Audio (VB-Audio Hi-Fi Cable)"]));
    // cpal sees nothing while Windows has devices: stale.
    assert!(crate::engine::stale_list(&(vec![], vec![]), &fresh));
    // cpal missing one output: stale.
    assert!(crate::engine::stale_list(&(s(&["Microphone (FIFINE K669)"]), s(&["Headphones (USB Audio)"])), &fresh));
    // Same devices (even renumbered by Windows): fine.
    assert!(!crate::engine::stale_list(&(s(&["Microphone (2- FIFINE K669)"]), s(&["Headphones (USB Audio)", "Atlas Voice PC Audio (VB-Audio Hi-Fi Cable)"])), &fresh));
    // Windows itself has nothing: not cpal's fault.
    assert!(!crate::engine::stale_list(&(vec![], vec![]), &(vec![], vec![])));
}

#[test]
fn restart_passes_the_same_arguments() {
    let a = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
    assert_eq!(crate::selfheal::restart_args(&a(&["--profile", "b"]), 42), a(&["--profile", "b", "--wait-pid", "42"]));
    assert_eq!(crate::selfheal::restart_args(&a(&["--wait-pid", "7", "--headless"]), 9), a(&["--headless", "--wait-pid", "9"]));
}

#[test]
fn guarded_calls_survive_failures() {
    // A failure inside a guarded call (like Windows' audio code failing) gives the fallback, not a crash.
    let v: Vec<u8> = crate::crash::guarded(vec![1, 2], || panic!("audio service went away"));
    assert_eq!(v, vec![1, 2]);
    assert_eq!(crate::crash::guarded(0, || 7), 7);
}

#[cfg(windows)]
#[test]
fn memory_reading_works() {
    // The memory check (memwatch.rs) can read this process's own memory, handles and threads.
    let m = crate::memwatch::read().expect("memory reading");
    assert!(m.private_mb < 100_000 && m.threads >= 1 && m.handles > 0);
}

#[cfg(windows)]
#[test]
fn device_state_for_a_missing_device_is_none() {
    // Asking for a device that doesn't exist neither crashes nor caches anything.
    assert!(crate::winvol::state("No Such Device Atlas Test", false).is_none());
}

// ---- 0.7.7 bug fixes ----

fn chan(id: u32, name: &str) -> ChannelConfig {
    ChannelConfig { id, name: name.into(), device: format!("Microphone ({name})"), kind: SourceKind::Input, settings: ChannelSettings::default() }
}

#[test]
fn window_edit_keeps_a_hotkey_mute_made_meanwhile() {
    // The window moves the mic's fader while a hotkey mutes the mic in the same moment: both changes stay.
    let mut base = NodeConfig::default();
    base.channels = vec![chan(1, "Mic"), chan(2, "Game")];
    let mut mine = base.clone();
    mine.channels[0].settings.gain_db = -6.0;
    let mut theirs = base.clone();
    theirs.channels[0].settings.muted = true;
    theirs.masters.voice_mute = true;
    let m = crate::config::merge3(&base, &mine, &theirs);
    assert_eq!(m.channels[0].settings.gain_db, -6.0);
    assert!(m.channels[0].settings.muted);
    assert!(m.masters.voice_mute);
}

#[test]
fn window_reorder_and_remote_remove_merge_by_id() {
    let mut base = NodeConfig::default();
    base.channels = vec![chan(1, "Mic"), chan(2, "Game"), chan(3, "Music")];
    // The window drags Music to the top; meanwhile the Stream Deck mutes Game.
    let mut mine = base.clone();
    let music = mine.channels.remove(2);
    mine.channels.insert(0, music);
    let mut theirs = base.clone();
    theirs.channels[1].settings.muted = true;
    let m = crate::config::merge3(&base, &mine, &theirs);
    let names: Vec<&str> = m.channels.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["Music", "Mic", "Game"]);
    assert!(m.channels[2].settings.muted, "Game's mute must survive the reorder");
    assert!(!m.channels[0].settings.muted && !m.channels[1].settings.muted);
    // The other PC removed an input while the window changed a fader on another one: the removal stays.
    let mut mine = base.clone();
    mine.channels[0].settings.gain_db = -3.0;
    let mut theirs = base.clone();
    theirs.channels.retain(|c| c.id != 2);
    let m = crate::config::merge3(&base, &mine, &theirs);
    assert_eq!(m.channels.iter().map(|c| c.id).collect::<Vec<_>>(), [1, 3]);
    assert_eq!(m.channels[0].settings.gain_db, -3.0);
}

#[test]
fn same_field_changed_on_both_sides_takes_the_window() {
    let base = NodeConfig::default();
    let mut mine = base.clone();
    mine.masters.mon_db = -10.0;
    let mut theirs = base.clone();
    theirs.masters.mon_db = -20.0;
    assert_eq!(crate::config::merge3(&base, &mine, &theirs).masters.mon_db, -10.0);
}

#[test]
fn damaged_settings_file_falls_back_to_the_backup() {
    let dir = std::env::temp_dir().join(format!("atlas-voice-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("AtlasVoice")).unwrap();
    let old = std::env::var("APPDATA").ok();
    std::env::set_var("APPDATA", &dir);
    let profile = "cfgtest";
    let mut cfg = crate::config::load(profile);
    cfg.node_name = "Keep Me".into();
    cfg.room_code = "secret-room".into();
    assert!(crate::config::save(profile, &cfg));
    let _ = crate::config::load(profile); // loads fine: becomes the backup
    // A power cut while saving left half a file.
    let path = crate::config::config_path(profile);
    std::fs::write(&path, "{\"node_id\": 12, \"node_na").unwrap();
    let back = crate::config::load(profile);
    assert_eq!(back.node_name, "Keep Me");
    assert_eq!(back.room_code, "secret-room");
    assert_eq!(back.node_id, cfg.node_id, "pairing id must survive");
    assert!(path.with_extension("json.broken").exists(), "the damaged file is kept");
    // No temporary file is left behind after a normal save.
    assert!(!path.with_extension("json.tmp").exists());
    match old {
        Some(v) => std::env::set_var("APPDATA", v),
        None => std::env::remove_var("APPDATA"),
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn vb_cable_link_found_even_with_plain_mentions_after_it() {
    let html = r#"<a href="https://download.vb-audio.com/Download_CABLE/VBCABLE_Driver_Pack45.zip">Download</a> ... VBCABLE_Driver_Pack45 is the latest"#;
    assert_eq!(crate::vbcable::find_zip_url(html).as_deref(), Some("https://download.vb-audio.com/Download_CABLE/VBCABLE_Driver_Pack45.zip"));
}

#[test]
fn denormals_are_flushed_on_the_audio_thread() {
    let t = std::thread::spawn(|| {
        crate::audio::flush_denormals();
        let tiny = std::hint::black_box(f32::MIN_POSITIVE);
        std::hint::black_box(tiny * 0.5)
    });
    assert_eq!(t.join().unwrap(), 0.0);
}

// ---- All PC sound leaves out the mixer's apps ----

fn procs(list: &[(u32, u32, &str)]) -> Vec<crate::appcapture::Proc> {
    list.iter().map(|&(pid, parent, exe)| crate::appcapture::Proc { pid, parent, exe: exe.into() }).collect()
}

#[test]
fn all_pc_sound_skips_apps_in_the_mixer() {
    use std::collections::HashSet;
    // explorer started Atlas Voice, Discord, Chrome and Steam; Steam started a game; Chrome plays from a child.
    let ps = procs(&[
        (4, 0, "System"),
        (100, 4, "explorer.exe"),
        (200, 100, "AtlasVoice.exe"),
        (300, 100, "Discord.exe"),
        (301, 300, "Discord.exe"),   // Discord's voice process
        (400, 100, "chrome.exe"),
        (401, 400, "chrome.exe"),    // Chrome's audio process
        (500, 100, "steam.exe"),
        (501, 500, "GTA5.exe"),
        (600, 4, "Spotify.exe"),
    ]);
    let audio: HashSet<u32> = [100, 301, 401, 500, 501, 600].into_iter().collect();
    let apps = vec!["discord.exe".to_string(), "gta5.exe".to_string()];
    let roots = crate::appcapture::plan_roots(&ps, &audio, &apps, 200);
    // Chrome's audio and Spotify are recorded. Discord and the game have their own rows. explorer (it started Atlas
    // Voice) and Steam (it started the game) can't be recorded without doubling, so they're left out.
    let got: HashSet<u32> = roots.into_iter().collect();
    assert_eq!(got, [401, 600].into_iter().collect::<HashSet<u32>>());
}

#[test]
fn all_pc_sound_records_a_parent_once_with_its_children() {
    use std::collections::HashSet;
    let ps = procs(&[(10, 0, "launcher.exe"), (11, 10, "game.exe"), (12, 10, "overlay.exe"), (20, 0, "AtlasVoice.exe")]);
    let audio: HashSet<u32> = [10, 11, 12].into_iter().collect();
    let roots = crate::appcapture::plan_roots(&ps, &audio, &["spotify.exe".to_string()], 20);
    assert_eq!(roots, vec![10], "the launcher's recording already has the game and overlay in it");
    // Never records Atlas Voice itself, even if Windows lists a session for it.
    let audio: HashSet<u32> = [20].into_iter().collect();
    assert!(crate::appcapture::plan_roots(&ps, &audio, &["spotify.exe".to_string()], 20).is_empty());
}

#[test]
fn mixer_app_names_for_all_pc_sound() {
    let mut cfg = NodeConfig::default();
    cfg.channels = vec![chan(1, "Mic"), chan(2, "Discord"), chan(3, "All")];
    cfg.channels[1].device = "@app:Discord.exe".into();
    cfg.channels[2].device = "@app:*".into();
    assert_eq!(crate::appcapture::app_exes(&cfg.channels), vec!["discord.exe".to_string()]);
}
