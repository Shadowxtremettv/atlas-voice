//! The Atlas look: same palette and type as the Atlas dashboard, kept quiet: small corners, thin lines, colour
//! only where it means something (the main action, a level, a state), drawn icons instead of emoji (glyph.rs).

use eframe::egui::{
    self, Color32, FontData, FontDefinitions, FontFamily, FontId, Margin, Response, RichText, Rounding, Stroke,
    TextStyle, Ui, Vec2,
};

// Palette (matches the Atlas dashboard)
pub const NIGHT: Color32 = Color32::from_rgb(0x07, 0x14, 0x19);
pub const DEEP: Color32 = Color32::from_rgb(0x05, 0x10, 0x1a);
pub const PANEL: Color32 = Color32::from_rgb(0x0d, 0x1f, 0x26);
pub const PANEL2: Color32 = Color32::from_rgb(0x0a, 0x1a, 0x20);
pub const HOVER: Color32 = Color32::from_rgb(0x12, 0x30, 0x3a);
pub const LINE: Color32 = Color32::from_rgb(0x1d, 0x3d, 0x45);
pub const LINE2: Color32 = Color32::from_rgb(0x2a, 0x55, 0x60);
pub const INK: Color32 = Color32::from_rgb(0xe8, 0xfb, 0xf9);
pub const MUTED: Color32 = Color32::from_rgb(0x9c, 0xc5, 0xc4);
pub const FAINT: Color32 = Color32::from_rgb(0x7a, 0xa6, 0xa6);
pub const ACCENT: Color32 = Color32::from_rgb(0x2d, 0xd4, 0xbf);
pub const ACCENT_DARK: Color32 = Color32::from_rgb(0x14, 0xb8, 0xa6);
pub const BUTTON: Color32 = Color32::from_rgb(0x0d, 0x94, 0x88);
pub const BUTTON_HOVER: Color32 = Color32::from_rgb(0x0f, 0x76, 0x6e);
pub const GOOD: Color32 = Color32::from_rgb(0x4a, 0xde, 0x80);
pub const WARN: Color32 = Color32::from_rgb(0xfb, 0xbf, 0x24);
pub const BAD: Color32 = Color32::from_rgb(0xfb, 0x71, 0x85);
pub const GAMING: Color32 = Color32::from_rgb(0x60, 0xa5, 0xfa);
pub const STREAMING: Color32 = Color32::from_rgb(0xc0, 0x84, 0xfc);

/// Fonts: Bahnschrift (a condensed-style DIN face that ships with Windows) for
/// headings, Segoe UI for text. Falls back to egui's built-in fonts.
pub fn display() -> FontFamily {
    FontFamily::Name("display".into())
}
pub fn semibold() -> FontFamily {
    FontFamily::Name("semibold".into())
}

