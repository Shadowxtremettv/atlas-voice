//! The Atlas Voice window (egui), styled like the Atlas dashboard.

use crate::audio::list_devices;
use crate::config::*;
use crate::net::local_ip;
use crate::protocol::ControlMsg;
use crate::shared::{lk, PeerState, Shared};
use crate::glyph;
use crate::theme::{self, Tone, ACCENT, BAD, FAINT, GAMING, GOOD, INK, LINE, MUTED, PANEL2, STREAMING, WARN};
use crate::sounds::SoundCmd;
use crate::updater::{self, Status};
use std::sync::atomic::AtomicBool;
use std::sync::Mutex;
use eframe::egui::{self, Color32, Margin, RichText, Rounding, Stroke, Vec2};
use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const EMBLEM_RGBA: &[u8] = include_bytes!("../assets/emblem96.rgba");
pub const EMBLEM_SIZE: u32 = 96;
/// The Atlas Voice app icon (window and taskbar), separate from the Atlas emblem.
pub const ICON_RGBA: &[u8] = include_bytes!("../assets/icon96.rgba");
pub const ICON_SIZE: u32 = 96;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Page {
    Mixer,
    Mic,
    SoundPads,
    VirtualCable,
    Setup,
    Pairing,
    Hotkeys,
    StreamDeck,
    Updates,
}

impl Page {
    const ALL: [Page; 9] = [Page::Mixer, Page::Mic, Page::SoundPads, Page::VirtualCable, Page::Setup, Page::Pairing, Page::Hotkeys, Page::StreamDeck, Page::Updates];
    fn icon(self) -> glyph::Icon {
        use glyph::Icon as I;
        match self {
            Page::Mixer => I::Sliders,
            Page::Mic => I::Mic,
            Page::SoundPads => I::Note,
            Page::VirtualCable => I::Plug,
            Page::Setup => I::Route,
            Page::Pairing => I::Link,
            Page::Hotkeys => I::Keyboard,
            Page::StreamDeck => I::Grid,
            Page::Updates => I::Refresh,
        }
    }
    fn name(self) -> &'static str {
        match self {
            Page::Mixer => "Mixer",
            Page::Mic => "Mic",
            Page::SoundPads => "Sound Pads",
            Page::VirtualCable => "Virtual Audio Cable Setup",
            Page::Setup => "Sources & outputs",
            Page::Pairing => "Pairing",
            Page::Hotkeys => "Hotkeys",
            Page::StreamDeck => "Stream Deck",
            Page::Updates => "Updates",
        }
    }
    fn subtitle(self) -> &'static str {
        match self {
            Page::Mixer => "Every input on both PCs, with its own level in each mix.",
            Page::Mic => "Your mic: level, noise cancellation, effects and tone.",
            Page::SoundPads => "Clips you can play into your stream and voice chat.",
            Page::VirtualCable => "A virtual mic for Discord and games, and a virtual speaker that brings all your PC sound into Atlas Voice.",
            Page::Setup => "Your headphones, virtual mic and every input.",
            Page::Pairing => "Link this PC with your other PC, at home or over the internet.",
            Page::Hotkeys => "Keyboard shortcuts that work anywhere, even in a game.",
            Page::StreamDeck => "Control Atlas Voice from your Stream Deck keys and dials.",
            Page::Updates => "Atlas Voice checks for new versions by itself while it runs.",
        }
    }
}

/// Read-only snapshot of shared state for one frame.
struct View {
    peer: Option<PeerState>,
    meters: HashMap<(u64, u32), f32>,
    chan_errors: HashMap<u32, String>,
    out_errors: HashMap<String, String>,
}

pub struct DuoApp {
    sh: Arc<Shared>,
    pub inputs: Vec<String>,
    pub outputs: Vec<String>,
    new_kind: SourceKind,
    new_dev: Option<String>,
    new_name: String,
    new_is_mic: bool,
    /// "An app" chosen as the new input's kind, and the open apps.
    new_app: bool,
    apps: Vec<String>,
    saved_version: u64,
    last_change: Instant,
    ip: String,
    /// Index of the hotkey whose combo is being recorded.
    capturing: Option<usize>,
    /// Custom mix whose settings panel is open, and the input asking "Remove?".
    editing_mix: Option<MixSlot>,
    /// The "New mix" window: (name, output device) while it's open.
    pub new_mix: Option<(String, Option<String>)>,
    /// Effect to return to when the voice changer is switched back on.
    prev_effect: EffectKind,
    /// Set when this is the first run after an update: the old version.
    updated_from: Option<String>,
    /// Set when the last update didn't install: (version, reason from the log).
    update_failed: Option<(String, String)>,
    /// Windows level/mute/peak per (device name, is recording), refreshed a few times a second.
    vol_cache: HashMap<(String, bool), (Instant, Option<crate::winvol::DevState>)>,
    /// Last result of a virtual-mic action (rename etc.).
    vmic_msg: Option<(String, Tone)>,
    rate_cache: HashMap<(String, bool), (Instant, Option<u32>)>,
    /// One-click VB-Cable install progress, and when the device list was last re-read.
    vb_progress: crate::vbcable::Progress,
    vb_last_scan: Instant,
    /// For the bandwidth readout: last sample (time, bytes sent, bytes received) and the rate.
    net_sample: (Instant, u64, u64),
    net_rate: (f64, f64),
    /// Device list re-read in the background every few seconds (hot-plugged capture cards).
    dev_watch: Arc<Mutex<Option<(Vec<String>, Vec<String>)>>>,
    /// Real app icons by exe name (None = not found; retried after a while).
    icon_cache: HashMap<String, (Instant, Option<egui::TextureHandle>)>,
    /// "Found your capture card" message.
    auto_msg: Option<String>,
    /// After the rename prompt: re-read device names a few times.
    rename_pending: Option<Instant>,
    /// "Atlas Voice PC Audio": installer progress, message, rename wait, and
    /// Windows' default speakers (checked every few seconds on that page).
    pc_progress: crate::vbcable::Progress,
    pc_msg: Option<(String, Tone)>,
    pc_rename_pending: Option<Instant>,
    pc_default: (Instant, Option<String>),
    confirm_remove: Option<(u64, u32)>,
    /// Input being dragged up/down in the mixer (its channel id).
    drag_row: Option<u32>,
    /// Mix whose header is asking "Delete this mix?".
    confirm_mix: Option<MixSlot>,
    /// Where each input on this PC was drawn last frame (used by tests).
    pub mixer_rows: Vec<(u32, egui::Rect)>,
    /// Where each mix header was drawn last frame (used by tests).
    pub mixer_headers: Vec<(MixSlot, egui::Rect)>,
    pub page: Page,
    styled: bool,
    emblem: Option<egui::TextureHandle>,
    /// Tells the redraw watcher (redraw.rs) whether the window is in front, behind another app or minimized.
    redraw: Option<Arc<std::sync::atomic::AtomicU8>>,
    /// Input whose settings panel is open on the Mixer page.
    selected: Option<(u64, u32)>,
    /// Result of the "Add sound" file dialog, and whether it's open.
    picked: Arc<Mutex<Option<String>>>,
    picking: Arc<AtomicBool>,
    /// Text of the "other PC's code" box before it's accepted.
    code_input: String,
}

impl DuoApp {
    pub fn new(sh: Arc<Shared>) -> Self {
        let (inputs, outputs) = list_devices();
        // Atlas Voice Mic driver installed and no virtual mic chosen yet: use it.
        if let Some(feed) = atlas_feed(&outputs) {
            if lk(&sh.cfg).outputs.voice.is_none() {
                lk(&sh.cfg).outputs.voice = Some(feed);
                sh.bump();
            }
        }
        let has_sources = !lk(&sh.cfg).channels.is_empty();
        // First run after an update? Remember it so the window can say so.
        let last = lk(&sh.cfg).last_version.clone();
        // Settings from before 0.5 have no version saved: if they already have
        // inputs, this is still an update (old version unknown).
        let had_setup = lk(&sh.cfg).channels.iter().any(|c| c.device != SOUNDBOARD_DEV);
        let updated_from = if !last.is_empty() && last != updater::CURRENT { Some(last) } else if last.is_empty() && had_setup { Some(String::new()) } else { None };
        if lk(&sh.cfg).last_version != updater::CURRENT {
            lk(&sh.cfg).last_version = updater::CURRENT.to_string();
            sh.save();
        }
        // An update was attempted but we're still on the old version: it failed.
        let attempt = lk(&sh.cfg).update_attempt.clone();
        let update_failed = if !attempt.is_empty() && attempt != updater::CURRENT { Some((attempt.clone(), updater::last_install_error())) } else { None };
        if !attempt.is_empty() {
            let mut c = lk(&sh.cfg);
            c.update_attempt.clear();
            if update_failed.is_some() {
                c.skip_auto_version = attempt;
            }
            drop(c);
            sh.save();
        }
        let saved_version = sh.version();
        Self {
            sh,
            inputs,
            outputs,
            new_kind: SourceKind::Input,
            new_dev: None,
            new_name: String::new(),
            new_is_mic: true,
            new_app: true,
            apps: crate::appcapture::running_apps(),
            saved_version,
            last_change: Instant::now(),
            ip: local_ip().map(|i| i.to_string()).unwrap_or_else(|| "?".into()),
            capturing: None,
            editing_mix: None,
            new_mix: None,
            prev_effect: EffectKind::Deep,
            updated_from,
            update_failed,
            vol_cache: HashMap::new(),
            vmic_msg: None,
            rate_cache: HashMap::new(),
            vb_progress: Arc::new(Mutex::new(crate::vbcable::Step::Idle)),
            vb_last_scan: Instant::now(),
            net_sample: (Instant::now(), 0, 0),
            net_rate: (0.0, 0.0),
            dev_watch: {
                let w: Arc<Mutex<Option<(Vec<String>, Vec<String>)>>> = Arc::new(Mutex::new(None));
                let w2 = w.clone();
                std::thread::Builder::new()
                    .name("device-watch".into())
                    .spawn(move || loop {
                        std::thread::sleep(Duration::from_secs(5));
                        let l = list_devices();
                        *lk(&w2) = Some(l);
                    })
                    .ok();
                w
            },
            icon_cache: HashMap::new(),
            auto_msg: None,
            rename_pending: None,
            pc_progress: Arc::new(Mutex::new(crate::vbcable::Step::Idle)),
            pc_msg: None,
            pc_rename_pending: None,
            pc_default: (Instant::now() - Duration::from_secs(60), None),
            confirm_remove: None,
            drag_row: None,
            confirm_mix: None,
            mixer_rows: Vec::new(),
            mixer_headers: Vec::new(),
            page: if has_sources { Page::Mixer } else { Page::Setup },
            styled: false,
            emblem: None,
            redraw: None,
            selected: None,
            picked: Arc::new(Mutex::new(None)),
            picking: Arc::new(AtomicBool::new(false)),
            code_input: String::new(),
        }
    }

    /// Draws one frame. Separate from eframe so tests can render it.
    pub fn frame(&mut self, ctx: &egui::Context) {
        // An update is installing: close the window normally so the installer
        // can replace the files.
        if self.sh.quit.load(Ordering::SeqCst) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        if !self.styled {
            // New fonts take effect on the NEXT frame; drawing with them now would panic.
            theme::apply(ctx);
            self.styled = true;
            ctx.request_repaint();
            return;
        }
        if self.emblem.is_none() {
            let img = egui::ColorImage::from_rgba_unmultiplied([EMBLEM_SIZE as usize; 2], EMBLEM_RGBA);
            self.emblem = Some(ctx.load_texture("emblem", img, egui::TextureOptions::LINEAR));
        }
        // Redraw only when something on screen changes (redraw.rs): a separate thread watches the meters and
        // settings, plus a slow check here for everything else, and once a second when minimized (still enough to
        // notice an update or a quit request).
        let minimized = ctx.input(|i| i.viewport().minimized.unwrap_or(false));
        let in_front = ctx.input(|i| i.viewport().focused.unwrap_or(true) || i.pointer.has_pointer());
        let state = if minimized {
            crate::redraw::HIDDEN
        } else if in_front {
            crate::redraw::SHOWN
        } else {
            crate::redraw::BEHIND
        };
        self.redraw.get_or_insert_with(|| crate::redraw::spawn(self.sh.clone(), ctx.clone())).store(state, Ordering::Relaxed);
        ctx.request_repaint_after(if minimized { Duration::from_secs(1) } else { crate::redraw::FALLBACK });

        let orig = lk(&self.sh.cfg).clone();
        let mut cfg = orig.clone();

        // Fresh device list from the background watcher (capture card plugged in, etc.).
        if let Some((i, o)) = lk(&self.dev_watch).take() {
            if i != self.inputs || o != self.outputs {
                self.inputs = i;
                self.outputs = o;
            }
        }
        // Older versions mistook virtual devices like "Elgato Sound Capture" for
        // the capture card; drop those auto-added rows so the real card replaces them.
        cfg.channels.retain(|c| !(c.name == "Game (capture card)" && c.kind == SourceKind::Input && !crate::audio::is_capture_card(&c.device)));
        // A capture card (PS5, Xbox, Switch via HDMI) that isn't in the mixer yet: add it.
        let new_cards: Vec<String> = self
            .inputs
            .iter()
            .filter(|d| crate::audio::is_capture_card(d) && !cfg.channels.iter().any(|c| &c.device == *d) && !cfg.auto_dismissed.contains(d))
            .cloned()
            .collect();
        for card in new_cards {
            add_input(&mut cfg, card.clone(), "Game (capture card)", SourceKind::Input, false);
            self.auto_msg = Some(format!("Found your capture card ({}) and added it as \"Game (capture card)\". It goes to your stream; turn on Monitor if you want to hear it here.", short_dev(&card)));
        }
        let view = View {
            peer: lk(&self.sh.peer).clone(),
            meters: lk(&self.sh.meters).clone(),
            chan_errors: lk(&self.sh.chan_errors).clone(),
            out_errors: lk(&self.sh.output_errors).clone(),
        };
        let mut remote_edits: Vec<(u32, ChannelSettings)> = Vec::new();

        self.keyboard(ctx, &mut cfg, &view, &mut remote_edits);

        egui::SidePanel::left("nav")
            .exact_width(256.0)
            .resizable(false)
            .frame(egui::Frame::none().fill(theme::DEEP).inner_margin(Margin::same(14.0)).stroke(Stroke::new(1.0_f32, LINE)))
            .show(ctx, |ui| self.sidebar(ui, &cfg, &view));

        egui::TopBottomPanel::top("header")
            .frame(
                egui::Frame::none()
                    .fill(theme::NIGHT)
                    .inner_margin(Margin { left: 24.0, right: 24.0, top: 16.0, bottom: 12.0 })
                    .stroke(Stroke::new(1.0_f32, LINE)),
            )
            .show(ctx, |ui| self.header(ui, &cfg, &view));

        egui::CentralPanel::default()
            .frame(egui::Frame::none().fill(theme::NIGHT).inner_margin(Margin::same(24.0)))
            .show(ctx, |ui| {
                // Just updated: say so, so it's clear the new version is running.
                if let Some(from) = self.updated_from.clone() {
                    let was = if from.is_empty() { String::new() } else { format!(" (was v{from})") };
                    if theme::notice_dismiss(ui, Tone::Good, &format!("Atlas Voice updated to v{}{was}. Your settings were kept.", updater::CURRENT)) {
                        self.updated_from = None;
                    }
                    ui.add_space(6.0);
                }
                // Atlas Voice is using far too much memory (memwatch.rs): offer a restart, never automatic.
                if let Some(mb) = crate::memwatch::over_limit() {
                    theme::notice(ui, Tone::Warn, &format!("Atlas Voice is using {:.1} GB of memory, far more than it should. Restarting it frees that up (it reopens in a couple of seconds). The details are saved in memory.log for Atlas.", mb as f64 / 1024.0));
                    ui.horizontal(|ui| {
                        if theme::primary(ui, "Restart Atlas Voice").clicked() {
                            crate::selfheal::restart_now(&self.sh, "you pressed Restart (memory)");
                        }
                        if ui.button("Not now").clicked() {
                            crate::memwatch::HIDE.store(true, std::sync::atomic::Ordering::Relaxed);
                        }
                    });
                    ui.add_space(6.0);
                }
                // Windows' audio engine is holding far too many handles (a leak inside Windows audio): offer Fix audio.
                if let Some(n) = crate::memwatch::audiodg_over() {
                    theme::notice(ui, Tone::Warn, &format!("Windows' audio engine (audiodg) is holding {:.1} million handles, so it uses a lot of memory and slows the PC down. Fix audio clears it (one admin prompt, sound cuts out for a few seconds):", n as f64 / 1_000_000.0));
                    ui.horizontal(|ui| {
                        if theme::primary(ui, "Fix audio").clicked() {
                            crate::memwatch::HIDE_AUDIODG.store(true, std::sync::atomic::Ordering::Relaxed);
                            crate::selfheal::repair_audio(self.sh.clone());
                        }
                        if ui.button("Not now").clicked() {
                            crate::memwatch::HIDE_AUDIODG.store(true, std::sync::atomic::Ordering::Relaxed);
                        }
                    });
                    ui.add_space(6.0);
                }
                // Devices dropped out (Windows' audio restarted or got stuck, usually after a day or more of uptime).
                // One notice, one fix: "Fix audio" runs the same steps as the PowerShell fix (only Windows Audio is
                // restarted, so nothing else disconnects), then Atlas Voice reopens. Nothing happens without a click.
                let waiting = crate::selfheal::waiting_count(&self.sh);
                let stale = crate::selfheal::stale();
                let repair_msg = crate::selfheal::repair_message();
                let hidden = crate::selfheal::HIDE_AUDIO_NOTICE.load(std::sync::atomic::Ordering::Relaxed);
                if ((waiting > 0 || stale) && !hidden) || repair_msg.is_some() {
                    if (waiting > 0 || stale) && !hidden {
                        theme::notice(ui, Tone::Warn, "Some of your audio devices dropped out. Windows' audio restarted or got stuck, which tends to happen after the PC has been on for a day or more. Fix it here, no PC restart needed:");
                        ui.horizontal(|ui| {
                            if theme::primary(ui, "Fix audio").on_hover_text("Does the same as the PowerShell fix: restarts only Windows Audio (one admin prompt), so your other devices stay connected. Then Atlas Voice reopens.").clicked() {
                                crate::selfheal::repair_audio(self.sh.clone());
                            }
                            if stale && ui.button("Just reconnect").on_hover_text("No admin prompt: only reopens Atlas Voice so it sees Windows' devices again. Enough when Windows' audio already came back by itself.").clicked() {
                                crate::selfheal::restart_now(&self.sh, "you pressed Just reconnect");
                            }
                            if ui.button("Not now").clicked() {
                                crate::selfheal::STALE.store(false, std::sync::atomic::Ordering::Relaxed);
                                crate::selfheal::HIDE_AUDIO_NOTICE.store(true, std::sync::atomic::Ordering::Relaxed);
                            }
                        });
                    }
                    if let Some(m) = &repair_msg { ui.label(RichText::new(m).color(MUTED)); }
                    ui.add_space(6.0);
                }
                // The last update didn't install: say why and offer to try again.
                if let Some((ver, why)) = self.update_failed.clone() {
                    let reason = if why.is_empty() { String::new() } else { format!(" Windows said: {why}") };
                    theme::notice(ui, Tone::Bad, &format!("The update to v{ver} didn't finish, so you're still on v{}.{reason}", updater::CURRENT));
                    ui.horizontal(|ui| {
                        if theme::primary(ui, "Try the update again").clicked() {
                            self.update_failed = None;
                            updater::request(&self.sh, updater::Cmd::Install);
                        }
                        if ui.button("Dismiss").clicked() {
                            self.update_failed = None;
                        }
                    });
                    ui.add_space(6.0);
                }
                if let Some(m) = self.auto_msg.clone() {
                    if theme::notice_dismiss(ui, Tone::Good, &m) {
                        self.auto_msg = None;
                    }
                    ui.add_space(6.0);
                }
                // Auto-install in progress
                match lk(&self.sh.update).status.clone() {
                    Status::Downloading => theme::notice(ui, Tone::Accent, "Downloading an update… Atlas Voice will restart on the new version by itself."),
                    Status::Installing => theme::notice(ui, Tone::Accent, "Installing the update… Atlas Voice reopens in a moment."),
                    _ => {}
                }
                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| match self.page {
                    Page::Mixer => self.page_mixer(ui, &mut cfg, &view, &mut remote_edits),
                    Page::Mic => self.page_basic(ui, &mut cfg, &view, &mut remote_edits),
                    Page::SoundPads => self.sound_pads(ui, &mut cfg),
                    Page::VirtualCable => {
                        self.vmic_card(ui, &mut cfg);
                        ui.add_space(10.0);
                        self.pcaudio_card(ui, &mut cfg);
                    }
                    Page::Setup => self.page_setup(ui, &mut cfg, &view),
                    Page::Pairing => self.page_pairing(ui, &mut cfg, &view),
                    Page::Hotkeys => self.page_hotkeys(ui, &mut cfg),
                    Page::StreamDeck => self.page_streamdeck(ui),
                    Page::Updates => self.page_updates(ui, &mut cfg),
                });
            });

