//! The app's look: colours for light and dark, type, spacing, fonts and the
//! few painted pieces (cards, buttons, pills, icons, progress, the segmented
//! control). Everything visual that is not layout lives here, so the window
//! code in `app.rs` only says what goes where.
//!
//! The build stage owns this file: pick the app's own accent (the six
//! `accent*`/`on_accent` values in each palette), add the painted pieces the
//! app needs, and delete the ones it does not use. The contrast test at the
//! bottom must keep passing.

#![allow(dead_code)]

use std::path::PathBuf;
use std::sync::Arc;

use crate::i18n::Lang;

use eframe::egui::{
    self, Color32, CornerRadius, FontFamily, FontId, Pos2, Rect, Sense, Shape, Stroke,
    StrokeKind, TextStyle, Theme, Vec2, pos2, vec2,
};

/// Corner radius of cards.
pub const CARD_RADIUS: u8 = 12;
/// Corner radius of buttons, inputs and the segmented control.
pub const CONTROL_RADIUS: u8 = 8;
/// Height of buttons and single-line controls.
pub const CONTROL_HEIGHT: f32 = 32.0;
/// Height of the main button.
pub const PRIMARY_HEIGHT: f32 = 44.0;
/// Text sizes.
pub const BODY_SIZE: f32 = 14.5;
pub const SMALL_SIZE: f32 = 12.5;
pub const TITLE_SIZE: f32 = 20.0;

/// Font family for headings and the main button. Always defined; it falls
/// back to the regular face when Segoe UI Semibold is missing.
pub fn semibold() -> FontFamily {
    FontFamily::Name("semibold".into())
}

pub fn body() -> FontId {
    FontId::new(BODY_SIZE, FontFamily::Proportional)
}

pub fn small() -> FontId {
    FontId::new(SMALL_SIZE, FontFamily::Proportional)
}

/// A text link in a given font, in the hyperlink colour.
pub fn link(ui: &mut egui::Ui, text: &str, font: FontId) -> egui::Response {
    let text = egui::RichText::new(text).font(font).color(ui.visuals().hyperlink_color);
    ui.add(egui::Label::new(text).sense(egui::Sense::click()))
        .on_hover_cursor(egui::CursorIcon::PointingHand)
}

pub fn title() -> FontId {
    FontId::new(TITLE_SIZE, semibold())
}

#[derive(Clone, Copy, Debug)]
pub struct Palette {
    /// Window background.
    pub bg: Color32,
    /// Cards and inputs.
    pub surface: Color32,
    /// A row under the pointer.
    pub hover: Color32,
    pub border: Color32,
    pub text: Color32,
    pub muted: Color32,
    /// Fills: the main button, the selected segment, progress.
    pub accent: Color32,
    /// Accent-coloured text, dark enough to read on surfaces and on
    /// `accent_soft`.
    pub accent_text: Color32,
    /// Text on an accent fill.
    pub on_accent: Color32,
    /// Accent at low strength, for tiles, pills and highlights.
    pub accent_soft: Color32,
    /// Resting fill of secondary buttons.
    pub control: Color32,
    pub control_hover: Color32,
    /// Unchecked boxes, progress tracks and the segmented control's track.
    pub track: Color32,
    pub success: Color32,
    pub success_soft: Color32,
    pub warn: Color32,
    pub warn_soft: Color32,
    pub error: Color32,
    pub error_soft: Color32,
}