pub fn apply(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let defaults = fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    let dir = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into()) + "\\Fonts\\";
    let mut load = |name: &str, file: &str| -> Option<String> {
        let bytes = std::fs::read(format!("{dir}{file}")).ok()?;
        fonts.font_data.insert(name.into(), FontData::from_owned(bytes));
        Some(name.to_string())
    };
    let body = load("segoe", "segoeui.ttf");
    let semi = load("segoe-semibold", "seguisb.ttf").or_else(|| body.clone());
    let disp = load("bahnschrift", "bahnschrift.ttf").or_else(|| semi.clone());
    // Symbols and icons that neither Segoe UI nor egui's fonts have.
    let symbols = load("segoe-symbol", "seguisym.ttf");
    let chain = |first: &Option<String>| {
        let mut v: Vec<String> = first.iter().cloned().collect();
        v.extend(defaults.iter().cloned());
        v.extend(symbols.iter().cloned());
        v
    };
    fonts.families.insert(FontFamily::Proportional, chain(&body));
    fonts.families.insert(semibold(), chain(&semi));
    fonts.families.insert(display(), chain(&disp));
    ctx.set_fonts(fonts);

    let mut style = (*ctx.style()).clone();
    style.text_styles = [
        (TextStyle::Heading, FontId::new(22.0, semibold())),
        (TextStyle::Body, FontId::new(14.5, FontFamily::Proportional)),
        (TextStyle::Button, FontId::new(14.0, semibold())),
        (TextStyle::Small, FontId::new(12.5, FontFamily::Proportional)),
        (TextStyle::Monospace, FontId::new(14.0, FontFamily::Monospace)),
    ]
    .into();
    let s = &mut style.spacing;
    s.item_spacing = Vec2::new(8.0, 8.0);
    s.button_padding = Vec2::new(11.0, 5.0);
    s.interact_size = Vec2::new(40.0, 30.0);
    s.slider_width = 160.0;
    s.combo_width = 260.0;
    s.window_margin = Margin::same(14.0);

    let v = &mut style.visuals;
    *v = egui::Visuals::dark();
    v.panel_fill = NIGHT;
    v.window_fill = PANEL;
    v.window_stroke = Stroke::new(1.0_f32, LINE2);
    v.window_rounding = Rounding::same(8.0);
    v.menu_rounding = Rounding::same(6.0);
    v.extreme_bg_color = DEEP;
    v.faint_bg_color = PANEL2;
    v.code_bg_color = PANEL2;
    v.hyperlink_color = ACCENT;
    v.warn_fg_color = WARN;
    v.error_fg_color = BAD;
    v.override_text_color = None;
    v.selection.bg_fill = BUTTON;
    v.selection.stroke = Stroke::new(1.5_f32, INK);
    v.slider_trailing_fill = true;
    v.handle_shape = egui::style::HandleShape::Circle;
    let r = Rounding::same(5.0);
    let w = &mut v.widgets;
    w.noninteractive.bg_fill = PANEL;
    w.noninteractive.weak_bg_fill = PANEL;
    w.noninteractive.bg_stroke = Stroke::new(1.0_f32, LINE);
    w.noninteractive.fg_stroke = Stroke::new(1.0_f32, MUTED);
    w.noninteractive.rounding = r;
    w.inactive.bg_fill = PANEL2;
    w.inactive.weak_bg_fill = PANEL2;
    w.inactive.bg_stroke = Stroke::new(1.0_f32, LINE2);
    w.inactive.fg_stroke = Stroke::new(1.0_f32, INK);
    w.inactive.rounding = r;
    w.hovered.bg_fill = HOVER;
    w.hovered.weak_bg_fill = HOVER;
    w.hovered.bg_stroke = Stroke::new(1.0_f32, LINE2);
    w.hovered.fg_stroke = Stroke::new(1.5_f32, INK);
    w.hovered.rounding = r;
    w.hovered.expansion = 0.0;
    w.active.bg_fill = BUTTON_HOVER;
    w.active.weak_bg_fill = BUTTON_HOVER;
    w.active.bg_stroke = Stroke::new(1.0_f32, ACCENT);
    w.active.fg_stroke = Stroke::new(2.0_f32, INK);
    w.active.rounding = r;
    w.active.expansion = 0.0;
    w.open = w.hovered;
    ctx.set_style(style);
}