        // A capture card the user removed shouldn't come back by itself.
        for c in &orig.channels {
            if crate::audio::is_capture_card(&c.device) && !cfg.channels.iter().any(|n| n.device == c.device) && !cfg.auto_dismissed.contains(&c.device) {
                cfg.auto_dismissed.push(c.device.clone());
            }
        }

        // ---- Apply changes ----
        if cfg != orig {
            let mut cur = lk(&self.sh.cfg);
            if *cur == orig {
                *cur = cfg;
            } else {
                // Something else changed the settings while this frame was drawn (a hotkey, the Stream Deck, the
                // other PC). Writing the window's copy back would undo that, so only what the window changed is applied.
                *cur = crate::config::merge3(&orig, &cfg, &cur);
            }
            drop(cur);
            self.sh.bump();
            self.last_change = Instant::now();
        }
        if let Some(p) = &view.peer {
            for (id, s) in remote_edits {
                self.sh.send_control(p.addr, &ControlMsg::SetChannel { target: p.node_id, chan_id: id, settings: s.clone() });
                // Show the change right away instead of waiting for their next update.
                if let Some(pp) = lk(&self.sh.peer).as_mut() {
                    if let Some(c) = pp.channels.iter_mut().find(|c| c.id == id) {
                        c.settings = s;
                    }
                }
            }
        }
        let v = self.sh.version();
        if v != self.saved_version && self.last_change.elapsed() > Duration::from_secs(1) {
            self.sh.save();
            self.saved_version = v;
        }
    }

    // ------------------------------------------------------------------ keys
    fn keyboard(&mut self, ctx: &egui::Context, cfg: &mut NodeConfig, view: &View, remote_edits: &mut Vec<(u32, ChannelSettings)>) {
        // Recording a new hotkey combo
        if let Some(idx) = self.capturing {
            let pressed = ctx.input(|inp| {
                inp.events.iter().find_map(|e| match e {
                    egui::Event::Key { key, pressed: true, modifiers, .. } => Some((*key, *modifiers)),
                    _ => None,
                })
            });
            if let Some((key, m)) = pressed {
                match key {
                    egui::Key::Escape => {}
                    egui::Key::Backspace | egui::Key::Delete if m.is_none() => {
                        if let Some(h) = cfg.hotkeys.get_mut(idx) {
                            h.combo.clear();
                        }
                    }
                    _ => {
                        let mut combo = String::new();
                        for (on, name) in [(m.ctrl, "Ctrl"), (m.alt, "Alt"), (m.shift, "Shift")] {
                            if on {
                                combo.push_str(name);
                                combo.push('+');
                            }
                        }
                        combo.push_str(key.name());
                        if let Some(h) = cfg.hotkeys.get_mut(idx) {
                            h.combo = combo;
                        }
                    }
                }
                self.capturing = None;
            }
        }
        if self.page != Page::Hotkeys {
            self.capturing = None;
        }
        self.sh.hotkeys_paused.store(self.capturing.is_some(), Ordering::SeqCst);

        // 1-9 pick an effect while the window is focused (no modifiers)
        if ctx.wants_keyboard_input() || self.capturing.is_some() {
            return;
        }
        use egui::Key::*;
        let keys = [Num1, Num2, Num3, Num4, Num5, Num6, Num7, Num8, Num9];
        for (i, k) in keys.iter().enumerate() {
            if ctx.input(|inp| inp.modifiers.is_none() && inp.key_pressed(*k)) {
                let e = EffectKind::ALL[i];
                for ch in cfg.channels.iter_mut().filter(|c| c.settings.is_mic) {
                    ch.settings.effect = e;
                }
                if let Some(p) = &view.peer {
                    for rc in p.channels.iter().filter(|c| c.settings.is_mic) {
                        let mut s = rc.settings.clone();
                        s.effect = e;
                        remote_edits.push((rc.id, s));
                    }
                }
            }
        }
    }

    // --------------------------------------------------------------- sidebar
    fn sidebar(&mut self, ui: &mut egui::Ui, cfg: &NodeConfig, view: &View) {
        // Brand
        ui.horizontal(|ui| {
            if let Some(t) = &self.emblem {
                ui.add(egui::Image::new(t).fit_to_exact_size(Vec2::splat(40.0)).rounding(Rounding::same(10.0)));
            }
            ui.vertical(|ui| {
                ui.add_space(2.0);
                ui.label(RichText::new("ATLAS").size(24.0).color(INK).family(theme::display()));
                tag(ui, "VOICE");
            });
        });
        ui.add_space(22.0);
        let _ = view;

        theme::label(ui, "Main");
        for page in [Page::Mixer, Page::Mic, Page::SoundPads, Page::VirtualCable, Page::Setup, Page::Pairing] {
            self.nav_item(ui, page, cfg);
        }
        ui.add_space(10.0);
        theme::label(ui, "Control");
        for page in [Page::Hotkeys, Page::StreamDeck] {
            self.nav_item(ui, page, cfg);
        }
        ui.add_space(10.0);
        theme::label(ui, "App");
        self.nav_item(ui, Page::Updates, cfg);

        ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
            ui.label(RichText::new(format!("Atlas Voice v{}", updater::CURRENT)).size(12.0).color(FAINT));
            ui.horizontal(|ui| {
                let (color, role) = (role_color(cfg.role), cfg.role.label());
                let (r, _) = ui.allocate_exact_size(Vec2::new(8.0, 16.0), egui::Sense::hover());
                ui.painter().circle_filled(r.center(), 3.5, color);
                ui.label(RichText::new(format!("{} · {}", cfg.node_name, role)).size(13.0).color(MUTED));
            });
        });
        let _ = Page::ALL;
    }

    fn nav_item(&mut self, ui: &mut egui::Ui, page: Page, _cfg: &NodeConfig) {
        let selected = self.page == page;
        let badge = match page {
            Page::Updates if matches!(lk(&self.sh.update).status, Status::Available(_)) => Some(("NEW", Tone::Accent)),
            Page::Hotkeys if !lk(&self.sh.hotkey_errors).is_empty() => Some(("!", Tone::Warn)),
            _ => None,
        };
        let desired = Vec2::new(ui.available_width(), 34.0);
        let (rect, resp) = ui.allocate_exact_size(desired, egui::Sense::click());
        let fill = if selected {
            theme::PANEL
        } else if resp.hovered() {
            PANEL2
        } else {
            Color32::TRANSPARENT
        };
        let p = ui.painter();
        p.rect_filled(rect, Rounding::same(6.0), fill);
        if selected {
            p.rect_filled(egui::Rect::from_min_size(rect.min + Vec2::new(0.0, 8.0), Vec2::new(2.0, rect.height() - 16.0)), Rounding::same(1.0), ACCENT);
        }
        let color = if selected { INK } else { MUTED };
        let ir = egui::Rect::from_center_size(rect.left_center() + Vec2::new(20.0, 0.0), Vec2::splat(16.0));
        glyph::paint(p, ir, page.icon(), if selected { ACCENT } else { FAINT });
        let font = if selected { egui::FontId::new(14.5, theme::semibold()) } else { egui::FontId::proportional(14.5) };
        p.text(rect.left_center() + Vec2::new(40.0, 0.0), egui::Align2::LEFT_CENTER, page.name(), font, color);
        if let Some((text, tone)) = badge {
            // A small dot; the hover text says what it is.
            let c = if tone == Tone::Accent { ACCENT } else { WARN };
            p.circle_filled(rect.right_center() - Vec2::new(14.0, 0.0), 3.5, c);
            let _ = text;
        }
        let resp = match badge {
            Some(("NEW", _)) => resp.on_hover_text("An update is ready"),
            Some(_) => resp.on_hover_text("Needs a look"),
            None => resp,
        };
        if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
            self.page = page;
        }
    }

    // ---------------------------------------------------------------- header
    fn header(&mut self, ui: &mut egui::Ui, _cfg: &NodeConfig, view: &View) {
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.label(RichText::new(self.page.name()).size(22.0).color(INK).family(theme::semibold()));
                ui.label(RichText::new(self.page.subtitle()).size(13.5).color(MUTED));
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let st = lk(&self.sh.update).status.clone();
                if let Status::Available(r) = &st {
                    if glyph::labeled(ui, glyph::Icon::Download, &format!("Update to v{}", r.version)).clicked() {
                        self.page = Page::Updates;
                    }
                    ui.add_space(10.0);
                }
                match &view.peer {
                    Some(p) => {
                        theme::status(ui, &format!("Connected to {}", p.name), Tone::Good)
                            .on_hover_text(format!("{} · {}{}", p.name, p.role.label(), if p.secure { " · encrypted" } else { "" }));
                    }
                    None => {
                        if theme::status(ui, "Looking for your other PC…", Tone::Warn)
                            .interact(egui::Sense::click())
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .on_hover_text("Open Pairing")
                            .clicked()
                        {
                            self.page = Page::Pairing;
                        }
                    }
                }
            });
        });
    }
    // ----------------------------------------------------------------- mixer
    /// Grid mixer: inputs are rows, mixes are columns. Every cell has its own
    /// mute and fader; muted cells turn red. Users can add their own mixes.
    fn page_mixer(&mut self, ui: &mut egui::Ui, cfg: &mut NodeConfig, view: &View, remote_edits: &mut Vec<(u32, ChannelSettings)>) {
        let my_id = cfg.node_id;

        // Friendly warnings
        if let Some(p) = &view.peer {
            if p.role == cfg.role {
                theme::notice(ui, Tone::Bad, &format!("Both PCs are set to \"{}\". Set one of them to Streaming PC on the Pairing page.", cfg.role.label()));
            }
        }
        for ch in &cfg.channels {
            if ch.kind == SourceKind::Loopback && ch.settings.to_monitor && cfg.outputs.monitor.as_deref() == Some(ch.device.as_str()) {
                theme::notice(ui, Tone::Bad, &format!("\"{}\" records your headphones and also plays into them, which will echo. Mute it in the Monitor column.", ch.name));
            }
        }

        let allow_mic = cfg.into_mic_allowed() || view.peer.as_ref().map(|p| p.allow_into_mic).unwrap_or(false);
        let gap = 10.0;
        let left_w = 330.0;
        let plus_w = if cfg.mixes.len() < MAX_MIXES || !cfg.hidden_mixes.is_empty() { 64.0 } else { 0.0 };
        let n = cfg.mix_columns().len().max(1);
        // Mix columns in the user's order: (slot, index) where index is 0/1/2 for
        // Monitor/Stream/Mic and the position in cfg.mixes for the user's own mixes.
        let cols: Vec<(MixSlot, usize)> = cfg
            .mix_columns()
            .into_iter()
            .map(|s| {
                let i = match s {
                    MixSlot::Monitor => 0,
                    MixSlot::Stream => 1,
                    MixSlot::Mic => 2,
                    MixSlot::Custom(id) => cfg.mixes.iter().position(|m| m.id == id).unwrap_or(0),
                };
                (s, i)
            })
            .collect();
        let col_w = ((ui.available_width() - left_w - plus_w - gap * (n as f32 + 1.0)) / n as f32).max(150.0);
        let mut remove_local: Option<u32> = None;
        let mut remove_remote: Option<u32> = None;
        let mut delete_mix: Option<MixSlot> = None;

        egui::ScrollArea::horizontal()
            .id_salt("grid")
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysVisible)
            .show(ui, |ui| {
            ui.spacing_mut().item_spacing = Vec2::new(gap, gap);
            // ---- Header row: every mix with its master fader ----
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(Vec2::new(left_w, HEADER_H), egui::Sense::hover());
                ui.painter().text(r.left_bottom() + Vec2::new(4.0, -10.0), egui::Align2::LEFT_BOTTOM, "Inputs", egui::FontId::new(13.0, theme::semibold()), MUTED);
                let role = cfg.role;
                let devices = [cfg.outputs.monitor.clone(), if role == Role::Streaming { cfg.outputs.stream.clone() } else { None }, cfg.outputs.voice.clone()];
                // Columns in the user's order; click any header to edit or move it.
                let mut header_rects = Vec::new();
                for (slot, ci) in cols.clone() {
                    let act = match slot {
                        MixSlot::Custom(_) => {
                            let Some(mx) = cfg.mixes.get_mut(ci) else { continue };
                            let dev = match &mx.device {
                                Some(d) => format!("on {}", d.split('(').next().unwrap_or(d).trim()),
                                None => "Click to choose an output".to_string(),
                            };
                            let level = view.meters.get(&(0, 100 + mx.id)).copied().unwrap_or(0.0);
                            let name = mx.name.clone();
                            mix_header(ui, col_w, &name, glyph::Icon::Note, custom_color(ci), &dev, &mut mx.db, &mut mx.mute, level, "Your mix. Click to rename it, move it or pick its output. The bin deletes it", self.confirm_mix == Some(slot))
                        }
                        _ => {
                            let i = ci;
                            let dev = match (&devices[i], i, role) {
                                (_, 1, Role::Gaming) => "Built on your Streaming PC".to_string(),
                                (Some(d), _, _) => format!("on {}", d.split('(').next().unwrap_or(d).trim()),
                                (None, _, _) => "No output set".to_string(),
                            };
                            let level = view.meters.get(&(0, i as u32 + 1)).copied().unwrap_or(0.0);
                            let m = &mut cfg.masters;
                            let (db, mute) = match i {
                                0 => (&mut m.mon_db, &mut m.mon_mute),
                                1 => (&mut m.stream_db, &mut m.stream_mute),
                                _ => (&mut m.voice_db, &mut m.voice_mute),
                            };
                            mix_header(ui, col_w, MIX_NAMES[i], MIX_ICONS[i], MIX_COLORS[i], &dev, db, mute, level, &format!("{}. Click to move it or pick its output. The bin deletes it (bring it back with +)", MIX_HINTS[i]), self.confirm_mix == Some(slot))
                        }
                    };
                    if let Some(r) = act.rect {
                        header_rects.push((slot, r));
                    }
                    if act.trash {
                        self.confirm_mix = Some(slot);
                    }
                    if act.keep {
                        self.confirm_mix = None;
                    }
                    if act.delete {
                        delete_mix = Some(slot);
                        self.confirm_mix = None;
                    }
                    if act.open {
                        self.editing_mix = if self.editing_mix == Some(slot) { None } else { Some(slot) };
                        self.selected = None;
                    }
                }
                self.mixer_headers = header_rects;
                if plus_w > 0.0 {
                    let (r, resp) = ui.allocate_exact_size(Vec2::new(plus_w, HEADER_H), egui::Sense::click());
                    ui.painter().rect(r, Rounding::same(6.0), if resp.hovered() { theme::HOVER } else { PANEL2 }, Stroke::new(1.0_f32, LINE));
                    glyph::paint(ui.painter(), egui::Rect::from_center_size(r.center(), Vec2::splat(16.0)), glyph::Icon::Plus, if resp.hovered() { INK } else { MUTED });
                    if resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text("Create a new mix (for example a recording, a second stream, or speakers)").clicked() {
                        // Ask for the name and output first (see new_mix_window).
                        self.new_mix = Some((format!("Mix {}", cfg.mixes.len() + 1), None));
                        let (i, o) = list_devices();
                        self.inputs = i;
                        self.outputs = o;
                    }
                }
            });

            // ---- One row per input ----
            let ctx = ui.ctx().clone();
            // Drawn rows on this PC, in order, for drag-to-reorder.
            let mut row_rects: Vec<(u32, egui::Rect)> = Vec::new();
            for ch in cfg.channels.iter_mut() {
                // Sound pads live on their own tab, not in the mixer.
                if ch.device == SOUNDBOARD_DEV {
                    continue;
                }
                let key = (my_id, ch.id);
                let skey = send_key(my_id, ch.id);
                let app_icon_id = self.app_icon(&ctx, &ch.device);
                let before: Vec<MixSend> = cfg.mixes.iter().map(|m| m.sends.get(&skey).copied().unwrap_or_default()).collect();
                let mut sends = before.clone();
                let pads = ch.device == SOUNDBOARD_DEV;
                let info = RowInfo {
                    name: &ch.name,
                    pc: "This PC",
                    role: cfg.role,
                    kind: row_kind(&ch.device, &ch.settings),
                    allow_mic,
                    error: view.chan_errors.get(&ch.id),
                    selected: self.selected == Some(key),
                    removable: !pads,
                    draggable: true,
                    icon: app_icon_id,
                };
                let meter = view.meters.get(&key).copied().unwrap_or(0.0);
                let act = grid_row(ui, key, &info, &mut ch.settings, &mut sends, &cols, meter, left_w, col_w, &mut self.confirm_remove);
                if act.drag_start {
                    self.drag_row = Some(ch.id);
                }
                if let Some(r) = act.rect {
                    row_rects.push((ch.id, r));
                }
                if act.open {
                    self.selected = if info.selected { None } else { Some(key) };
                    self.editing_mix = None;
                }
                if act.remove {
                    remove_local = Some(ch.id);
                }
                for (m, (b, a)) in cfg.mixes.iter_mut().zip(before.iter().zip(&sends)) {
                    if a != b {
                        m.sends.insert(skey.clone(), *a);
                    }
                }
            }
            // ---- Drag an input up or down ----
            if let Some(drag_id) = self.drag_row {
                let (down, pointer) = ctx.input(|i| (i.pointer.primary_down(), i.pointer.interact_pos()));
                // Slot to drop into: before the first row whose middle is below the pointer.
                let target = pointer.map(|pt| row_rects.iter().position(|(_, r)| pt.y < r.center().y).unwrap_or(row_rects.len()));
                if let (Some(t), Some(from)) = (target, row_rects.iter().position(|(id, _)| *id == drag_id)) {
                    let (_, fr) = row_rects[from];
                    ui.painter().rect_stroke(fr, Rounding::same(10.0), Stroke::new(2.0_f32, ACCENT.gamma_multiply(0.6)));
                    if t != from && t != from + 1 {
                        let y = if t < row_rects.len() { row_rects[t].1.top() - 3.0 } else { row_rects[row_rects.len() - 1].1.bottom() + 3.0 };
                        let x0 = fr.left();
                        let x1 = row_rects.iter().map(|(_, r)| r.right()).fold(x0, f32::max);
                        ui.painter().line_segment([egui::pos2(x0, y), egui::pos2(x1, y)], Stroke::new(3.0_f32, ACCENT));
                        ui.painter().circle_filled(egui::pos2(x0, y), 5.0, ACCENT);
                    }
                    if !down {
                        // Dropped: move it so it sits just before row `t` (or last).
                        let before = row_rects.get(t).map(|(id, _)| *id);
                        if t != from && t != from + 1 {
                            if let Some(pos) = cfg.channels.iter().position(|c| c.id == drag_id) {
                                let ch = cfg.channels.remove(pos);
                                let at = match before {
                                    Some(b) => cfg.channels.iter().position(|c| c.id == b).unwrap_or(cfg.channels.len()),
                                    None => cfg.channels.iter().rposition(|c| c.device != SOUNDBOARD_DEV).map(|i| i + 1).unwrap_or(cfg.channels.len()),
                                };
                                cfg.channels.insert(at, ch);
                            }
                        }
                        self.drag_row = None;
                    }
                } else if !down {
                    self.drag_row = None;
                }
            }
            self.mixer_rows = row_rects;
            if let Some(p) = &view.peer {
                for rc in &p.channels {
                    // The other PC's sound pads are set up on that PC's Sound pads tab.
                    if rc.device == SOUNDBOARD_DEV {
                        continue;
                    }
                    let key = (p.node_id, rc.id);
                    let skey = send_key(p.node_id, rc.id);
                    let before: Vec<MixSend> = cfg.mixes.iter().map(|m| m.sends.get(&skey).copied().unwrap_or_default()).collect();
                    let mut sends = before.clone();
                    let mut s = rc.settings.clone();
                    let info = RowInfo {
                        name: &rc.name,
                        pc: &p.name,
                        role: p.role,
                        kind: row_kind(&rc.device, &rc.settings),
                        allow_mic,
                        error: None,
                        selected: self.selected == Some(key),
                        removable: rc.device != SOUNDBOARD_DEV,
                        draggable: false,
                        icon: None,
                    };
                    let meter = view.meters.get(&key).copied().unwrap_or(0.0);
                    let act = grid_row(ui, key, &info, &mut s, &mut sends, &cols, meter, left_w, col_w, &mut self.confirm_remove);
                    if act.open {
                        self.selected = if info.selected { None } else { Some(key) };
                        self.editing_mix = None;
                    }
                    if act.remove {
                        remove_remote = Some(rc.id);
                    }
                    if s != rc.settings {
                        remote_edits.push((rc.id, s));
                    }
                    for (m, (b, a)) in cfg.mixes.iter_mut().zip(before.iter().zip(&sends)) {
                        if a != b {
                            m.sends.insert(skey.clone(), *a);
                        }
                    }
                }
            }

            // ---- Add input ----
            let (r, resp) = ui.allocate_exact_size(Vec2::new(left_w, ROW_H), egui::Sense::click());
            ui.painter().rect(r, Rounding::same(10.0), if resp.hovered() { theme::HOVER } else { PANEL2 }, Stroke::new(1.0_f32, LINE));
            ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, "+   Add input", egui::FontId::new(15.0, theme::semibold()), INK);
            if resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text("Add a mic, an app like Discord, or a device").clicked() {
                self.page = Page::Setup;
            }
        });

        // ---- Removals ----
        if let Some(slot) = delete_mix {
            cfg.delete_mix(slot);
            if self.editing_mix == Some(slot) {
                self.editing_mix = None;
            }
        }
        if let Some(id) = remove_local {
            let skey = send_key(my_id, id);
            cfg.channels.retain(|c| c.id != id);
            for m in cfg.mixes.iter_mut() {
                m.sends.remove(&skey);
            }
            if self.selected == Some((my_id, id)) {
                self.selected = None;
            }
        }
        if let (Some(id), Some(p)) = (remove_remote, &view.peer) {
            self.sh.send_control(p.addr, &ControlMsg::RemoveChannel { target: p.node_id, chan_id: id });
            if let Some(pp) = lk(&self.sh.peer).as_mut() {
                pp.channels.retain(|c| c.id != id);
            }
            let skey = send_key(p.node_id, id);
            for m in cfg.mixes.iter_mut() {
                m.sends.remove(&skey);
            }
        }

        self.new_mix_window(ui.ctx(), cfg);

        // ---- Editing a mix (click its header) ----
        if let Some(slot) = self.editing_mix {
            ui.add_space(10.0);
            let mut delete = false;
            let mut step = 0i32;
            let outputs = self.outputs.clone();
            let cols_now = cfg.mix_columns();
            let pos = cols_now.iter().position(|s| *s == slot).unwrap_or(0);
            let last = cols_now.len().saturating_sub(1);
            let title = match slot {
                MixSlot::Monitor => MIX_NAMES[0].to_string(),
                MixSlot::Stream => MIX_NAMES[1].to_string(),
                MixSlot::Mic => MIX_NAMES[2].to_string(),
                MixSlot::Custom(id) => cfg.mixes.iter().find(|m| m.id == id).map(|m| m.name.clone()).unwrap_or_default(),
            };
            let mut move_row = |ui: &mut egui::Ui, done: &mut bool| {
                ui.horizontal(|ui| {
                    theme::title(ui, &title);
                    ui.add_space(12.0);
                    if ui.add_enabled(pos > 0, egui::Button::new("Move left")).clicked() {
                        step = -1;
                    }
                    if ui.add_enabled(pos < last, egui::Button::new("Move right")).clicked() {
                        step = 1;
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button("Done").clicked() {
                            *done = true;
                        }
                    });
                });
            };
            let mut done = false;
            match slot {
                MixSlot::Custom(_) => {}
                builtin => {
                    theme::card(ui, |ui| {
                        ui.set_width(ui.available_width());
                        move_row(ui, &mut done);
                        let (label, value, hint): (&str, &mut Option<String>, &str) = match builtin {
                            MixSlot::Monitor => ("Plays on", &mut cfg.outputs.monitor, "Your headphones or speakers."),
                            MixSlot::Mic => ("Plays on", &mut cfg.outputs.voice, "Your virtual mic (the Virtual Audio Cable Setup tab picks it for you)."),
                            _ => ("Plays on", &mut cfg.outputs.stream, "Where OBS picks up the stream (Streaming PC only)."),
                        };
                        if builtin == MixSlot::Stream && cfg.role != Role::Streaming {
                            theme::hint(ui, "The Stream mix is built on your Streaming PC: set its output there.");
                        } else {
                            ui.horizontal_wrapped(|ui| {
                                theme::label(ui, label);
                                egui::ComboBox::from_id_salt(("builtin_dev", pos))
                                    .width(320.0)
                                    .selected_text(value.clone().unwrap_or_else(|| "Not set".into()))
                                    .show_ui(ui, |ui| {
                                        ui.selectable_value(value, None, "Not set");
                                        for d in &outputs {
                                            ui.selectable_value(value, Some(d.clone()), d);
                                        }
                                    });
                            });
                            theme::hint(ui, hint);
                        }
                    });
                }
            }
            if let MixSlot::Custom(mid) = slot {
            if let Some(mx) = cfg.mixes.iter_mut().find(|m| m.id == mid) {
                theme::card(ui, |ui| {
                    ui.set_width(ui.available_width());
                    move_row(ui, &mut done);
                    if ui.add(egui::Button::new(RichText::new("Delete mix").size(13.0).color(BAD)).frame(false)).clicked() {
                        delete = true;
                    }
                    ui.horizontal_wrapped(|ui| {
                        theme::label(ui, "Name");
                        ui.add(egui::TextEdit::singleline(&mut mx.name).desired_width(220.0).margin(Vec2::new(8.0, 6.0)));
                        ui.add_space(16.0);
                        theme::label(ui, "Plays on");
                        egui::ComboBox::from_id_salt(("mixdev", mid))
                            .width(320.0)
                            .selected_text(mx.device.clone().unwrap_or_else(|| "Not set".into()))
                            .show_ui(ui, |ui| {
                                ui.selectable_value(&mut mx.device, None, "Not set");
                                for d in &outputs {
                                    ui.selectable_value(&mut mx.device, Some(d.clone()), d);
                                }
                            });
                    });
                    if let Some(e) = view.out_errors.get(&format!("mix{mid}")) {
                        theme::notice(ui, Tone::Bad, e);
                    }
                    theme::hint(ui, "Every input starts muted in a new mix: click the crossed-out speaker in this mix's column to add an input, then set its level. A mix lives on this PC and can include inputs from both PCs.");
                });
            } else {
                self.editing_mix = None;
            }
            if delete {
                cfg.delete_mix(slot);
                self.editing_mix = None;
            }
            }
            if step != 0 {
                cfg.move_mix(slot, step);
            }
            if done {
                self.editing_mix = None;
            }
        }

        // ---- Settings for the selected input (effects etc.) ----
        if let Some((node, id)) = self.selected {
            ui.add_space(10.0);
            if node == my_id {
                let mut remove = false;
                // Reorder this input in the mixer.
                if let Some(pos) = cfg.channels.iter().position(|c| c.id == id) {
                    ui.horizontal(|ui| {
                        if ui.add_enabled(pos > 0, egui::Button::new("Move up")).clicked() {
                            cfg.channels.swap(pos, pos - 1);
                        }
                        if ui.add_enabled(pos + 1 < cfg.channels.len(), egui::Button::new("Move down")).clicked() {
                            cfg.channels.swap(pos, pos + 1);
                        }
                    });
                    ui.add_space(4.0);
                }
                if let Some(ch) = cfg.channels.iter_mut().find(|c| c.id == id) {
                    let pads = ch.device == SOUNDBOARD_DEV;
                    remove = channel_details(ui, &ch.name, &mut ch.settings, !pads, pads);
                }
                if remove {
                    cfg.channels.retain(|c| c.id != id);
                    self.selected = None;
                }
            } else if let Some(p) = &view.peer {
                if let Some(rc) = p.channels.iter().find(|c| c.id == id) {
                    let mut s = rc.settings.clone();
                    channel_details(ui, &rc.name, &mut s, false, rc.device == SOUNDBOARD_DEV);
                    if s != rc.settings {
                        remote_edits.push((rc.id, s));
                    }
                }
            }
        }

        ui.add_space(6.0);
        theme::hint(ui, "Tip: drag an input up or down to reorder it. Drag or scroll a fader, double-click it for 0 dB. The bin removes an input; + after the last mix makes a new one. Press 1–9 to switch every mic's effect.");
    }

    /// The Basic view (see basic.rs): your mic, voice, sound pads and outputs.
    fn page_basic(&mut self, ui: &mut egui::Ui, cfg: &mut NodeConfig, view: &View, remote_edits: &mut Vec<(u32, ChannelSettings)>) {
        let my_id = cfg.node_id;
        let allow_mic = cfg.into_mic_allowed() || view.peer.as_ref().map(|p| p.allow_into_mic).unwrap_or(false);
        let latency_ms = self.sh.latency_tenths.load(Ordering::Relaxed) as f32 / 10.0;
        let mon_level = view.meters.get(&(0, 1)).copied().unwrap_or(0.0);
        let voice_level = view.meters.get(&(0, 3)).copied().unwrap_or(0.0);

        // Your mic: on this PC if there is one, else the other PC's.
        let local_mic = cfg.channels.iter().position(|c| c.settings.is_mic);
        let remote_mic = if local_mic.is_none() { view.peer.as_ref().and_then(|p| p.channels.iter().find(|c| c.settings.is_mic).map(|c| (p.node_id, c.id, c.settings.clone(), p.name.clone()))) } else { None };
        let mut remote_s = remote_mic.as_ref().map(|r| r.2.clone());
        let pads_meter = view.meters.get(&(my_id, SOUNDBOARD_ID)).copied().unwrap_or(0.0);
        let inputs = self.inputs.clone();
        let outputs_list = self.outputs.clone();

        let NodeConfig { channels, outputs, masters, .. } = cfg;
        let mut mic_ch = None;
        let mut pads_ch = None;
        for (i, ch) in channels.iter_mut().enumerate() {
            if Some(i) == local_mic {
                mic_ch = Some(ch);
            } else if ch.device == SOUNDBOARD_DEV && pads_ch.is_none() {
                pads_ch = Some(ch);
            }
        }
        let remote_name = remote_mic.as_ref().map(|r| r.3.clone()).unwrap_or_default();
        let mic = match (mic_ch, remote_s.as_mut(), &remote_mic) {
            (Some(ch), _, _) => {
                let meter = view.meters.get(&(my_id, ch.id)).copied().unwrap_or(0.0);
                Some((&mut ch.settings, Some(&mut ch.device), meter, "This PC"))
            }
            (None, Some(s), Some(r)) => {
                let meter = view.meters.get(&(r.0, r.1)).copied().unwrap_or(0.0);
                Some((s, None, meter, remote_name.as_str()))
            }
            _ => None,
        };
        let ctx = crate::basic::BasicCtx {
            mic,
            pads: pads_ch.map(|p| (&mut p.settings, pads_meter)),
            outputs,
            masters,
            allow_mic,
            inputs: &inputs,
            out_list: &outputs_list,
            mon_level,
            voice_level,
            latency_ms,
            prev_effect: &mut self.prev_effect,
        };
        let out = crate::basic::show(ui, ctx);
        if let (Some(r), Some(s)) = (&remote_mic, remote_s) {
            if s != r.2 {
                remote_edits.push((r.1, s));
            }
        }
        if out.add_mic {
            if let Some(m) = crate::audio::best_mic(&self.inputs) {
                add_input(cfg, m, "Mic", SourceKind::Input, true);
            } else {
                self.page = Page::Setup;
            }
        }
        ui.add_space(10.0);
        // Virtual mic not set up yet: point to its own page.
        if crate::vmic::detect(&self.inputs, &self.outputs).feed().map(|f| cfg.outputs.voice.as_deref() != Some(f)).unwrap_or(true) {
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                theme::notice(ui, Tone::Warn, "Discord can't hear your effects yet: set up the virtual audio cable first.");
            });
            if theme::primary(ui, "Open Virtual Audio Cable Setup").clicked() {
                self.page = Page::VirtualCable;
            }
        }
        ui.add_space(6.0);
        theme::hint(ui, "Every input and your own mixes are on the Mixer page; clips are on Sound Pads.");
    }

    /// The real icon of an app input ("@app:Discord.exe"), loaded once and cached.
    /// If the app isn't running yet, it's retried every 10 seconds.
    fn app_icon(&mut self, ctx: &egui::Context, device: &str) -> Option<egui::TextureId> {
        let exe = device.strip_prefix(crate::appcapture::PREFIX)?;
        if exe == "*" {
            return None;
        }
        let retry = self.icon_cache.get(exe).map(|(t, tex)| tex.is_none() && t.elapsed() > Duration::from_secs(10)).unwrap_or(true);
        if retry {
            let tex = crate::icons::exe_icon(exe).map(|(w, h, px)| {
                let img = egui::ColorImage::from_rgba_unmultiplied([w, h], &px);
                ctx.load_texture(format!("icon-{exe}"), img, egui::TextureOptions::LINEAR)
            });
            self.icon_cache.insert(exe.to_string(), (Instant::now(), tex));
        }
        self.icon_cache.get(exe).and_then(|(_, t)| t.as_ref().map(|t| t.id()))
    }

    /// Windows' level/mute/peak for a device, cached so the window stays fast.
    fn win_state(&mut self, name: &str, capture: bool) -> Option<crate::winvol::DevState> {
        let key = (name.to_string(), capture);
        let stale = self.vol_cache.get(&key).map(|(t, _)| t.elapsed() > Duration::from_millis(250)).unwrap_or(true);
        if stale {
            let s = crate::winvol::state(name, capture);
            self.vol_cache.insert(key.clone(), (Instant::now(), s));
        }
        self.vol_cache.get(&key).and_then(|(_, s)| *s)
    }

    /// A device's sample rate, re-read once a minute (asking opens the device in Windows' audio engine).
    fn cached_rate(&mut self, name: &str, output: bool) -> Option<u32> {
        let key = (format!("rate:{name}"), output);
        let stale = self.rate_cache.get(&key).map(|(t, _)| t.elapsed() > Duration::from_secs(60)).unwrap_or(true);
        if stale {
            self.rate_cache.insert(key.clone(), (Instant::now(), crate::audio::device_rate(name, output)));
        }
        self.rate_cache.get(&key).and_then(|(_, r)| *r)
    }

    /// One "Windows level" row: name, level slider, live peak, mute.
    fn win_level_row(&mut self, ui: &mut egui::Ui, title: &str, hint: &str, name: &str, capture: bool) {
        ui.label(RichText::new(title).color(INK).family(theme::semibold()));
        ui.label(RichText::new(hint).size(12.5).color(MUTED));
        match self.win_state(name, capture) {
            None => {
                ui.label(RichText::new("Windows didn't report this device's level.").size(12.5).color(FAINT));
            }
            Some(st) => {
                ui.horizontal(|ui| {
                    let mut muted = st.muted;
                    if toggle_switch(ui, &mut muted).on_hover_text("On = muted in Windows").changed() {
                        crate::winvol::set_mute(name, capture, muted);
                        self.vol_cache.remove(&(name.to_string(), capture));
                    }
                    ui.label(RichText::new(if muted { "Muted" } else { "Live" }).size(12.5).color(if muted { BAD } else { theme::GOOD }));
                    ui.add_space(8.0);
                    let mut pct = (st.level * 100.0).round();
                    ui.spacing_mut().slider_width = 260.0;
                    if ui.add(egui::Slider::new(&mut pct, 0.0..=100.0).suffix("%").fixed_decimals(0)).changed() {
                        crate::winvol::set_level(name, capture, pct / 100.0);
                        self.vol_cache.remove(&(name.to_string(), capture));
                    }
                    // live peak bar
                    let (r, _) = ui.allocate_exact_size(Vec2::new(140.0, 10.0), egui::Sense::hover());
                    ui.painter().rect_filled(r, Rounding::same(5.0), theme::DEEP);
                    let mut f = r;
                    f.set_right(r.left() + r.width() * st.peak.clamp(0.0, 1.0));
                    let c = if st.peak > 0.9 { BAD } else if st.peak > 0.6 { WARN } else { theme::GOOD };
                    ui.painter().rect_filled(f, Rounding::same(5.0), c);
                    if st.peak > 0.98 {
                        ui.label(RichText::new("Too loud").size(12.5).color(BAD));
                    }
                });
            }
        }
        ui.add_space(6.0);
    }

    /// The Atlas Voice Mic card: setup, Windows levels, and VB-Cable checks.
    fn vmic_card(&mut self, ui: &mut egui::Ui, cfg: &mut NodeConfig) {
        // After the rename prompt, re-read device names for a few seconds.
        if let Some(t) = self.rename_pending {
            if t.elapsed() > Duration::from_secs(2) {
                let (i, o) = list_devices();
                self.inputs = i;
                self.outputs = o;
                self.vol_cache.clear();
                if t.elapsed() > Duration::from_secs(12) || matches!(crate::vmic::detect(&self.inputs, &self.outputs), crate::vmic::VMic::Cable { renamed: true, .. }) {
                    self.rename_pending = None;
                    if let crate::vmic::VMic::Cable { renamed: true, feed, .. } = crate::vmic::detect(&self.inputs, &self.outputs) {
                        if cfg.outputs.voice.as_deref().map(crate::winvol::is_vb_cable).unwrap_or(false) {
                            cfg.outputs.voice = Some(feed);
                        }
                        self.vmic_msg = Some(("Renamed. Discord now lists it as \"Atlas Voice Mic\" (restart Discord if it still shows the old name).".into(), Tone::Good));
                    }
                }
            }
        }
        let vm = crate::vmic::detect(&self.inputs, &self.outputs);
        // Just installed through the button: connect to it right away.
        if *lk(&self.vb_progress) == crate::vbcable::Step::InstallerOpen {
            if let crate::vmic::VMic::Cable { feed, .. } = &vm {
                cfg.outputs.voice = Some(feed.clone());
                *lk(&self.vb_progress) = crate::vbcable::Step::Idle;
                self.vmic_msg = Some(("Virtual audio cable installed and connected. Rename it below so Discord shows \"Atlas Voice Mic\".".into(), Tone::Good));
            }
        }
        let real_mic = cfg
            .channels
            .iter()
            .find(|c| c.settings.is_mic && c.kind == SourceKind::Input && !crate::appcapture::is_app_device(&c.device))
            .map(|c| c.device.clone());

        theme::card(ui, |ui| {
            ui.set_width(ui.available_width());
            theme::title(ui, "Atlas Voice Mic");
            theme::hint(ui, "Discord and games can only use a microphone, so Atlas Voice sends your processed voice (level, noise cancellation, effects, sound pads) into a virtual mic.");
            ui.add_space(6.0);
            if let Some((m, tone)) = self.vmic_msg.clone() {
                theme::notice(ui, tone, &m);
            }
            match &vm {
                crate::vmic::VMic::None => {
                    use crate::vbcable::Step;
                    let step = lk(&self.vb_progress).clone();
                    // While VB-Cable's installer is open, keep looking for the new devices.
                    if step == Step::InstallerOpen && self.vb_last_scan.elapsed() > Duration::from_secs(3) {
                        let (i, o) = list_devices();
                        self.inputs = i;
                        self.outputs = o;
                        self.vb_last_scan = Instant::now();
                    }
                    match &step {
                        Step::Idle | Step::Failed(_) => {
                            theme::notice(ui, Tone::Warn, "No virtual audio cable yet. Atlas Voice uses the free VB-Audio Virtual Cable: press the button and it's downloaded from VB-Audio's site, checked, and its installer opened for you.");
                            if let Step::Failed(e) = &step {
                                theme::notice(ui, Tone::Bad, e);
                            }
                            if theme::primary(ui, "Download and install the virtual audio cable").clicked() {
                                crate::vbcable::start(self.vb_progress.clone());
                            }
                        }
                        Step::Finding | Step::Downloading | Step::Checking => {
                            ui.horizontal(|ui| {
                                ui.spinner();
                                ui.label(RichText::new(match step {
                                    Step::Finding => "Finding the latest version on vb-audio.com…",
                                    Step::Downloading => "Downloading from vb-audio.com…",
                                    _ => "Checking it's genuinely signed by VB-Audio…",
                                }).color(INK));
                            });
                        }
                        Step::InstallerOpen => {
                            theme::notice(ui, Tone::Accent, "VB-Cable's installer is open. Click \"Install Driver\" in it (and allow the Windows prompt). Atlas Voice will notice by itself when it's done. If Windows asks to restart, do that and open Atlas Voice again.");
                            ui.horizontal(|ui| {
                                ui.spinner();
                                ui.label(RichText::new("Waiting for the virtual cable to appear…").color(MUTED));
                            });
                        }
                    }
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        if ui.button("Check again").clicked() {
                            let (i, o) = list_devices();
                            self.inputs = i;
                            self.outputs = o;
                        }
                        ui.add_space(12.0);
                        ui.hyperlink_to("Or download it yourself from vb-audio.com ↗", crate::vbcable::PAGE_URL);
                    });
                    theme::hint(ui, "VB-Cable is free (donationware) and signed by VB-Audio. Its license doesn't allow putting it inside the Atlas Voice installer, so it's fetched from VB-Audio when you ask.");
                }
                vm => {
                    let feed = vm.feed().unwrap_or_default().to_string();
                    let mic = vm.mic().unwrap_or_default().to_string();
                    let in_use = cfg.outputs.voice.as_deref() == Some(feed.as_str());
                    if !in_use {
                        theme::notice(ui, Tone::Warn, &format!("Found \"{}\", but Atlas Voice isn't sending your voice to it yet.", short_name(&mic)));
                        if theme::primary(ui, "Use it as my virtual mic").clicked() {
                            cfg.outputs.voice = Some(feed.clone());
                        }
                    } else {
                        theme::notice(ui, Tone::Good, &format!("Ready. In Discord (Settings > Voice & Video), set Input Device to \"{mic}\"."));
                    }
                    if let crate::vmic::VMic::Cable { renamed, .. } = vm {
                        if !renamed {
                            ui.horizontal(|ui| {
                                let busy = self.rename_pending.is_some();
                                if ui.add_enabled(!busy, egui::Button::new("Rename it to \"Atlas Voice Mic\"")).on_hover_text("Windows asks for admin permission once. Discord will then list it as Atlas Voice Mic.").clicked() {
                                    match crate::winvol::rename_cable_elevated() {
                                        Ok(()) => {
                                            self.rename_pending = Some(Instant::now());
                                            self.vmic_msg = Some(("Renaming… approve the Windows prompt.".into(), Tone::Accent));
                                        }
                                        Err(e) => self.vmic_msg = Some((format!("Couldn't rename: {e}"), Tone::Warn)),
                                    }
                                }
                                ui.label(RichText::new("Shows up in Discord as \"Atlas Voice Mic\" instead of \"CABLE Output\".").size(12.5).color(MUTED));
                            });
                        }
                        // The most common VB-Cable glitch: its two ends at different sample rates.
                        let (a, b) = (self.cached_rate(&feed, true), self.cached_rate(&mic, false));
                        if let (Some(a), Some(b)) = (a, b) {
                            if a != b {
                                theme::notice(ui, Tone::Bad, &format!(
                                    "The virtual mic's two ends run at different rates ({} Hz and {} Hz), which causes crackling or a robot voice. Fix: Windows Sound settings > More sound settings > Playback tab > \"{}\" > Properties > Advanced > 48000 Hz, then Recording tab > \"{}\" > the same.",
                                    a, b, short_name(&feed), short_name(&mic)
                                ));
                            }
                        }
                    }
                    ui.add_space(6.0);
                    ui.separator();
                    ui.add_space(4.0);
                    if let Some(rm) = &real_mic {
                        self.win_level_row(ui, "Your microphone (Windows level)", "The hardware input level, same as in Windows Sound settings. Turn it down if the bar hits red.", rm, true);
                    }
                    self.win_level_row(ui, "Atlas Voice Mic (what Discord hears)", "How loud the virtual mic is for Discord and games.", &mic, true);
                }
            }
        });
    }

    /// "Atlas Voice PC Audio": a virtual speaker Windows plays everything into,
    /// so all PC sound becomes one input you can switch on or off per mix.
    fn pcaudio_card(&mut self, ui: &mut egui::Ui, cfg: &mut NodeConfig) {
        use crate::vbcable::Step;
        // After the rename prompt, re-read device names for a few seconds.
        if let Some(t) = self.pc_rename_pending {
            if t.elapsed() > Duration::from_secs(2) {
                let (i, o) = list_devices();
                self.inputs = i;
                self.outputs = o;
                let done = crate::pcaudio::detect(&self.inputs, &self.outputs).map(|p| p.renamed).unwrap_or(false);
                if done || t.elapsed() > Duration::from_secs(12) {
                    self.pc_rename_pending = None;
                    if let (true, Some(pc)) = (done, crate::pcaudio::detect(&self.inputs, &self.outputs)) {
                        if cfg.pc_audio_sink.is_some() {
                            cfg.pc_audio_sink = Some(pc.sink.clone());
                        }
                        self.pc_msg = Some(("Renamed. Windows now lists it as \"Atlas Voice PC Audio\".".into(), Tone::Good));
                    }
                }
            }
        }
        let step = lk(&self.pc_progress).clone();
        if step == Step::InstallerOpen && self.vb_last_scan.elapsed() > Duration::from_secs(3) {
            let (i, o) = list_devices();
            self.inputs = i;
            self.outputs = o;
            self.vb_last_scan = Instant::now();
        }
        let pc = crate::pcaudio::detect(&self.inputs, &self.outputs);
        if pc.is_some() && step == Step::InstallerOpen {
            *lk(&self.pc_progress) = Step::Idle;
            self.pc_msg = Some(("Installed. Now turn it on below.".into(), Tone::Good));
        }
        // What Windows currently plays to (checked every 3 s while this page is open).
        if self.pc_default.0.elapsed() > Duration::from_secs(3) {
            self.pc_default = (Instant::now(), crate::winvol::default_output());
        }
        let win_default = self.pc_default.1.clone();

        theme::card(ui, |ui| {
            ui.set_width(ui.available_width());
            theme::title(ui, "Atlas Voice PC Audio");
            theme::hint(ui, "A virtual speaker that all your PC sound plays into (games, browser, music, notifications). It comes into Atlas Voice as one \"PC audio\" input, so you choose what you hear: switch PC audio on or off, or turn it down, in each mix.");
            ui.add_space(6.0);
            if let Some((m, tone)) = self.pc_msg.clone() {
                theme::notice(ui, tone, &m);
            }
            let Some(pc) = pc else {
                match &step {
                    Step::Idle | Step::Failed(_) => {
                        theme::notice(ui, Tone::Warn, "Not installed yet. It uses VB-Audio's free Hi-Fi Cable (separate from the mic cable, so both work at once). Press the button: it's downloaded from VB-Audio's site, checked, and its installer opened for you.");
                        if let Step::Failed(e) = &step {
                            theme::notice(ui, Tone::Bad, e);
                        }
                        if theme::primary(ui, "Download and install PC audio").clicked() {
                            crate::vbcable::start_product(self.pc_progress.clone(), crate::vbcable::Product::HiFi);
                        }
                    }
                    Step::Finding | Step::Downloading | Step::Checking => {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label(
                                RichText::new(match step {
                                    Step::Finding => "Finding it on vb-audio.com…",
                                    Step::Downloading => "Downloading from vb-audio.com…",
                                    _ => "Checking it's genuinely signed by VB-Audio…",
                                })
                                .color(INK),
                            );
                        });
                    }
                    Step::InstallerOpen => {
                        theme::notice(ui, Tone::Accent, "The Hi-Fi Cable installer is open. Click Install in it (and allow the Windows prompt). Atlas Voice notices by itself when it's done. If Windows asks to restart, do that and open Atlas Voice again.");
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label(RichText::new("Waiting for it to appear…").color(MUTED));
                        });
                    }
                }
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    if ui.button("Check again").clicked() {
                        let (i, o) = list_devices();
                        self.inputs = i;
                        self.outputs = o;
                    }
                    ui.add_space(12.0);
                    ui.hyperlink_to("Or download Hi-Fi Cable yourself from vb-audio.com ↗", crate::vbcable::PAGE_URL);
                });
                theme::hint(ui, "Hi-Fi Cable is free for personal use (donationware) and signed by VB-Audio. VB-CABLE A or B also work if you have them.");
                return;
            };

            let on = cfg.pc_audio_sink.as_deref().map(|s| crate::audio::same_device(s, &pc.sink)).unwrap_or(false);
            if !pc.renamed {
                ui.horizontal(|ui| {
                    let busy = self.pc_rename_pending.is_some();
                    if ui.add_enabled(!busy, egui::Button::new("Rename it to \"Atlas Voice PC Audio\"")).on_hover_text("Windows asks for admin permission once.").clicked() {
                        match crate::winvol::rename_elevated(crate::winvol::Rename::PcAudio) {
                            Ok(()) => {
                                self.pc_rename_pending = Some(Instant::now());
                                self.pc_msg = Some(("Renaming… approve the Windows prompt.".into(), Tone::Accent));
                            }
                            Err(e) => self.pc_msg = Some((format!("Couldn't rename: {e}"), Tone::Warn)),
                        }
                    }
                    ui.label(RichText::new(format!("Shows in Windows' sound menu as \"Atlas Voice PC Audio\" instead of \"{}\".", short_name(&pc.sink))).size(12.5).color(MUTED));
                });
                ui.add_space(4.0);
            }
            let real_outputs: Vec<String> = self.outputs.iter().filter(|o| !crate::pcaudio::is_pc_cable(o)).cloned().collect();
            if !on {
                theme::notice(ui, Tone::Accent, "Ready to turn on. Windows will play all PC sound into Atlas Voice PC Audio, and you hear it through your Monitor mix on your headphones.");
                // You need to hear the Monitor mix somewhere real first.
                let mon_ok = cfg.outputs.monitor.as_deref().map(|m| !crate::pcaudio::is_pc_cable(m)).unwrap_or(false);
                if !mon_ok {
                    let suggest = win_default.clone().filter(|d| !crate::pcaudio::is_pc_cable(d));
                    if cfg.outputs.monitor.is_none() && suggest.is_some() {
                        theme::hint(ui, &format!("Your Monitor mix will play on {} (your current speakers).", short_name(suggest.as_deref().unwrap_or_default())));
                    } else {
                        ui.horizontal_wrapped(|ui| {
                            theme::label(ui, "Your headphones (Monitor mix)");
                            egui::ComboBox::from_id_salt("pc_mon")
                                .width(300.0)
                                .selected_text(cfg.outputs.monitor.clone().unwrap_or_else(|| "Choose…".into()))
                                .show_ui(ui, |ui| {
                                    for d in &real_outputs {
                                        ui.selectable_value(&mut cfg.outputs.monitor, Some(d.clone()), d);
                                    }
                                });
                        });
                    }
                }
                if theme::primary(ui, "Turn on PC audio").clicked() {
                    match enable_pc_audio(cfg, &pc, win_default.clone()) {
                        Ok(msg) => {
                            self.pc_msg = Some((msg, Tone::Good));
                            self.pc_default.0 = Instant::now() - Duration::from_secs(60);
                        }
                        Err(e) => {
                            self.pc_msg = Some((e, Tone::Warn));
                            self.pc_default.0 = Instant::now() - Duration::from_secs(60);
                        }
                    }
                }
            } else {
                let mon = cfg.outputs.monitor.clone().map(|m| short_name(&m)).unwrap_or_else(|| "your headphones".into());
                theme::notice(ui, Tone::Good, &format!("On. All PC sound plays into Atlas Voice PC Audio. You hear it on {mon} through the Monitor mix: switch PC audio's speaker in the Mixer to choose what you hear."));
                if let Some(d) = &win_default {
                    if !crate::audio::same_device(d, &pc.sink) {
                        theme::notice(ui, Tone::Warn, &format!("Windows is playing to {} instead, so that sound skips Atlas Voice.", short_name(d)));
                        ui.horizontal(|ui| {
                            if ui.button("Send PC sound to Atlas Voice PC Audio").clicked() {
                                if let Err(e) = crate::winvol::set_default_output(&pc.sink) {
                                    self.pc_msg = Some((format!("Windows didn't let Atlas Voice switch your speakers ({e}). Use Open Windows sound settings and pick \"{}\".", short_name(&pc.sink)), Tone::Warn));
                                }
                                self.pc_default.0 = Instant::now() - Duration::from_secs(60);
                            }
                            if ui.button("Open Windows sound settings ↗").clicked() {
                                crate::winvol::open_sound_settings();
                            }
                        });
                    }
                }
                let prev = cfg.pc_audio_prev.clone().map(|p| short_name(&p)).unwrap_or_else(|| "your speakers".into());
                if ui.button(format!("Turn off (play PC sound on {prev} directly again)")).clicked() {
                    match disable_pc_audio(cfg, &pc) {
                        Ok(msg) => self.pc_msg = Some((msg, Tone::Good)),
                        Err(e) => self.pc_msg = Some((e, Tone::Warn)),
                    }
                    self.pc_default.0 = Instant::now() - Duration::from_secs(60);
                }
                // The usual virtual-cable glitch: its two ends at different rates.
                if let (Some(a), Some(b)) = (self.cached_rate(&pc.sink, true), self.cached_rate(&pc.capture, false)) {
                    if a != b {
                        theme::notice(
                            ui,
                            Tone::Bad,
                            &format!(
                                "Atlas Voice PC Audio's two ends run at different rates ({a} Hz and {b} Hz), which causes crackling. Fix: Windows Sound settings > More sound settings > Playback > \"{}\" > Properties > Advanced > 48000 Hz, then Recording > \"{}\" > the same.",
                                short_name(&pc.sink),
                                short_name(&pc.capture)
                            ),
                        );
                    }
                }
                // Apps with their own row in the mixer are kept out of PC audio (approute.rs), so they aren't doubled.
                match crate::approute::status() {
                    Some(st) => {
                        if !st.routed.is_empty() {
                            theme::notice(ui, Tone::Good, &format!("Kept out of PC audio so nothing is doubled: {}. These play straight to your headphones, and their own rows in the mixer send them to your stream.", st.routed.join(", ")));
                        }
                        if !st.failed.is_empty() {
                            theme::notice(ui, Tone::Warn, &format!("Windows didn't let Atlas Voice move these off PC audio, so they're still heard twice on stream: {}. Fix: Windows Settings > System > Sound > Volume mixer, and set each one's output to your headphones.", st.failed.join(", ")));
                        }
                        if let Some(n) = &st.note {
                            theme::notice(ui, Tone::Warn, n);
                        }
                    }
                    None => {}
                }
                theme::hint(ui, "Apps you add as their own inputs (like Discord) are kept out of PC audio automatically while it's on, so nothing is heard twice. Removing the app from the mixer, turning PC audio off or closing Atlas Voice puts it back on Windows' default output.");
            }
        });
    }

    /// "New mix" window: pick a name and where the mix plays, then Create.
    fn new_mix_window(&mut self, ctx: &egui::Context, cfg: &mut NodeConfig) {
        let Some((mut name, mut device)) = self.new_mix.take() else { return };
        let mut keep_open = true;
        let mut create = false;
        egui::Window::new(RichText::new("New mix").size(18.0).color(INK).family(theme::semibold()))
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .fixed_size(Vec2::new(420.0, 0.0))
            .frame(egui::Frame::window(&ctx.style()).fill(theme::PANEL).stroke(Stroke::new(1.0_f32, theme::LINE2)).rounding(Rounding::same(14.0)).inner_margin(Margin::same(18.0)))
            .show(ctx, |ui| {
                // Built-in mixes that were deleted can come back from here.
                let hidden: Vec<MixSlot> = cfg.hidden_mixes.clone();
                if !hidden.is_empty() {
                    theme::label(ui, "Bring back a mix you deleted");
                    ui.horizontal_wrapped(|ui| {
                        for slot in hidden {
                            let i = match slot {
                                MixSlot::Monitor => 0,
                                MixSlot::Stream => 1,
                                _ => 2,
                            };
                            if ui.button(MIX_NAMES[i]).clicked() {
                                cfg.restore_mix(slot);
                                keep_open = false;
                            }
                        }
                    });
                    theme::hint(ui, "It comes back with the output it had before.");
                    ui.add_space(6.0);
                    ui.separator();
                    ui.add_space(6.0);
                }
                if cfg.mixes.len() >= MAX_MIXES {
                    theme::hint(ui, "You have the most mixes allowed; delete one to make a new mix.");
                    if ui.button("Close").clicked() {
                        keep_open = false;
                    }
                    return;
                }
                theme::label(ui, "Name");
                ui.add(egui::TextEdit::singleline(&mut name).hint_text("e.g. Recording, Speakers, Second stream").desired_width(f32::INFINITY).margin(Vec2::new(8.0, 6.0)));
                ui.add_space(8.0);
                theme::label(ui, "Output: where should this mix play?");
                egui::ComboBox::from_id_salt("newmix_dev")
                    .width(ui.available_width())
                    .selected_text(device.clone().unwrap_or_else(|| "Choose an output…".into()))
                    .show_ui(ui, |ui| {
                        if self.outputs.is_empty() {
                            ui.label(RichText::new("No outputs found").color(MUTED));
                        }
                        for d in &self.outputs {
                            ui.selectable_value(&mut device, Some(d.clone()), d);
                        }
                    });
                theme::hint(ui, "Speakers, a second headset, a recorder or a virtual cable. You can change it later by clicking the mix's name.");
                if let Some(d) = &device {
                    let used = [&cfg.outputs.monitor, &cfg.outputs.stream, &cfg.outputs.voice].iter().any(|o| o.as_deref() == Some(d.as_str())) || cfg.mixes.iter().any(|m| m.device.as_deref() == Some(d.as_str()));
                    if used {
                        theme::notice(ui, Tone::Warn, "Another mix already plays on this output, so both will be heard there together.");
                    }
                }
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    let ok = !name.trim().is_empty() && device.is_some();
                    if theme::primary_enabled(ui, ok, "Create mix").clicked() {
                        create = true;
                    }
                    if ui.button("Cancel").clicked() {
                        keep_open = false;
                    }
                });
            });
        if create {
            let id = cfg.next_mix_id.max(1);
            cfg.next_mix_id = id + 1;
            cfg.mixes.push(CustomMix { id, name: name.trim().to_string(), device, ..Default::default() });
            self.editing_mix = None;
            self.selected = None;
        } else if keep_open && !ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.new_mix = Some((name, device));
        }
    }

    fn sound_pads(&mut self, ui: &mut egui::Ui, cfg: &mut NodeConfig) {
        // A file chosen in the Open dialog (it runs on its own thread).
        if let Some(path) = lk(&self.picked).take() {
            add_sound(cfg, path);
        }
        // Files dropped onto the window
        let dropped: Vec<String> = ui.ctx().input(|i| i.raw.dropped_files.iter().filter_map(|f| f.path.as_ref().map(|p| p.display().to_string())).collect());
        for path in dropped {
            add_sound(cfg, path);
        }

        theme::card(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                theme::title(ui, "Sound pads");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if theme::primary(ui, "+  Add sound").clicked() && !self.picking.swap(true, Ordering::SeqCst) {
                        let (picked, picking) = (self.picked.clone(), self.picking.clone());
                        std::thread::spawn(move || {
                            let r = crate::filepick::pick_audio_file();
                            *lk(&picked) = r;
                            picking.store(false, Ordering::SeqCst);
                        });
                    }
                    if ui.button("Stop all").clicked() {
                        self.sh.sounds.send(SoundCmd::StopAll);
                    }
                });
            });
            theme::hint(ui, "Play clips into your mix. Add MP3, WAV, OGG or FLAC files, or drag them onto this window. Choose which mixes hear them under \"Where sound pads play\" below.");
            ui.add_space(6.0);

            // Permission: may sounds go out through the virtual mic?
            let mut allow = cfg.into_mic_allowed();
            ui.horizontal(|ui| {
                if toggle_switch(ui, &mut allow).changed() {
                    cfg.allow_into_mic = Some(allow);
                }
                ui.vertical(|ui| {
                    ui.label(RichText::new("Let sounds play through my mic").color(INK).family(theme::semibold()));
                    ui.label(
                        RichText::new(if allow {
                            "On: sound pads and other non-mic inputs with their Mic fader up are heard in Discord and games."
                        } else {
                            "Off: only your microphone goes into your virtual mic. Turn this on to let people in voice chat hear sound pads, music or game audio."
                        })
                        .size(13.0)
                        .color(MUTED),
                    );
                });
            });
            if allow {
                let pads_to_mic = cfg.channels.iter().find(|c| c.device == SOUNDBOARD_DEV).map(|c| c.settings.to_voice).unwrap_or(false);
                if !pads_to_mic {
                    theme::notice(ui, Tone::Warn, "The pads' Mic mix is off, so voice chat won't hear them yet.");
                    if ui.button("Turn it on").clicked() {
                        if let Some(c) = cfg.channels.iter_mut().find(|c| c.device == SOUNDBOARD_DEV) {
                            c.settings.to_voice = true;
                        }
                    }
                }
                if cfg.outputs.voice.is_none() {
                    theme::notice(ui, Tone::Warn, "No virtual mic is set. Choose one on Sources & outputs so voice chat can hear you.");
                }
            }
            ui.add_space(8.0);

            if cfg.sounds.is_empty() {
                ui.label(RichText::new("No pads yet. Press Add sound to make one.").color(FAINT));
                return;
            }
            let playing = lk(&self.sh.sounds.playing).clone();
            let loading = lk(&self.sh.sounds.loading).clone();
            let errors = lk(&self.sh.sounds.errors).clone();
            let mut remove = None;
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(10.0, 10.0);
                for s in cfg.sounds.iter_mut() {
                    let on = playing.contains(&s.id);
                    let err = errors.get(&s.id);
                    let (rect, resp) = ui.allocate_exact_size(Vec2::new(150.0, 92.0), egui::Sense::click());
                    let fill = if on { Color32::from_rgb(0x0b, 0x3b, 0x38) } else if resp.hovered() { theme::HOVER } else { PANEL2 };
                    let p = ui.painter();
                    p.rect(rect, Rounding::same(6.0), fill, Stroke::new(1.0_f32, if on { ACCENT } else { theme::LINE2 }));
                    glyph::paint(p, egui::Rect::from_min_size(rect.left_top() + Vec2::new(12.0, 12.0), Vec2::splat(15.0)), if on { glyph::Icon::Stop } else { glyph::Icon::Play }, if err.is_some() { BAD } else { ACCENT });
                    let name: String = s.name.chars().take(18).collect();
                    p.text(rect.left_top() + Vec2::new(12.0, 40.0), egui::Align2::LEFT_TOP, name, egui::FontId::new(14.5, theme::semibold()), INK);
                    let status = if err.is_some() { "Can't play" } else if loading.contains(&s.id) { "Loading…" } else if on { "Playing" } else { "Click to play" };
                    p.text(rect.left_top() + Vec2::new(12.0, 64.0), egui::Align2::LEFT_TOP, status, egui::FontId::proportional(12.5), MUTED);
                    // The × in the corner deletes the pad
                    let x_rect = egui::Rect::from_center_size(rect.right_top() + Vec2::new(-16.0, 16.0), Vec2::splat(22.0));
                    let x = ui.interact(x_rect, ui.id().with(("padx", s.id)), egui::Sense::click());
                    glyph::paint(ui.painter(), egui::Rect::from_center_size(x_rect.center(), Vec2::splat(11.0)), glyph::Icon::Close, if x.hovered() { BAD } else { FAINT });
                    if x.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text("Delete this pad").clicked() {
                        remove = Some(s.id);
                        continue;
                    }
                    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(err.cloned().unwrap_or_else(|| s.path.clone()));
                    if resp.clicked() {
                        if err.is_some() {
                            // "Can't play" used to stick until Atlas Voice restarted, even after the file came back
                            // (a USB drive plugged in again, a file restored). Clicking tries loading it again.
                            lk(&self.sh.sounds.errors).remove(&s.id);
                            self.sh.bump();
                        } else {
                            self.sh.sounds.send(SoundCmd::Toggle(s.id));
                        }
                    }
                    resp.context_menu(|ui| {
                        ui.label(RichText::new("Volume").color(MUTED));
                        ui.add(egui::Slider::new(&mut s.volume_db, -40.0..=crate::config::VOL_MAX_DB).suffix(" dB"));
                        ui.text_edit_singleline(&mut s.name);
                        if ui.button("Remove pad").clicked() {
                            remove = Some(s.id);
                            ui.close_menu();
                        }
                    });
                }
            });
            theme::hint(ui, "The × in a pad's corner deletes it. Right-click a pad to rename it or change its volume.");
            if let Some(id) = remove {
                if playing.contains(&id) {
                    self.sh.sounds.send(SoundCmd::Toggle(id)); // stop it first
                }
                cfg.sounds.retain(|s| s.id != id);
                lk(&self.sh.sounds.errors).remove(&id);
            }
        });
        self.pads_routing(ui, cfg);
    }

    /// Where the sound pads play: their overall level and one cell per mix.
    /// (Lives here instead of as a row in the mixer.)
    fn pads_routing(&mut self, ui: &mut egui::Ui, cfg: &mut NodeConfig) {
        let my_id = cfg.node_id;
        let Some(pos) = cfg.channels.iter().position(|c| c.device == SOUNDBOARD_DEV) else { return };
        let id = cfg.channels[pos].id;
        let skey = send_key(my_id, id);
        let meter = lk(&self.sh.meters).get(&(my_id, id)).copied().unwrap_or(0.0);
        let allow_mic = cfg.into_mic_allowed();
        // Mixes in the same order as the mixer's columns, with their names.
        let cols: Vec<(MixSlot, usize, String)> = cfg
            .mix_columns()
            .into_iter()
            .map(|s| match s {
                MixSlot::Monitor => (s, 0, MIX_NAMES[0].to_string()),
                MixSlot::Stream => (s, 1, MIX_NAMES[1].to_string()),
                MixSlot::Mic => (s, 2, MIX_NAMES[2].to_string()),
                MixSlot::Custom(mid) => {
                    let i = cfg.mixes.iter().position(|m| m.id == mid).unwrap_or(0);
                    (s, i, cfg.mixes.get(i).map(|m| m.name.clone()).unwrap_or_default())
                }
            })
            .collect();
        ui.add_space(10.0);
        let NodeConfig { channels, mixes, .. } = cfg;
        let s = &mut channels[pos].settings;
        theme::card(ui, |ui| {
            ui.set_width(ui.available_width());
            theme::title(ui, "Where sound pads play");
            theme::hint(ui, "Turn each mix on or off for your pads and set how loud they are in it. Monitor is what you hear, Stream is what OBS gets, Mic is what Discord and games hear.");
            ui.add_space(8.0);
            let label_w = 150.0;
            let cell_w = (ui.available_width() - label_w - 12.0).clamp(200.0, 420.0);
            ui.horizontal(|ui| {
                ui.add_sized([label_w, ROW_H], egui::Label::new(RichText::new("All pads").color(INK).family(theme::semibold())));
                let muted = s.muted;
                let (cell, _) = ui.allocate_exact_size(Vec2::new(cell_w, ROW_H), egui::Sense::hover());
                ui.painter().rect(cell, Rounding::same(10.0), theme::PANEL, Stroke::new(1.0_f32, LINE));
                let mut c = ui.new_child(egui::UiBuilder::new().max_rect(cell.shrink2(Vec2::new(10.0, 0.0))).layout(egui::Layout::left_to_right(egui::Align::Center)));
                c.spacing_mut().item_spacing.x = 6.0;
                if mute_button(&mut c, muted, false, if muted { "Unmute the sound pads" } else { "Mute the sound pads everywhere" }).clicked() {
                    s.muted = !muted;
                }
                let fw = c.available_width();
                hfader(&mut c, fw, &mut s.gain_db, DB_MIN, !s.muted, meter, WARN).on_hover_text("Level of every pad, in every mix");
            });
            ui.add_space(4.0);
            let level = if s.muted { 0.0 } else { meter };
            let input_muted = s.muted;
            for (slot, ci, name) in &cols {
                ui.horizontal(|ui| {
                    ui.add_sized([label_w, ROW_H], egui::Label::new(RichText::new(name.as_str()).color(MUTED)));
                    match slot {
                        MixSlot::Custom(_) => {
                            if let Some(m) = mixes.get_mut(*ci) {
                                let mut snd = m.sends.get(&skey).copied().unwrap_or_default();
                                let before = snd;
                                let hint = if snd.on { "Mute the pads in this mix" } else { "Add the pads to this mix" };
                                mix_cell(ui, cell_w, &mut snd.on, &mut snd.db, false, input_muted, level, custom_color(*ci), hint);
                                if snd != before {
                                    m.sends.insert(skey.clone(), snd);
                                }
                            }
                        }
                        _ => {
                            let (on, db, locked) = match slot {
                                MixSlot::Monitor => (&mut s.to_monitor, &mut s.mon_db, false),
                                MixSlot::Stream => (&mut s.to_stream, &mut s.stream_db, false),
                                _ => (&mut s.to_voice, &mut s.voice_db, !allow_mic),
                            };
                            let hint = if locked {
                                "Locked: turn on \"Let sounds play through my mic\" above".to_string()
                            } else {
                                format!("{} {}", if *on { "Mute the pads in the" } else { "Play the pads in the" }, name)
                            };
                            mix_cell(ui, cell_w, on, db, locked, input_muted, level, MIX_COLORS[*ci], &hint);
                        }
                    }
                });
            }
        });
    }

    // ----------------------------------------------------------------- setup
    fn page_setup(&mut self, ui: &mut egui::Ui, cfg: &mut NodeConfig, view: &View) {
        self.quick_add(ui, cfg);
        ui.add_space(8.0);
        self.your_inputs(ui, cfg, view);
        ui.add_space(8.0);
        ui.columns(2, |cols| {
            // Outputs
            theme::card(&mut cols[0], |ui| {
                ui.set_width(ui.available_width());
                theme::title(ui, "Where sound goes on this PC");
                theme::hint(ui, "Choose the devices Atlas Voice plays its mixes into.");
                ui.add_space(8.0);
                device_combo(ui, "out_mon", "Headphones (Monitor mix)", "What you hear: your headphones or speakers.", &mut cfg.outputs.monitor, &self.outputs);
                show_err(ui, view.out_errors.get("monitor"));
                let voice_hint = if atlas_feed(&self.outputs).is_some() {
                    "Atlas Voice Mic is installed: pick \"Atlas Voice Mic (feed)\" here, then choose \"Microphone (Atlas Voice Mic)\" as your mic in Discord."
                } else {
                    "Optional. Only needed if Discord friends should hear your voice effects or sound pads: pick a virtual cable, then choose its other end as your mic in Discord."
                };
                device_combo(ui, "out_voice", "Virtual mic (Mic mix)", voice_hint, &mut cfg.outputs.voice, &self.outputs);
                show_err(ui, view.out_errors.get("voice"));
                if cfg.role == Role::Streaming {
                    device_combo(ui, "out_stream", "Stream (Stream mix)", "No cable needed: pick any output on this PC, then in OBS add \"Application Audio Capture\" and choose AtlasVoice.exe. (With a virtual cable, use Audio Input Capture on its other end instead.)", &mut cfg.outputs.stream, &self.outputs);
                    show_err(ui, view.out_errors.get("stream"));
                    if cfg.outputs.stream.is_some() && (cfg.outputs.monitor.is_some() || cfg.outputs.voice.is_some()) {
                        theme::notice(ui, Tone::Warn, "If OBS uses Application Audio Capture on Atlas Voice, it hears every mix this PC plays. Leave Headphones and Virtual mic as \"Not set\" here, or OBS gets more than the Stream mix.");
                    }
                } else {
                    theme::label(ui, "Stream mix");
                    theme::hint(ui, "Built on your Streaming PC. Nothing to set here.");
                }
                if self.outputs.is_empty() {
                    theme::notice(ui, Tone::Warn, "No playback devices found. Plug one in, then press Refresh devices.");
                }
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    toggle_switch(ui, &mut cfg.low_latency);
                    ui.vertical(|ui| {
                        ui.label(RichText::new("Lowest latency").color(INK).family(theme::semibold()));
                        ui.label(RichText::new("On by default for every input and output: the smallest buffers Windows allows, sized to each device. Good for rhythm games. Turn off only if you hear crackles.").size(13.0).color(MUTED));
                        let lat = self.sh.latency_tenths.load(Ordering::Relaxed) as f32 / 10.0;
                        if lat > 0.0 {
                            ui.label(RichText::new(format!("Delay added by Atlas Voice right now: about {lat:.0} ms")).size(13.0).color(ACCENT));
                        }
                    });
                });
            });

            // Add a source
            theme::card(&mut cols[1], |ui| {
                ui.set_width(ui.available_width());
                theme::title(ui, "Add an input");
                theme::hint(ui, "Anything you want in the mixer: your mic, Discord, a game, music.");
                ui.add_space(8.0);
                theme::label(ui, "1 · What kind?");
                // Three tiles side by side, or stacked when the card is too narrow.
                let narrow = ui.available_width() < 3.0 * 150.0 + 16.0;
                let w = if narrow { ui.available_width() } else { ((ui.available_width() - 16.0) / 3.0).min(200.0) };
                let layout = if narrow { egui::Layout::top_down(egui::Align::Min) } else { egui::Layout::left_to_right(egui::Align::Min) };
                ui.with_layout(layout, |ui| {
                    if big_choice(ui, w, self.new_app, "An app", "Discord, a game, Spotify").clicked() {
                        self.new_app = true;
                        self.new_dev = None;
                        self.new_is_mic = false;
                        self.apps = crate::appcapture::running_apps();
                    }
                    if big_choice(ui, w, !self.new_app && self.new_kind == SourceKind::Input, "A mic or input", "Mic, capture card, interface").clicked() {
                        self.new_app = false;
                        self.new_kind = SourceKind::Input;
                        self.new_dev = None;
                        self.new_is_mic = true;
                    }
                    if big_choice(ui, w, !self.new_app && self.new_kind == SourceKind::Loopback, "A whole device", "All sound on one output").clicked() {
                        self.new_app = false;
                        self.new_kind = SourceKind::Loopback;
                        self.new_dev = None;
                        self.new_is_mic = false;
                    }
                });
                ui.add_space(6.0);
                theme::label(ui, if self.new_app { "2 · Which app?" } else { "2 · Which device?" });
                let list: Vec<(String, String)> = if self.new_app {
                    std::iter::once((crate::appcapture::ALL_APPS.to_string(), "All PC sound (except apps already in the mixer)".to_string()))
                        .chain(self.apps.iter().map(|e| (format!("{}{e}", crate::appcapture::PREFIX), crate::appcapture::display_name(e))))
                        .collect()
                } else {
                    let l = if self.new_kind == SourceKind::Input { &self.inputs } else { &self.outputs };
                    l.iter().map(|d| (d.clone(), d.clone())).collect()
                };
                ui.horizontal(|ui| {
                    let shown = self.new_dev.as_ref().map(|d| list.iter().find(|(k, _)| k == d).map(|(_, v)| v.clone()).unwrap_or_else(|| d.clone()));
                    egui::ComboBox::from_id_salt("new_dev")
                        .width(ui.available_width().min(330.0))
                        .selected_text(shown.unwrap_or_else(|| if self.new_app { "Choose an app…".into() } else { "Choose a device…".into() }))
                        .show_ui(ui, |ui| {
                            if list.is_empty() {
                                ui.label(RichText::new("Nothing found").color(MUTED));
                            }
                            for (k, v) in &list {
                                ui.selectable_value(&mut self.new_dev, Some(k.clone()), v);
                            }
                        });
                    if self.new_app && glyph::button(ui, glyph::Icon::Refresh, 28.0, 14.0, MUTED, INK).on_hover_text("Refresh the list of open apps").clicked() {
                        self.apps = crate::appcapture::running_apps();
                    }
                });
                if self.new_app {
                    theme::hint(ui, "Open the app first so it shows up here. The app keeps playing to your headphones as normal; Atlas Voice records it for your stream, so its Monitor column starts muted. All PC sound leaves out every app that has its own input, so nothing is heard twice.");
                }
                ui.add_space(6.0);
                theme::label(ui, "3 · Give it a name");
                ui.add(egui::TextEdit::singleline(&mut self.new_name).hint_text("e.g. Mic, Game, Discord").desired_width(ui.available_width().min(380.0)).margin(Vec2::new(8.0, 6.0)));
                if !self.new_app && self.new_kind == SourceKind::Input {
                    ui.checkbox(&mut self.new_is_mic, "This is my microphone (voice effects and noise gate)");
                }
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if theme::primary_enabled(ui, self.new_dev.is_some(), "+  Add input").clicked() {
                        let dev = self.new_dev.clone().unwrap_or_default();
                        let kind = if self.new_app { SourceKind::Input } else { self.new_kind };
                        let mic = !self.new_app && self.new_is_mic && self.new_kind == SourceKind::Input;
                        add_input(cfg, dev, self.new_name.trim(), kind, mic);
                        self.new_dev = None;
                        self.new_name.clear();
                        self.page = Page::Mixer;
                    }
                    if ui.button("Refresh devices").clicked() {
                        let (i, o) = list_devices();
                        self.inputs = i;
                        self.outputs = o;
                    }
                });
            });
        });
        ui.add_space(8.0);
        theme::card(ui, |ui| {
            ui.set_width(ui.available_width());
            theme::title(ui, "Do I need a virtual cable?");
            theme::hint(ui, "No for game audio, Discord and OBS: add them as apps. Only if your Discord friends should hear your voice effects or sound pads do you need one free virtual cable for the Virtual mic.");
            ui.hyperlink_to("Get VB-Audio Virtual Cable (only for the virtual mic) ↗", "https://vb-audio.com/Cable/");
        });
    }

    /// Every input on both PCs, with what it records and a Remove button.
    fn your_inputs(&mut self, ui: &mut egui::Ui, cfg: &mut NodeConfig, view: &View) {
        let my_id = cfg.node_id;
        // (key, name, what it records, which PC, removable)
        let mut rows: Vec<((u64, u32), String, String, String, bool)> = cfg
            .channels
            .iter()
            .map(|c| ((my_id, c.id), c.name.clone(), source_desc(&c.device, c.kind), "This PC".to_string(), c.device != SOUNDBOARD_DEV))
            .collect();
        if let Some(p) = &view.peer {
            rows.extend(p.channels.iter().map(|c| ((p.node_id, c.id), c.name.clone(), source_desc(&c.device, c.kind), p.name.clone(), c.device != SOUNDBOARD_DEV)));
        }
        let mut remove: Option<(u64, u32)> = None;
        theme::card(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                theme::title(ui, "Your inputs");
                theme::hint(ui, &format!("{} in the mixer", rows.len()));
            });
            ui.add_space(4.0);
            for (key, name, what, pc, removable) in &rows {
                let asking = self.confirm_remove == Some(*key);
                egui::Frame::none()
                    .fill(if asking { MUTED_FILL } else { PANEL2 })
                    .stroke(Stroke::new(1.0_f32, if asking { BAD } else { LINE }))
                    .rounding(Rounding::same(8.0))
                    .inner_margin(Margin::symmetric(12.0, 6.0))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(name).color(INK).family(theme::semibold()));
                            ui.label(RichText::new(format!("{what} · {pc}")).size(13.0).color(MUTED));
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if !removable {
                                    ui.label(RichText::new("Built in").size(12.5).color(FAINT));
                                } else if asking {
                                    if ui.button("Keep").clicked() {
                                        self.confirm_remove = None;
                                    }
                                    let yes = egui::Button::new(RichText::new("Remove").color(Color32::WHITE).family(theme::semibold())).fill(Color32::from_rgb(0xbe, 0x2a, 0x45));
                                    if ui.add(yes).clicked() {
                                        remove = Some(*key);
                                        self.confirm_remove = None;
                                    }
                                    ui.label(RichText::new(format!("Remove {name}?")).color(BAD));
                                } else if ui.add(egui::Button::new(RichText::new("Remove").size(13.5).color(MUTED)).frame(false)).on_hover_text("Remove this input from Atlas Voice").clicked() {
                                    self.confirm_remove = Some(*key);
                                }
                            });
                        });
                    });
                ui.add_space(4.0);
            }
        });
        if let Some((node, id)) = remove {
            let skey = send_key(node, id);
            for m in cfg.mixes.iter_mut() {
                m.sends.remove(&skey);
            }
            if node == my_id {
                cfg.channels.retain(|c| c.id != id);
            } else if let Some(p) = &view.peer {
                self.sh.send_control(p.addr, &ControlMsg::RemoveChannel { target: p.node_id, chan_id: id });
                if let Some(pp) = lk(&self.sh.peer).as_mut() {
                    pp.channels.retain(|c| c.id != id);
                }
            }
            if self.selected == Some((node, id)) {
                self.selected = None;
            }
        }
    }

    /// One-click buttons for the usual inputs, so most people never need the form.
    fn quick_add(&mut self, ui: &mut egui::Ui, cfg: &mut NodeConfig) {
        let has = |cfg: &NodeConfig, dev: &str| cfg.channels.iter().any(|c| c.device == dev);
        let mut chips: Vec<(String, String, String, SourceKind, bool)> = Vec::new(); // label, device, name, kind, mic
        if !cfg.channels.iter().any(|c| c.settings.is_mic) {
            if let Some(m) = crate::audio::best_mic(&self.inputs).as_ref() {
                chips.push((format!("My mic ({})", short_dev(m)), m.clone(), "Mic".into(), SourceKind::Input, true));
            }
        }
        for card in self.inputs.iter().filter(|d| is_capture_card(d)) {
            if !has(cfg, card) {
                chips.push((format!("Capture card ({})", short_dev(card)), card.clone(), "Game (capture card)".into(), SourceKind::Input, false));
            }
        }
        for (exe, label) in [("Discord.exe", "Discord"), ("Spotify.exe", "Spotify")] {
            let dev = format!("{}{exe}", crate::appcapture::PREFIX);
            if self.apps.iter().any(|a| a.eq_ignore_ascii_case(exe)) && !has(cfg, &dev) {
                chips.push((format!("{label}"), dev, label.into(), SourceKind::Input, false));
            }
        }
        if !has(cfg, crate::appcapture::ALL_APPS) {
            chips.push(("All PC sound".into(), crate::appcapture::ALL_APPS.into(), "PC sound".into(), SourceKind::Input, false));
        }
        theme::card(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                theme::title(ui, "Quick add");
                theme::hint(ui, "One click adds it to the mixer, set up the usual way.");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button("Refresh").clicked() {
                        let (i, o) = list_devices();
                        self.inputs = i;
                        self.outputs = o;
                        self.apps = crate::appcapture::running_apps();
                    }
                });
            });
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
                if chips.is_empty() {
                    ui.label(RichText::new("Everything common is already added. Open Discord or a game, then press Refresh.").color(FAINT));
                }
                for (label, dev, name, kind, mic) in chips {
                    let b = egui::Button::new(RichText::new(format!("+  {label}")).color(INK).family(theme::semibold())).fill(PANEL2).stroke(Stroke::new(1.0_f32, theme::LINE2)).rounding(Rounding::same(8.0)).min_size(Vec2::new(0.0, 34.0));
                    if ui.add(b).clicked() {
                        add_input(cfg, dev, &name, kind, mic);
                    }
                }
            });
            if cfg.role == Role::Streaming && self.inputs.iter().any(|d| is_capture_card(d)) {
                ui.add_space(4.0);
                theme::notice(ui, Tone::Good, "Capture card found. Its audio goes straight into the Stream mix on this PC with no network delay. For perfect lip-sync you can instead keep the capture card's audio in OBS's Video Capture Device and leave it out of Atlas Voice.");
            }
        });
    }

    // --------------------------------------------------------------- pairing
    fn page_pairing(&mut self, ui: &mut egui::Ui, cfg: &mut NodeConfig, view: &View) {
        ui.columns(2, |cols| {
            theme::card(&mut cols[0], |ui| {
                ui.set_width(ui.available_width());
                theme::title(ui, "This PC");
                ui.add_space(4.0);
                theme::label(ui, "Name");
                ui.add(egui::TextEdit::singleline(&mut cfg.node_name).desired_width(ui.available_width().min(320.0)).margin(Vec2::new(8.0, 6.0)));
                theme::hint(ui, "Shown on your other PC and on Stream Deck keys.");
                ui.add_space(8.0);
                theme::label(ui, "What does this PC do?");
                ui.horizontal(|ui| {
                    let w = ((ui.available_width() - 8.0) / 2.0).clamp(150.0, 260.0);
                    if big_choice(ui, w, cfg.role == Role::Gaming, "Gaming PC", "Where you play").clicked() {
                        cfg.role = Role::Gaming;
                    }
                    if big_choice(ui, w, cfg.role == Role::Streaming, "Streaming PC", "Runs OBS and builds the stream mix").clicked() {
                        cfg.role = Role::Streaming;
                    }
                });
                theme::hint(ui, "Your mic can be plugged into either one.");
            });
            theme::card(&mut cols[1], |ui| {
                ui.set_width(ui.available_width());
                theme::title(ui, "Connect to your other PC");
                ui.add_space(4.0);
                match &view.peer {
                    Some(p) => theme::notice(ui, Tone::Good, &format!("Paired with {} ({}) at {}.", p.name, p.role.label(), p.addr)),
                    None => theme::notice(ui, Tone::Warn, "Looking for your other PC. Open Atlas Voice there and type the same room code."),
                }
                ui.add_space(6.0);
                theme::label(ui, "Room code");
                ui.add(egui::TextEdit::singleline(&mut cfg.room_code).desired_width(200.0).margin(Vec2::new(8.0, 6.0)).font(egui::FontId::new(18.0, theme::semibold())));
                theme::hint(ui, "Use the same code on both PCs on the same home network. Different networks? Use the internet option below.");
                ui.add_space(8.0);
                theme::label(ui, "This PC's address");
                ui.horizontal(|ui| {
                    let addr = format!("{}:{}", self.ip, self.sh.bound_port);
                    ui.label(RichText::new(&addr).size(17.0).color(INK).family(theme::semibold()));
                    if ui.small_button("Copy").clicked() {
                        ui.ctx().copy_text(addr);
                    }
                });
                ui.add_space(8.0);
                theme::label(ui, "Not finding it? Connect by address");
                ui.add(egui::TextEdit::singleline(&mut cfg.manual_peer).hint_text("e.g. 192.168.1.20:47801").desired_width(260.0).margin(Vec2::new(8.0, 6.0)));
                theme::hint(ui, "Type the address shown on your other PC. Also allow Atlas Voice through Windows Firewall on private networks.");
            });
        });
        ui.add_space(10.0);
        self.internet_card(ui, cfg, view);
        ui.add_space(10.0);
        self.network_audio_card(ui, cfg, view);
    }

    /// Bandwidth between the PCs right now, in Mbps (sent, received).
    fn net_rates(&mut self) -> (f64, f64) {
        let (tx, rx) = (self.sh.tx_bytes.load(Ordering::Relaxed), self.sh.rx_bytes.load(Ordering::Relaxed));
        let (t0, tx0, rx0) = self.net_sample;
        let dt = t0.elapsed().as_secs_f64();
        if dt >= 1.0 {
            self.net_rate = ((tx - tx0) as f64 * 8.0 / dt / 1e6, (rx - rx0) as f64 * 8.0 / dt / 1e6);
            self.net_sample = (Instant::now(), tx, rx);
        }
        self.net_rate
    }

    /// Audio quality between the PCs (Opus or uncompressed) and live bandwidth.
    fn network_audio_card(&mut self, ui: &mut egui::Ui, cfg: &mut NodeConfig, view: &View) {
        let (up, down) = self.net_rates();
        let inputs = cfg.channels.len();
        theme::card(ui, |ui| {
            ui.set_width(ui.available_width());
            theme::title(ui, "Network audio");
            theme::hint(ui, "How audio travels between your two PCs. Compressed (Opus, the codec Discord uses) adds only 2.5 ms and needs about 10x less bandwidth, so it runs fine over Wi-Fi and internet connections of 20 Mbps or less.");
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
                for (kbps, title, hint) in [
                    (64u32, "Light", "~0.08 Mbps per input. Slow connections."),
                    (128, "Standard", "~0.15 Mbps per input. Sounds the same for streaming."),
                    (192, "High", "~0.2 Mbps per input. For music."),
                    (0, "Uncompressed", "~1.6 Mbps per input. Wired home network only."),
                ] {
                    let on = cfg.net_kbps == kbps;
                    let b = egui::Button::new(RichText::new(title).color(if on { Color32::WHITE } else { INK }).family(theme::semibold()))
                        .fill(if on { theme::BUTTON } else { PANEL2 })
                        .rounding(Rounding::same(8.0))
                        .min_size(Vec2::new(120.0, 34.0));
                    if ui.add(b).on_hover_text(hint).clicked() {
                        cfg.net_kbps = kbps;
                    }
                }
            });
            ui.add_space(6.0);
            let per_input = if cfg.net_kbps == 0 { 1.6 } else { cfg.net_kbps as f64 * 1.15 / 1000.0 };
            theme::hint(ui, &format!("With your {inputs} input(s) on this PC that's about {:.1} Mbps sent to the other PC.", per_input * inputs as f64));
            match &view.peer {
                Some(p) => {
                    let codec = if cfg.net_kbps > 0 && p.opus { "Opus" } else if cfg.net_kbps > 0 { "uncompressed (the other PC needs updating for Opus)" } else { "uncompressed" };
                    theme::notice(ui, Tone::Good, &format!("Right now: {up:.2} Mbps up, {down:.2} Mbps down. Sending {codec}."));
                }
                None => theme::hint(ui, "Connect your other PC to see the live bandwidth."),
            }
        });
    }

    /// Pairing PCs that are on different networks (different houses, Wi-Fi vs. hotspot…).
    fn internet_card(&mut self, ui: &mut egui::Ui, cfg: &mut NodeConfig, view: &View) {
        theme::card(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                toggle_switch(ui, &mut cfg.internet);
                ui.vertical(|ui| {
                    theme::title(ui, "PCs on different networks");
                    theme::hint(ui, "Connect over the internet when your PCs aren't on the same Wi-Fi or router. The link is encrypted.");
                });
            });
            if !cfg.internet {
                return;
            }
            ui.add_space(8.0);
            if let Some(p) = view.peer.as_ref().filter(|p| p.secure) {
                let how = if crate::crypto::is_local(&p.addr) { "on this network" } else { "over the internet" };
                theme::notice(ui, Tone::Good, &format!("Connected to {} {how}, encrypted.", p.name));
                ui.add_space(6.0);
            }
            ui.columns(2, |cols| {
                // Step 1: this PC's code
                let ui = &mut cols[0];
                theme::label(ui, "1 · Send this code to your other PC");
                match crate::net::my_code(&self.sh) {
                    Some(code) => {
                        let short = format!("{}…{}", &code[..14], &code[code.len() - 6..]);
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(short).size(16.0).color(INK).family(egui::FontFamily::Monospace)).on_hover_text(&code);
                            if theme::primary(ui, "Copy code").clicked() {
                                ui.ctx().copy_text(code.clone());
                            }
                        });
                    }
                    None => {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label(RichText::new("Finding this PC's internet address…").color(MUTED));
                        });
                    }
                }
                let upnp = lk(&self.sh.upnp).1.clone();
                if let Some(a) = *lk(&self.sh.public_addr) {
                    theme::hint(ui, &format!("Internet address: {}. {}", a.ip(), upnp));
                } else if !upnp.is_empty() {
                    theme::hint(ui, &upnp);
                }
                theme::hint(ui, "Anyone with this code can connect to this PC's mixer, so only send it to yourself (for example in a private Discord DM to your own alt).");
                ui.horizontal(|ui| {
                    if ui.small_button("Make a new code").on_hover_text("Old codes stop working. You'll need to send the new one.").clicked() {
                        cfg.net_secret = crate::crypto::new_secret_b64();
                    }
                });

                // Step 2: paste theirs
                let ui = &mut cols[1];
                theme::label(ui, "2 · Paste your other PC's code here");
                if self.code_input.is_empty() && !cfg.remote_code.is_empty() {
                    self.code_input = cfg.remote_code.clone();
                }
                ui.add(egui::TextEdit::singleline(&mut self.code_input).hint_text("AV1-…").desired_width(ui.available_width()).margin(Vec2::new(8.0, 6.0)).font(egui::TextStyle::Monospace));
                let parsed = if self.code_input.trim().is_empty() { None } else { Some(crate::crypto::ConnCode::decode(&self.code_input)) };
                ui.horizontal(|ui| {
                    let valid = matches!(parsed, Some(Ok(_)));
                    if theme::primary_enabled(ui, valid, "Connect").clicked() {
                        cfg.remote_code = self.code_input.trim().to_string();
                    }
                    if !cfg.remote_code.is_empty() && ui.button("Forget").clicked() {
                        cfg.remote_code.clear();
                        self.code_input.clear();
                    }
                });
                match parsed {
                    Some(Err(e)) => theme::notice(ui, Tone::Bad, &e),
                    Some(Ok(c)) if c.secret == *lk(&self.sh.own_key) => theme::notice(ui, Tone::Bad, "That's this PC's own code. Paste the code from your other PC."),
                    _ => {}
                }
                if !cfg.remote_code.is_empty() && view.peer.as_ref().map(|p| !p.secure).unwrap_or(true) {
                    theme::notice(ui, Tone::Warn, "Trying to reach your other PC… If it doesn't connect within 15 seconds, paste each PC's code into the other one so both sides knock at once.");
                }
                theme::hint(ui, "Doing it in one direction is usually enough. Some mobile hotspots and strict networks block direct links; then use Tailscale or open UDP port 47801 on the router.");
            });
        });
    }

    // --------------------------------------------------------------- hotkeys
    fn page_hotkeys(&mut self, ui: &mut egui::Ui, cfg: &mut NodeConfig) {
        theme::card(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                theme::title(ui, "Global hotkeys");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    toggle_switch(ui, &mut cfg.hotkeys_enabled);
                    ui.label(RichText::new(if cfg.hotkeys_enabled { "On" } else { "Off" }).color(MUTED));
                });
            });
            theme::hint(ui, "These work in games and other apps. Mic actions change every mic on both PCs. Click a shortcut to change it, then press the new keys.");
            if let Some((what, at)) = lk(&self.sh.last_hotkey).clone() {
                if at.elapsed() < Duration::from_secs(4) {
                    theme::pill(ui, &format!("{what}"), Tone::Good);
                }
            }
            ui.add_space(8.0);
            let hk_errors = lk(&self.sh.hotkey_errors).clone();
            ui.add_enabled_ui(cfg.hotkeys_enabled, |ui| {
                egui::Grid::new("hotkeys").num_columns(3).spacing([24.0, 8.0]).striped(false).show(ui, |ui| {
                    theme::label(ui, "Action");
                    theme::label(ui, "Shortcut");
                    ui.label("");
                    ui.end_row();
                    for (i, h) in cfg.hotkeys.iter().enumerate() {
                        ui.label(RichText::new(h.action.label()).color(INK));
                        let text = if self.capturing == Some(i) {
                            RichText::new("Press keys…  (Esc cancels)").color(WARN)
                        } else if h.combo.is_empty() {
                            RichText::new("Not set").color(FAINT)
                        } else {
                            RichText::new(&h.combo).family(theme::semibold())
                        };
                        if ui.add(egui::Button::new(text).min_size(Vec2::new(190.0, 30.0))).clicked() {
                            self.capturing = Some(i);
                        }
                        match hk_errors.get(&i) {
                            Some(e) => {
                                theme::pill(ui, &format!("{e}"), Tone::Warn);
                            }
                            None if !h.combo.is_empty() && cfg.hotkeys_enabled => {
                                theme::pill(ui, "Ready", Tone::Good);
                            }
                            None => {
                                ui.label("");
                            }
                        }
                        ui.end_row();
                    }
                });
            });
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.button("Reset to defaults").clicked() {
                    cfg.hotkeys = default_hotkeys();
                    self.capturing = None;
                }
                theme::hint(ui, "Backspace clears a shortcut. Shortcuts need Ctrl, Alt, Shift or Win, except F1–F24.");
            });
        });
    }

    // ----------------------------------------------------------- stream deck
    fn page_streamdeck(&mut self, ui: &mut egui::Ui) {
        let ok = self.sh.control_ok.load(Ordering::SeqCst);
        theme::card(ui, |ui| {
            ui.set_width(ui.available_width());
            theme::title(ui, "Status");
            if ok {
                theme::notice(ui, Tone::Good, "Ready. The Atlas Voice Stream Deck plugin on this PC can connect.");
            } else {
                theme::notice(ui, Tone::Warn, "Off: another copy of Atlas Voice on this PC is already handling the Stream Deck.");
            }
            theme::hint(ui, "The installer adds the plugin for you. Install Atlas Voice on the PC your Stream Deck is plugged into; its keys can control channels on both PCs.");
        });
        ui.add_space(8.0);
        ui.columns(2, |cols| {
            theme::card(&mut cols[0], |ui| {
                ui.set_width(ui.available_width());
                theme::title(ui, "Keys");
                for (k, d) in [
                    ("Mute", "Mute or unmute a channel"),
                    ("Monitor (M)", "Add or remove a channel from your headphones"),
                    ("Stream (S)", "Put a channel on stream or take it off"),
                    ("Voice out (V)", "Add or remove a channel from the virtual mic"),
                    ("Voice Effect", "Switch to an effect; press again for Clean"),
                ] {
                    feature_row(ui, k, d);
                }
            });
            theme::card(&mut cols[1], |ui| {
                ui.set_width(ui.available_width());
                theme::title(ui, "Stream Deck+ dials");
                feature_row(ui, "Volume Dial", "Turn for volume, push to mute, hold the screen for 0 dB");
                feature_row(ui, "Voice Effect Dial", "Turn to pick an effect, push and turn for its amount");
            });
        });
    }

    // --------------------------------------------------------------- updates
    fn page_updates(&mut self, ui: &mut egui::Ui, cfg: &mut NodeConfig) {
        let st = lk(&self.sh.update).clone();
        theme::card(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    theme::label(ui, "Installed version");
                    ui.label(theme::big(format!("v{}", updater::CURRENT)));
                });
                ui.add_space(40.0);
                ui.vertical(|ui| {
                    theme::label(ui, "Last checked");
                    let when = match st.last_check {
                        Some(t) => ago(t.elapsed()),
                        None => "Not yet".into(),
                    };
                    ui.label(theme::big(when));
                });
            });
            ui.add_space(8.0);
            match &st.status {
                // Before the first check it can't know yet (it used to say "latest" here anyway).
                Status::Idle => theme::notice(ui, Tone::Off, "Not checked yet. Atlas Voice checks a few seconds after opening, or press Check now."),
                Status::UpToDate => theme::notice(ui, Tone::Good, "You're on the latest version."),
                Status::Checking => theme::notice(ui, Tone::Accent, "Checking for updates…"),
                Status::NoInfo => theme::notice(ui, Tone::Off, "No update info published yet. Atlas Voice will check again later."),
                Status::Available(r) => {
                    theme::notice(ui, Tone::Accent, &format!("Version {} is available.", r.version));
                    if !r.notes.is_empty() {
                        theme::label(ui, "What's new");
                        ui.label(RichText::new(&r.notes).color(INK));
                    }
                    ui.add_space(4.0);
                    if theme::primary(ui, &format!("Install v{} and restart", r.version)).clicked() {
                        self.sh.save();
                        updater::request(&self.sh, updater::Cmd::Install);
                    }
                    theme::hint(ui, "Takes about a minute. Atlas Voice closes, updates, and opens again by itself. Your settings are kept.");
                }
                Status::Downloading => theme::notice(ui, Tone::Accent, "Downloading the update…"),
                Status::Installing => theme::notice(ui, Tone::Accent, "Installing… Atlas Voice will restart by itself."),
                Status::Failed(e) => theme::notice(ui, Tone::Warn, &format!("Update check failed: {e}. It will try again later.")),
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let busy = matches!(st.status, Status::Checking | Status::Downloading | Status::Installing);
                if ui.add_enabled(!busy, egui::Button::new("Check now")).clicked() {
                    updater::request(&self.sh, updater::Cmd::Check);
                }
                ui.checkbox(&mut cfg.auto_update, "Check automatically (every 30 minutes)");
                ui.checkbox(&mut cfg.auto_install, "Install updates by themselves").on_hover_text("Updates install when you close Atlas Voice, so it never restarts while you're using it.");
            });
            theme::hint(ui, "Updates come only from Atlas and are signed. Atlas Voice won't install a file that fails the signature check.");
        });
    }
}

