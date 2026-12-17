//! Look and feel: palette, custom vector icons, shared widgets and the left navigation bar.

pub mod intercept;
pub mod mock;
pub mod send;
pub mod settings;
pub mod view;

use egui::{
    Align, Align2, Color32, CornerRadius, FontId, Frame, Layout, Margin, Pos2, Rect, RichText,
    Sense, Stroke, StrokeKind, Ui, Vec2,
};

use crate::model::{BodyView, Category};
use crate::{App, Page};

#[derive(Clone, Copy)]
pub struct Pal {
    pub dark: bool,
    pub bg: Color32,
    pub card: Color32,
    pub card_alt: Color32,
    pub card_hover: Color32,
    pub input_bg: Color32,
    pub text: Color32,
    pub dim: Color32,
    pub border: Color32,
    pub border_strong: Color32,
    pub accent: Color32,
    pub blue: Color32,
    pub blue_hover: Color32,
    pub sidebar: Color32,
    pub ok: Color32,
    pub warn: Color32,
    pub bad: Color32,
    pub info: Color32,
    pub code_bg: Color32,
}

impl Pal {
    pub fn new(dark: bool) -> Pal {
        // Exact theme tokens from httptoolkit-ui/src/styles.ts
        let accent = Color32::from_rgb(0xE1, 0x42, 0x1F); // popColor #e1421f
        let blue = Color32::from_rgb(0x2D, 0x4C, 0xBD); // darkerBlue #2d4cbd
        let blue_hover = Color32::from_rgb(0x62, 0x84, 0xFA); // lighterBlue #6284fa
        if dark {
            Pal {
                dark,
                bg: Color32::from_rgb(0x1E, 0x20, 0x28), // inkGrey #1e2028 (containerBackground)
                card: Color32::from_rgb(0x32, 0x34, 0x3B), // darkGrey #32343B (mainBackground)
                card_alt: Color32::from_rgb(0x25, 0x26, 0x2E), // darkerGrey #25262e (mainLowlightBackground)
                card_hover: Color32::from_rgb(0x3C, 0x3F, 0x48),
                input_bg: Color32::from_rgb(0x16, 0x18, 0x1E), // inkBlack #16181e (inputBackground)
                text: Color32::WHITE, // #ffffff (mainColor)
                dim: Color32::from_rgb(0x9A, 0x9D, 0xA8), // lightGrey #9a9da8 / mediumGrey
                border: Color32::from_rgb(0x23, 0x25, 0x2D),
                border_strong: Color32::from_rgb(0x53, 0x56, 0x5E), // darkishGrey #53565e (inputBorder)
                accent,
                blue,
                blue_hover,
                sidebar: Color32::from_rgb(0x32, 0x34, 0x3B), // darkGrey #32343B (mainBackground)
                ok: Color32::from_rgb(0x4C, 0xAF, 0x7D), // #4caf7d
                warn: Color32::from_rgb(0xF1, 0x97, 0x1F), // warningColor #f1971f
                bad: Color32::from_rgb(0xEB, 0x57, 0x57),
                info: Color32::from_rgb(0x86, 0x99, 0xFF), // linkColor #8699ff
                code_bg: Color32::from_rgb(0x16, 0x18, 0x1E), // inkBlack #16181e
            }
        } else {
            Pal {
                dark,
                bg: Color32::from_rgb(0xE4, 0xE8, 0xED), // ghostGrey #e4e8ed (containerBackground)
                card: Color32::from_rgb(0xFA, 0xFA, 0xFA), // almostWhite #fafafa (mainBackground)
                card_alt: Color32::from_rgb(0xF2, 0xF2, 0xF2), // greyWhite #f2f2f2 (mainLowlightBackground)
                card_hover: Color32::WHITE,
                input_bg: Color32::WHITE,
                text: Color32::from_rgb(0x1E, 0x20, 0x28), // inkGrey #1e2028
                dim: Color32::from_rgb(0x53, 0x56, 0x5E), // darkishGrey #53565e
                border: Color32::from_rgb(0xCC, 0xD1, 0xDA),
                border_strong: Color32::from_rgb(0x81, 0x84, 0x90),
                accent,
                blue,
                blue_hover,
                sidebar: Color32::from_rgb(0xFA, 0xFA, 0xFA), // matches mainBackground in HTTP Toolkit lightTheme
                ok: Color32::from_rgb(0x2B, 0x99, 0x59),
                warn: Color32::from_rgb(0xD6, 0x7F, 0x1C),
                bad: Color32::from_rgb(0xD6, 0x3B, 0x3B),
                info: Color32::from_rgb(0x2D, 0x4C, 0xBD),
                code_bg: Color32::WHITE,
            }
        }
    }

    pub fn method(&self, m: &str) -> Color32 {
        match m {
            "GET" => self.ok,
            "POST" => self.warn,
            "PUT" | "PATCH" => self.info,
            "DELETE" => self.bad,
            "OPTIONS" | "HEAD" => Color32::from_rgb(0x9E, 0x7B, 0xEA),
            _ => self.dim,
        }
    }

    pub fn status(&self, s: u16) -> Color32 {
        match s {
            100..=199 => self.dim,
            200..=299 => self.ok,
            300..=399 => self.info,
            400..=499 => self.warn,
            _ => self.bad,
        }
    }