/// Mouse-wheel steps for a fader (1 dB each), or 0. Fixes two old problems:
/// - scrolling the page with the wheel changed every fader the pointer passed over, and the page scrolled at the
///   same time. Now a fader only takes the wheel once the pointer has rested on it for a moment (or it's already
///   being scrolled), and while it does, the page stays still;
/// - a touchpad sends many tiny scroll events, and each one moved the fader a full step (it jumped around).
///   Now the movement adds up: one wheel notch = one step.
pub fn wheel_steps(ui: &Ui, resp: &Response) -> f32 {
    #[derive(Clone, Copy, Default)]
    struct Wheel {
        since: f64,
        last: f64,
        acc: f32,
    }
    let ctx = ui.ctx();
    let id = resp.id.with("wheel");
    if !resp.hovered() {
        ctx.data_mut(|d| d.remove::<Wheel>(id));
        return 0.0;
    }
    let now = ctx.input(|i| i.time);
    let mut w: Wheel = ctx.data(|d| d.get_temp(id)).unwrap_or_default();
    if w.since == 0.0 {
        w.since = now;
    }
    let dy = ctx.input(|i| i.raw_scroll_delta.y);
    let engaged = w.last > 0.0 && now - w.last < 0.6;
    let mut steps = 0.0;
    if dy != 0.0 && (engaged || now - w.since >= 0.35) {
        w.last = now;
        w.acc += dy / ctx.options(|o| o.line_scroll_speed).max(1.0);
        steps = w.acc.trunc();
        w.acc -= steps;
    }
    if w.last > 0.0 && now - w.last < 0.6 {
        ctx.input_mut(|i| i.smooth_scroll_delta = Vec2::ZERO);
    }
    ctx.data_mut(|d| d.insert_temp(id, w));
    steps
}

/// A panel like the dashboard's cards.
pub fn card<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    egui::Frame::none()
        .fill(PANEL)
        .stroke(Stroke::new(1.0_f32, LINE))
        .rounding(Rounding::same(8.0))
        .inner_margin(Margin::same(16.0))
        .show(ui, add)
        .inner
}

/// Small label that sits above a value or a group of controls.
pub fn label(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).size(12.5).color(MUTED).family(semibold()));
}

/// Short plain-language explanation under a control.
pub fn hint(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).size(13.0).color(MUTED));
}

/// Card title.
pub fn title(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).size(16.5).color(INK).family(semibold()));
}

pub fn big(text: impl Into<String>) -> RichText {
    RichText::new(text).size(22.0).color(INK).family(display())
}

#[derive(Clone, Copy, PartialEq)]
pub enum Tone {
    Good,
    Warn,
    Bad,
    Off,
    Accent,
}

fn tone_colors(t: Tone) -> (Color32, Color32, Color32) {
    // (text, border, background)
    match t {
        Tone::Good => (GOOD, Color32::from_rgb(0x1f, 0x5a, 0x3a), Color32::from_rgb(0x0f, 0x2a, 0x1d)),
        Tone::Warn => (WARN, Color32::from_rgb(0x6a, 0x52, 0x22), Color32::from_rgb(0x2a, 0x20, 0x0f)),
        Tone::Bad => (BAD, Color32::from_rgb(0x6a, 0x22, 0x36), Color32::from_rgb(0x2a, 0x0f, 0x18)),
        Tone::Off => (MUTED, LINE2, PANEL2),
        Tone::Accent => (ACCENT, Color32::from_rgb(0x1a, 0x5c, 0x56), Color32::from_rgb(0x0b, 0x2b, 0x2b)),
    }
}

/// A status pill: rounded label with a tinted background.
pub fn pill(ui: &mut Ui, text: &str, tone: Tone) -> Response {
    let (fg, border, bg) = tone_colors(tone);
    chip(ui, text, 13.0, fg, border, bg)
}

/// A label drawn at exactly its own size (never stretches with the layout).
pub fn chip(ui: &mut Ui, text: &str, size: f32, fg: Color32, border: Color32, bg: Color32) -> Response {
    let galley = ui.painter().layout_no_wrap(text.to_string(), FontId::new(size, semibold()), fg);
    let pad = Vec2::new(7.0, 2.5);
    let (rect, resp) = ui.allocate_exact_size(galley.size() + pad * 2.0, egui::Sense::hover());
    let p = ui.painter();
    p.rect(rect, Rounding::same(4.0), bg, Stroke::new(1.0_f32, border));
    p.galley(rect.min + pad, galley, fg);
    resp
}

