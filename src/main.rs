#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod approute;
mod vbcable;
mod vmic;
mod winvol;
mod appcapture;
mod audio;
mod basic;
mod codec;
mod config;
mod crypto;
mod control;
mod dsp;
mod engine;
mod icons;
mod filepick;
mod hotkeys;
mod nat;
mod pcaudio;
mod selfheal;
mod crash;
mod memwatch;
mod lowcap;
mod net;
mod protocol;
mod redraw;
mod shared;
mod sounds;
mod theme;
mod glyph;
mod updater;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_ui;

use std::sync::Arc;

/// The window's GPU connection, so a frame Windows refuses can still be sent and cleaned up (on_surface_error).
static GPU: std::sync::OnceLock<eframe::egui_wgpu::RenderState> = std::sync::OnceLock::new();

#[cfg(windows)]
#[link(name = "winmm")]
extern "system" {
    fn timeBeginPeriod(u: u32) -> u32;
}

fn main() -> anyhow::Result<()> {
    // Helper run by Atlas Voice itself: give one app its own playback device (approute.rs). Handled before the
    // crash handler is installed, so a failure here only ends this helper and never reopens anything.
    {
        let args: Vec<String> = std::env::args().collect();
        if args.iter().any(|a| a == "--route-app") {
            std::process::exit(approute::helper_main(&args));
        }
    }
    // 1 ms timer resolution so the audio engine thread wakes up on time.
    #[cfg(windows)]
    unsafe {
        timeBeginPeriod(1);
    }
    audio::no_background_throttle();
    crash::install();

    // `--profile <name>` lets you run two copies on one PC for testing.
    // `--headless` runs audio + network + Stream Deck control with no window.
    let mut profile = "default".to_string();
    let mut headless = false;
    let args: Vec<String> = std::env::args().collect();
    // Run elevated by the window to rename VB-Cable to "Atlas Voice Mic", then quit.
    if args.iter().any(|a| a == "--rename-pcaudio") {
        let code = match winvol::rename_devices(winvol::Rename::PcAudio) {
            Ok(n) if n > 0 => 0,
            _ => 1,
        };
        std::process::exit(code);
    }
    // Run as admin by the window's "Repair Windows audio" button: restart Windows' audio services.
    if args.iter().any(|a| a == "--repair-audio") {
        std::process::exit(selfheal::repair_audio_services());
    }
    // Used by Atlas Voice itself: a fresh process's view of the audio devices (to spot a stale one).
    if args.iter().any(|a| a == "--list-devices") {
        use std::io::Write;
        let (ins, outs) = audio::list_devices();
        let mut o = std::io::stdout();
        for d in ins { let _ = writeln!(o, "in\t{d}"); }
        for d in outs { let _ = writeln!(o, "out\t{d}"); }
        let _ = o.flush();
        std::process::exit(0);
    }
    if args.iter().any(|a| a == "--rename-vmic") {
        let code = match winvol::rename_cable() {
            Ok(n) if n > 0 => 0,
            _ => 1,
        };
        std::process::exit(code);
    }
    // Restarted by Atlas Voice itself (stale audio connection): let the old copy finish exiting first.
    if let Some(p) = args.iter().position(|a| a == "--wait-pid").and_then(|i| args.get(i + 1)).and_then(|v| v.parse::<u32>().ok()) {
        selfheal::wait_for(p);
    }
    let mut i = 1;
    while i < args.len() {
        if args[i] == "--wait-pid" {
            i += 2;
            continue;
        }
        if args[i] == "--profile" && i + 1 < args.len() {
            profile = args[i + 1].clone();
            i += 1;
        } else if args[i] == "--headless" {
            headless = true;
        }
        i += 1;
    }

    let cfg = config::load(&profile);
    // PC audio was on when Atlas Voice last closed (it gave Windows its speakers back then): route PC sound
    // through Atlas Voice again.
    pcaudio::take_over(&cfg);
    let (socket, port) = net::bind_data_socket(cfg.data_port)?;
    let shared = Arc::new(shared::Shared::new(profile.clone(), cfg, socket, port));
    crash::set_shared(shared.clone());
    memwatch::start();

    net::spawn(shared.clone());
    engine::spawn(shared.clone());
    control::spawn(shared.clone());
    hotkeys::spawn(shared.clone());
    updater::spawn(shared.clone());
    approute::spawn(shared.clone());

    if headless {
        loop {
            std::thread::sleep(std::time::Duration::from_secs(1));
            shared.save();
            // An update is installing: exit cleanly.
            if shared.quit.load(std::sync::atomic::Ordering::SeqCst) {
                pcaudio::give_back(&shared::lk(&shared.cfg));
                approute::give_back_all();
                return Ok(());
            }
        }
    }

    let title = if profile == "default" {
        "Atlas Voice".to_string()
    } else {
        format!("Atlas Voice — {profile}")
    };
    let options = eframe::NativeOptions {
        renderer: eframe::Renderer::Wgpu,
        // Prefer the power-saving GPU (integrated graphics) and wait for vsync:
        // the mixer doesn't need a gaming GPU's power.
        // Small GPU memory blocks: by default the GPU library (Vulkan here) sets aside big blocks at a time, and
        // on integrated graphics that comes out of your RAM. The mixer's window needs a few MB.
        wgpu_options: eframe::egui_wgpu::WgpuConfiguration {
            power_preference: eframe::wgpu::PowerPreference::LowPower,
            device_descriptor: std::sync::Arc::new(|adapter| {
                let base = if adapter.get_info().backend == eframe::wgpu::Backend::Gl {
                    eframe::wgpu::Limits::downlevel_webgl2_defaults()
                } else {
                    eframe::wgpu::Limits::default()
                };
                eframe::wgpu::DeviceDescriptor {
                    label: Some("Atlas Voice"),
                    required_features: eframe::wgpu::Features::default(),
                    required_limits: eframe::wgpu::Limits { max_texture_dimension_2d: 8192, ..base },
                    memory_hints: eframe::wgpu::MemoryHints::MemoryUsage,
                }
            }),
            // A frame Windows won't take (always the case while the window is minimized): egui has already
            // uploaded the whole mixer for it, and then skips it without sending anything to the GPU. Those
            // uploads waited in memory for a frame that never came, once a second, for as long as the window
            // stayed minimized: 14 GB after a long stream. Send them anyway (they only fill egui's own buffers,
            // which the next frame overwrites) so the GPU library can free them.
            on_surface_error: std::sync::Arc::new(|_err| {
                if let Some(gpu) = GPU.get() {
                    gpu.queue.submit(std::iter::empty());
                    gpu.device.poll(eframe::wgpu::Maintain::Poll);
                }
                eframe::egui_wgpu::SurfaceErrorAction::SkipFrame
            }),
            ..Default::default()
        },
        viewport: eframe::egui::ViewportBuilder::default()
            .with_inner_size([1360.0, 860.0])
            .with_min_inner_size([980.0, 600.0])
            .with_icon(eframe::egui::IconData {
                rgba: app::ICON_RGBA.to_vec(),
                width: app::ICON_SIZE,
                height: app::ICON_SIZE,
            }),
        ..Default::default()
    };
    let sh2 = shared.clone();
    let result = eframe::run_native(
        &title,
        options,
        Box::new(move |cc| {
            if let Some(gpu) = &cc.wgpu_render_state {
                let _ = GPU.set(gpu.clone());
            }
            Ok(Box::new(app::DuoApp::new(shared)))
        }),
    );
    // However the window ended: never leave Windows playing into the PC audio cable with nobody listening, and
    // give the apps Atlas Voice sent to your headphones back to the Windows default.
    pcaudio::give_back(&shared::lk(&sh2.cfg));
    approute::give_back_all();
    if let Err(e) = &result {
        // No console in the release build: without this the app would just vanish.
        show_error(&format!(
            "Atlas Voice couldn't open its window.

{e}

This usually means the graphics driver is missing or too old (Atlas Voice needs DirectX 12 or Vulkan), or the PC is being used over Remote Desktop. Update your graphics driver from NVIDIA, AMD or Intel and try again."
        ));
    }
    result.map_err(|e| anyhow::anyhow!("{e}"))
}

/// A plain Windows message box (works before any window exists).
fn show_error(msg: &str) {
    #[cfg(windows)]
    {
        use windows::core::HSTRING;
        use windows::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK};
        unsafe {
            MessageBoxW(None, &HSTRING::from(msg), &HSTRING::from("Atlas Voice"), MB_OK | MB_ICONERROR);
        }
    }
    #[cfg(not(windows))]
    eprintln!("{msg}");
}