const fn hex(rgb: u32) -> Color32 {
    Color32::from_rgb((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
}

const LIGHT: Palette = Palette {
    bg: hex(0xF5F6F8),
    surface: hex(0xFFFFFF),
    hover: hex(0xF7F3F1),
    border: hex(0xE2E5EB),
    text: hex(0x1A1C22),
    muted: hex(0x5F6471),
    accent: hex(0xC2410C),
    accent_text: hex(0xB13A0A),
    on_accent: hex(0xFFFFFF),
    accent_soft: hex(0xFDEDE4),
    control: hex(0xFFFFFF),
    control_hover: hex(0xEFF1F5),
    track: hex(0xE9EBF0),
    success: hex(0x17794A),
    success_soft: hex(0xE5F4EC),
    warn: hex(0x8F5600),
    warn_soft: hex(0xFBF0DC),
    error: hex(0xC0302E),
    error_soft: hex(0xFCEBEA),
};

const DARK: Palette = Palette {
    bg: hex(0x121318),
    surface: hex(0x1B1D24),
    hover: hex(0x22252E),
    border: hex(0x2C2F3A),
    text: hex(0xEAECF1),
    muted: hex(0x989DAB),
    accent: hex(0xFF8F50),
    accent_text: hex(0xFFAA7A),
    on_accent: hex(0x1A1008),
    accent_soft: hex(0x3B2416),
    control: hex(0x23262F),
    control_hover: hex(0x2C303B),
    track: hex(0x2E313C),
    success: hex(0x5CCB8F),
    success_soft: hex(0x1B3328),
    warn: hex(0xE5AE55),
    warn_soft: hex(0x3A2E19),
    error: hex(0xFF8A85),
    error_soft: hex(0x3E2226),
};

pub fn palette(ctx: &egui::Context) -> Palette {
    match ctx.theme() {
        Theme::Dark => DARK,
        Theme::Light => LIGHT,
    }
}

fn visuals(p: Palette, mut v: egui::Visuals) -> egui::Visuals {
    let radius = CornerRadius::same(CONTROL_RADIUS);
    v.panel_fill = p.bg;
    v.window_fill = p.surface;
    v.window_stroke = Stroke::new(1.0, p.border);
    v.window_corner_radius = CornerRadius::same(CARD_RADIUS);
    v.menu_corner_radius = CornerRadius::same(CONTROL_RADIUS);
    v.extreme_bg_color = p.surface;
    v.faint_bg_color = p.bg;
    v.hyperlink_color = p.accent_text;
    v.warn_fg_color = p.warn;
    v.error_fg_color = p.error;
    v.selection.bg_fill = p.accent;
    v.selection.stroke = Stroke::new(1.0, p.on_accent);
    v.slider_trailing_fill = true;
    v.handle_shape = egui::style::HandleShape::Circle;

    let w = &mut v.widgets;
    w.noninteractive.bg_fill = p.surface;
    w.noninteractive.weak_bg_fill = p.surface;
    w.noninteractive.bg_stroke = Stroke::new(1.0, p.border);
    w.noninteractive.fg_stroke = Stroke::new(1.0, p.text);
    w.noninteractive.corner_radius = radius;

    w.inactive.bg_fill = p.track;
    w.inactive.weak_bg_fill = p.control;
    w.inactive.bg_stroke = Stroke::new(1.0, p.border);
    w.inactive.fg_stroke = Stroke::new(1.0, p.text);
    w.inactive.corner_radius = radius;

    w.hovered.bg_fill = p.control_hover;
    w.hovered.weak_bg_fill = p.control_hover;
    w.hovered.bg_stroke = Stroke::new(1.0, p.accent);
    w.hovered.fg_stroke = Stroke::new(1.5, p.text);
    w.hovered.corner_radius = radius;
    w.hovered.expansion = 0.0;

    w.active.bg_fill = p.accent_soft;
    w.active.weak_bg_fill = p.accent_soft;
    w.active.bg_stroke = Stroke::new(1.0, p.accent);
    w.active.fg_stroke = Stroke::new(1.5, p.text);
    w.active.corner_radius = radius;
    w.active.expansion = 0.0;

    w.open.bg_fill = p.control_hover;
    w.open.weak_bg_fill = p.control_hover;
    w.open.bg_stroke = Stroke::new(1.0, p.accent);
    w.open.fg_stroke = Stroke::new(1.0, p.text);
    w.open.corner_radius = radius;
    v
}

/// Colours, type sizes and spacing. Call once at start.
pub fn apply(ctx: &egui::Context) {
    ctx.set_visuals_of(Theme::Light, visuals(LIGHT, egui::Visuals::light()));
    ctx.set_visuals_of(Theme::Dark, visuals(DARK, egui::Visuals::dark()));
    ctx.all_styles_mut(|style| {
        style.spacing.item_spacing = Vec2::new(8.0, 8.0);
        style.spacing.button_padding = Vec2::new(12.0, 6.0);
        style.spacing.interact_size.y = CONTROL_HEIGHT;
        style.spacing.slider_width = 150.0;
        style.spacing.icon_width = 18.0;
        style.spacing.combo_width = 110.0;
        for (text_style, size) in [
            (TextStyle::Body, BODY_SIZE),
            (TextStyle::Button, BODY_SIZE),
            (TextStyle::Small, 12.0),
            (TextStyle::Heading, TITLE_SIZE),
        ] {
            style
                .text_styles
                .insert(text_style, FontId::new(size, FontFamily::Proportional));
        }
    });
}

/// Uses Windows' Segoe UI for the interface, so the app looks at home, and
/// adds Windows' East Asian fonts for the display language and Windows'
/// language (so file names in the user's script show too). egui's built-in
/// fonts stay as the fallback and supply the symbols.
pub fn install_fonts(ctx: &egui::Context, languages: &[Lang]) {
    let fonts_dir = PathBuf::from(std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into()))
        .join("Fonts");
    let mut fonts = egui::FontDefinitions::default();
    let add = |fonts: &mut egui::FontDefinitions, file: &str, shift: f32| -> bool {
        if fonts.font_data.contains_key(file) {
            return true;
        }
        let Ok(bytes) = std::fs::read(fonts_dir.join(file)) else {
            return false;
        };
        let data = egui::FontData::from_owned(bytes).tweak(egui::FontTweak {
            y_offset_factor: shift,
            ..Default::default()
        });
        fonts.font_data.insert(file.to_owned(), Arc::new(data));
        true
    };

    let proportional = fonts
        .families
        .get(&FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();
    let mut regular = proportional.clone();
    if add(&mut fonts, "segoeui.ttf", 0.0) {
        regular.insert(0, "segoeui.ttf".to_owned());
    }
    let mut strong = regular.clone();
    if add(&mut fonts, "seguisb.ttf", 0.0) {
        strong.insert(0, "seguisb.ttf".to_owned());
    }
    for lang in languages {
        // The shift puts mixed text ("3枚", "IMG_1.jpg") on one baseline:
        // some of these fonts sit higher on the line than the Latin font.
        let found = lang
            .system_fonts()
            .iter()
            .find(|(file, shift)| add(&mut fonts, file, *shift));
        if let Some((file, _)) = found {
            for list in [&mut regular, &mut strong] {
                if !list.iter().any(|name| name == file) {
                    list.push((*file).to_owned());
                }
            }
            fonts
                .families
                .entry(FontFamily::Monospace)
                .or_default()
                .push((*file).to_owned());
        }
    }
    fonts.families.insert(FontFamily::Proportional, regular);
    fonts.families.insert(semibold(), strong);
    ctx.set_fonts(fonts);
}

/// A rounded panel that groups related things.
pub fn card(p: Palette) -> egui::Frame {
    egui::Frame::new()
        .fill(p.surface)
        .stroke(Stroke::new(1.0, p.border))
        .corner_radius(CARD_RADIUS)
        .inner_margin(egui::Margin::symmetric(16, 12))
}

/// A small heading above a group of controls.
pub fn section_label(ui: &mut egui::Ui, text: &str, p: Palette) {
    ui.label(
        egui::RichText::new(text)
            .family(semibold())
            .size(SMALL_SIZE)
            .color(p.muted),
    );
}

/// The one filled button on the screen: the thing to press next.
pub fn primary_button<'a>(p: Palette, text: impl Into<String>, enabled: bool, width: f32) -> egui::Button<'a> {
    let label = egui::RichText::new(text)
        .family(semibold())
        .size(15.5)
        .color(if enabled { p.on_accent } else { p.muted });
    egui::Button::new(label)
        .fill(if enabled { p.accent } else { p.track })
        .stroke(Stroke::NONE)
        .corner_radius(10)
        .min_size(Vec2::new(width, PRIMARY_HEIGHT))
}

/// A quiet bordered button for everything that is not the next step.
pub fn secondary_button<'a>(p: Palette, text: impl Into<String>) -> egui::Button<'a> {
    egui::Button::new(egui::RichText::new(text).color(p.text))
        .fill(p.control)
        .stroke(Stroke::new(1.0, p.border))
        .corner_radius(CONTROL_RADIUS)
        .min_size(Vec2::new(0.0, CONTROL_HEIGHT))
}

/// A one-line text cut to `width` with an ellipsis.
pub fn truncated(
    painter: &egui::Painter,
    text: &str,
    font: FontId,
    color: Color32,
    width: f32,
) -> Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), font, color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(width.max(1.0));
    painter.layout_job(job)
}