/// A notice: a plain panel with a bar in the notice's colour on its left.
pub fn notice(ui: &mut Ui, tone: Tone, text: &str) {
    let (fg, _, _) = tone_colors(tone);
    let resp = egui::Frame::none()
        .fill(PANEL)
        .stroke(Stroke::new(1.0_f32, LINE))
        .rounding(Rounding::same(6.0))
        .inner_margin(Margin { left: 15.0, right: 12.0, top: 8.0, bottom: 8.0 })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(text).color(INK));
        })
        .response;
    let r = resp.rect;
    let bar = egui::Rect::from_min_max(r.left_top() + Vec2::new(1.0, 1.0), egui::pos2(r.left() + 4.0, r.bottom() - 1.0));
    ui.painter().rect_filled(bar, Rounding { nw: 5.0, sw: 5.0, ne: 0.0, se: 0.0 }, fg);
}

/// A state shown as a small dot and plain text (connected, looking, paired…), instead of a tinted box.
pub fn status(ui: &mut Ui, text: &str, tone: Tone) -> Response {
    let (fg, _, _) = tone_colors(tone);
    let galley = ui.painter().layout_no_wrap(text.to_string(), FontId::proportional(13.5), MUTED);
    let size = Vec2::new(14.0 + galley.size().x, galley.size().y.max(18.0));
    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::hover());
    ui.painter().circle_filled(egui::pos2(rect.left() + 4.0, rect.center().y), 3.5, fg);
    ui.painter().galley(egui::pos2(rect.left() + 14.0, rect.center().y - galley.size().y / 2.0), galley, MUTED);
    resp
}

/// Filled teal button for the main action on a card.
pub fn primary(ui: &mut Ui, text: &str) -> Response {
    primary_enabled(ui, true, text)
}

pub fn primary_enabled(ui: &mut Ui, enabled: bool, text: &str) -> Response {
    let btn = egui::Button::new(RichText::new(text).color(Color32::WHITE).family(semibold()))
        .fill(if enabled { BUTTON } else { PANEL2 })
        .stroke(Stroke::NONE)
        .rounding(Rounding::same(5.0))
        .min_size(Vec2::new(0.0, 32.0));
    ui.add_enabled(enabled, btn)
}

/// Dashed "nothing here yet" box.
#[allow(dead_code)]
pub fn empty_state(ui: &mut Ui, headline: &str, text: &str) -> bool {
    let mut clicked = false;
    let resp = egui::Frame::none()
        .fill(PANEL2)
        .rounding(Rounding::same(8.0))
        .inner_margin(Margin::same(28.0))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.vertical_centered(|ui| {
                ui.label(RichText::new(headline).size(20.0).color(INK).family(semibold()));
                ui.label(RichText::new(text).color(MUTED));
                ui.add_space(6.0);
                clicked = primary(ui, "Add a source").clicked();
            });
        })
        .response;
    dashed_rect(ui, resp.rect, LINE2);
    clicked
}

#[allow(dead_code)]
fn dashed_rect(ui: &Ui, rect: egui::Rect, color: Color32) {
    let p = ui.painter();
    let stroke = Stroke::new(1.0_f32, color);
    let r = rect.shrink(0.5);
    let pts = [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom(), r.left_top()];
    for w in pts.windows(2) {
        p.extend(egui::Shape::dashed_line(&[w[0], w[1]], stroke, 6.0, 4.0));
    }
}

/// A notice with a close button on its right. The button is placed first so the notice only
/// takes the width that's left (otherwise it would spill off the edge).
/// Returns true when it was clicked.
pub fn notice_dismiss(ui: &mut Ui, tone: Tone, text: &str) -> bool {
    let mut closed = false;
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
        if crate::glyph::button(ui, crate::glyph::Icon::Close, 26.0, 12.0, FAINT, INK).on_hover_text("Dismiss").clicked() {
            closed = true;
        }
        // Lay the notice itself out left to right so its text reads normally.
        ui.with_layout(egui::Layout::left_to_right(egui::Align::Min), |ui| notice(ui, tone, text));
    });
    closed
}
