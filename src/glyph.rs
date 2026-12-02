//! Line icons drawn with the painter: one stroke weight, one size grid, the same on every PC. They replace the
//! emoji and symbol-font characters the app used to show (each came from a different font and looked different
//! from the next).
//!
//! Every icon is drawn on a 16×16 grid scaled into the given square.

use eframe::egui::{self, pos2, vec2, Color32, Painter, Pos2, Rect, Response, Sense, Shape, Stroke, Ui, Vec2};
use std::f32::consts::{FRAC_PI_2, PI, TAU};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Icon {
    Sliders,
    Mic,
    Note,
    Plug,
    Route,
    Link,
    Keyboard,
    Grid,
    Refresh,
    Speaker,
    SpeakerOff,
    Headphones,
    Broadcast,
    Lock,
    Trash,
    Gear,
    Close,
    Plus,
    Check,
    Warn,
    Info,
    Download,
    Play,
    Stop,
    App,
    Gamepad,
    Pencil,
    External,
}

/// Draws `icon` centred in `rect` (the largest square that fits).
pub fn paint(p: &Painter, rect: Rect, icon: Icon, color: Color32) {
    let side = rect.width().min(rect.height());
    let s = side / 16.0;
    let o = rect.center() - Vec2::splat(side / 2.0);
    let at = |x: f32, y: f32| pos2(o.x + x * s, o.y + y * s);
    let st = Stroke::new((1.5 * s).max(1.1), color);
    let line = |pts: &[(f32, f32)]| { p.add(Shape::line(pts.iter().map(|&(x, y)| at(x, y)).collect(), st)); };
    let closed = |pts: &[(f32, f32)]| { p.add(Shape::closed_line(pts.iter().map(|&(x, y)| at(x, y)).collect(), st)); };
    let filled = |pts: &[(f32, f32)]| { p.add(Shape::convex_polygon(pts.iter().map(|&(x, y)| at(x, y)).collect(), color, Stroke::NONE)); };
    // Arc around (cx, cy), radius r, from angle a0 to a1 (radians, 0 = right, clockwise on screen).
    let arc = |cx: f32, cy: f32, r: f32, a0: f32, a1: f32| {
        let n = ((a1 - a0).abs() * r).ceil().max(6.0) as usize;
        let pts: Vec<Pos2> = (0..=n).map(|i| { let a = a0 + (a1 - a0) * i as f32 / n as f32; at(cx + r * a.cos(), cy + r * a.sin()) }).collect();
        p.add(Shape::line(pts, st));
    };
    let dot = |x: f32, y: f32, r: f32| { p.circle_filled(at(x, y), r * s, color); };
    let rrect = |x0: f32, y0: f32, x1: f32, y1: f32, r: f32| { p.rect_stroke(Rect::from_min_max(at(x0, y0), at(x1, y1)), r * s, st); };
    let rfill = |x0: f32, y0: f32, x1: f32, y1: f32, r: f32| { p.rect_filled(Rect::from_min_max(at(x0, y0), at(x1, y1)), r * s, color); };
    let speaker = || closed(&[(2.0, 6.0), (4.5, 6.0), (8.0, 3.0), (8.0, 13.0), (4.5, 10.0), (2.0, 10.0)]);
    match icon {
        Icon::Sliders => {
            for (x, k) in [(4.0, 10.5), (8.0, 5.5), (12.0, 9.0)] {
                line(&[(x, 2.0), (x, k - 1.6)]);
                line(&[(x, k + 1.6), (x, 14.0)]);
                rrect(x - 1.6, k - 1.6, x + 1.6, k + 1.6, 0.8);
            }
        }
        Icon::Mic => {
            rrect(5.75, 1.75, 10.25, 9.5, 2.25);
            arc(8.0, 7.5, 4.5, 0.0, PI);
            line(&[(8.0, 12.0), (8.0, 14.5)]);
            line(&[(5.5, 14.5), (10.5, 14.5)]);
        }
        Icon::Note => {
            line(&[(6.5, 12.0), (6.5, 2.5), (13.0, 1.5), (13.0, 10.5)]);
            p.circle_stroke(at(4.75, 12.0), 1.9 * s, st);
            p.circle_stroke(at(11.25, 10.5), 1.9 * s, st);
        }
        Icon::Plug => {
            line(&[(6.0, 1.5), (6.0, 4.5)]);
            line(&[(10.0, 1.5), (10.0, 4.5)]);
            closed(&[(3.5, 4.5), (12.5, 4.5), (12.5, 7.0), (10.0, 10.0), (6.0, 10.0), (3.5, 7.0)]);
            line(&[(8.0, 10.0), (8.0, 14.5)]);
        }
        Icon::Route => {
            line(&[(2.0, 5.0), (12.5, 5.0)]);
            line(&[(10.0, 2.5), (12.5, 5.0), (10.0, 7.5)]);
            line(&[(14.0, 11.0), (3.5, 11.0)]);
            line(&[(6.0, 8.5), (3.5, 11.0), (6.0, 13.5)]);
        }
        Icon::Link => {
            // Two chain links on a diagonal.
            let link = |cx: f32, cy: f32| {
                let (a, hl, r) = (-PI / 4.0, 2.6_f32, 2.3_f32);
                let (dx, dy) = (a.cos() * hl, a.sin() * hl);
                let mut pts = vec![];
                for i in 0..=10 { let t = a - FRAC_PI_2 + PI * i as f32 / 10.0; pts.push(at(cx + dx + r * t.cos(), cy + dy + r * t.sin())); }
                for i in 0..=10 { let t = a + FRAC_PI_2 + PI * i as f32 / 10.0; pts.push(at(cx - dx + r * t.cos(), cy - dy + r * t.sin())); }
                p.add(Shape::closed_line(pts, st));
            };
            link(5.6, 10.4);
            link(10.4, 5.6);
        }
        Icon::Keyboard => {
            rrect(1.5, 4.0, 14.5, 12.5, 1.5);
            for x in [4.25, 6.75, 9.25, 11.75] { dot(x, 6.75, 0.75); }
            for x in [4.25, 11.75] { dot(x, 9.5, 0.75); }
            line(&[(6.5, 9.75), (9.5, 9.75)]);
        }
        Icon::Grid => {
            for (x, y) in [(2.0, 2.0), (9.0, 2.0), (2.0, 9.0), (9.0, 9.0)] { rrect(x, y, x + 5.0, y + 5.0, 1.2); }
        }
        Icon::Refresh => {
            arc(8.0, 8.0, 5.5, -PI * 0.35, PI * 1.35);
            let (ex, ey) = (8.0 + 5.5 * (-PI * 0.35_f32).cos(), 8.0 + 5.5 * (-PI * 0.35_f32).sin());
            line(&[(ex - 3.2, ey - 0.3), (ex, ey), (ex - 0.2, ey + 3.2)]);
        }
        Icon::Speaker => {
            speaker();
            arc(8.0, 8.0, 3.0, -PI / 4.0, PI / 4.0);
            arc(8.0, 8.0, 5.75, -PI / 4.0, PI / 4.0);
        }
        Icon::SpeakerOff => {
            speaker();
            line(&[(10.5, 6.0), (14.5, 10.0)]);
            line(&[(14.5, 6.0), (10.5, 10.0)]);
        }
        Icon::Headphones => {
            arc(8.0, 9.0, 6.0, PI, TAU);
            rfill(1.5, 9.0, 4.75, 14.5, 1.2);
            rfill(11.25, 9.0, 14.5, 14.5, 1.2);
        }
        Icon::Broadcast => {
            dot(8.0, 8.0, 1.6);
            arc(8.0, 8.0, 4.0, -PI / 4.0, PI / 4.0);
            arc(8.0, 8.0, 4.0, PI * 0.75, PI * 1.25);
            arc(8.0, 8.0, 6.75, -PI / 4.0, PI / 4.0);
            arc(8.0, 8.0, 6.75, PI * 0.75, PI * 1.25);
        }
        Icon::Lock => {
            rrect(3.0, 7.0, 13.0, 14.25, 1.5);
            line(&[(5.25, 7.0), (5.25, 5.0)]);
            arc(8.0, 5.0, 2.75, PI, TAU);
            line(&[(10.75, 5.0), (10.75, 7.0)]);
        }
        Icon::Trash => {
            line(&[(2.5, 4.0), (13.5, 4.0)]);
            line(&[(6.0, 4.0), (6.0, 2.25), (10.0, 2.25), (10.0, 4.0)]);
            line(&[(3.75, 4.0), (4.6, 14.0), (11.4, 14.0), (12.25, 4.0)]);
            line(&[(6.75, 6.75), (6.75, 11.5)]);
            line(&[(9.25, 6.75), (9.25, 11.5)]);
        }
        Icon::Gear => {
            p.circle_stroke(at(8.0, 8.0), 2.1 * s, st);
            p.circle_stroke(at(8.0, 8.0), 4.6 * s, st);
            let tooth = Stroke::new(2.6 * s, color);
            for i in 0..8 {
                let a = i as f32 * TAU / 8.0;
                p.line_segment([at(8.0 + 4.6 * a.cos(), 8.0 + 4.6 * a.sin()), at(8.0 + 6.6 * a.cos(), 8.0 + 6.6 * a.sin())], tooth);
            }
        }
        Icon::Close => {
            line(&[(4.0, 4.0), (12.0, 12.0)]);
            line(&[(12.0, 4.0), (4.0, 12.0)]);
        }
        Icon::Plus => {
            line(&[(8.0, 3.0), (8.0, 13.0)]);
            line(&[(3.0, 8.0), (13.0, 8.0)]);
        }
        Icon::Check => line(&[(3.0, 8.5), (6.5, 12.0), (13.0, 4.5)]),
        Icon::Warn => {
            closed(&[(8.0, 2.0), (14.75, 13.75), (1.25, 13.75)]);
            line(&[(8.0, 6.25), (8.0, 9.75)]);
            dot(8.0, 11.75, 0.85);
        }
        Icon::Info => {
            p.circle_stroke(at(8.0, 8.0), 6.5 * s, st);
            line(&[(8.0, 7.25), (8.0, 11.5)]);
            dot(8.0, 4.9, 0.85);
        }
        Icon::Download => {
            line(&[(8.0, 2.0), (8.0, 10.5)]);
            line(&[(4.5, 7.0), (8.0, 10.5), (11.5, 7.0)]);
            line(&[(2.5, 13.75), (13.5, 13.75)]);
        }
        Icon::Play => filled(&[(4.5, 2.5), (13.5, 8.0), (4.5, 13.5)]),
        Icon::Stop => rfill(3.5, 3.5, 12.5, 12.5, 1.2),
        Icon::App => {
            rrect(1.75, 2.75, 14.25, 13.25, 1.5);
            line(&[(1.75, 5.75), (14.25, 5.75)]);
        }
        Icon::Gamepad => {
            rrect(1.5, 4.5, 14.5, 12.0, 3.5);
            line(&[(4.0, 8.25), (7.0, 8.25)]);
            line(&[(5.5, 6.75), (5.5, 9.75)]);
            dot(10.25, 7.5, 0.8);
            dot(12.0, 9.0, 0.8);
        }
        Icon::Pencil => {
            closed(&[(2.5, 13.5), (3.0, 10.5), (10.75, 2.75), (13.25, 5.25), (5.5, 13.0)]);
            line(&[(9.25, 4.25), (11.75, 6.75)]);
        }
        Icon::External => {
            line(&[(9.5, 2.5), (13.5, 2.5), (13.5, 6.5)]);
            line(&[(13.5, 2.5), (7.0, 9.0)]);
            line(&[(11.5, 9.5), (11.5, 13.5), (2.5, 13.5), (2.5, 4.5), (6.5, 4.5)]);
        }
    }
}