/// A small rounded label such as a status, laid out like a widget.
pub fn pill(ui: &mut egui::Ui, text: &str, fg: Color32, bg: Color32) -> egui::Response {
    let max = ui.available_width().max(40.0);
    let galley = truncated(ui.painter(), text, FontId::new(12.0, semibold()), fg, max - 20.0);
    let (rect, response) = ui.allocate_exact_size(vec2(galley.size().x + 20.0, 24.0), Sense::hover());
    ui.painter().rect_filled(rect, 12, bg);
    ui.painter().galley(rect.center() - galley.size() / 2.0, galley, fg);
    response
}

/// Icons drawn with lines, so they never depend on a font having a glyph.
/// Never put emoji or symbol characters in labels: draw the icon here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    Close,
    Play,
    Stop,
    Plus,
    Folder,
    Retry,
    ChevronLeft,
    ChevronRight,
    ChevronDown,
    /// Corners of a frame: fit to view.
    Fit,
    /// A quarter-turn arrow: rotate the model.
    Rotate,
    Ruler,
    /// A plane through a box: cross-section.
    Section,
    Camera,
    /// An arrow out of a tray: save as another format.
    Export,
    Clock,
    Check,
    Warning,
}

pub fn paint_icon(painter: &egui::Painter, centre: Pos2, icon: Icon, color: Color32) {
    let stroke = Stroke::new(1.6, color);
    let c = centre;
    match icon {
        Icon::ChevronLeft | Icon::ChevronRight | Icon::ChevronDown => {
            let pts = match icon {
                Icon::ChevronLeft => [c + vec2(2.5, -5.0), c + vec2(-2.5, 0.0), c + vec2(2.5, 5.0)],
                Icon::ChevronRight => [c + vec2(-2.5, -5.0), c + vec2(2.5, 0.0), c + vec2(-2.5, 5.0)],
                _ => [c + vec2(-4.0, -2.0), c + vec2(0.0, 2.0), c + vec2(4.0, -2.0)],
            };
            painter.add(Shape::line(pts.to_vec(), stroke));
        }
        Icon::Fit => {
            let (d, l) = (6.5, 3.5);
            for (sx, sy) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
                let corner = c + vec2(sx * d, sy * d);
                painter.add(Shape::line(
                    vec![corner - vec2(0.0, sy * l), corner, corner - vec2(sx * l, 0.0)],
                    stroke,
                ));
            }
            painter.circle_filled(c, 1.8, color);
        }
        Icon::Rotate => {
            let r = 5.5;
            let points: Vec<Pos2> = (0..=16)
                .map(|i| {
                    let a = std::f32::consts::PI * (0.15 + 1.35 * i as f32 / 16.0);
                    c + vec2(a.cos() * r, -a.sin() * r)
                })
                .collect();
            let end = *points.last().unwrap_or(&c);
            painter.add(Shape::line(points, stroke));
            painter.add(Shape::convex_polygon(
                vec![end + vec2(-3.2, -2.2), end + vec2(3.2, -1.2), end + vec2(0.2, 3.2)],
                color,
                Stroke::NONE,
            ));
        }
        Icon::Ruler => {
            let body = [c + vec2(-7.0, 2.0), c + vec2(2.0, -7.0), c + vec2(7.0, -2.0), c + vec2(-2.0, 7.0)];
            painter.add(Shape::closed_line(body.to_vec(), stroke));
            for k in 0..3 {
                let t = -3.5 + k as f32 * 3.0;
                let a = c + vec2(t - 1.5, -t - 1.5) * 0.9;
                painter.line_segment([a, a + vec2(1.8, 1.8)], stroke);
            }
        }
        Icon::Section => {
            let box_rect = Rect::from_center_size(c, vec2(12.0, 12.0));
            painter.rect_stroke(box_rect, 2, Stroke::new(1.2, color.gamma_multiply(0.6)), StrokeKind::Middle);
            painter.line_segment([c + vec2(-8.0, 3.0), c + vec2(8.0, -3.0)], Stroke::new(2.0, color));
        }
        Icon::Camera => {
            let body = Rect::from_center_size(c + vec2(0.0, 1.0), vec2(15.0, 10.0));
            painter.rect_stroke(body, 2, stroke, StrokeKind::Middle);
            let lt = body.left_top();
            painter.add(Shape::line(
                vec![lt + vec2(4.0, 0.0), lt + vec2(5.5, -2.5), lt + vec2(9.5, -2.5), lt + vec2(11.0, 0.0)],
                stroke,
            ));
            painter.circle_stroke(c + vec2(0.0, 1.0), 2.8, stroke);
        }
        Icon::Export => {
            painter.add(Shape::line(
                vec![c + vec2(-6.0, 1.0), c + vec2(-6.0, 6.0), c + vec2(6.0, 6.0), c + vec2(6.0, 1.0)],
                stroke,
            ));
            painter.line_segment([c + vec2(0.0, 2.5), c + vec2(0.0, -6.5)], stroke);
            painter.add(Shape::line(vec![c + vec2(-3.5, -3.0), c + vec2(0.0, -6.5), c + vec2(3.5, -3.0)], stroke));
        }
        Icon::Clock => {
            painter.circle_stroke(c, 6.5, stroke);
            painter.add(Shape::line(vec![c + vec2(0.0, -3.8), c, c + vec2(2.8, 1.6)], stroke));
        }
        Icon::Check => {
            painter.add(Shape::line(
                vec![c + vec2(-4.5, 0.0), c + vec2(-1.5, 3.2), c + vec2(4.5, -3.5)],
                Stroke::new(2.0, color),
            ));
        }
        Icon::Warning => {
            let tri = vec![c + vec2(0.0, -6.0), c + vec2(6.5, 5.0), c + vec2(-6.5, 5.0)];
            painter.add(Shape::closed_line(tri, stroke));
            painter.line_segment([c + vec2(0.0, -2.0), c + vec2(0.0, 1.5)], stroke);
            painter.circle_filled(c + vec2(0.0, 3.4), 0.9, color);
        }
        Icon::Close => {
            let d = 4.5;
            painter.line_segment([c + vec2(-d, -d), c + vec2(d, d)], stroke);
            painter.line_segment([c + vec2(d, -d), c + vec2(-d, d)], stroke);
        }
        Icon::Play => {
            let points = vec![c + vec2(-3.5, -5.5), c + vec2(5.5, 0.0), c + vec2(-3.5, 5.5)];
            painter.add(Shape::convex_polygon(points, color, Stroke::NONE));
        }
        Icon::Stop => {
            painter.rect_filled(Rect::from_center_size(c, vec2(10.0, 10.0)), 2, color);
        }
        Icon::Plus => {
            let d = 5.0;
            painter.line_segment([c + vec2(-d, 0.0), c + vec2(d, 0.0)], stroke);
            painter.line_segment([c + vec2(0.0, -d), c + vec2(0.0, d)], stroke);
        }
        Icon::Folder => {
            let body = Rect::from_center_size(c + vec2(0.0, 1.0), vec2(14.0, 10.0));
            painter.rect_stroke(body, 2, stroke, StrokeKind::Middle);
            let tab = [
                body.left_top(),
                body.left_top() + vec2(0.0, -2.5),
                body.left_top() + vec2(5.0, -2.5),
                body.left_top() + vec2(6.5, 0.0),
            ];
            painter.add(Shape::line(tab.to_vec(), stroke));
        }
        Icon::Retry => {
            // Three quarters of a circle with an arrow head at its end.
            let r = 5.5;
            let points: Vec<Pos2> = (0..=18)
                .map(|i| {
                    let a = -0.4 + i as f32 / 18.0 * std::f32::consts::PI * 1.6;
                    c + vec2(a.cos() * r, a.sin() * r)
                })
                .collect();
            let end = c + vec2((-0.4f32).cos() * r, (-0.4f32).sin() * r);
            painter.add(Shape::line(points, stroke));
            painter.line_segment([end, end + vec2(-0.5, -4.0)], stroke);
            painter.line_segment([end, end + vec2(-4.0, 0.5)], stroke);
        }
    }
}

