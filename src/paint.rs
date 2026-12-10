//! Classic grey-blue skin: gradients, bevels, metal buttons and sliders.
//!
//! Everything here is drawn from simple shapes on purpose.  The pictures show
//! a grey-blue case with silver buttons, a gold-accented title bar and a black
//! green LCD; no image assets from the original are used.

use eframe::egui::{
    self, Align2, Color32, FontFamily, FontId, Pos2, Rect, Response, Sense, Stroke, StrokeKind, Ui,
    Vec2,
};

use crate::font;
use std::sync::atomic::{AtomicU32, Ordering};

static SCALE_BITS: AtomicU32 = AtomicU32::new(1.75f32.to_bits());

/// The classic skin is designed in 267 pixel wide units. On screen they are
/// multiplied by this factor, which follows the real size of the window.
pub fn set_scale(value: f32) {
    SCALE_BITS.store(value.to_bits(), Ordering::Relaxed);
}

pub fn scale() -> f32 {
    f32::from_bits(SCALE_BITS.load(Ordering::Relaxed))
}

pub const BODY_TOP: Color32 = Color32::from_rgb(62, 63, 94);
pub const BODY_BOTTOM: Color32 = Color32::from_rgb(33, 33, 57);
pub const OUTER: Color32 = Color32::from_rgb(9, 9, 14);
pub const TITLE_TOP: Color32 = Color32::from_rgb(198, 203, 214);
pub const TITLE_BOTTOM: Color32 = Color32::from_rgb(91, 95, 112);
pub const SILVER_TOP: Color32 = Color32::from_rgb(232, 244, 248);
pub const SILVER_BOTTOM: Color32 = Color32::from_rgb(157, 177, 190);
pub const BLUE_ACCENT: Color32 = Color32::from_rgb(99, 144, 174);
pub const GOLD: Color32 = Color32::from_rgb(212, 189, 123);
pub const GREEN: Color32 = Color32::from_rgb(0, 255, 0);
pub const GREEN_DARK: Color32 = Color32::from_rgb(0, 152, 0);
pub const AMBER: Color32 = Color32::from_rgb(231, 212, 47);
pub const TEXT: Color32 = Color32::from_rgb(225, 229, 234);
pub const DARK_TEXT: Color32 = Color32::from_rgb(18, 21, 27);

pub fn s(v: f32) -> f32 {
    v * scale()
}

pub fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    Color32::from_rgb(
        (a.r() as f32 + (b.r() as f32 - a.r() as f32) * t) as u8,
        (a.g() as f32 + (b.g() as f32 - a.g() as f32) * t) as u8,
        (a.b() as f32 + (b.b() as f32 - a.b() as f32) * t) as u8,
    )
}

pub fn gradient(p: &egui::Painter, rect: Rect, top: Color32, bottom: Color32) {
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(rect.left_top(), top);
    mesh.colored_vertex(rect.right_top(), top);
    mesh.colored_vertex(rect.right_bottom(), bottom);
    mesh.colored_vertex(rect.left_bottom(), bottom);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    p.add(egui::Shape::mesh(mesh));
}

pub fn window_body(p: &egui::Painter, rect: Rect) {
    gradient(p, rect, BODY_TOP, BODY_BOTTOM);
    p.rect_stroke(
        rect,
        0,
        Stroke::new(1.0_f32, Color32::from_rgb(7, 7, 11)),
        StrokeKind::Inside,
    );
    // Keep the case texture quiet behind labels and controls.
    let mut x = rect.left() - rect.height();
    while x < rect.right() {
        p.line_segment(
            [
                Pos2::new(x, rect.bottom()),
                Pos2::new(x + rect.height(), rect.top()),
            ],
            Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(120, 124, 154, 6)),
        );
        x += s(6.0);
    }
}

pub fn titlebar(p: &egui::Painter, rect: Rect, title: &str) {
    p.rect_filled(rect, 0, OUTER);
    let inner = rect.shrink(1.0);
    gradient(p, inner, TITLE_TOP, TITLE_BOTTOM);
    // Gold pin-stripes give the classic title bar its warm trim.
    p.line_segment(
        [
            Pos2::new(inner.left() + 1.0, inner.top() + 2.0),
            Pos2::new(inner.right() - 2.0, inner.top() + 2.0),
        ],
        Stroke::new(1.0_f32, GOLD),
    );
    p.line_segment(
        [
            Pos2::new(inner.left() + 1.0, inner.bottom() - 2.0),
            Pos2::new(inner.right() - 2.0, inner.bottom() - 2.0),
        ],
        Stroke::new(1.0_f32, Color32::from_rgb(118, 104, 68)),
    );
    let pixel = s(1.05);
    font::led_text(
        p,
        title,
        Pos2::new(rect.center().x, rect.center().y + 0.5),
        pixel,
        Color32::from_rgb(248, 249, 252),
        Align2::CENTER_CENTER,
    );
}