    pub fn category(&self, c: Category) -> Color32 {
        match c {
            Category::Html => Color32::from_rgb(0x3E, 0xA8, 0x6B),
            Category::Script => Color32::from_rgb(0xE8, 0xB3, 0x2E),
            Category::Css => Color32::from_rgb(0x7C, 0x5C, 0xE0),
            Category::Image => Color32::from_rgb(0x2B, 0xB3, 0xC0),
            Category::Data => Color32::from_rgb(0x3D, 0x7E, 0xF0),
            Category::Font => Color32::from_rgb(0xD9, 0x5F, 0x9F),
            Category::Media => Color32::from_rgb(0xF0, 0x7C, 0x3A),
            Category::Mutation => Color32::from_rgb(0xD6, 0x3B, 0x3B),
            Category::Other => Color32::from_rgb(0x88, 0x90, 0x9E),
        }
    }
}

pub const SIDEBAR_WIDTH: f32 = 75.0;

pub fn bold_font(size: f32) -> FontId {
    FontId::new(size, egui::FontFamily::Name("bold".into()))
}

pub fn bold_text(text: impl Into<String>, size: f32, color: Color32) -> RichText {
    RichText::new(text).font(bold_font(size)).color(color)
}

pub fn card_shadow(p: &Pal) -> egui::Shadow {
    egui::Shadow {
        offset: [0, 3],
        blur: 10,
        spread: 0,
        color: Color32::from_black_alpha(if p.dark { 95 } else { 38 }),
    }
}

/// Load crisp system UI + bold + monospace fonts (Segoe UI / Consolas on Windows) so
/// headings and card titles render with genuine bold weight like HTTP Toolkit's Saira/DM Sans.
pub fn install_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    let mut has_bold = false;

    #[cfg(windows)]
    {
        let root = std::path::Path::new(r"C:\Windows\Fonts");
        if let Ok(bytes) = std::fs::read(root.join("segoeui.ttf")) {
            fonts.font_data.insert(
                "sys-regular".into(),
                egui::FontData::from_owned(bytes).into(),
            );
            fonts
                .families
                .entry(egui::FontFamily::Proportional)
                .or_default()
                .insert(0, "sys-regular".into());
        }
        if let Ok(bytes) = std::fs::read(root.join("segoeuib.ttf")) {
            fonts.font_data.insert(
                "sys-bold".into(),
                egui::FontData::from_owned(bytes).into(),
            );
            fonts.families.insert(
                egui::FontFamily::Name("bold".into()),
                vec!["sys-bold".into(), "sys-regular".into()],
            );
            has_bold = true;
        }
        if let Ok(bytes) = std::fs::read(root.join("consola.ttf")) {
            fonts.font_data.insert(
                "sys-mono".into(),
                egui::FontData::from_owned(bytes).into(),
            );
            fonts
                .families
                .entry(egui::FontFamily::Monospace)
                .or_default()
                .insert(0, "sys-mono".into());
        }
    }

    if !has_bold {
        let fallback = fonts
            .families
            .get(&egui::FontFamily::Proportional)
            .cloned()
            .unwrap_or_default();
        fonts
            .families
            .insert(egui::FontFamily::Name("bold".into()), fallback);
    }
    ctx.set_fonts(fonts);
}

pub fn apply_style(ctx: &egui::Context, p: &Pal) {
    ctx.set_theme(if p.dark {
        egui::ThemePreference::Dark
    } else {
        egui::ThemePreference::Light
    });
    ctx.style_mut(|s| {
        let mut v = if p.dark {
            egui::Visuals::dark()
        } else {
            egui::Visuals::light()
        };
        v.panel_fill = p.bg;
        v.window_fill = p.card;
        v.window_stroke = Stroke::new(1.0_f32, p.border_strong);
        v.window_shadow = card_shadow(p);
        v.popup_shadow = card_shadow(p);
        v.extreme_bg_color = p.input_bg;
        v.faint_bg_color = p.card_alt;
        v.code_bg_color = p.code_bg;
        v.override_text_color = Some(p.text);
        v.weak_text_color = Some(p.dim);
        v.hyperlink_color = p.info;
        v.selection.bg_fill = Color32::from_rgba_unmultiplied(0x2D, 0x4C, 0xBD, 95);
        v.selection.stroke = Stroke::new(1.0_f32, p.blue_hover);
        v.window_corner_radius = CornerRadius::same(6);
        let r = CornerRadius::same(4);
        v.widgets.noninteractive.bg_fill = p.card;
        v.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, p.border);
        v.widgets.noninteractive.corner_radius = r;
        v.widgets.inactive.corner_radius = r;
        v.widgets.hovered.corner_radius = r;
        v.widgets.active.corner_radius = r;
        v.widgets.open.corner_radius = r;
        v.widgets.inactive.bg_fill = p.card;
        v.widgets.inactive.weak_bg_fill = p.card_alt;
        v.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, p.border_strong);
        v.widgets.hovered.bg_fill = p.card_hover;
        v.widgets.hovered.weak_bg_fill = p.card_hover;
        v.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, p.blue_hover);
        v.widgets.active.bg_fill = p.card_hover;
        v.widgets.active.bg_stroke = Stroke::new(1.0_f32, p.blue_hover);
        v.text_cursor.stroke = Stroke::new(2.0_f32, p.text);
        s.visuals = v;
        s.spacing.item_spacing = Vec2::new(8.0, 7.0);
        s.spacing.button_padding = Vec2::new(10.0, 5.0);
        s.spacing.interact_size.y = 28.0;
        use egui::{FontFamily, TextStyle};
        s.text_styles = [
            (TextStyle::Heading, FontId::new(22.0, FontFamily::Name("bold".into()))),
            (TextStyle::Body, FontId::new(14.0, FontFamily::Proportional)),
            (TextStyle::Button, FontId::new(13.5, FontFamily::Proportional)),
            (TextStyle::Monospace, FontId::new(12.5, FontFamily::Monospace)),
            (TextStyle::Small, FontId::new(12.0, FontFamily::Proportional)),
        ]
        .into();
    });
}

