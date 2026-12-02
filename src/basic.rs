//! Basic view: the few controls most people need, as big vertical faders.
//! Input (your mic) -> Voice & Sounds -> Output, plus a voice panel and a
//! bottom bar with mute, voice changer, Hear myself and noise cancellation.

use crate::config::*;
use crate::theme::{self, ACCENT, BAD, FAINT, INK, LINE, MUTED, PANEL, PANEL2, WARN};
use eframe::egui::{self, Color32, Margin, RichText, Rounding, Stroke, Vec2};

const FADER_H: f32 = 230.0;
const DB_MIN: f32 = -60.0;
/// Faders stop at the normal level (0 dB): turn down, never boost.
const DB_MAX: f32 = crate::config::VOL_MAX_DB;
const YELLOW: Color32 = Color32::from_rgb(0xfa, 0xe0, 0x4b);
const CYAN: Color32 = Color32::from_rgb(0x2d, 0xd4, 0xbf);

pub struct BasicOut {
    /// "Add my mic" was pressed.
    pub add_mic: bool,
}

fn db_t(db: f32) -> f32 {
    ((db - DB_MIN) / (DB_MAX - DB_MIN)).clamp(0.0, 1.0)
}

/// Big vertical fader with a dotted level meter beside it.
fn vfader(ui: &mut egui::Ui, db: &mut f32, active: bool, level: f32, color: Color32) -> egui::Response {
    let (rect, mut resp) = ui.allocate_exact_size(Vec2::new(56.0, FADER_H), egui::Sense::click_and_drag());
    let track = egui::Rect::from_center_size(rect.center() + Vec2::new(8.0, 0.0), Vec2::new(6.0, FADER_H - 24.0));
    let before = *db;
    if resp.double_clicked() {
        *db = 0.0;
    } else if resp.dragged() || resp.clicked() {
        if let Some(p) = resp.interact_pointer_pos() {
            let t = ((track.bottom() - p.y) / track.height()).clamp(0.0, 1.0);
            *db = DB_MIN + t * (DB_MAX - DB_MIN);
        }
    }
    let steps = theme::wheel_steps(ui, &resp);
    if steps != 0.0 {
        *db = (*db + steps).clamp(DB_MIN, DB_MAX);
    }
    if *db != before {
        *db = (*db * 2.0).round() / 2.0;
        resp.mark_changed();
    }
    let p = ui.painter();
    let c = if active { color } else { FAINT.gamma_multiply(0.5) };
    // dotted meter on the left
    let lt = if active { db_t(20.0 * level.max(1e-5).log10()) } else { 0.0 };
    let dots = 30;
    for i in 0..dots {
        let f = i as f32 / dots as f32;
        let y = track.bottom() - track.height() * f;
        let lit = f < lt;
        p.circle_filled(egui::pos2(rect.left() + 10.0, y), 1.6, if lit { theme::GOOD } else { theme::LINE2 });
    }
    p.rect_filled(track, Rounding::same(3.0), theme::DEEP);
    let t = db_t(*db);
    let y = track.bottom() - track.height() * t;
    let mut fill = track;
    fill.set_top(y);
    p.rect_filled(fill, Rounding::same(3.0), c);
    let handle = egui::Rect::from_center_size(egui::pos2(track.center().x, y), Vec2::new(32.0, 34.0));
    let hot = resp.hovered() || resp.dragged();
    p.rect(handle, Rounding::same(5.0), if hot { Color32::WHITE } else { Color32::from_rgb(0xd8, 0xe4, 0xe3) }, Stroke::new(1.0_f32, theme::DEEP));
    for k in [-6.0, 0.0, 6.0] {
        p.line_segment([egui::pos2(handle.left() + 6.0, y + k), egui::pos2(handle.right() - 6.0, y + k)], Stroke::new(1.0_f32, Color32::from_rgb(0x9a, 0xaa, 0xa9)));
    }
    resp.on_hover_cursor(egui::CursorIcon::ResizeVertical)
}

fn db_label(db: f32) -> String {
    if db <= DB_MIN { "-∞".into() } else if db >= DB_MAX - 0.5 { "0 dB max".into() } else { format!("{:.0} dB", db) }
}