pub fn draw_close_box(p: &egui::Painter, rect: Rect, hovered: bool) {
    let fill = if hovered {
        Color32::from_rgb(182, 84, 72)
    } else {
        Color32::from_rgb(154, 162, 176)
    };
    gradient(
        p,
        rect,
        lerp_color(fill, Color32::WHITE, 0.35),
        lerp_color(fill, Color32::BLACK, 0.3),
    );
    p.rect_stroke(
        rect,
        1,
        Stroke::new(1.0_f32, Color32::from_rgb(20, 20, 28)),
        StrokeKind::Inside,
    );
    let r = rect.shrink(rect.width() * 0.32);
    p.line_segment(
        [r.left_top(), r.right_bottom()],
        Stroke::new(1.4_f32, Color32::from_rgb(36, 12, 10)),
    );
    p.line_segment(
        [r.right_top(), r.left_bottom()],
        Stroke::new(1.4_f32, Color32::from_rgb(36, 12, 10)),
    );
}

pub fn classic_button(
    ui: &mut Ui,
    p: &egui::Painter,
    rect: Rect,
    id: &str,
    label: Option<&str>,
    active: bool,
    enabled: bool,
) -> Response {
    let resp = ui.interact(rect, ui.id().with(id), Sense::click());
    let pressed = resp.is_pointer_button_down_on();
    let hovered = resp.hovered() && enabled;
    let top = if !enabled {
        Color32::from_rgb(126, 132, 144)
    } else if pressed {
        Color32::from_rgb(142, 154, 164)
    } else if hovered {
        Color32::from_rgb(246, 253, 255)
    } else {
        SILVER_TOP
    };
    let bottom = if !enabled {
        Color32::from_rgb(92, 98, 110)
    } else if pressed {
        Color32::from_rgb(104, 116, 126)
    } else {
        SILVER_BOTTOM
    };
    gradient(p, rect, top, bottom);
    p.rect_stroke(
        rect,
        1,
        Stroke::new(1.0_f32, Color32::from_rgb(14, 15, 21)),
        StrokeKind::Inside,
    );
    // Bevel highlight and shade.
    p.line_segment(
        [
            Pos2::new(rect.left() + 1.0, rect.top() + 1.0),
            Pos2::new(rect.right() - 2.0, rect.top() + 1.0),
        ],
        Stroke::new(1.0_f32, Color32::from_rgb(255, 255, 255)),
    );
    p.line_segment(
        [
            Pos2::new(rect.left() + 1.0, rect.bottom() - 2.0),
            Pos2::new(rect.right() - 2.0, rect.bottom() - 2.0),
        ],
        Stroke::new(1.0_f32, Color32::from_rgb(84, 94, 106)),
    );
    if let Some(label) = label {
        let color = if !enabled {
            Color32::from_rgb(70, 74, 84)
        } else {
            DARK_TEXT
        };
        p.text(
            rect.center()
                + if pressed {
                    Vec2::new(0.0, 1.0)
                } else {
                    Vec2::ZERO
                },
            Align2::CENTER_CENTER,
            label,
            FontId::new(s(7.2), FontFamily::Proportional),
            color,
        );
    }
    if active {
        p.circle_filled(
            Pos2::new(rect.left() + s(4.5), rect.center().y),
            s(1.6),
            GREEN,
        );
        p.circle_filled(
            Pos2::new(rect.left() + s(4.5), rect.center().y),
            s(2.8),
            Color32::from_rgba_unmultiplied(0, 255, 0, 35),
        );
    }
    if hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}

pub fn led_toggle(
    ui: &mut Ui,
    p: &egui::Painter,
    rect: Rect,
    id: &str,
    label: &str,
    on: bool,
) -> Response {
    let resp = ui.interact(rect, ui.id().with(id), Sense::click());
    let pressed = resp.is_pointer_button_down_on();
    let fill = if on {
        Color32::from_rgb(18, 52, 24)
    } else if pressed {
        Color32::from_rgb(24, 24, 34)
    } else {
        Color32::from_rgb(44, 45, 62)
    };
    gradient(
        p,
        rect,
        lerp_color(fill, Color32::WHITE, 0.14),
        lerp_color(fill, Color32::BLACK, 0.25),
    );
    p.rect_stroke(
        rect,
        1,
        Stroke::new(1.0_f32, Color32::from_rgb(10, 11, 16)),
        StrokeKind::Inside,
    );
    let color = if on {
        GREEN
    } else {
        Color32::from_rgb(188, 198, 206)
    };
    p.text(
        Pos2::new(rect.center().x + s(2.0), rect.center().y),
        Align2::CENTER_CENTER,
        label,
        FontId::new(s(6.2), FontFamily::Proportional),
        color,
    );
    if on {
        p.circle_filled(
            Pos2::new(rect.left() + s(4.0), rect.center().y),
            s(1.6),
            GREEN,
        );
    } else {
        p.circle_filled(
            Pos2::new(rect.left() + s(4.0), rect.center().y),
            s(1.6),
            Color32::from_rgb(62, 66, 80),
        );
    }
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}