// ---------------------------------------------------------------- vector icons

#[derive(Clone, Copy)]
#[allow(dead_code)]
pub enum Icon {
    Plug,
    Search,
    Pencil,
    SendPlane,
    Settings,
    Trash,
    Copy,
    ArrowRight,
    ArrowLeft,
    ArrowUp,
    ArrowDown,
    ChevronDown,
    ChevronUp,
    Pause,
    Play,
    Save,
    Folder,
    Export,
    Undo,
    Plus,
    SortSwap,
    ToggleOn,
    ToggleOff,
    CloseX,
    Format,
}

pub fn draw_icon(painter: &egui::Painter, rect: Rect, icon: Icon, color: Color32, stroke_w: f32) {
    let c = rect.center();
    let s = rect.width().min(rect.height()) * 0.5;
    let st = Stroke::new(stroke_w, color);

    match icon {
        Icon::Plug => {
            // Diagonal 45-degree two-pin plug matching the reference sidebar & empty state.
            let p = |x: f32, y: f32| {
                // rotate (x, y) by -45 degrees around center
                let rx = (x - y) * 0.7071;
                let ry = (x + y) * 0.7071;
                Pos2::new(c.x + rx * s, c.y + ry * s)
            };
            // Prongs at top-right (+x)
            painter.line_segment([p(0.28, -0.25), p(0.75, -0.25)], st);
            painter.line_segment([p(0.28, 0.25), p(0.75, 0.25)], st);
            // Plug face bar
            painter.line_segment([p(0.28, -0.48), p(0.28, 0.48)], st);
            // Plug body (rounded trapezoid / rect)
            let body = [
                p(0.28, -0.42),
                p(-0.18, -0.42),
                p(-0.42, -0.18),
                p(-0.42, 0.18),
                p(-0.18, 0.42),
                p(0.28, 0.42),
            ];
            for w in body.windows(2) {
                painter.line_segment([w[0], w[1]], st);
            }
            // Cord at bottom-left (-x)
            painter.line_segment([p(-0.42, 0.0), p(-0.82, 0.0)], st);
        }
        Icon::Search => {
            let lens = Pos2::new(c.x - s * 0.14, c.y - s * 0.14);
            let r = s * 0.48;
            painter.circle_stroke(lens, r, st);
            let dir = Vec2::splat(0.7071);
            painter.line_segment([lens + dir * r, c + Vec2::new(s * 0.76, s * 0.76)], st);
        }
        Icon::Pencil => {
            let p = |x: f32, y: f32| Pos2::new(c.x + x * s, c.y + y * s);
            // Angled pencil body
            let pts = [
                p(-0.68, 0.68),
                p(-0.56, 0.22),
                p(0.36, -0.70),
                p(0.70, -0.36),
                p(-0.22, 0.56),
                p(-0.68, 0.68),
            ];
            for w in pts.windows(2) {
                painter.line_segment([w[0], w[1]], st);
            }
            painter.line_segment([p(0.16, -0.50), p(0.50, -0.16)], st);
        }
        Icon::SendPlane => {
            let p = |x: f32, y: f32| Pos2::new(c.x + x * s, c.y + y * s);
            let tip = p(0.76, -0.68);
            let left = p(-0.76, -0.06);
            let mid = p(-0.08, 0.12);
            let bot = p(0.14, 0.76);
            painter.line_segment([tip, left], st);
            painter.line_segment([left, mid], st);
            painter.line_segment([mid, bot], st);
            painter.line_segment([bot, tip], st);
            painter.line_segment([mid, tip], st);
        }
        Icon::Settings => {
            let r_outer = s * 0.74;
            let r_mid = s * 0.54;
            let r_in = s * 0.26;
            painter.circle_stroke(c, r_in, st);
            let teeth = 8;
            let mut pts = Vec::with_capacity(teeth * 4);
            for i in 0..teeth {
                let base = (i as f32) * std::f32::consts::TAU / (teeth as f32);
                let step = std::f32::consts::TAU / (teeth as f32 * 4.0);
                let a0 = base - step * 1.1;
                let a1 = base - step * 0.55;
                let a2 = base + step * 0.55;
                let a3 = base + step * 1.1;
                pts.push(c + Vec2::angled(a0) * r_mid);
                pts.push(c + Vec2::angled(a1) * r_outer);
                pts.push(c + Vec2::angled(a2) * r_outer);
                pts.push(c + Vec2::angled(a3) * r_mid);
            }
            painter.add(egui::Shape::closed_line(pts, st));
        }
        Icon::Trash => {
            let p = |x: f32, y: f32| Pos2::new(c.x + x * s, c.y + y * s);
            painter.line_segment([p(-0.62, -0.42), p(0.62, -0.42)], st);
            painter.line_segment([p(-0.24, -0.42), p(-0.24, -0.68)], st);
            painter.line_segment([p(-0.24, -0.68), p(0.24, -0.68)], st);
            painter.line_segment([p(0.24, -0.68), p(0.24, -0.42)], st);
            painter.line_segment([p(-0.46, -0.42), p(-0.38, 0.72)], st);
            painter.line_segment([p(-0.38, 0.72), p(0.38, 0.72)], st);
            painter.line_segment([p(0.38, 0.72), p(0.46, -0.42)], st);
            painter.line_segment([p(-0.14, -0.14), p(-0.12, 0.46)], st);
            painter.line_segment([p(0.14, -0.14), p(0.12, 0.46)], st);
        }
        Icon::Copy => {
            let back = Rect::from_min_max(
                Pos2::new(c.x - s * 0.58, c.y - s * 0.64),
                Pos2::new(c.x + s * 0.24, c.y + s * 0.30),
            );
            let front = Rect::from_min_max(
                Pos2::new(c.x - s * 0.22, c.y - s * 0.26),
                Pos2::new(c.x + s * 0.60, c.y + s * 0.68),
            );
            painter.rect_stroke(back, CornerRadius::same(1), st, StrokeKind::Middle);
            painter.rect_stroke(front, CornerRadius::same(1), st, StrokeKind::Middle);
        }
        Icon::ArrowRight => {
            let p = |x: f32, y: f32| Pos2::new(c.x + x * s, c.y + y * s);
            painter.line_segment([p(-0.66, 0.0), p(0.62, 0.0)], st);
            painter.line_segment([p(0.12, -0.50), p(0.66, 0.0)], st);
            painter.line_segment([p(0.12, 0.50), p(0.66, 0.0)], st);
        }
        Icon::ArrowLeft => {
            let p = |x: f32, y: f32| Pos2::new(c.x + x * s, c.y + y * s);
            painter.line_segment([p(0.66, 0.0), p(-0.62, 0.0)], st);
            painter.line_segment([p(-0.12, -0.50), p(-0.66, 0.0)], st);
            painter.line_segment([p(-0.12, 0.50), p(-0.66, 0.0)], st);
        }
        Icon::ArrowUp => {
            let p = |x: f32, y: f32| Pos2::new(c.x + x * s, c.y + y * s);
            painter.line_segment([p(0.0, 0.66), p(0.0, -0.62)], st);
            painter.line_segment([p(-0.50, -0.12), p(0.0, -0.66)], st);
            painter.line_segment([p(0.50, -0.12), p(0.0, -0.66)], st);
        }
        Icon::ArrowDown => {
            let p = |x: f32, y: f32| Pos2::new(c.x + x * s, c.y + y * s);
            painter.line_segment([p(0.0, -0.66), p(0.0, 0.62)], st);
            painter.line_segment([p(-0.50, 0.12), p(0.0, 0.66)], st);
            painter.line_segment([p(0.50, 0.12), p(0.0, 0.66)], st);
        }
        Icon::ChevronDown => {
            let p = |x: f32, y: f32| Pos2::new(c.x + x * s, c.y + y * s);
            painter.line_segment([p(-0.48, -0.22), p(0.0, 0.28)], st);
            painter.line_segment([p(0.0, 0.28), p(0.48, -0.22)], st);
        }
        Icon::ChevronUp => {
            let p = |x: f32, y: f32| Pos2::new(c.x + x * s, c.y + y * s);
            painter.line_segment([p(-0.48, 0.22), p(0.0, -0.28)], st);
            painter.line_segment([p(0.0, -0.28), p(0.48, 0.22)], st);
        }
        Icon::Pause => {
            let w = (s * 0.34).max(2.0);
            let h = s * 1.15;
            painter.rect_filled(
                Rect::from_center_size(Pos2::new(c.x - s * 0.30, c.y), Vec2::new(w, h)),
                1,
                color,
            );
            painter.rect_filled(
                Rect::from_center_size(Pos2::new(c.x + s * 0.30, c.y), Vec2::new(w, h)),
                1,
                color,
            );
        }
        Icon::Play => {
            let p = |x: f32, y: f32| Pos2::new(c.x + x * s, c.y + y * s);
            painter.add(egui::Shape::convex_polygon(
                vec![p(-0.42, -0.58), p(0.60, 0.0), p(-0.42, 0.58)],
                color,
                Stroke::NONE,
            ));
        }
        Icon::Save => {
            let p = |x: f32, y: f32| Pos2::new(c.x + x * s, c.y + y * s);
            let outer = [
                p(-0.62, -0.62),
                p(0.32, -0.62),
                p(0.62, -0.32),
                p(0.62, 0.62),
                p(-0.62, 0.62),
            ];
            painter.add(egui::Shape::closed_line(outer.to_vec(), st));
            painter.rect_stroke(
                Rect::from_min_max(p(-0.34, -0.62), p(0.24, -0.18)),
                0,
                st,
                StrokeKind::Middle,
            );
            painter.rect_stroke(
                Rect::from_min_max(p(-0.36, 0.14), p(0.36, 0.62)),
                0,
                st,
                StrokeKind::Middle,
            );
        }
        Icon::Folder => {
            let p = |x: f32, y: f32| Pos2::new(c.x + x * s, c.y + y * s);
            let pts = [
                p(-0.68, -0.52),
                p(-0.14, -0.52),
                p(0.04, -0.30),
                p(0.68, -0.30),
                p(0.68, 0.56),
                p(-0.68, 0.56),
            ];
            painter.add(egui::Shape::closed_line(pts.to_vec(), st));
        }
        Icon::Export => {
            let p = |x: f32, y: f32| Pos2::new(c.x + x * s, c.y + y * s);
            painter.line_segment([p(0.0, -0.64), p(0.0, 0.28)], st);
            painter.line_segment([p(-0.36, -0.06), p(0.0, 0.30)], st);
            painter.line_segment([p(0.36, -0.06), p(0.0, 0.30)], st);
            painter.line_segment([p(-0.62, 0.24), p(-0.62, 0.62)], st);
            painter.line_segment([p(-0.62, 0.62), p(0.62, 0.62)], st);
            painter.line_segment([p(0.62, 0.62), p(0.62, 0.24)], st);
        }
        Icon::Undo => {
            let p = |x: f32, y: f32| Pos2::new(c.x + x * s, c.y + y * s);
            let arc: Vec<Pos2> = (0..=12)
                .map(|i| {
                    let t = -std::f32::consts::FRAC_PI_2 * 1.1
                        + (i as f32 / 12.0) * std::f32::consts::PI * 1.45;
                    c + Vec2::angled(t) * (s * 0.56)
                })
                .collect();
            for w in arc.windows(2) {
                painter.line_segment([w[0], w[1]], st);
            }
            painter.line_segment([p(-0.56, -0.18), p(-0.56, -0.64)], st);
            painter.line_segment([p(-0.56, -0.18), p(-0.14, -0.18)], st);
        }
        Icon::Plus => {
            let p = |x: f32, y: f32| Pos2::new(c.x + x * s, c.y + y * s);
            painter.line_segment([p(-0.56, 0.0), p(0.56, 0.0)], st);
            painter.line_segment([p(0.0, -0.56), p(0.0, 0.56)], st);
        }
        Icon::SortSwap => {
            let p = |x: f32, y: f32| Pos2::new(c.x + x * s, c.y + y * s);
            painter.line_segment([p(-0.24, -0.56), p(-0.24, 0.56)], st);
            painter.line_segment([p(-0.54, 0.24), p(-0.24, 0.56)], st);
            painter.line_segment([p(0.04, 0.24), p(-0.24, 0.56)], st);
            painter.line_segment([p(0.32, -0.56), p(0.32, 0.56)], st);
            painter.line_segment([p(0.04, -0.24), p(0.32, -0.56)], st);
            painter.line_segment([p(0.60, -0.24), p(0.32, -0.56)], st);
        }
        Icon::ToggleOn | Icon::ToggleOff => {
            let on = matches!(icon, Icon::ToggleOn);
            let pill = Rect::from_center_size(c, Vec2::new(s * 1.65, s * 0.96));
            painter.rect_stroke(pill, CornerRadius::same((s * 0.48) as u8), st, StrokeKind::Middle);
            let knob_x = if on { c.x + s * 0.34 } else { c.x - s * 0.34 };
            painter.circle_filled(Pos2::new(knob_x, c.y), s * 0.28, color);
        }
        Icon::CloseX => {
            let p = |x: f32, y: f32| Pos2::new(c.x + x * s, c.y + y * s);
            painter.line_segment([p(-0.46, -0.46), p(0.46, 0.46)], st);
            painter.line_segment([p(0.46, -0.46), p(-0.46, 0.46)], st);
        }
        Icon::Format => {
            let p = |x: f32, y: f32| Pos2::new(c.x + x * s, c.y + y * s);
            painter.line_segment([p(-0.60, -0.44), p(0.60, -0.44)], st);
            painter.line_segment([p(-0.28, -0.14), p(0.60, -0.14)], st);
            painter.line_segment([p(-0.28, 0.16), p(0.44, 0.16)], st);
            painter.line_segment([p(-0.60, 0.46), p(0.60, 0.46)], st);
        }
    }
}