impl eframe::App for DuoApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.frame(ctx);
    }

    /// Closing the window: install a waiting update (if automatic updates are on).
    fn on_exit(&mut self) {
        self.sh.save();
        // PC audio on: Windows plays on your real speakers again while Atlas Voice is closed.
        crate::pcaudio::give_back(&lk(&self.sh.cfg));
        updater::install_on_exit(&self.sh);
    }
}

// --------------------------------------------------------------------- bits

fn role_color(r: Role) -> Color32 {
    match r {
        Role::Gaming => GAMING,
        Role::Streaming => STREAMING,
    }
}

fn tag(ui: &mut egui::Ui, text: &str) {
    theme::chip(ui, text, 11.0, ACCENT, Color32::from_rgb(0x1a, 0x5c, 0x56), Color32::from_rgb(0x0b, 0x2b, 0x2b));
}

fn feature_row(ui: &mut egui::Ui, name: &str, desc: &str) {
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new(name).color(INK).family(theme::semibold()));
        ui.label(RichText::new(desc).color(MUTED));
    });
}

fn ago(d: Duration) -> String {
    let s = d.as_secs();
    match s {
        0..=59 => "Just now".into(),
        60..=3599 => format!("{} min ago", s / 60),
        _ => format!("{} h ago", s / 3600),
    }
}