/// One fader column: icon on top, fader, then a mute button and the value.
#[allow(clippy::too_many_arguments)]
fn column(ui: &mut egui::Ui, icon: &str, tip: &str, db: &mut f32, on: &mut bool, locked: bool, level: f32, color: Color32) {
    ui.allocate_ui_with_layout(Vec2::new(70.0, FADER_H + 90.0), egui::Layout::top_down(egui::Align::Center), |ui| {
        ui.set_width(70.0);
        ui.label(RichText::new(if locked { "🔒" } else { icon }).size(20.0).color(if locked { FAINT } else { MUTED })).on_hover_text(tip);
        vfader(ui, db, *on && !locked, level, color).on_hover_text(format!("{tip}\nDrag or scroll, double-click for 0 dB"));
        ui.horizontal(|ui| {
            let muted = !*on || locked;
            let b = egui::Button::new(RichText::new(if muted { "🔇" } else { "🔊" }).size(13.0).color(if muted { BAD } else { MUTED }))
                .fill(if muted { Color32::from_rgb(0x3a, 0x14, 0x1d) } else { PANEL2 })
                .stroke(Stroke::new(1.0_f32, if muted { BAD } else { theme::LINE2 }))
                .rounding(Rounding::same(5.0))
                .min_size(Vec2::new(26.0, 24.0));
            if ui.add(b).on_hover_text(if locked { "Locked: turn on \"Let sounds play through my mic\" on the Sound Pads page" } else if muted { "Turn on" } else { "Turn off" }).clicked() && !locked {
                *on = !*on;
            }
            ui.label(RichText::new(db_label(*db)).size(12.5).color(INK));
        });
    });
}

fn panel(ui: &mut egui::Ui, title: &str, add: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::none().fill(PANEL).stroke(Stroke::new(1.0_f32, LINE)).rounding(Rounding::same(14.0)).inner_margin(Margin::same(14.0)).show(ui, |ui| {
        ui.vertical(|ui| {
            ui.label(RichText::new(title).size(12.5).color(MUTED).family(theme::semibold()));
            ui.add_space(6.0);
            add(ui);
        });
    });
}

fn device_pick(ui: &mut egui::Ui, id: &str, value: &mut Option<String>, list: &[String], w: f32) {
    egui::ComboBox::from_id_salt(id)
        .width(w)
        .selected_text(value.as_deref().map(|d| d.split('(').next().unwrap_or(d).trim().to_string()).unwrap_or_else(|| "Not set".into()))
        .show_ui(ui, |ui| {
            ui.selectable_value(value, None, "Not set");
            for d in list {
                ui.selectable_value(value, Some(d.clone()), d);
            }
        });
}