pub fn icon_button(
    ui: &mut Ui,
    size: Vec2,
    icon: Icon,
    color: Color32,
    hover_bg: Color32,
    fill_bg: Color32,
    tooltip: &str,
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let bg = if resp.hovered() { hover_bg } else { fill_bg };
    if bg != Color32::TRANSPARENT {
        ui.painter().rect_filled(rect, CornerRadius::same(3), bg);
    }
    let icon_rect = rect.shrink((size.x.min(size.y) * 0.24).max(3.0));
    draw_icon(ui.painter(), icon_rect, icon, color, 1.6);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(tooltip)
}

// ---------------------------------------------------------------- shared widgets

pub fn card<R>(ui: &mut Ui, p: &Pal, add: impl FnOnce(&mut Ui) -> R) -> R {
    Frame::new()
        .fill(p.card)
        .stroke(Stroke::new(
            1.0_f32,
            if p.dark {
                Color32::from_rgba_unmultiplied(0, 0, 0, 65)
            } else {
                p.border
            },
        ))
        .shadow(card_shadow(p))
        .corner_radius(4)
        .inner_margin(Margin::same(18))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        })
        .inner
}

pub fn chip(ui: &mut Ui, text: &str, color: Color32) -> egui::Response {
    let font = FontId::proportional(11.5);
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_string(), font, color);
    let size = galley.size() + Vec2::new(12.0, 5.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::hover());
    ui.painter().rect(
        rect,
        CornerRadius::same(3),
        color.gamma_multiply(0.18),
        Stroke::new(1.0_f32, color.gamma_multiply(0.45)),
        StrokeKind::Inside,
    );
    ui.painter()
        .galley(rect.center() - galley.size() / 2.0, galley, color);
    resp
}