/// A round, borderless icon button with a soft hover disc.
pub fn icon_button(ui: &mut egui::Ui, icon: Icon, p: Palette) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(28.0, 28.0), Sense::click());
    let hot = ui
        .ctx()
        .animate_bool_with_time(response.id, response.hovered(), 0.12);
    if hot > 0.0 {
        ui.painter()
            .circle_filled(rect.center(), rect.width() / 2.0, p.track.gamma_multiply(hot));
    }
    let color = if response.hovered() { p.text } else { p.muted };
    paint_icon(ui.painter(), rect.center(), icon, color);
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A rounded progress track. `None` is an unknown amount: a short segment
/// sweeps along the track instead.
pub fn progress_track(painter: &egui::Painter, rect: Rect, fraction: Option<f32>, time: f64, p: Palette) {
    let radius = rect.height() / 2.0;
    painter.rect_filled(rect, radius, p.track);
    let fill = match fraction {
        Some(f) => Rect::from_min_size(rect.min, vec2(rect.width() * f.clamp(0.0, 1.0), rect.height())),
        None => {
            let span = rect.width() * 0.3;
            let t = (time * 0.8).fract() as f32;
            let left = rect.left() - span + (rect.width() + span) * t;
            Rect::from_x_y_ranges(left.max(rect.left())..=(left + span).min(rect.right()), rect.y_range())
        }
    };
    if fill.width() > 0.5 {
        painter.rect_filled(fill, radius, p.accent);
    }
}