/// An icon on its own, `size` points square.
pub fn show(ui: &mut Ui, icon: Icon, size: f32, color: Color32) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    paint(ui.painter(), rect, icon, color);
    resp
}

/// A flat icon button: `box_size` square, the icon `size` inside, a soft fill on hover.
pub fn button(ui: &mut Ui, icon: Icon, box_size: f32, size: f32, color: Color32, hover_color: Color32) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(box_size, box_size), Sense::click());
    let hot = resp.hovered() && ui.is_enabled();
    if hot {
        ui.painter().rect_filled(rect, 5.0, crate::theme::HOVER);
    }
    paint(ui.painter(), Rect::from_center_size(rect.center(), Vec2::splat(size)), icon, if hot { hover_color } else { color });
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A normal button with an icon before its text.
pub fn labeled(ui: &mut Ui, icon: Icon, text: &str) -> Response {
    labeled_enabled(ui, true, icon, text)
}

pub fn labeled_enabled(ui: &mut Ui, enabled: bool, icon: Icon, text: &str) -> Response {
    let pad = ui.spacing().button_padding;
    let font = egui::TextStyle::Button.resolve(ui.style());
    let galley = ui.painter().layout_no_wrap(text.to_string(), font, crate::theme::INK);
    let icon_w = 14.0;
    let size = vec2(pad.x * 2.0 + icon_w + 7.0 + galley.size().x, ui.spacing().interact_size.y.max(galley.size().y + pad.y * 2.0));
    let (rect, resp) = ui.allocate_exact_size(size, if enabled { Sense::click() } else { Sense::hover() });
    let vis = if enabled { ui.style().interact(&resp) } else { &ui.visuals().widgets.noninteractive };
    let fg = if enabled { crate::theme::INK } else { crate::theme::FAINT };
    ui.painter().rect(rect, vis.rounding, vis.weak_bg_fill, vis.bg_stroke);
    let ir = Rect::from_center_size(pos2(rect.left() + pad.x + icon_w / 2.0, rect.center().y), Vec2::splat(icon_w));
    paint(ui.painter(), ir, icon, if enabled { crate::theme::MUTED } else { crate::theme::FAINT });
    ui.painter().galley(pos2(ir.right() + 7.0, rect.center().y - galley.size().y / 2.0), galley, fg);
    if enabled { resp.on_hover_cursor(egui::CursorIcon::PointingHand) } else { resp }
}