pub fn accent_button(ui: &mut Ui, p: &Pal, text: &str) -> egui::Response {
    ui.add(
        egui::Button::new(RichText::new(text).color(Color32::WHITE).strong())
            .fill(p.blue)
            .stroke(Stroke::NONE)
            .corner_radius(3),
    )
    .on_hover_cursor(egui::CursorIcon::PointingHand)
}

pub fn orange_button(ui: &mut Ui, p: &Pal, text: &str) -> egui::Response {
    ui.add(
        egui::Button::new(RichText::new(text).color(Color32::WHITE).strong())
            .fill(p.accent)
            .stroke(Stroke::NONE)
            .corner_radius(3),
    )
    .on_hover_cursor(egui::CursorIcon::PointingHand)
}

pub fn section_title(ui: &mut Ui, p: &Pal, text: &str) {
    ui.label(
        RichText::new(text.to_uppercase())
            .size(11.5)
            .strong()
            .color(p.dim),
    );
}

pub fn headers_grid(ui: &mut Ui, p: &Pal, id: &str, headers: &[(String, String)]) {
    if headers.is_empty() {
        ui.label(RichText::new("No headers").italics().color(p.dim));
        return;
    }
    egui::Grid::new(id)
        .num_columns(2)
        .spacing([14.0, 4.0])
        .striped(false)
        .show(ui, |ui| {
            for (k, v) in headers {
                ui.label(RichText::new(k).monospace().strong().color(p.dim));
                ui.add(
                    egui::Label::new(RichText::new(v).monospace())
                        .wrap()
                        .selectable(true),
                );
                ui.end_row();
            }
        });
}