/// Where each choice sits on a track: (offset, width). Equal cells, unless a
/// long translation would be cut off in one, then cells follow their text.
fn cell_spans(ui: &egui::Ui, labels: &[&str], total: f32) -> Vec<(f32, f32)> {
    let n = labels.len().max(1);
    let equal = total / n as f32;
    let wanted: Vec<f32> = labels
        .iter()
        .map(|l| ui.painter().layout_no_wrap((*l).to_owned(), FontId::new(13.5, semibold()), Color32::WHITE).size().x + 16.0)
        .collect();
    let sum: f32 = wanted.iter().sum();
    let widths: Vec<f32> = if wanted.iter().any(|w| *w > equal) && sum <= total {
        let extra = (total - sum) / n as f32;
        wanted.iter().map(|w| w + extra).collect()
    } else {
        vec![equal; n]
    };
    let mut left = 0.0;
    widths
        .into_iter()
        .map(|w| {
            let span = (left, w);
            left += w;
            span
        })
        .collect()
}

/// Choices side by side on one track; the chosen one is filled with the
/// accent, which slides when the choice changes. Returns the newly chosen
/// index, if any.
pub fn segmented(ui: &mut egui::Ui, id: egui::Id, labels: &[&str], selected: usize, p: Palette) -> Option<usize> {
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(width, CONTROL_HEIGHT), Sense::hover());
    let enabled = ui.is_enabled();
    ui.painter().rect_filled(rect, CONTROL_RADIUS, p.track);
    let inner = rect.shrink(3.0);
    let cells = cell_spans(ui, labels, inner.width());
    let slide = ui.ctx().animate_value_with_time(id, selected as f32, 0.15);
    let (from, to) = (slide.floor().max(0.0) as usize, slide.ceil().max(0.0) as usize);
    let (from, to) = (from.min(cells.len() - 1), to.min(cells.len() - 1));
    let frac = slide - slide.floor();
    let knob_left = cells[from].0 + (cells[to].0 - cells[from].0) * frac;
    let knob_w = cells[from].1 + (cells[to].1 - cells[from].1) * frac;
    let knob = Rect::from_min_size(pos2(inner.left() + knob_left, inner.top()), vec2(knob_w, inner.height()));
    let knob_fill = if enabled { p.accent } else { p.muted };
    ui.painter().rect_filled(knob, CONTROL_RADIUS - 2, knob_fill);
    let mut chosen = None;
    for (i, label) in labels.iter().enumerate() {
        let (left, width) = cells[i];
        let cell = Rect::from_min_size(pos2(inner.left() + left, inner.top()), vec2(width, inner.height()));
        let response = ui.interact(cell, id.with(i), Sense::click());
        if response.clicked() && i != selected {
            chosen = Some(i);
        }
        let on = i == selected;
        if response.hovered() && !on {
            ui.painter().rect_filled(cell, CONTROL_RADIUS - 2, p.surface.gamma_multiply(0.7));
        }
        let fg = if on { p.on_accent } else { p.text };
        let galley = truncated(ui.painter(), label, FontId::new(13.5, semibold()), fg, cell.width() - 8.0);
        ui.painter().galley(cell.center() - galley.size() / 2.0, galley, fg);
        let _ = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    }
    chosen
}