/// Large selectable tile with a title and a hint line.
fn big_choice(ui: &mut egui::Ui, w: f32, selected: bool, title: &str, hint: &str) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 58.0), egui::Sense::click());
    let (fill, stroke) = if selected {
        (Color32::from_rgb(0x0b, 0x2b, 0x2b), Stroke::new(1.5_f32, ACCENT))
    } else if resp.hovered() {
        (theme::HOVER, Stroke::new(1.0_f32, theme::LINE2))
    } else {
        (PANEL2, Stroke::new(1.0_f32, theme::LINE2))
    };
    let p = ui.painter();
    p.rect(rect, Rounding::same(10.0), fill, stroke);
    p.text(rect.left_top() + Vec2::new(12.0, 10.0), egui::Align2::LEFT_TOP, title, egui::FontId::new(15.0, theme::semibold()), INK);
    p.text(rect.left_top() + Vec2::new(12.0, 32.0), egui::Align2::LEFT_TOP, hint, egui::FontId::proportional(12.5), MUTED);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// iOS-style on/off switch.
fn toggle_switch(ui: &mut egui::Ui, on: &mut bool) -> egui::Response {
    let size = Vec2::new(44.0, 24.0);
    let (rect, mut resp) = ui.allocate_exact_size(size, egui::Sense::click());
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    let t = ui.ctx().animate_bool(resp.id, *on);
    let bg = if *on { theme::BUTTON } else { theme::LINE2 };
    let p = ui.painter();
    p.rect_filled(rect, Rounding::same(12.0), bg);
    let x = egui::lerp(rect.left() + 12.0..=rect.right() - 12.0, t);
    p.circle_filled(egui::pos2(x, rect.center().y), 9.0, Color32::WHITE);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn show_err(ui: &mut egui::Ui, e: Option<&String>) {
    if let Some(e) = e {
        theme::notice(ui, Tone::Bad, e);
    }
}

fn device_combo(ui: &mut egui::Ui, id: &str, label: &str, hint: &str, value: &mut Option<String>, list: &[String]) {
    theme::label(ui, label);
    egui::ComboBox::from_id_salt(id)
        .width(ui.available_width().min(380.0))
        .selected_text(value.clone().unwrap_or_else(|| "Not set".into()))
        .show_ui(ui, |ui| {
            ui.selectable_value(value, None, "Not set");
            for d in list {
                ui.selectable_value(value, Some(d.clone()), d);
            }
        });
    theme::hint(ui, hint);
    ui.add_space(6.0);
}

// ------------------------------------------------------------- grid mixer

const MIX_NAMES: [&str; 3] = ["Monitor mix", "Stream mix", "Mic mix"];
const MIX_ICONS: [glyph::Icon; 3] = [glyph::Icon::Headphones, glyph::Icon::Broadcast, glyph::Icon::Mic];
const MIX_HINTS: [&str; 3] = ["What you hear in your headphones", "What your viewers hear (OBS)", "What Discord and in-game chat hear"];
const MIX_COLORS: [Color32; 3] = [
    Color32::from_rgb(0x2d, 0xd4, 0xbf), // teal
    Color32::from_rgb(0xc0, 0x84, 0xfc), // violet
    Color32::from_rgb(0xfb, 0xbf, 0x24), // amber
];
const HEADER_H: f32 = 76.0;
const ROW_H: f32 = 62.0;
const DB_MIN: f32 = -60.0;
/// Faders stop at the normal level (0 dB): turn down, never boost.
const DB_MAX: f32 = crate::config::VOL_MAX_DB;
const MUTED_FILL: Color32 = Color32::from_rgb(0x3a, 0x14, 0x1d);

#[derive(Clone, Copy, PartialEq)]
enum RowKind {
    Mic,
    App,
    /// Capture card (console via HDMI).
    Capture,
    Pads,
    Device,
}

struct RowInfo<'a> {
    name: &'a str,
    pc: &'a str,
    role: Role,
    kind: RowKind,
    allow_mic: bool,
    error: Option<&'a String>,
    selected: bool,
    removable: bool,
    /// Can be dragged up/down (inputs on this PC).
    draggable: bool,
    /// The app's real icon, when it's an app that's running.
    icon: Option<egui::TextureId>,
}