pub fn body_box(ui: &mut Ui, p: &Pal, id: &str, view: &BodyView) {
    if let Some(n) = &view.note {
        ui.label(RichText::new(n).small().color(p.warn));
    }
    Frame::new()
        .fill(p.code_bg)
        .stroke(Stroke::new(1.0_f32, p.border))
        .corner_radius(3)
        .inner_margin(Margin::same(8))
        .show(ui, |ui| {
            egui::ScrollArea::both()
                .id_salt(id)
                .max_height(420.0)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    let mut t = view.text.as_str();
                    ui.add(
                        egui::TextEdit::multiline(&mut t)
                            .code_editor()
                            .frame(false)
                            .desired_width(f32::INFINITY)
                            .desired_rows(1),
                    );
                });
        });
}

pub fn empty_state_icon(ui: &mut Ui, p: &Pal, icon: Icon, title: &str) {
    let avail = ui.available_size();
    ui.allocate_ui_with_layout(avail, Layout::top_down(Align::Center), |ui| {
        ui.add_space((avail.y * 0.28).max(24.0));
        let (rect, _) = ui.allocate_exact_size(Vec2::splat(92.0), Sense::hover());
        draw_icon(ui.painter(), rect, icon, p.dim.gamma_multiply(0.75), 3.2);
        ui.add_space(18.0);
        let text_w = (avail.x - 64.0).clamp(220.0, 380.0);
        ui.allocate_ui_with_layout(
            Vec2::new(text_w, 120.0),
            Layout::top_down(Align::Center),
            |ui| {
                ui.add(
                    egui::Label::new(
                        RichText::new(title)
                            .size(21.0)
                            .color(p.dim.gamma_multiply(0.95)),
                    )
                    .wrap(),
                );
            },
        );
    });
}

// ---------------------------------------------------------------- desktop menu bar