/// A checkbox with squarer corners than the buttons: at this size the
/// button radius would make it look like a radio button.
pub fn checkbox(ui: &mut egui::Ui, checked: &mut bool, text: impl Into<egui::WidgetText>) -> egui::Response {
    ui.scope(|ui| {
        let widgets = &mut ui.visuals_mut().widgets;
        for state in [&mut widgets.inactive, &mut widgets.hovered, &mut widgets.active] {
            state.corner_radius = CornerRadius::same(5);
        }
        ui.checkbox(checked, text)
    })
    .inner
}

// ------------------------------------------------------------ viewer pieces

/// Width of the info column.
pub const SIDE_WIDTH: f32 = 292.0;
/// Space between cards.
pub const CARD_GAP: f32 = 12.0;
/// Height of the view-preset chips.
pub const CHIP_HEIGHT: f32 = 28.0;
/// Diameter of a colour swatch.
pub const SWATCH: f32 = 24.0;
/// Radius of the measuring points.
pub const MEASURE_DOT: f32 = 5.0;
/// Length of the axis gizmo's arms.
pub const AXIS_LENGTH: f32 = 30.0;
/// Height of one label-and-value row in the info column.
pub const STAT_ROW_HEIGHT: f32 = 22.0;

/// Model colours offered as swatches, sRGB. The first is the default.
pub const MODEL_COLORS: [(&str, [u8; 3]); 6] = [
    ("Orange", [0xE2, 0x7A, 0x3F]),
    ("Grey", [0x9A, 0xA1, 0xAB]),
    ("Blue", [0x3E, 0x7C, 0xC4]),
    ("Green", [0x4E, 0xA3, 0x6E]),
    ("Ivory", [0xE6, 0xE0, 0xD2]),
    ("Charcoal", [0x4A, 0x4D, 0x55]),
];

/// The 3D view's background, chosen apart from the window theme.
pub fn backdrop(dark: bool) -> Color32 {
    if dark { hex(0x25272D) } else { hex(0xE9EBEF) }
}

/// Text drawn straight on the backdrop.
pub fn backdrop_text(dark: bool) -> Color32 {
    if dark { hex(0xC9CCD4) } else { hex(0x4A4E58) }
}

/// X, Y and Z, as CAD tools colour them.
pub const AXIS_COLORS: [Color32; 3] = [hex(0xD8493F), hex(0x3D9C4A), hex(0x3B78D8)];

/// A floating bar of controls over the 3D view.
pub fn overlay(p: Palette) -> egui::Frame {
    egui::Frame::new()
        .fill(p.surface)
        .stroke(Stroke::new(1.0, p.border))
        .corner_radius(CONTROL_RADIUS + 2)
        .inner_margin(egui::Margin::same(4))
}

/// A bordered button with a drawn icon before its text.
pub fn icon_text_button(ui: &mut egui::Ui, icon: Icon, text: &str, p: Palette) -> egui::Response {
    let enabled = ui.is_enabled();
    let fg = if enabled { p.text } else { p.muted };
    let galley = ui.painter().layout_no_wrap(text.to_owned(), body(), fg);
    let width = 12.0 + 18.0 + 6.0 + galley.size().x + 14.0;
    let (rect, response) = ui.allocate_exact_size(vec2(width, CONTROL_HEIGHT), Sense::click());
    let fill = if response.hovered() && enabled { p.control_hover } else { p.control };
    ui.painter().rect(rect, CONTROL_RADIUS, fill, Stroke::new(1.0, p.border), StrokeKind::Inside);
    paint_icon(ui.painter(), pos2(rect.left() + 21.0, rect.center().y), icon, fg);
    ui.painter().galley(pos2(rect.left() + 36.0, rect.center().y - galley.size().y / 2.0), galley, fg);
    if enabled { response.on_hover_cursor(egui::CursorIcon::PointingHand) } else { response }
}