fn row_kind(device: &str, s: &ChannelSettings) -> RowKind {
    if device == SOUNDBOARD_DEV {
        RowKind::Pads
    } else if s.is_mic {
        RowKind::Mic
    } else if crate::appcapture::is_app_device(device) {
        RowKind::App
    } else if crate::audio::is_capture_card(device) {
        RowKind::Capture
    } else {
        RowKind::Device
    }
}

fn db_to_t(db: f32) -> f32 {
    ((db - DB_MIN) / (DB_MAX - DB_MIN)).clamp(0.0, 1.0)
}

fn level_t(level: f32) -> f32 {
    let db = 20.0 * level.max(1e-5).log10();
    db_to_t(db.min(DB_MAX))
}

fn db_text(db: f32) -> String {
    if db <= DB_MIN { "-∞ dB".into() } else if db >= DB_MAX - 0.05 { "0 dB · max".into() } else { format!("{:.1} dB", db) }
}

/// Horizontal fader with the live level drawn inside the track.
/// Drag or scroll to change, double-click for 0 dB.
fn hfader(ui: &mut egui::Ui, w: f32, db: &mut f32, min: f32, active: bool, level: f32, color: Color32) -> egui::Response {
    let (rect, mut resp) = ui.allocate_exact_size(Vec2::new(w, 24.0), egui::Sense::click_and_drag());
    let track = egui::Rect::from_center_size(rect.center(), Vec2::new(w - 16.0, 8.0));
    let range = DB_MAX - min;
    let before = *db;
    if resp.double_clicked() {
        *db = 0.0;
    } else if resp.dragged() || resp.clicked() {
        if let Some(p) = resp.interact_pointer_pos() {
            let t = ((p.x - track.left()) / track.width()).clamp(0.0, 1.0);
            *db = min + t * range;
        }
    }
    let steps = theme::wheel_steps(ui, &resp);
    if steps != 0.0 {
        *db = (*db + steps).clamp(min, DB_MAX);
    }
    if *db != before {
        *db = (*db * 2.0).round() / 2.0;
        resp.mark_changed();
    }
    let t = ((*db - min) / range).clamp(0.0, 1.0);
    let p = ui.painter();
    p.rect_filled(track, Rounding::same(4.0), theme::DEEP);
    let c = if active { color } else { FAINT.gamma_multiply(0.5) };
    if active {
        let lt = (((20.0 * level.max(1e-5).log10()).min(DB_MAX) - min) / range).clamp(0.0, 1.0).min(t);
        if lt > 0.0 {
            let mut lv = track;
            lv.set_right(track.left() + track.width() * lt);
            p.rect_filled(lv, Rounding::same(4.0), GOOD);
        }
    }
    let x = track.left() + track.width() * t;
    let x0 = track.left() + track.width() * ((0.0 - min) / range);
    p.line_segment([egui::pos2(x0, track.bottom() + 2.0), egui::pos2(x0, track.bottom() + 5.0)], Stroke::new(1.0_f32, theme::LINE2));
    let hot = resp.hovered() || resp.dragged();
    p.circle(egui::pos2(x, track.center().y), if hot { 9.0 } else { 8.0 }, c, Stroke::new(2.0_f32, theme::DEEP));
    resp.on_hover_cursor(egui::CursorIcon::ResizeHorizontal).on_hover_text(format!("{}  ·  drag, scroll, double-click for 0 dB", db_text(*db)))
}