/// Top File / Edit / View / Help menu bar matching httptoolkit-desktop/src/menu.ts.
pub fn menu_bar(app: &mut App, ctx: &egui::Context, p: &Pal) {
    // Global keyboard shortcuts matching HTTP Toolkit Desktop
    ctx.input(|i| {
        if i.modifiers.command {
            if i.key_pressed(egui::Key::Num1) {
                app.page = Page::Intercept;
            } else if i.key_pressed(egui::Key::Num2) {
                app.page = Page::View;
            } else if i.key_pressed(egui::Key::Num3) {
                app.page = Page::Mock;
            } else if i.key_pressed(egui::Key::Num4) {
                app.page = Page::Send;
            } else if i.key_pressed(egui::Key::Comma) {
                app.page = Page::Settings;
            }
        }
    });

    egui::TopBottomPanel::top("desktop-menubar")
        .exact_height(26.0)
        .show_separator_line(true)
        .frame(
            Frame::new()
                .fill(if p.dark {
                    Color32::from_rgb(0x25, 0x26, 0x2E)
                } else {
                    Color32::from_rgb(0xF2, 0xF2, 0xF2)
                })
                .inner_margin(Margin::symmetric(8, 2)),
        )
        .show(ctx, |ui| {
            egui::MenuBar::new().ui(ui, |ui| {
                ui.spacing_mut().button_padding = Vec2::new(8.0, 2.0);
                ui.menu_button(RichText::new("File").size(12.5).color(p.text), |ui| {
                    if ui.button("Export captured traffic (HAR)…").clicked() {
                        let xs = app.sh.exchanges.lock().unwrap().clone();
                        let har = crate::model::to_har(&xs);
                        let path = crate::model::export_dir()
                            .join(format!("reqscope-{}.har", crate::model::now_unix_ms() / 1000));
                        match std::fs::write(
                            &path,
                            serde_json::to_string_pretty(&har).unwrap_or_default(),
                        ) {
                            Ok(_) => app.toast(format!("Saved {} requests to {}", xs.len(), path.display())),
                            Err(e) => app.toast(format!("Couldn't save HAR: {e}")),
                        }
                        ui.close();
                    }
                    if ui.button("Export rules (.htkrules)…").clicked() {
                        let path = crate::model::export_dir().join(format!(
                            "reqscope-rules-{}.htkrules",
                            crate::model::now_unix_ms() / 1000
                        ));
                        let exported = crate::model::export_htkrules(&app.mock.rules);
                        match serde_json::to_string_pretty(&exported)
                            .ok()
                            .and_then(|s| std::fs::write(&path, s).ok())
                        {
                            Some(_) => app.toast(format!("Exported rules to {}", path.display())),
                            None => app.toast("Couldn't export rules"),
                        }
                        ui.close();
                    }
                    ui.separator();
                    if ui.button("Open data folder").clicked() {
                        crate::launch::open_folder(&app.sh.data_dir);
                        ui.close();
                    }
                    ui.separator();
                    if ui.button("Exit").clicked() {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        ui.close();
                    }
                });

                ui.menu_button(RichText::new("Edit").size(12.5).color(p.text), |ui| {
                    let capturing = app.sh.capturing();
                    if ui
                        .button(if capturing {
                            "Pause capturing"
                        } else {
                            "Resume capturing"
                        })
                        .clicked()
                    {
                        app.sh
                            .capture_paused
                            .store(capturing, std::sync::atomic::Ordering::Relaxed);
                        ui.close();
                    }
                    if ui.button("Clear captured traffic").clicked() {
                        let ids: Vec<u64> = app.sh.breakpoints.lock().unwrap().keys().copied().collect();
                        for id in ids {
                            app.sh.decide(id, crate::model::Decision::Close);
                        }
                        app.sh.exchanges.lock().unwrap().clear();
                        app.view.selected = None;
                        app.toast("Captured traffic cleared");
                        ui.close();
                    }
                    ui.separator();
                    if ui.button("Copy active CA certificate (PEM)").clicked() {
                        let pem = app
                            .sh
                            .ca
                            .read()
                            .unwrap()
                            .as_ref()
                            .ok()
                            .map(|ca| ca.cert_pem.clone());
                        if let Some(pem) = pem {
                            ctx.copy_text(pem);
                            app.toast("CA certificate copied to clipboard");
                        }
                        ui.close();
                    }
                });

                ui.menu_button(RichText::new("View").size(12.5).color(p.text), |ui| {
                    if ui.button("Intercept  (Ctrl+1)").clicked() {
                        app.page = Page::Intercept;
                        ui.close();
                    }
                    if ui.button("View  (Ctrl+2)").clicked() {
                        app.page = Page::View;
                        ui.close();
                    }
                    if ui.button("Modify  (Ctrl+3)").clicked() {
                        app.page = Page::Mock;
                        ui.close();
                    }
                    if ui.button("Send  (Ctrl+4)").clicked() {
                        app.page = Page::Send;
                        ui.close();
                    }
                    if ui.button("Settings  (Ctrl+,)").clicked() {
                        app.page = Page::Settings;
                        ui.close();
                    }
                    ui.separator();
                    if ui
                        .button(if p.dark {
                            "Switch to Light theme"
                        } else {
                            "Switch to Dark theme"
                        })
                        .clicked()
                    {
                        {
                            let mut s = app.sh.settings.write().unwrap();
                            s.dark = !s.dark;
                        }
                        app.sh.save_settings();
                        ui.close();
                    }
                });

                ui.menu_button(RichText::new("Help").size(12.5).color(p.text), |ui| {
                    #[cfg(windows)]
                    if ui.button("Trust CA certificate on this PC").clicked() {
                        if let Some(cert) = app.sh.cert_path() {
                            let sh = app.sh.clone();
                            std::thread::spawn(move || match crate::launch::trust_certificate(&cert) {
                                Ok(m) | Err(m) => sh.notice(m),
                            });
                        }
                        ui.close();
                    }
                    if ui.button("Open exports folder").clicked() {
                        crate::launch::open_folder(&crate::model::export_dir());
                        ui.close();
                    }
                    ui.separator();
                    ui.label(
                        RichText::new(format!("{} v0.1 — Local HTTPS Inspector", crate::model::APP_NAME))
                            .small()
                            .color(p.dim),
                    );
                });

                // Subtle live proxy pill on the far right of the menu bar
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let st = app.sh.status.lock().unwrap().clone();
                    let listen_all = app.sh.settings.read().unwrap().listen_all;
                    if let Some(port) = st.port {
                        let host = if listen_all { "0.0.0.0" } else { "127.0.0.1" };
                        ui.label(
                            RichText::new(format!("{host}:{port}"))
                                .monospace()
                                .size(11.5)
                                .color(p.dim),
                        );
                        let (dot, _) = ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
                        ui.painter().circle_filled(dot.center(), 3.8, p.ok);
                    }
                });
            });
        });
}