/// A small bordered square button holding one icon.
pub fn square_icon_button(ui: &mut egui::Ui, icon: Icon, on: bool, p: Palette) -> egui::Response {
    let enabled = ui.is_enabled();
    let (rect, response) = ui.allocate_exact_size(vec2(CONTROL_HEIGHT, CONTROL_HEIGHT), Sense::click());
    let (fill, fg) = if on {
        (p.accent_soft, p.accent_text)
    } else if response.hovered() && enabled {
        (p.control_hover, p.text)
    } else {
        (p.control, if enabled { p.text } else { p.muted })
    };
    ui.painter().rect(rect, CONTROL_RADIUS, fill, Stroke::new(1.0, if on { p.accent } else { p.border }), StrokeKind::Inside);
    paint_icon(ui.painter(), rect.center(), icon, fg);
    if enabled { response.on_hover_cursor(egui::CursorIcon::PointingHand) } else { response }
}

/// A small selectable label, as used for the view presets.
pub fn chip(ui: &mut egui::Ui, text: &str, selected: bool, p: Palette) -> egui::Response {
    let fg = if selected { p.accent_text } else { p.text };
    let galley = ui.painter().layout_no_wrap(text.to_owned(), FontId::new(13.0, semibold()), fg);
    let (rect, response) = ui.allocate_exact_size(vec2(galley.size().x + 20.0, CHIP_HEIGHT), Sense::click());
    let fill = if selected {
        p.accent_soft
    } else if response.hovered() {
        p.track
    } else {
        Color32::TRANSPARENT
    };
    ui.painter().rect_filled(rect, CONTROL_RADIUS - 2, fill);
    ui.painter().galley(rect.center() - galley.size() / 2.0, galley, fg);
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A round colour swatch, ringed when chosen.
pub fn swatch(ui: &mut egui::Ui, color: Color32, selected: bool, p: Palette) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(SWATCH + 4.0, SWATCH + 4.0), Sense::click());
    let c = rect.center();
    if selected {
        ui.painter().circle_stroke(c, SWATCH / 2.0 + 1.5, Stroke::new(2.0, p.accent));
    }
    ui.painter().circle(c, SWATCH / 2.0 - 2.0, color, Stroke::new(1.0, p.border));
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A swatch in three colours: "use the file's own colours".
pub fn file_colors_swatch(ui: &mut egui::Ui, selected: bool, p: Palette) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(SWATCH + 4.0, SWATCH + 4.0), Sense::click());
    let c = rect.center();
    if selected {
        ui.painter().circle_stroke(c, SWATCH / 2.0 + 1.5, Stroke::new(2.0, p.accent));
    }
    let r = SWATCH / 2.0 - 2.0;
    for (k, idx) in [2usize, 3, 0].iter().enumerate() {
        let [cr, cg, cb] = MODEL_COLORS[*idx].1;
        let a0 = k as f32 / 3.0 * std::f32::consts::TAU - std::f32::consts::FRAC_PI_2;
        let mut pts = vec![c];
        for s in 0..=12 {
            let a = a0 + s as f32 / 12.0 * std::f32::consts::TAU / 3.0;
            pts.push(c + vec2(a.cos() * r, a.sin() * r));
        }
        ui.painter().add(Shape::convex_polygon(pts, Color32::from_rgb(cr, cg, cb), Stroke::NONE));
    }
    ui.painter().circle_stroke(c, r, Stroke::new(1.0, p.border));
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A label on the left and its value on the right, on one row.
pub fn stat_row(ui: &mut egui::Ui, label: &str, value: &str, p: Palette) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), STAT_ROW_HEIGHT), Sense::hover());
    let painter = ui.painter();
    painter.text(rect.left_center(), egui::Align2::LEFT_CENTER, label, body(), p.muted);
    painter.text(rect.right_center(), egui::Align2::RIGHT_CENTER, value, body(), p.text);
}