/// Everything the Basic view edits for one frame.
pub struct BasicCtx<'a> {
    pub mic: Option<(&'a mut ChannelSettings, Option<&'a mut String>, f32, &'a str)>,
    pub pads: Option<(&'a mut ChannelSettings, f32)>,
    pub outputs: &'a mut OutputsConfig,
    pub masters: &'a mut Masters,
    pub allow_mic: bool,
    pub inputs: &'a [String],
    pub out_list: &'a [String],
    pub mon_level: f32,
    pub voice_level: f32,
    pub latency_ms: f32,
    pub prev_effect: &'a mut EffectKind,
}

pub fn show(ui: &mut egui::Ui, c: BasicCtx) -> BasicOut {
    let mut out = BasicOut { add_mic: false };
    let BasicCtx { mic, pads, outputs, masters, allow_mic, inputs, out_list, mon_level, voice_level, latency_ms, prev_effect } = c;
    let Some((s, device, meter, mic_pc)) = mic else {
        ui.add_space(20.0);
        theme::notice(ui, theme::Tone::Warn, "Add your microphone to use the Basic view.");
        if theme::primary(ui, "+  Add my mic").clicked() {
            out.add_mic = true;
        }
        return out;
    };
    let live = if s.muted { 0.0 } else { meter };

    // The Output panel moves to its own row when the window is too narrow for
    // all three (instead of being squashed or spilling off the edge).
    let two_rows = ui.available_width() < 1010.0;
    let mut output_panel = |ui: &mut egui::Ui| {
        panel(ui, "OUTPUT", |ui| {
            ui.horizontal_top(|ui| {
                ui.vertical(|ui| {
                    ui.label(RichText::new("🎧  Headphones").color(INK).family(theme::semibold()));
                    device_pick(ui, "basic_mon", &mut outputs.monitor, out_list, 140.0);
                    let mut on = !masters.mon_mute;
                    column(ui, "🔈", "Everything you hear", &mut masters.mon_db, &mut on, false, mon_level, YELLOW);
                    masters.mon_mute = !on;
                });
                divider(ui);
                ui.vertical(|ui| {
                    ui.label(RichText::new("🎙  Virtual mic").color(INK).family(theme::semibold()));
                    device_pick(ui, "basic_voice", &mut outputs.voice, out_list, 140.0);
                    let mut on = !masters.voice_mute;
                    column(ui, "🔈", "Everything Discord hears from you", &mut masters.voice_db, &mut on, false, voice_level, CYAN);
                    masters.voice_mute = !on;
                });
            });
        });
    };
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 12.0;
        // ---- INPUT ----
        panel(ui, "INPUT", |ui| {
            ui.label(RichText::new("🎤  Microphone").color(INK).family(theme::semibold()));
            match device {
                Some(dev) => {
                    let mut v = Some(dev.clone());
                    device_pick(ui, "basic_mic", &mut v, inputs, 150.0);
                    if let Some(n) = v {
                        if &n != dev {
                            *dev = n;
                        }
                    }
                }
                None => {
                    ui.label(RichText::new(format!("On {mic_pc}")).size(12.5).color(MUTED));
                }
            }
            ui.add_space(4.0);
            let mut on = !s.muted;
            column(ui, "🎚", "Mic input level: turn it down if you're too loud or distorting", &mut s.gain_db, &mut on, false, meter, YELLOW);
            s.muted = !on;
        });
        // ---- VOICE AND SOUNDS ----
        panel(ui, "VOICE AND SOUNDS", |ui| {
            ui.horizontal_top(|ui| {
                ui.vertical(|ui| {
                    ui.label(RichText::new("〰  Voice").color(INK).family(theme::semibold()));
                    ui.horizontal_top(|ui| {
                        column(ui, "🎧", "Hear myself: your voice in your headphones", &mut s.mon_db, &mut s.to_monitor, false, live, YELLOW);
                        column(ui, "🎙", "Your voice in your virtual mic (Discord)", &mut s.voice_db, &mut s.to_voice, false, live, CYAN);
                    });
                });
                divider(ui);
                ui.vertical(|ui| {
                    ui.label(RichText::new("⚡  Sounds").color(INK).family(theme::semibold()));
                    match pads {
                        Some((p, plevel)) => {
                            ui.horizontal_top(|ui| {
                                column(ui, "🎧", "Sound pads in your headphones", &mut p.mon_db, &mut p.to_monitor, false, plevel, YELLOW);
                                column(ui, "🎙", "Sound pads in your virtual mic (Discord)", &mut p.voice_db, &mut p.to_voice, !allow_mic, plevel, CYAN);
                            });
                        }
                        None => {
                            ui.label(RichText::new("No sound pads").color(FAINT));
                        }
                    }
                });
            });
        });
        if !two_rows {
            output_panel(ui);
        }
    });
    if two_rows {
        ui.add_space(12.0);
        output_panel(ui);
    }

    // ---- VOICE PANEL (full width under the faders) ----
    ui.add_space(12.0);
    egui::Frame::none().fill(PANEL).stroke(Stroke::new(1.0_f32, LINE)).rounding(Rounding::same(14.0)).inner_margin(Margin::same(14.0)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(330.0);
                ui.label(RichText::new(if s.effect == EffectKind::None { "Clean mic".to_string() } else { s.effect.label().to_string() }).size(20.0).color(INK).family(theme::semibold()));
                ui.label(RichText::new("Voice effect").size(12.5).color(MUTED));
                ui.add_space(6.0);
                egui::Grid::new("basic_fx").num_columns(5).spacing([6.0, 6.0]).show(ui, |ui| {
                    for (i, e) in EffectKind::ALL.iter().enumerate() {
                        let on = s.effect == *e;
                        let b = egui::Button::new(RichText::new(e.label()).size(13.0).color(if on { Color32::WHITE } else { INK }))
                            .fill(if on { theme::BUTTON } else { PANEL2 })
                            .rounding(Rounding::same(7.0))
                            .min_size(Vec2::new(60.0, 30.0));
                        if ui.add(b).clicked() {
                            s.effect = *e;
                        }
                        if i % 5 == 4 {
                            ui.end_row();
                        }
                    }
                });
            });
            ui.add_space(20.0);
            ui.vertical(|ui| {
                ui.label(RichText::new("Voice tone").size(12.5).color(MUTED).family(theme::semibold()));
                for (name, v, lo, hi) in [("Effect amount", &mut s.effect_mix, 0.0, 1.0), ("Bass", &mut s.eq_bass, -12.0, 12.0), ("Mid", &mut s.eq_mid, -12.0, 12.0), ("Treble", &mut s.eq_treble, -12.0, 12.0)] {
                    ui.horizontal(|ui| {
                        ui.add_sized([96.0, 22.0], egui::Label::new(RichText::new(name).color(INK)));
                        ui.spacing_mut().slider_width = 220.0;
                        ui.add(egui::Slider::new(v, lo..=hi).show_value(false));
                        let txt = if lo == 0.0 { format!("{:.0}%", *v * 100.0) } else { format!("{:+.0} dB", *v) };
                        ui.label(RichText::new(txt).size(12.5).color(MUTED));
                    });
                }
            });
        });
    });

    // ---- Bottom bar ----
    ui.add_space(12.0);
    ui.vertical_centered(|ui| {
        egui::Frame::none().fill(PANEL).stroke(Stroke::new(1.0_f32, theme::LINE2)).rounding(Rounding::same(18.0)).inner_margin(Margin::symmetric(16.0, 10.0)).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                // Voice changer on/off
                let fx_on = s.effect != EffectKind::None;
                if round_button(ui, "⏻", 44.0, fx_on, ACCENT, if fx_on { "Voice changer is on. Click to turn it off" } else { "Voice changer is off. Click to turn it on" }).clicked() {
                    if fx_on {
                        *prev_effect = s.effect;
                        s.effect = EffectKind::None;
                    } else {
                        s.effect = if *prev_effect == EffectKind::None { EffectKind::Deep } else { *prev_effect };
                    }
                }
                // Big mic mute
                let live_mic = !s.muted;
                if round_button(ui, if live_mic { "🎤" } else { "🔇" }, 64.0, live_mic, if live_mic { ACCENT } else { BAD }, if live_mic { "Mic is live. Click to mute" } else { "Mic is muted. Click to unmute" }).clicked() {
                    s.muted = !s.muted;
                }
                // Hear myself
                if round_button(ui, "👂", 44.0, s.to_monitor, ACCENT, if s.to_monitor { "Hear myself: on" } else { "Hear myself: off" }).clicked() {
                    s.to_monitor = !s.to_monitor;
                }
                // Noise cancellation
                if round_button(ui, "🌬", 44.0, s.denoise, ACCENT, if s.denoise { "Noise cancellation: on (adds 10 ms)" } else { "Noise cancellation: off. Click to remove background noise (adds 10 ms)" }).clicked() {
                    s.denoise = !s.denoise;
                }
                ui.add_space(6.0);
                ui.vertical(|ui| {
                    ui.label(RichText::new(if s.denoise { "Noise cancel ON" } else { "Noise cancel off" }).size(12.5).color(if s.denoise { ACCENT } else { MUTED }));
                    let lat = if latency_ms > 0.0 { format!("Delay ~{latency_ms:.0} ms") } else { "Delay: no audio yet".into() };
                    ui.label(RichText::new(lat).size(12.5).color(if latency_ms > 30.0 { WARN } else { MUTED })).on_hover_text("Delay Atlas Voice adds between your input and your headphones (Windows' own device delay comes on top)");
                });
            });
        });
    });
    out
}

/// Short vertical line between groups (ui.separator would stretch the panel).
fn divider(ui: &mut egui::Ui) {
    let (r, _) = ui.allocate_exact_size(Vec2::new(9.0, FADER_H + 100.0), egui::Sense::hover());
    ui.painter().line_segment([r.center_top(), r.center_bottom()], Stroke::new(1.0_f32, LINE));
}

fn round_button(ui: &mut egui::Ui, icon: &str, d: f32, on: bool, color: Color32, hint: &str) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(d), egui::Sense::click());
    let p = ui.painter();
    let fill = if on { color } else { PANEL2 };
    p.circle(rect.center(), d / 2.0, if resp.hovered() { fill.gamma_multiply(0.85) } else { fill }, Stroke::new(if on { 3.0 } else { 1.0_f32 }, if on { color.gamma_multiply(0.5) } else { theme::LINE2 }));
    p.text(rect.center(), egui::Align2::CENTER_CENTER, icon, egui::FontId::proportional(d * 0.42), if on { theme::DEEP } else { INK });
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(hint)
}