/// Speaker button: a speaker when on, a crossed-out red speaker when muted, a lock when it can't be changed.
fn mute_button(ui: &mut egui::Ui, muted: bool, locked: bool, hint: &str) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(30.0, 30.0), egui::Sense::click());
    let p = ui.painter();
    if resp.hovered() && !locked {
        p.rect_filled(rect, Rounding::same(5.0), theme::HOVER);
    }
    let (icon, color) = if locked { (glyph::Icon::Lock, FAINT) } else if muted { (glyph::Icon::SpeakerOff, BAD) } else { (glyph::Icon::Speaker, INK) };
    glyph::paint(p, egui::Rect::from_center_size(rect.center(), Vec2::splat(16.0)), icon, color);
    resp.on_hover_cursor(if locked { egui::CursorIcon::NotAllowed } else { egui::CursorIcon::PointingHand }).on_hover_text(hint)
}

/// Colors for the mixes the user creates.
fn custom_color(i: usize) -> Color32 {
    const C: [Color32; 6] = [
        Color32::from_rgb(0xf4, 0x72, 0xb6), // pink
        Color32::from_rgb(0x60, 0xa5, 0xfa), // blue
        Color32::from_rgb(0xa3, 0xe6, 0x35), // lime
        Color32::from_rgb(0xfb, 0x92, 0x3c), // orange
        Color32::from_rgb(0x22, 0xd3, 0xee), // cyan
        Color32::from_rgb(0xf8, 0x71, 0x71), // red
    ];
    C[i % C.len()]
}