/// The empty state's picture: a wireframe cube standing on a grid, drawn
/// in the accent colour.
pub fn paint_cube_motif(painter: &egui::Painter, centre: Pos2, size: f32, p: Palette) {
    let s = size / 2.0;
    let iso = |x: f32, y: f32, z: f32| centre + vec2((x - y) * 0.866 * s, ((x + y) * 0.5 - z * 1.1) * s);
    // Grid under the cube.
    let grid = Stroke::new(1.0, p.muted.gamma_multiply(0.35));
    for i in -3..=3 {
        let t = i as f32 * 0.4;
        painter.line_segment([iso(t, -1.2, -0.6), iso(t, 1.2, -0.6)], grid);
        painter.line_segment([iso(-1.2, t, -0.6), iso(1.2, t, -0.6)], grid);
    }
    let v = |x: f32, y: f32, z: f32| iso(x * 0.75, y * 0.75, z * 0.75 - 0.15);
    let corners = [
        v(-1.0, -1.0, -0.6),
        v(1.0, -1.0, -0.6),
        v(1.0, 1.0, -0.6),
        v(-1.0, 1.0, -0.6),
        v(-1.0, -1.0, 1.4),
        v(1.0, -1.0, 1.4),
        v(1.0, 1.0, 1.4),
        v(-1.0, 1.0, 1.4),
    ];
    // Faces seen from the front, filled softly, then the edges.
    for face in [[4usize, 5, 6, 7], [1, 2, 6, 5], [2, 3, 7, 6]] {
        let pts: Vec<Pos2> = face.iter().map(|&i| corners[i]).collect();
        painter.add(Shape::convex_polygon(pts, p.accent_soft, Stroke::NONE));
    }
    let hidden = Stroke::new(1.2, p.accent.gamma_multiply(0.35));
    let edge = Stroke::new(2.0, p.accent);
    for (a, b) in [(0, 1), (0, 3), (0, 4)] {
        painter.line_segment([corners[a], corners[b]], hidden);
    }
    for (a, b) in [(1, 2), (2, 3), (4, 5), (5, 6), (6, 7), (7, 4), (1, 5), (2, 6), (3, 7)] {
        painter.line_segment([corners[a], corners[b]], edge);
    }
}

/// The X, Y and Z axes as seen by the camera; `dirs` are their screen
/// directions (y down) with length up to 1.
pub fn paint_axes(painter: &egui::Painter, centre: Pos2, dirs: [Vec2; 3]) {
    let mut order = [0usize, 1, 2];
    // Draw the axis pointing away first so the nearer ones sit on top.
    order.sort_by(|a, b| dirs[*a].length().total_cmp(&dirs[*b].length()));
    for &i in &order {
        let end = centre + dirs[i] * AXIS_LENGTH;
        painter.line_segment([centre, end], Stroke::new(2.0, AXIS_COLORS[i]));
        painter.circle_filled(end, 8.5, AXIS_COLORS[i]);
        let label = ["X", "Y", "Z"][i];
        painter.text(end, egui::Align2::CENTER_CENTER, label, FontId::new(11.5, semibold()), Color32::WHITE);
    }
}

/// WCAG 2 contrast ratio between two colours (1 to 21).
#[cfg(test)]
fn contrast(a: Color32, b: Color32) -> f32 {
    fn channel(c: u8) -> f32 {
        let c = c as f32 / 255.0;
        if c <= 0.03928 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    }
    fn luminance(c: Color32) -> f32 {
        0.2126 * channel(c.r()) + 0.7152 * channel(c.g()) + 0.0722 * channel(c.b())
    }
    let (la, lb) = (luminance(a), luminance(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contrast_of_known_pairs() {
        assert!((contrast(Color32::BLACK, Color32::WHITE) - 21.0).abs() < 0.01);
        assert!((contrast(Color32::WHITE, Color32::WHITE) - 1.0).abs() < 0.01);
    }

    /// Every text colour reaches WCAG AA (4.5:1) on what it is drawn on.
    #[test]
    fn text_is_readable_in_both_palettes() {
        for (name, p) in [("light", LIGHT), ("dark", DARK)] {
            let pairs = [
                ("text/bg", p.text, p.bg),
                ("text/surface", p.text, p.surface),
                ("text/hover", p.text, p.hover),
                ("text/track", p.text, p.track),
                ("muted/bg", p.muted, p.bg),
                ("muted/surface", p.muted, p.surface),
                ("muted/hover", p.muted, p.hover),
                ("muted/track", p.muted, p.track),
                ("on_accent/accent", p.on_accent, p.accent),
                ("accent_text/surface", p.accent_text, p.surface),
                ("accent_text/accent_soft", p.accent_text, p.accent_soft),
                ("success/surface", p.success, p.surface),
                ("warn/surface", p.warn, p.surface),
                ("error/surface", p.error, p.surface),
                ("success/success_soft", p.success, p.success_soft),
                ("warn/warn_soft", p.warn, p.warn_soft),
                ("error/error_soft", p.error, p.error_soft),
                ("text/control", p.text, p.control),
            ];
            for (pair, fg, bg) in pairs {
                let ratio = contrast(fg, bg);
                assert!(ratio >= 4.5, "{name} {pair}: {ratio:.2}");
            }
        }
    }
}