pub fn draw_play(p: &egui::Painter, center: Pos2, color: Color32) {
    p.add(egui::Shape::convex_polygon(
        vec![
            Pos2::new(center.x - s(4.0), center.y - s(6.0)),
            Pos2::new(center.x + s(6.0), center.y),
            Pos2::new(center.x - s(4.0), center.y + s(6.0)),
        ],
        color,
        Stroke::NONE,
    ));
}

pub fn draw_pause(p: &egui::Painter, center: Pos2, color: Color32) {
    p.rect_filled(
        Rect::from_min_size(
            Pos2::new(center.x - s(5.0), center.y - s(6.0)),
            Vec2::new(s(3.4), s(12.0)),
        ),
        0,
        color,
    );
    p.rect_filled(
        Rect::from_min_size(
            Pos2::new(center.x + s(1.6), center.y - s(6.0)),
            Vec2::new(s(3.4), s(12.0)),
        ),
        0,
        color,
    );
}

pub fn draw_stop(p: &egui::Painter, center: Pos2, color: Color32) {
    p.rect_filled(
        Rect::from_center_size(center, Vec2::new(s(10.0), s(10.0))),
        0,
        color,
    );
}

pub fn draw_prev(p: &egui::Painter, center: Pos2, color: Color32) {
    p.rect_filled(
        Rect::from_min_size(
            Pos2::new(center.x - s(7.0), center.y - s(6.0)),
            Vec2::new(s(2.4), s(12.0)),
        ),
        0,
        color,
    );
    p.add(egui::Shape::convex_polygon(
        vec![
            Pos2::new(center.x + s(6.0), center.y - s(6.0)),
            Pos2::new(center.x - s(4.0), center.y),
            Pos2::new(center.x + s(6.0), center.y + s(6.0)),
        ],
        color,
        Stroke::NONE,
    ));
}

pub fn draw_next(p: &egui::Painter, center: Pos2, color: Color32) {
    p.add(egui::Shape::convex_polygon(
        vec![
            Pos2::new(center.x - s(6.0), center.y - s(6.0)),
            Pos2::new(center.x + s(4.0), center.y),
            Pos2::new(center.x - s(6.0), center.y + s(6.0)),
        ],
        color,
        Stroke::NONE,
    ));
    p.rect_filled(
        Rect::from_min_size(
            Pos2::new(center.x + s(4.6), center.y - s(6.0)),
            Vec2::new(s(2.4), s(12.0)),
        ),
        0,
        color,
    );
}

pub fn draw_eject(p: &egui::Painter, center: Pos2, color: Color32) {
    p.add(egui::Shape::convex_polygon(
        vec![
            Pos2::new(center.x, center.y - s(7.0)),
            Pos2::new(center.x + s(6.5), center.y + s(1.0)),
            Pos2::new(center.x - s(6.5), center.y + s(1.0)),
        ],
        color,
        Stroke::NONE,
    ));
    p.rect_filled(
        Rect::from_min_size(
            Pos2::new(center.x - s(6.5), center.y + s(4.0)),
            Vec2::new(s(13.0), s(2.0)),
        ),
        0,
        color,
    );
}

pub fn draw_repeat(p: &egui::Painter, center: Pos2, color: Color32) {
    let r = Rect::from_center_size(center, Vec2::new(s(12.0), s(7.0)));
    p.line_segment([r.left_top(), r.right_top()], Stroke::new(1.4_f32, color));
    p.line_segment(
        [r.right_top(), r.right_bottom()],
        Stroke::new(1.4_f32, color),
    );
    p.line_segment(
        [r.left_bottom(), r.right_bottom()],
        Stroke::new(1.4_f32, color),
    );
    p.line_segment([r.left_top(), r.left_bottom()], Stroke::new(1.4_f32, color));
    p.add(egui::Shape::convex_polygon(
        vec![
            Pos2::new(r.right() - s(1.0), r.top() - s(2.0)),
            Pos2::new(r.right() + s(3.0), r.top() + s(1.0)),
            Pos2::new(r.right() - s(1.0), r.top() + s(4.0)),
        ],
        color,
        Stroke::NONE,
    ));
}