/// Column header for one mix: icon, name, where it plays, and its master
/// fader. Returns the click response of the name area.
#[allow(clippy::too_many_arguments)]
#[derive(Default)]
struct HeaderAct {
    /// Clicked the title: open the mix's settings.
    open: bool,
    /// Clicked 🗑: ask "Delete this mix?".
    trash: bool,
    /// Answered the question.
    delete: bool,
    keep: bool,
    rect: Option<egui::Rect>,
}

#[allow(clippy::too_many_arguments)]
fn mix_header(ui: &mut egui::Ui, w: f32, name: &str, icon: glyph::Icon, color: Color32, dev: &str, db: &mut f32, mute: &mut bool, level: f32, hint: &str, asking: bool) -> HeaderAct {
    let mut act = HeaderAct::default();
    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, HEADER_H), egui::Sense::hover());
    act.rect = Some(rect);
    if asking {
        // "Delete this mix?" with Delete / Keep, in place of the header.
        ui.painter().rect(rect, Rounding::same(6.0), MUTED_FILL, Stroke::new(1.0_f32, BAD));
        let n: String = name.chars().take(18).collect();
        ui.painter().text(rect.left_top() + Vec2::new(12.0, 10.0), egui::Align2::LEFT_TOP, format!("Delete {n}?"), egui::FontId::new(14.5, theme::semibold()), INK);
        let mut c = ui.new_child(egui::UiBuilder::new().max_rect(egui::Rect::from_min_max(rect.left_top() + Vec2::new(10.0, 36.0), rect.right_bottom() - Vec2::new(10.0, 6.0))).layout(egui::Layout::left_to_right(egui::Align::Center)));
        c.spacing_mut().item_spacing.x = 6.0;
        let yes = egui::Button::new(RichText::new("Delete").color(Color32::WHITE).family(theme::semibold())).fill(Color32::from_rgb(0xbe, 0x2a, 0x45)).rounding(Rounding::same(7.0)).min_size(Vec2::new(70.0, 28.0));
        if c.add(yes).clicked() {
            act.delete = true;
        }
        if c.add(egui::Button::new("Keep").rounding(Rounding::same(7.0)).min_size(Vec2::new(56.0, 28.0))).clicked() {
            act.keep = true;
        }
        return act;
    }
    let title_rect = egui::Rect::from_min_size(rect.min, Vec2::new(w, 46.0));
    let title = ui.interact(title_rect, ui.id().with(("mixhdr", name, rect.min.x as i32)), egui::Sense::click());
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(egui::Layout::top_down(egui::Align::Min)));
    let p = ui.painter();
    p.rect(rect, Rounding::same(6.0), if title.hovered() { theme::HOVER } else { theme::PANEL }, Stroke::new(1.0_f32, LINE));
    let bar = egui::Rect::from_min_size(rect.left_bottom() + Vec2::new(10.0, -4.0), Vec2::new((w - 20.0) * if *mute { 0.0 } else { level_t(level) }, 2.0));
    p.rect_filled(bar, Rounding::same(1.0), color);
    glyph::paint(p, egui::Rect::from_min_size(rect.left_top() + Vec2::new(12.0, 12.0), Vec2::splat(16.0)), icon, color);
    let (name_f, dev_f) = (egui::FontId::new(14.5, theme::semibold()), egui::FontId::proportional(12.5));
    p.text(rect.left_top() + Vec2::new(38.0, 10.0), egui::Align2::LEFT_TOP, fit(ui, name, &name_f, w - 46.0), name_f, INK);
    p.text(rect.left_top() + Vec2::new(38.0, 29.0), egui::Align2::LEFT_TOP, fit(ui, dev, &dev_f, w - 46.0), dev_f, MUTED);
    child.add_space(46.0);
    let bin = child.horizontal(|ui| {
        ui.add_space(6.0);
        ui.spacing_mut().item_spacing.x = 4.0;
        let mut m = *mute;
        if mute_button_small(ui, &mut m, &format!("Mute the whole {name}")).clicked() {
            *mute = !*mute;
        }
        hfader(ui, w - 78.0, db, DB_MIN, !*mute, level, color).on_hover_text(hint);
        // The bin at the end of the fader row deletes the mix (asks first).
        let (r, resp) = ui.allocate_exact_size(Vec2::new(22.0, 24.0), egui::Sense::click());
        glyph::paint(ui.painter(), egui::Rect::from_center_size(r.center(), Vec2::splat(13.0)), glyph::Icon::Trash, if resp.hovered() { BAD } else { FAINT });
        resp
    });
    let bin = bin.inner;
    if bin.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(format!("Delete {name}")).clicked() {
        act.trash = true;
    } else if title.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(hint).clicked() {
        act.open = true;
    }
    act
}