// ---------------------------------------------------------------- sidebar

pub fn sidebar(app: &mut App, ctx: &egui::Context, p: &Pal) {
    let paused = app.paused_count;
    let total = app.total_count;
    egui::SidePanel::left("nav")
        .exact_width(SIDEBAR_WIDTH)
        .resizable(false)
        .show_separator_line(false)
        .frame(
            Frame::new()
                .fill(p.sidebar)
                .stroke(Stroke::new(
                    1.0_f32,
                    if p.dark {
                        Color32::from_rgba_unmultiplied(0, 0, 0, 50)
                    } else {
                        p.border
                    },
                ))
                .shadow(egui::Shadow {
                    offset: [3, 0],
                    blur: 18,
                    spread: 0,
                    color: Color32::from_black_alpha(if p.dark { 90 } else { 32 }),
                }),
        )
        .show(ctx, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            ui.add_space(10.0);
            // Signature orange square brand icon matching httptoolkit-ui/src/components/sidebar.tsx
            let (rect, logo_resp) =
                ui.allocate_exact_size(Vec2::new(SIDEBAR_WIDTH, 56.0), Sense::click());
            let box_rect = Rect::from_center_size(rect.center(), Vec2::splat(42.0));
            let st = Stroke::new(3.2_f32, p.accent);
            ui.painter()
                .rect_stroke(box_rect, CornerRadius::same(6), st, StrokeKind::Inside);
            let c = box_rect.center();
            ui.painter().line_segment(
                [c + Vec2::new(-10.0, 9.0), c + Vec2::new(-10.0, -9.0)],
                Stroke::new(2.8_f32, p.accent),
            );
            ui.painter().line_segment(
                [c + Vec2::new(-2.5, 9.0), c + Vec2::new(5.5, -9.0)],
                Stroke::new(2.8_f32, p.accent),
            );
            ui.painter()
                .circle_filled(c + Vec2::new(10.5, 7.0), 2.8, p.accent);
            if logo_resp
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text("ReqScope — Intercept HTTP")
                .clicked()
            {
                app.page = Page::Intercept;
            }

            ui.add_space(6.0);
            let items = [
                (Page::Intercept, Icon::Plug, "Intercept", 0usize),
                (Page::View, Icon::Search, "View", paused),
                (Page::Mock, Icon::Pencil, "Modify", 0),
                (Page::Send, Icon::SendPlane, "Send", 0),
            ];
            for (page, icon, label, badge) in items {
                nav_item(
                    ui,
                    app,
                    p,
                    page,
                    icon,
                    label,
                    badge,
                    page == Page::View && total > 0,
                );
            }
            ui.with_layout(Layout::bottom_up(Align::Center), |ui| {
                ui.add_space(8.0);
                nav_item(ui, app, p, Page::Settings, Icon::Settings, "Settings", 0, false);
            });
        });
}

#[allow(clippy::too_many_arguments)]
fn nav_item(
    ui: &mut Ui,
    app: &mut App,
    p: &Pal,
    page: Page,
    icon: Icon,
    label: &str,
    badge: usize,
    dot: bool,
) {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(SIDEBAR_WIDTH, 72.0), Sense::click());
    let selected = app.page == page;
    let hovered = resp.hovered();
    let painter = ui.painter();
    if selected {
        // Signature 4px solid #e1421f active stripe on the right edge (matches sidebar.tsx:95-104)
        painter.rect_filled(
            Rect::from_min_size(
                Pos2::new(rect.max.x - 4.0, rect.min.y),
                Vec2::new(4.0, rect.height()),
            ),
            0,
            p.accent,
        );
    }
    let col = if hovered {
        p.accent
    } else if selected {
        p.text
    } else {
        p.text.gamma_multiply(0.76)
    };
    let icon_rect = Rect::from_center_size(rect.center() - Vec2::new(0.0, 10.0), Vec2::splat(28.0));
    draw_icon(painter, icon_rect, icon, col, 1.85);
    painter.text(
        rect.center() + Vec2::new(0.0, 20.0),
        Align2::CENTER_CENTER,
        label,
        FontId::proportional(13.0),
        col,
    );
    if badge > 0 {
        let c = rect.center() + Vec2::new(17.0, -20.0);
        painter.circle_filled(c, 8.5, p.accent);
        painter.text(
            c,
            Align2::CENTER_CENTER,
            badge.to_string(),
            bold_font(10.0),
            Color32::WHITE,
        );
    } else if dot && !selected {
        painter.circle_filled(rect.center() + Vec2::new(17.0, -18.0), 3.2, p.ok);
    }
    if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
        app.page = page;
    }
}