/// `text` cut to fit `max_w` points in `font`, ending in "…" when it's cut.
fn fit(ui: &egui::Ui, text: &str, font: &egui::FontId, max_w: f32) -> String {
    let width = |t: &str| ui.fonts(|f| f.layout_no_wrap(t.to_string(), font.clone(), INK).size().x);
    if width(text) <= max_w {
        return text.to_string();
    }
    let chars: Vec<char> = text.chars().collect();
    for n in (1..chars.len()).rev() {
        let t = format!("{}…", chars[..n].iter().collect::<String>().trim_end());
        if width(&t) <= max_w {
            return t;
        }
    }
    "…".into()
}

fn mute_button_small(ui: &mut egui::Ui, muted: &mut bool, hint: &str) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(24.0, 24.0), egui::Sense::click());
    let p = ui.painter();
    if resp.hovered() {
        p.rect_filled(rect, Rounding::same(4.0), theme::HOVER);
    }
    let (icon, color) = if *muted { (glyph::Icon::SpeakerOff, BAD) } else { (glyph::Icon::Speaker, MUTED) };
    glyph::paint(p, egui::Rect::from_center_size(rect.center(), Vec2::splat(13.0)), icon, color);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(hint)
}

#[derive(Default)]
struct RowAction {
    open: bool,
    remove: bool,
    /// The input card was grabbed this frame (drag to reorder).
    drag_start: bool,
    /// Where the whole row was drawn.
    rect: Option<egui::Rect>,
}

/// One mix cell: mute button + fader; a muted cell is darker and its speaker red.
#[allow(clippy::too_many_arguments)]
fn mix_cell(ui: &mut egui::Ui, w: f32, on: &mut bool, db: &mut f32, locked: bool, input_muted: bool, level: f32, color: Color32, hint: &str) {
    let off = !*on || locked;
    let (cell, _) = ui.allocate_exact_size(Vec2::new(w, ROW_H), egui::Sense::hover());
    ui.painter().rect(cell, Rounding::same(6.0), if off { PANEL2 } else { theme::PANEL }, Stroke::new(1.0_f32, LINE));
    let mut c = ui.new_child(egui::UiBuilder::new().max_rect(cell.shrink2(Vec2::new(10.0, 0.0))).layout(egui::Layout::left_to_right(egui::Align::Center)));
    c.spacing_mut().item_spacing.x = 6.0;
    if mute_button(&mut c, !*on, locked, hint).clicked() && !locked {
        *on = !*on;
    }
    let fw = c.available_width();
    hfader(&mut c, fw, db, DB_MIN, !off && !input_muted, level, color);
}

/// One input row: the input card, then a cell per mix (the three built-in
/// mixes, then the user's own). `confirm` holds the row asking "Remove?".
#[allow(clippy::too_many_arguments)]
fn grid_row(ui: &mut egui::Ui, key: (u64, u32), info: &RowInfo, s: &mut ChannelSettings, sends: &mut [MixSend], cols: &[(MixSlot, usize)], meter: f32, left_w: f32, col_w: f32, confirm: &mut Option<(u64, u32)>) -> RowAction {
    let mut act = RowAction::default();
    ui.push_id(key, |ui| {
        let row = ui.horizontal(|ui| {
            // ---- Input card ----
            let asking = *confirm == Some(key);
            // Click the input (its name or icon) to open its settings, like Wave Link.
            let (rect, card) = ui.allocate_exact_size(Vec2::new(left_w, ROW_H), if info.draggable { egui::Sense::click_and_drag() } else { egui::Sense::click() });
            if card.drag_started() && info.draggable && !asking {
                act.drag_start = true;
            }
            let hint = if info.draggable { "Click to edit this input. Drag it up or down to move it" } else { "Click to edit this input" };
            let cursor = if card.dragged() { egui::CursorIcon::Grabbing } else if info.draggable { egui::CursorIcon::Grab } else { egui::CursorIcon::PointingHand };
            if card.on_hover_cursor(cursor).on_hover_text(hint).clicked() && !asking {
                act.open = true;
            }
            {
                let p = ui.painter();
                let (fill, line) = if asking {
                    (MUTED_FILL, BAD)
                } else if info.selected {
                    (Color32::from_rgb(0x0c, 0x26, 0x2c), ACCENT)
                } else {
                    (theme::PANEL, LINE)
                };
                p.rect(rect, Rounding::same(6.0), fill, Stroke::new(1.0_f32, line));
                let icon_c = rect.left_center() + Vec2::new(28.0, 0.0);
                let kind_icon = match info.kind {
                    RowKind::Mic => glyph::Icon::Mic,
                    RowKind::App => glyph::Icon::App,
                    RowKind::Capture => glyph::Icon::Gamepad,
                    RowKind::Pads => glyph::Icon::Note,
                    RowKind::Device => glyph::Icon::Speaker,
                };
                let col = if info.kind == RowKind::Mic { ACCENT } else { MUTED };
                p.rect(egui::Rect::from_center_size(icon_c, Vec2::splat(36.0)), Rounding::same(6.0), PANEL2, Stroke::new(1.0_f32, LINE));
                match info.icon {
                    Some(tex) => {
                        let r = egui::Rect::from_center_size(icon_c, Vec2::splat(26.0));
                        p.image(tex, r, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
                    }
                    None => {
                        glyph::paint(p, egui::Rect::from_center_size(icon_c, Vec2::splat(18.0)), kind_icon, col);
                    }
                }
                let name_f = egui::FontId::new(14.5, theme::semibold());
                p.text(rect.left_top() + Vec2::new(56.0, 12.0), egui::Align2::LEFT_TOP, fit(ui, &info.name, &name_f, 112.0), name_f, INK);
                let sub = if asking {
                    ("Remove this input?".to_string(), BAD)
                } else if let Some(e) = info.error {
                    (format!("{e}"), if e.starts_with("Waiting") { WARN } else { BAD })
                } else if info.kind == RowKind::Mic && s.effect != EffectKind::None {
                    (format!("{} · FX {}", info.pc, s.effect.label()), WARN)
                } else {
                    (info.pc.to_string(), role_color(info.role))
                };
                let sub_f = egui::FontId::proportional(12.0);
                p.text(rect.left_top() + Vec2::new(56.0, 33.0), egui::Align2::LEFT_TOP, fit(ui, &sub.0, &sub_f, 112.0), sub_f, sub.1);
            }
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(egui::Rect::from_min_max(rect.left_top() + Vec2::new(176.0, 0.0), rect.right_bottom() - Vec2::new(6.0, 0.0))).layout(egui::Layout::left_to_right(egui::Align::Center)));
            child.spacing_mut().item_spacing.x = 2.0;
            if asking {
                let yes = egui::Button::new(RichText::new("Remove").color(Color32::WHITE).family(theme::semibold())).fill(Color32::from_rgb(0xbe, 0x2a, 0x45)).rounding(Rounding::same(7.0)).min_size(Vec2::new(78.0, 32.0));
                if child.add(yes).clicked() {
                    act.remove = true;
                    *confirm = None;
                }
                if child.add(egui::Button::new("Keep").rounding(Rounding::same(7.0)).min_size(Vec2::new(64.0, 32.0))).clicked() {
                    *confirm = None;
                }
            } else {
                let muted = s.muted;
                if mute_button(&mut child, muted, false, if muted { "Unmute this input everywhere" } else { "Mute this input everywhere" }).clicked() {
                    s.muted = !muted;
                }
                hfader(&mut child, 56.0, &mut s.gain_db, DB_MIN, !s.muted, meter, ACCENT).on_hover_text("Input level (affects every mix)");
                if glyph::button(&mut child, glyph::Icon::Gear, 26.0, 15.0, if info.selected { ACCENT } else { FAINT }, INK).on_hover_text("Settings, voice effects, Hear myself").clicked() {
                    act.open = true;
                }
                if info.removable {
                    if glyph::button(&mut child, glyph::Icon::Trash, 26.0, 14.0, FAINT, BAD).on_hover_text("Remove this input").clicked() {
                        *confirm = Some(key);
                    }
                }
            }

            // ---- One cell per mix ----
            let mic_locked = !(s.is_mic || info.allow_mic);
            let level = if s.muted { 0.0 } else { meter };
            let muted = s.muted;
            // In the same order as the column headers.
            for &(slot, ci) in cols {
                let (on, db, locked, i) = match slot {
                    MixSlot::Monitor => (&mut s.to_monitor, &mut s.mon_db, false, 0),
                    MixSlot::Stream => (&mut s.to_stream, &mut s.stream_db, false, 1),
                    MixSlot::Mic => (&mut s.to_voice, &mut s.voice_db, mic_locked, 2),
                    MixSlot::Custom(_) => {
                        if let Some(snd) = sends.get_mut(ci) {
                            let hint = if snd.on { "Mute in this mix" } else { "Add to this mix" };
                            mix_cell(ui, col_w, &mut snd.on, &mut snd.db, false, muted, level, custom_color(ci), hint);
                        }
                        continue;
                    }
                };
                let hint = match (i, info.kind, locked) {
                    (_, _, true) => "Locked: turn on \"Let sounds play through my mic\" on the Sound Pads tab".to_string(),
                    (0, RowKind::Mic, _) => if *on { "You hear yourself. Click to stop hearing yourself".into() } else { "You don't hear yourself. Click to hear yourself".into() },
                    _ => format!("{} {}", if *on { "Mute in the" } else { "Unmute in the" }, MIX_NAMES[i]),
                };
                mix_cell(ui, col_w, on, db, locked, muted, level, MIX_COLORS[i], &hint);
            }
        });
        act.rect = Some(row.response.rect);
    });
    act
}

/// Settings for one input: gain, mic input, voice effects, noise gate.
/// Returns true if Remove was clicked.
fn channel_details(ui: &mut egui::Ui, name: &str, s: &mut ChannelSettings, removable: bool, pads: bool) -> bool {
    let mut remove = false;
    theme::card(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            theme::title(ui, &format!("{name} settings"));
            if removable {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.add(egui::Button::new(RichText::new("Remove input").size(13.0).color(BAD)).frame(false)).clicked() {
                        remove = true;
                    }
                });
            }
        });
        if !pads {
            ui.checkbox(&mut s.is_mic, "This is a mic (voice effects and noise gate)");
        }
        if s.is_mic && !pads {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                toggle_switch(ui, &mut s.to_monitor);
                ui.vertical(|ui| {
                    ui.label(RichText::new("Hear myself").color(INK).family(theme::semibold()));
                    ui.label(RichText::new(if s.to_monitor { "On: your voice plays in your headphones." } else { "Off: you won't hear your own voice. Viewers and voice chat still do." }).size(13.0).color(MUTED));
                });
            });
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                theme::label(ui, "Mic input");
                for (v, t) in [(MicInput::First, "Input 1 / Left"), (MicInput::Second, "Input 2 / Right"), (MicInput::Mix, "Both")] {
                    ui.selectable_value(&mut s.mic_input, v, t);
                }
            });
            ui.add_space(4.0);
            theme::label(ui, "Voice effect");
            ui.horizontal_wrapped(|ui| {
                for e in EffectKind::ALL.iter() {
                    let on = s.effect == *e;
                    let b = egui::Button::new(RichText::new(e.label()).color(if on { Color32::WHITE } else { INK }).family(theme::semibold()))
                        .fill(if on { theme::BUTTON } else { PANEL2 })
                        .rounding(Rounding::same(8.0))
                        .min_size(Vec2::new(84.0, 34.0));
                    if ui.add(b).clicked() {
                        s.effect = *e;
                    }
                }
            });
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().slider_width = 180.0;
                theme::label(ui, "Effect amount");
                ui.add(egui::Slider::new(&mut s.effect_mix, 0.0..=1.0).show_value(false));
                ui.add_space(16.0);
                ui.checkbox(&mut s.gate_on, "Noise gate").on_hover_text("Silences background noise when you're not talking");
                if s.gate_on {
                    ui.add(egui::Slider::new(&mut s.gate_db, -80.0..=-10.0).suffix(" dB"));
                }
            });
        }
    });
    remove
}

fn add_sound(cfg: &mut NodeConfig, path: String) {
    let name = std::path::Path::new(&path).file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "Sound".into());
    let id = cfg.next_sound_id.max(1);
    cfg.next_sound_id = id + 1;
    cfg.sounds.push(Sound { id, name, path, volume_db: 0.0 });
}

/// Capture cards show up as recording devices with names like these.
fn is_capture_card(dev: &str) -> bool {
    crate::audio::is_capture_card(dev)
}

/// "Microphone (USB Audio Device)" -> "USB Audio Device"
fn short_dev(dev: &str) -> String {
    let inner = dev.split_once('(').map(|(_, r)| r.trim_end_matches(')')).unwrap_or(dev);
    inner.chars().take(24).collect()
}

/// Add an input with sensible defaults for its kind.
fn add_input(cfg: &mut NodeConfig, dev: String, name: &str, kind: SourceKind, mic: bool) {
    let auto = if crate::appcapture::is_app_device(&dev) { crate::appcapture::display_name(&dev) } else { dev.split('(').next().unwrap_or(&dev).trim().to_string() };
    let name = if name.is_empty() { auto } else { name.to_string() };
    let mut s = ChannelSettings::default();
    if mic {
        s.is_mic = true;
        s.to_voice = true;
        s.gate_on = true;
        s.to_monitor = false; // you don't hear yourself unless you turn on "Hear myself"
    } else if crate::appcapture::is_app_device(&dev) || is_capture_card(&dev) {
        // You already hear these directly; this copy is for the stream.
        s.to_monitor = false;
    }
    let id = cfg.next_channel_id;
    cfg.next_channel_id += 1;
    cfg.channels.push(ChannelConfig { id, name, device: dev, kind, settings: s });
}

/// What an input records, in plain words.
fn source_desc(device: &str, kind: SourceKind) -> String {
    if device == SOUNDBOARD_DEV {
        "Sound pads".into()
    } else if crate::appcapture::is_app_device(device) {
        format!("App: {}", crate::appcapture::display_name(device))
    } else {
        let short = device.split('(').next().unwrap_or(device).trim();
        match kind {
            SourceKind::Loopback => format!("Everything playing on {short}"),
            SourceKind::Input => format!("Device: {short}"),
        }
    }
}

/// The Atlas Voice Mic driver's feed endpoint, if the driver is installed.
/// Whatever plays into it comes out of "Microphone (Atlas Voice Mic)".
pub fn atlas_feed(outputs: &[String]) -> Option<String> {
    outputs.iter().find(|d| d.contains("Atlas Voice Mic (feed)")).cloned()
}

/// A recording device that is a real microphone (not a capture card, a
/// virtual cable, or Atlas Voice's own virtual mic).
/// "CABLE Output (VB-Audio Virtual Cable)" -> "CABLE Output" (what Windows
/// Sound settings shows); other names are kept as they are.
fn short_name(dev: &str) -> String {
    if crate::winvol::is_vb_cable(dev) {
        dev.split('(').next().unwrap_or(dev).trim().to_string()
    } else {
        dev.to_string()
    }
}

/// Turn PC audio on: remember Windows' current speakers, make sure the Monitor
/// mix plays somewhere real, switch Windows to the PC audio speaker, and add
/// the "PC audio" input (or switch an old "All PC sound" input over to it).
fn enable_pc_audio(cfg: &mut NodeConfig, pc: &crate::pcaudio::PcCable, win_default: Option<String>) -> Result<String, String> {
    let prev = win_default.filter(|d| !crate::pcaudio::is_pc_cable(d));
    if cfg.outputs.monitor.as_deref().map(crate::pcaudio::is_pc_cable).unwrap_or(true) {
        match &prev {
            Some(p) => cfg.outputs.monitor = Some(p.clone()),
            None => return Err("Choose your headphones for the Monitor mix first, so you can still hear your PC.".into()),
        }
    }
    let switched = crate::winvol::set_default_output(&pc.sink);
    apply_pc_audio(cfg, pc, prev);
    if let Err(e) = switched {
        // On anyway; the user picks the speaker in Windows themselves.
        return Err(format!("PC audio is on, but Windows didn't let Atlas Voice switch your speakers ({e}). Open Windows sound settings and pick \"{}\" as your output.", short_name(&pc.sink)));
    }
    let mon = cfg.outputs.monitor.clone().map(|m| short_name(&m)).unwrap_or_default();
    Ok(format!("PC audio is on. Your PC sound now comes through Atlas Voice and plays on {mon}. Switch it on or off per mix in the Mixer."))
}

/// The settings part of turning PC audio on (no Windows calls; tested).
pub(crate) fn apply_pc_audio(cfg: &mut NodeConfig, pc: &crate::pcaudio::PcCable, prev: Option<String>) {
    if prev.is_some() {
        cfg.pc_audio_prev = prev.clone();
    }
    cfg.pc_audio_sink = Some(pc.sink.clone());
    if cfg.channels.iter().any(|c| crate::audio::same_device(&c.device, &pc.capture)) {
        return;
    }
    // An "All PC sound" input recording the old speakers becomes PC audio.
    let old = prev.as_deref().and_then(|p| cfg.channels.iter().position(|c| c.kind == SourceKind::Loopback && crate::audio::same_device(&c.device, p)));
    match old {
        Some(i) => {
            cfg.channels[i].device = pc.capture.clone();
            cfg.channels[i].kind = SourceKind::Input;
        }
        None => {
            add_input(cfg, pc.capture.clone(), "PC audio", SourceKind::Input, false);
            if let Some(c) = cfg.channels.last_mut() {
                c.settings.to_monitor = true; // you hear your PC like before
                c.settings.to_stream = true;
                c.settings.to_voice = false;
            }
        }
    }
}

/// Turn PC audio off: Windows goes back to the speakers it used before, and
/// the (now silent) PC audio input is removed from the mixer.
fn disable_pc_audio(cfg: &mut NodeConfig, pc: &crate::pcaudio::PcCable) -> Result<String, String> {
    cfg.pc_audio_sink = None;
    cfg.channels.retain(|c| !crate::audio::same_device(&c.device, &pc.capture));
    let back = cfg.pc_audio_prev.take().or_else(|| cfg.outputs.monitor.clone());
    match back {
        Some(b) => {
            crate::winvol::set_default_output(&b).map_err(|e| format!("PC audio is off, but Windows couldn't switch back to {} ({e}). Pick it in the taskbar's sound menu.", short_name(&b)))?;
            Ok(format!("PC audio is off. Windows plays on {} directly again.", short_name(&b)))
        }
        None => Ok("PC audio is off. Pick your speakers in the taskbar's sound menu.".into()),
    }
}
