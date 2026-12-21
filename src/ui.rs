//! Flat custom widgets, vector icons and overlays in the look of the family's desktop apps.

use egui::{
    Align, Align2, Color32, FontId, Frame, Layout, Margin, Painter, Pos2, Rect, Response, RichText,
    Sense, Shape, Stroke, StrokeKind, Ui, UiBuilder, pos2, vec2,
};

use crate::theme;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    BrandMark,
    Plus,
    Pencil,
    Trash,
    Monitor,
    FolderOpen,
    Maximize,
    Restore,
    Keyboard,
    WindowsKey,
    Power,
    Agent,
    Pause,
    Play,
    Shield,
    Copy,
    Check,
    AlertCircle,
    WarningTriangle,
    Close,
}

/// Paints a crisp vector icon inside `rect`.
pub fn paint_icon(painter: &Painter, rect: Rect, icon: Icon, color: Color32) {
    let s = rect.width().min(rect.height());
    let o = rect.center() - vec2(s * 0.5, s * 0.5);
    let p = |x: f32, y: f32| pos2(o.x + x * s, o.y + y * s);
    let stroke = Stroke::new((s * 0.095).clamp(1.25, 2.0), color);

    match icon {
        Icon::BrandMark => paint_brand_mark(painter, rect),
        Icon::Plus => {
            painter.line_segment([p(0.50, 0.18), p(0.50, 0.82)], stroke);
            painter.line_segment([p(0.18, 0.50), p(0.82, 0.50)], stroke);
        }
        Icon::Pencil => {
            painter.add(Shape::closed_line(
                vec![
                    p(0.64, 0.16),
                    p(0.84, 0.36),
                    p(0.36, 0.84),
                    p(0.16, 0.84),
                    p(0.16, 0.64),
                ],
                stroke,
            ));
            painter.line_segment([p(0.54, 0.26), p(0.74, 0.46)], Stroke::new(1.1, color));
        }
        Icon::Trash => {
            painter.line_segment([p(0.16, 0.28), p(0.84, 0.28)], stroke);
            painter.add(Shape::line(
                vec![p(0.40, 0.28), p(0.40, 0.16), p(0.60, 0.16), p(0.60, 0.28)],
                stroke,
            ));
            painter.add(Shape::line(
                vec![p(0.26, 0.28), p(0.30, 0.86), p(0.70, 0.86), p(0.74, 0.28)],
                stroke,
            ));
            let detail = Stroke::new((s * 0.07).clamp(1.0, 1.5), color);
            painter.line_segment([p(0.44, 0.42), p(0.44, 0.72)], detail);
            painter.line_segment([p(0.56, 0.42), p(0.56, 0.72)], detail);
        }
        Icon::Monitor => {
            painter.rect_stroke(
                Rect::from_min_max(p(0.10, 0.16), p(0.90, 0.68)),
                2.0,
                stroke,
                StrokeKind::Inside,
            );
            painter.line_segment([p(0.50, 0.68), p(0.50, 0.82)], stroke);
            painter.line_segment([p(0.30, 0.84), p(0.70, 0.84)], stroke);
        }
        Icon::FolderOpen => {
            let pts = vec![
                p(0.12, 0.24),
                p(0.40, 0.24),
                p(0.50, 0.34),
                p(0.88, 0.34),
                p(0.88, 0.80),
                p(0.12, 0.80),
            ];
            painter.add(Shape::closed_line(pts, stroke));
        }
        Icon::Maximize => {
            painter.line_segment([p(0.56, 0.18), p(0.82, 0.18)], stroke);
            painter.line_segment([p(0.82, 0.18), p(0.82, 0.44)], stroke);
            painter.line_segment([p(0.56, 0.44), p(0.82, 0.18)], stroke);
            painter.line_segment([p(0.44, 0.82), p(0.18, 0.82)], stroke);
            painter.line_segment([p(0.18, 0.82), p(0.18, 0.56)], stroke);
            painter.line_segment([p(0.44, 0.56), p(0.18, 0.82)], stroke);
        }
        Icon::Restore => {
            painter.line_segment([p(0.56, 0.44), p(0.82, 0.18)], stroke);
            painter.line_segment([p(0.56, 0.22), p(0.56, 0.44)], stroke);
            painter.line_segment([p(0.56, 0.44), p(0.78, 0.44)], stroke);
            painter.line_segment([p(0.44, 0.56), p(0.18, 0.82)], stroke);
            painter.line_segment([p(0.22, 0.56), p(0.44, 0.56)], stroke);
            painter.line_segment([p(0.44, 0.56), p(0.44, 0.78)], stroke);
        }
        Icon::Keyboard => {
            painter.rect_stroke(
                Rect::from_min_max(p(0.08, 0.24), p(0.92, 0.76)),
                2.0,
                stroke,
                StrokeKind::Inside,
            );
            let key = (s * 0.045).max(0.9);
            for x in [0.26, 0.42, 0.58, 0.74] {
                painter.circle_filled(p(x, 0.40), key, color);
            }
            for x in [0.34, 0.50, 0.66] {
                painter.circle_filled(p(x, 0.52), key, color);
            }
            painter.line_segment(
                [p(0.32, 0.64), p(0.68, 0.64)],
                Stroke::new((s * 0.07).clamp(1.0, 1.5), color),
            );
        }
        Icon::WindowsKey => {
            for (x0, y0) in [(0.16, 0.16), (0.53, 0.16), (0.16, 0.53), (0.53, 0.53)] {
                painter.rect_filled(
                    Rect::from_min_max(p(x0, y0), p(x0 + 0.31, y0 + 0.31)),
                    1.0,
                    color,
                );
            }
        }
        Icon::Power => {
            let center = p(0.50, 0.54);
            let radius = s * 0.32;
            let start = -std::f32::consts::FRAC_PI_2 + 0.65;
            let sweep = std::f32::consts::TAU - 1.3;
            let arc: Vec<Pos2> = (0..=18)
                .map(|i| {
                    let angle = start + sweep * (i as f32 / 18.0);
                    center + vec2(angle.cos(), angle.sin()) * radius
                })
                .collect();
            painter.add(Shape::line(arc, stroke));
            painter.line_segment([p(0.50, 0.12), p(0.50, 0.50)], stroke);
        }
        Icon::Agent => {
            // A four-pointed spark with a small companion.
            painter.add(Shape::closed_line(
                vec![
                    p(0.44, 0.14),
                    p(0.52, 0.44),
                    p(0.82, 0.52),
                    p(0.52, 0.60),
                    p(0.44, 0.90),
                    p(0.36, 0.60),
                    p(0.06, 0.52),
                    p(0.36, 0.44),
                ],
                stroke,
            ));
            painter.circle_filled(p(0.80, 0.20), (s * 0.07).max(1.0), color);
        }
        Icon::Pause => {
            painter.rect_filled(Rect::from_min_max(p(0.28, 0.20), p(0.42, 0.80)), 1.0, color);
            painter.rect_filled(Rect::from_min_max(p(0.58, 0.20), p(0.72, 0.80)), 1.0, color);
        }
        Icon::Play => {
            painter.add(Shape::convex_polygon(
                vec![p(0.30, 0.18), p(0.82, 0.50), p(0.30, 0.82)],
                color,
                Stroke::NONE,
            ));
        }
        Icon::Shield => {
            painter.add(Shape::closed_line(
                vec![
                    p(0.50, 0.10),
                    p(0.82, 0.22),
                    p(0.82, 0.48),
                    p(0.72, 0.68),
                    p(0.50, 0.88),
                    p(0.28, 0.68),
                    p(0.18, 0.48),
                    p(0.18, 0.22),
                ],
                stroke,
            ));
            painter.add(Shape::line(
                vec![p(0.36, 0.50), p(0.46, 0.60), p(0.65, 0.38)],
                stroke,
            ));
        }
        Icon::Copy => {
            painter.rect_stroke(
                Rect::from_min_max(p(0.34, 0.34), p(0.84, 0.84)),
                1.5,
                stroke,
                StrokeKind::Inside,
            );
            painter.add(Shape::line(
                vec![
                    p(0.34, 0.64),
                    p(0.18, 0.64),
                    p(0.18, 0.18),
                    p(0.64, 0.18),
                    p(0.64, 0.34),
                ],
                stroke,
            ));
        }
        Icon::Check => {
            painter.add(Shape::line(
                vec![p(0.18, 0.52), p(0.42, 0.74), p(0.84, 0.26)],
                stroke,
            ));
        }
        Icon::AlertCircle => {
            painter.circle_stroke(rect.center(), s * 0.39, stroke);
            painter.line_segment([p(0.50, 0.28), p(0.50, 0.56)], stroke);
            painter.circle_filled(p(0.50, 0.70), (s * 0.065).max(1.0), color);
        }
        Icon::WarningTriangle => {
            painter.add(Shape::closed_line(
                vec![p(0.50, 0.14), p(0.88, 0.82), p(0.12, 0.82)],
                stroke,
            ));
            painter.line_segment([p(0.50, 0.38), p(0.50, 0.60)], stroke);
            painter.circle_filled(p(0.50, 0.71), (s * 0.06).max(1.0), color);
        }
        Icon::Close => {
            painter.line_segment([p(0.24, 0.24), p(0.76, 0.76)], stroke);
            painter.line_segment([p(0.76, 0.24), p(0.24, 0.76)], stroke);
        }
    }
}

/// The app icon (`assets/icon.svg`) without its tile: a monitor with a window and the amber
/// pointer. Coordinates are those of the SVG.
fn paint_brand_mark(painter: &Painter, rect: Rect) {
    let s = rect.width().min(rect.height());
    let o = rect.center() - vec2(s * 0.5, s * 0.5);
    // The SVG's own transform, then its content box (about 340 × 293 units) into the square.
    let q = |x: f32, y: f32| {
        let x = (x - 256.0) * 1.12 + 252.0;
        let y = (y - 256.0) * 1.12 + 250.0;
        pos2(
            o.x + ((x - 252.0) / 350.0 + 0.5) * s,
            o.y + ((y - 253.5) / 350.0 + 0.5) * s,
        )
    };
    let r = |units: f32| units * 1.12 / 350.0 * s;
    let rounded = |x: f32, y: f32, w: f32, h: f32, radius: f32, color: Color32| {
        painter.rect_filled(
            Rect::from_min_max(q(x, y), q(x + w, y + h)),
            r(radius),
            color,
        );
    };
    let frame = Color32::from_rgb(0xf8, 0xfa, 0xfc);
    let screen = Color32::from_rgb(0x03, 0x69, 0xa1);
    let window = Color32::from_rgb(0x38, 0xbd, 0xf8);
    let title = Color32::from_rgb(0x02, 0x84, 0xc7);
    let amber = Color32::from_rgb(0xfb, 0xbf, 0x24);
    let outline = Color32::from_rgb(0x21, 0x26, 0x32);

    rounded(104.0, 128.0, 304.0, 212.0, 26.0, frame);
    rounded(124.0, 148.0, 264.0, 172.0, 12.0, screen);
    rounded(146.0, 170.0, 164.0, 112.0, 10.0, window);
    rounded(146.0, 170.0, 164.0, 26.0, 10.0, title);
    rounded(146.0, 186.0, 164.0, 10.0, 0.0, title);
    for (y, w) in [(212.0, 96.0), (234.0, 124.0), (256.0, 74.0)] {
        rounded(162.0, y, w, 11.0, 5.5, screen);
    }
    painter.add(Shape::convex_polygon(
        vec![
            q(232.0, 340.0),
            q(280.0, 340.0),
            q(288.0, 376.0),
            q(224.0, 376.0),
        ],
        Color32::from_rgb(0xcb, 0xd5, 0xe1),
        Stroke::NONE,
    ));
    rounded(178.0, 370.0, 156.0, 20.0, 10.0, frame);

    // The pointer: a dark halo, then the amber fill as convex pieces (egui fills only convex
    // shapes), each with a hairline of its own colour so no seams show.
    let tip = q(300.0, 224.0);
    let heel = q(300.0, 350.0);
    let notch = q(328.0, 326.0);
    let tail_left = q(350.0, 370.0);
    let tail_right = q(376.0, 360.0);
    let notch_right = q(357.0, 316.0);
    let wing = q(396.0, 311.0);
    painter.add(Shape::closed_line(
        vec![tip, heel, notch, tail_left, tail_right, notch_right, wing],
        Stroke::new(r(24.0 / 1.12).max(1.0), outline),
    ));
    let seam = Stroke::new(0.6, amber);
    for piece in [
        vec![tip, heel, notch],
        vec![tip, notch, notch_right],
        vec![tip, notch_right, wing],
        vec![notch, tail_left, tail_right, notch_right],
    ] {
        painter.add(Shape::convex_polygon(piece, amber, seam));
    }
}

/// How a button looks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Secondary,
    Primary,
    Danger,
}

fn kind_colors(kind: Kind, hovered: bool) -> (Color32, Color32, Color32) {
    match (kind, hovered) {
        (Kind::Secondary, false) => (theme::CONTROL, theme::BORDER_SUBTLE, theme::TEXT),
        (Kind::Secondary, true) => (theme::HOVERED, theme::BORDER, theme::TEXT),
        (Kind::Primary, false) => (theme::SELECTED, theme::BORDER_STRONG, theme::TEXT),
        (Kind::Primary, true) => (theme::SELECTED, theme::TEXT_SECONDARY, theme::TEXT),
        (Kind::Danger, false) => (theme::ERROR_BG, theme::ERROR_BORDER, theme::ERROR),
        (Kind::Danger, true) => (theme::ERROR_BORDER, theme::ERROR, theme::TEXT),
    }
}

fn focus_ring(ui: &Ui, response: &Response, radius: f32) {
    if response.has_focus() {
        ui.painter().rect_stroke(
            response.rect,
            radius,
            Stroke::new(2.0, theme::FOCUS),
            StrokeKind::Inside,
        );
    }
}

/// Square flat icon button (28 × 28) with crisp hover, active and focus states.
pub fn icon_button(ui: &mut Ui, icon: Icon, label: &str, active: bool, tooltip: &str) -> Response {
    sized_icon_button(ui, icon, label, active, tooltip, 28.0)
}

/// A flat icon button of `size` points.
pub fn sized_icon_button(
    ui: &mut Ui,
    icon: Icon,
    label: &str,
    active: bool,
    tooltip: &str,
    size: f32,
) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(size, size), Sense::click());
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, active, label));
    let (fill, border, fg) = if active {
        (theme::SELECTED, theme::BORDER_STRONG, theme::TEXT)
    } else if response.hovered() {
        (theme::HOVERED, theme::BORDER, theme::TEXT)
    } else {
        (Color32::TRANSPARENT, Color32::TRANSPARENT, theme::MUTED)
    };
    ui.painter().rect(
        rect,
        theme::RADIUS,
        fill,
        Stroke::new(1.0, border),
        StrokeKind::Inside,
    );
    focus_ring(ui, &response, theme::RADIUS);
    let glyph = (size * 0.54).round();
    paint_icon(
        ui.painter(),
        Rect::from_center_size(rect.center(), vec2(glyph, glyph)),
        icon,
        fg,
    );
    response.on_hover_text(tooltip)
}

/// A text button with an optional leading icon and trailing shortcut keycap.
#[derive(Clone, Copy, Debug)]
pub struct Button<'a> {
    pub icon: Option<Icon>,
    pub label: &'a str,
    pub kind: Kind,
    pub shortcut: Option<&'a str>,
}

impl<'a> Button<'a> {
    pub fn new(label: &'a str, kind: Kind) -> Self {
        Self {
            icon: None,
            label,
            kind,
            shortcut: None,
        }
    }

    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn shortcut(mut self, shortcut: &'a str) -> Self {
        self.shortcut = Some(shortcut);
        self
    }

    fn width(&self, ui: &Ui) -> f32 {
        let label = ui
            .painter()
            .layout_no_wrap(self.label.into(), FontId::proportional(12.5), theme::TEXT)
            .size()
            .x;
        let icon = if self.icon.is_some() { 18.0 } else { 0.0 };
        let key = self.shortcut.map_or(0.0, |text| {
            ui.painter()
                .layout_no_wrap(text.into(), FontId::monospace(10.5), theme::MUTED)
                .size()
                .x
                + 18.0
        });
        (label + icon + key + 18.0).ceil()
    }

    pub fn show(self, ui: &mut Ui) -> Response {
        let width = self.width(ui);
        let (rect, response) = ui.allocate_exact_size(vec2(width, 28.0), Sense::click());
        response.widget_info(|| {
            egui::WidgetInfo::selected(
                egui::Role::Button,
                true,
                self.kind == Kind::Primary,
                self.label,
            )
        });
        let (fill, border, fg) = kind_colors(self.kind, response.hovered());
        let painter = ui.painter();
        painter.rect(
            rect,
            theme::RADIUS,
            fill,
            Stroke::new(1.0, border),
            StrokeKind::Inside,
        );
        focus_ring(ui, &response, theme::RADIUS);
        let mut x = rect.left() + 9.0;
        if let Some(icon) = self.icon {
            let icon_rect =
                Rect::from_center_size(pos2(x + 7.0, rect.center().y), vec2(14.0, 14.0));
            paint_icon(painter, icon_rect, icon, fg);
            x += 18.0;
        }
        let galley = painter.layout_no_wrap(self.label.into(), FontId::proportional(12.5), fg);
        painter.galley(pos2(x, rect.center().y - galley.size().y * 0.5), galley, fg);
        if let Some(text) = self.shortcut {
            let key_galley =
                painter.layout_no_wrap(text.into(), FontId::monospace(10.5), theme::MUTED);
            let key_width = key_galley.size().x + 10.0;
            let key_rect = Rect::from_center_size(
                pos2(rect.right() - 7.0 - key_width * 0.5, rect.center().y),
                vec2(key_width, 18.0),
            );
            painter.rect(
                key_rect,
                theme::RADIUS_SM,
                theme::WELL,
                Stroke::new(1.0, theme::BORDER),
                StrokeKind::Inside,
            );
            painter.galley(
                key_rect.center() - key_galley.size() * 0.5,
                key_galley,
                theme::MUTED,
            );
        }
        response
    }
}

/// A row of buttons placed at the start, centre or end of the available width. Returns the
/// index of the clicked one.
pub fn button_row(ui: &mut Ui, align: Align, buttons: &[Button<'_>]) -> Option<usize> {
    let gap = theme::SPACING;
    let total: f32 = buttons.iter().map(|button| button.width(ui)).sum::<f32>()
        + gap * buttons.len().saturating_sub(1) as f32;
    let free = (ui.available_width() - total).max(0.0);
    let offset = match align {
        Align::Min => 0.0,
        Align::Center => free * 0.5,
        Align::Max => free,
    };
    let mut clicked = None;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        ui.add_space(offset);
        for (index, button) in buttons.iter().enumerate() {
            if index > 0 {
                ui.add_space(gap);
            }
            if button.show(ui).clicked() {
                clicked = Some(index);
            }
        }
    });
    clicked
}

/// Equal-width recessed segmented selector for mutually exclusive options.
pub fn segmented_toggle<T: PartialEq + Copy>(
    ui: &mut Ui,
    value: &mut T,
    choices: &[(T, &str, &str)],
) -> bool {
    let mut changed = false;
    Frame::new()
        .fill(theme::WELL)
        .stroke(Stroke::new(1.0, theme::BORDER_SUBTLE))
        .corner_radius(theme::RADIUS)
        .inner_margin(1.0)
        .show(ui, |ui| {
            // Rows are at least as tall as a control, which would pad the segments.
            ui.spacing_mut().interact_size.y = 24.0;
            let gap = 2.0;
            let count = choices.len().max(1) as f32;
            let width = ((ui.available_width() - gap * (count - 1.0)) / count).max(24.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for &(choice, label, tooltip) in choices {
                    let selected = *value == choice;
                    let (rect, response) =
                        ui.allocate_exact_size(vec2(width, 24.0), Sense::click());
                    response.widget_info(|| {
                        egui::WidgetInfo::selected(egui::Role::Button, true, selected, label)
                    });
                    let (fill, border, fg) = if selected {
                        (theme::SELECTED, theme::BORDER_STRONG, theme::TEXT)
                    } else if response.hovered() {
                        (theme::HOVERED, Color32::TRANSPARENT, theme::TEXT)
                    } else {
                        (
                            Color32::TRANSPARENT,
                            Color32::TRANSPARENT,
                            theme::TEXT_SECONDARY,
                        )
                    };
                    ui.painter().rect(
                        rect,
                        theme::RADIUS_SM,
                        fill,
                        Stroke::new(1.0, border),
                        StrokeKind::Inside,
                    );
                    focus_ring(ui, &response, theme::RADIUS_SM);
                    ui.painter().text(
                        rect.center(),
                        Align2::CENTER_CENTER,
                        label,
                        FontId::proportional(11.5),
                        fg,
                    );
                    if response.on_hover_text(tooltip).clicked() && !selected {
                        *value = choice;
                        changed = true;
                    }
                }
            });
        });
    changed
}

/// Flat monospace badge, such as `NLA` or `TLS`.
pub fn paint_badge(painter: &Painter, rect_min: Pos2, height: f32, text: &str) -> Rect {
    let galley =
        painter.layout_no_wrap(text.into(), FontId::monospace(10.0), theme::TEXT_SECONDARY);
    let rect = Rect::from_min_size(rect_min, vec2((galley.size().x + 9.0).max(24.0), height));
    painter.rect(
        rect,
        theme::RADIUS_SM,
        theme::WELL,
        Stroke::new(1.0, theme::BORDER),
        StrokeKind::Inside,
    );
    painter.galley(
        rect.center() - galley.size() * 0.5,
        galley,
        theme::TEXT_SECONDARY,
    );
    rect
}

/// Severity of a status pill.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Severity {
    Success,
    Warning,
    Error,
}

impl Severity {
    fn colors(self) -> (Color32, Color32, Color32, Icon) {
        match self {
            Self::Success => (
                theme::SUCCESS,
                theme::SUCCESS_BG,
                theme::SUCCESS_BORDER,
                Icon::Check,
            ),
            Self::Warning => (
                theme::WARNING,
                theme::WARNING_BG,
                theme::WARNING_BORDER,
                Icon::WarningTriangle,
            ),
            Self::Error => (
                theme::ERROR,
                theme::ERROR_BG,
                theme::ERROR_BORDER,
                Icon::AlertCircle,
            ),
        }
    }
}

/// Status pill with a leading icon; long text is cut and shown in full as a tooltip.
pub fn status_pill(ui: &mut Ui, severity: Severity, text: &str) -> Response {
    let (fg, bg, border, icon) = severity.colors();
    let max_width = ui.available_width().clamp(80.0, 420.0);
    let mut job =
        egui::text::LayoutJob::simple_singleline(text.into(), FontId::proportional(11.5), fg);
    job.wrap = egui::text::TextWrapping::truncate_at_width((max_width - 26.0).max(40.0));
    let galley = ui.painter().layout_job(job);
    let width = (galley.size().x + 26.0).min(max_width);
    let (rect, response) = ui.allocate_exact_size(vec2(width, 20.0), Sense::hover());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, text));
    let painter = ui.painter();
    painter.rect(
        rect,
        theme::RADIUS_SM,
        bg,
        Stroke::new(1.0, border),
        StrokeKind::Inside,
    );
    paint_icon(
        painter,
        Rect::from_center_size(pos2(rect.left() + 10.0, rect.center().y), vec2(11.0, 11.0)),
        icon,
        fg,
    );
    painter.galley(
        pos2(rect.left() + 19.0, rect.center().y - galley.size().y * 0.5),
        galley,
        fg,
    );
    response.on_hover_text(text)
}

/// A checkbox whose empty box stands out from the dialog behind it.
pub fn checkbox(ui: &mut Ui, checked: &mut bool, label: &str) -> Response {
    ui.scope(|ui| {
        let widgets = &mut ui.visuals_mut().widgets;
        widgets.inactive.bg_fill = theme::WELL;
        for state in [
            &mut widgets.inactive,
            &mut widgets.hovered,
            &mut widgets.active,
        ] {
            state.bg_stroke = Stroke::new(1.0, theme::BORDER_STRONG);
            state.corner_radius = egui::CornerRadius::same(3);
        }
        ui.checkbox(checked, label)
    })
    .inner
}

/// A one-pixel separator line across the available width.
pub fn hairline(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter().hline(
        rect.x_range(),
        rect.center().y,
        Stroke::new(1.0, theme::BORDER_SUBTLE),
    );
}

/// A short vertical separator between groups of buttons.
pub fn separator(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(vec2(8.0, 20.0), Sense::hover());
    ui.painter().vline(
        rect.center().x,
        rect.y_range(),
        Stroke::new(1.0, theme::BORDER),
    );
}

/// Quiet uppercase label above a group of fields or a list.
pub fn section_label(ui: &mut Ui, title: &str) {
    ui.label(RichText::new(title).size(10.5).color(theme::MUTED));
}

/// A list header: uppercase title, a muted count on the right and a hairline below.
pub fn panel_header(ui: &mut Ui, title: &str, right: &str) {
    ui.horizontal(|ui| {
        section_label(ui, title);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(
                RichText::new(right)
                    .font(FontId::monospace(10.5))
                    .color(theme::MUTED),
            );
        });
    });
    hairline(ui);
}

/// What the user did with a connection row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowAction {
    Connect,
    Edit,
    Delete,
}

/// A saved connection: clicking the row connects; edit and delete sit on the right.
pub fn connection_row(ui: &mut Ui, name: &str, detail: &str, badge: &str) -> Option<RowAction> {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 56.0), Sense::click());
    // The row is the connect button; include the connection's name so rows can be told apart.
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::Button, true, format!("Connect {name}"))
    });
    let hovered = ui.rect_contains_pointer(rect);
    let (fill, border, title_color, detail_color) = if hovered {
        (
            theme::HOVERED,
            theme::BORDER,
            theme::TEXT,
            theme::TEXT_SECONDARY,
        )
    } else {
        (
            theme::RAISED,
            theme::BORDER_SUBTLE,
            theme::TEXT,
            theme::MUTED,
        )
    };
    let painter = ui.painter_at(rect);
    painter.rect(
        rect,
        theme::RADIUS,
        fill,
        Stroke::new(1.0, border),
        StrokeKind::Inside,
    );
    focus_ring(ui, &response, theme::RADIUS);

    let well = Rect::from_min_size(
        pos2(rect.left() + 10.0, rect.center().y - 18.0),
        vec2(36.0, 36.0),
    );
    painter.rect(
        well,
        theme::RADIUS_SM,
        theme::WELL,
        Stroke::new(1.0, theme::BORDER_SUBTLE),
        StrokeKind::Inside,
    );
    paint_icon(
        &painter,
        Rect::from_center_size(well.center(), vec2(20.0, 20.0)),
        Icon::Monitor,
        title_color,
    );

    // Edit and delete on the right, on top of the row.
    let actions_width = 2.0 * 28.0 + 4.0;
    let actions = Rect::from_min_size(
        pos2(rect.right() - 10.0 - actions_width, rect.center().y - 14.0),
        vec2(actions_width, 28.0),
    );
    let mut action = None;
    // A child that does not move the list's cursor.
    let mut buttons = ui.new_child(
        UiBuilder::new()
            .max_rect(actions)
            .layout(Layout::left_to_right(Align::Center)),
    );
    buttons.spacing_mut().item_spacing.x = 4.0;
    if icon_button(&mut buttons, Icon::Pencil, "Edit", false, "Edit connection").clicked() {
        action = Some(RowAction::Edit);
    }
    if icon_button(
        &mut buttons,
        Icon::Trash,
        "Delete",
        false,
        "Delete connection",
    )
    .clicked()
    {
        action = Some(RowAction::Delete);
    }

    let text_x = well.right() + 12.0;
    let text_width = (actions.left() - 12.0 - text_x).max(40.0);
    let mut title = egui::text::LayoutJob::simple_singleline(
        name.into(),
        FontId::proportional(13.0),
        title_color,
    );
    title.wrap = egui::text::TextWrapping::truncate_at_width((text_width - 40.0).max(40.0));
    let title = painter.layout_job(title);
    let title_y = rect.top() + 19.0;
    let title_width = title.size().x;
    painter.galley(
        pos2(text_x, title_y - title.size().y * 0.5),
        title,
        title_color,
    );
    paint_badge(
        &painter,
        pos2(text_x + title_width + 8.0, title_y - 8.0),
        16.0,
        badge,
    );
    let mut sub = egui::text::LayoutJob::simple_singleline(
        detail.into(),
        FontId::proportional(11.5),
        detail_color,
    );
    sub.wrap = egui::text::TextWrapping::truncate_at_width(text_width);
    let sub = painter.layout_job(sub);
    painter.galley(
        pos2(text_x, rect.top() + 39.0 - sub.size().y * 0.5),
        sub,
        detail_color,
    );

    action.or_else(|| response.clicked().then_some(RowAction::Connect))
}

/// A clickable card row with an icon well, title, subtitle and a chevron-like arrow, for a
/// secondary action in an empty state.
pub fn card_link(ui: &mut Ui, icon: Icon, title: &str, subtitle: &str) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 58.0), Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, title));
    let (fill, border, arrow) = if response.hovered() {
        (theme::HOVERED, theme::BORDER, theme::TEXT)
    } else {
        (theme::CONTROL, theme::BORDER_SUBTLE, theme::MUTED)
    };
    let painter = ui.painter();
    painter.rect(
        rect,
        theme::RADIUS,
        fill,
        Stroke::new(1.0, border),
        StrokeKind::Inside,
    );
    focus_ring(ui, &response, theme::RADIUS);
    let well = Rect::from_min_size(
        pos2(rect.left() + 11.0, rect.center().y - 18.0),
        vec2(36.0, 36.0),
    );
    painter.rect(
        well,
        theme::RADIUS_SM,
        theme::WELL,
        Stroke::new(1.0, theme::BORDER_SUBTLE),
        StrokeKind::Inside,
    );
    paint_icon(
        painter,
        Rect::from_center_size(well.center(), vec2(20.0, 20.0)),
        icon,
        theme::AGENT,
    );
    let chevron =
        Rect::from_center_size(pos2(rect.right() - 16.0, rect.center().y), vec2(14.0, 14.0));
    painter.add(Shape::line(
        vec![
            pos2(chevron.left() + 0.38 * 14.0, chevron.top() + 0.22 * 14.0),
            pos2(chevron.left() + 0.66 * 14.0, chevron.center().y),
            pos2(chevron.left() + 0.38 * 14.0, chevron.top() + 0.78 * 14.0),
        ],
        Stroke::new(1.5, arrow),
    ));
    let text_x = well.right() + 11.0;
    let max_width = (chevron.left() - 8.0 - text_x).max(40.0);
    let mut job = egui::text::LayoutJob::simple_singleline(
        title.into(),
        FontId::proportional(13.0),
        theme::TEXT,
    );
    job.wrap = egui::text::TextWrapping::truncate_at_width(max_width);
    let title = painter.layout_job(job);
    painter.galley(
        pos2(text_x, rect.top() + 19.0 - title.size().y * 0.5),
        title,
        theme::TEXT,
    );
    let mut job = egui::text::LayoutJob::simple_singleline(
        subtitle.into(),
        FontId::proportional(11.5),
        theme::MUTED,
    );
    job.wrap = egui::text::TextWrapping::truncate_at_width(max_width);
    let subtitle = painter.layout_job(job);
    painter.galley(
        pos2(text_x, rect.top() + 39.0 - subtitle.size().y * 0.5),
        subtitle,
        theme::MUTED,
    );
    response
}

/// What happened in a modal dialog.
pub struct ModalResponse<R> {
    /// What the body returned.
    pub inner: R,
    /// The footer button that was clicked.
    pub clicked: Option<usize>,
    /// The dialog was dismissed: close button, Esc or a click on the backdrop.
    pub dismissed: bool,
}

/// Shows a modal dialog in the family's style: a dimmed backdrop, a title with a close button,
/// a hairline, the body and `buttons` at the bottom right. The body scrolls when the window is
/// too small; the buttons stay visible.
pub fn modal<R>(
    ctx: &egui::Context,
    id: &str,
    title: &str,
    width: f32,
    buttons: &[Button<'_>],
    body: impl FnOnce(&mut Ui) -> R,
) -> ModalResponse<R> {
    let mut close = false;
    let mut clicked = None;
    let modal = egui::Modal::new(egui::Id::unique(("modal", id)))
        .backdrop_color(Color32::from_black_alpha(156))
        .frame(
            Frame::new()
                .fill(theme::RAISED)
                .stroke(Stroke::new(1.0, theme::BORDER))
                .corner_radius(theme::RADIUS)
                .inner_margin(18.0),
        )
        .show(ctx, |ui| {
            ui.set_width(width.min(ctx.content_rect().width() - 40.0));
            ui.horizontal(|ui| {
                ui.label(RichText::new(title).size(15.5).color(theme::TEXT));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if icon_button(ui, Icon::Close, "Close", false, "Close (Esc)").clicked() {
                        close = true;
                    }
                });
            });
            ui.add_space(10.0);
            hairline(ui);
            ui.add_space(12.0);
            // The area lays its content out in last frame's size, so the body's height is fixed
            // here rather than taken from what is left.
            let height = (ctx.content_rect().height() - 190.0).max(100.0);
            let inner = egui::ScrollArea::vertical()
                .max_height(height)
                .min_scrolled_height(height)
                .auto_shrink([false, true])
                .show(ui, body)
                .inner;
            ui.add_space(theme::SPACING_LG);
            clicked = button_row(ui, Align::Max, buttons);
            inner
        });
    ModalResponse {
        dismissed: close || modal.should_close(),
        inner: modal.inner,
        clicked,
    }
}

/// The raised card used for empty and status screens.
pub fn card_frame() -> Frame {
    Frame::new()
        .fill(theme::RAISED)
        .stroke(Stroke::new(1.0, theme::BORDER))
        .corner_radius(theme::RADIUS)
        .inner_margin(Margin::symmetric(28, 24))
}

/// The translucent frame of bars and chips over the remote desktop.
pub fn overlay_frame() -> Frame {
    Frame::new()
        .fill(theme::OVERLAY_BG)
        .stroke(Stroke::new(1.0, theme::OVERLAY_BORDER))
        .corner_radius(theme::RADIUS)
        .inner_margin(Margin::symmetric(6, 4))
}

/// A small coloured dot, as in status indicators.
pub fn dot(ui: &mut Ui, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(vec2(10.0, 20.0), Sense::hover());
    ui.painter().circle_filled(rect.center(), 3.5, color);
}

/// A translucent chip with a short text, painted over the remote desktop.
pub fn overlay_chip(painter: &Painter, anchor: Pos2, align: Align2, text: &str) -> Rect {
    let galley =
        painter.layout_no_wrap(text.into(), FontId::monospace(11.5), theme::TEXT_SECONDARY);
    let rect = align.anchor_size(anchor, galley.size() + vec2(14.0, 8.0));
    painter.rect(
        rect,
        theme::RADIUS_SM,
        theme::OVERLAY_BG,
        Stroke::new(1.0, theme::OVERLAY_BORDER),
        StrokeKind::Inside,
    );
    painter.galley(
        rect.center() - galley.size() * 0.5,
        galley,
        theme::TEXT_SECONDARY,
    );
    rect
}

/// An error message in a tinted box with an icon; it wraps.
pub fn error_box(ui: &mut Ui, text: &str) {
    Frame::new()
        .fill(theme::ERROR_BG)
        .stroke(Stroke::new(1.0, theme::ERROR_BORDER))
        .corner_radius(theme::RADIUS_SM)
        .inner_margin(Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_top(|ui| {
                let (icon, _) = ui.allocate_exact_size(vec2(14.0, 16.0), Sense::hover());
                paint_icon(
                    ui.painter(),
                    Rect::from_center_size(icon.center(), vec2(14.0, 14.0)),
                    Icon::AlertCircle,
                    theme::ERROR,
                );
                ui.add(egui::Label::new(RichText::new(text).size(12.0).color(theme::ERROR)).wrap());
            });
        });
}

/// Monospace text in a recessed box with a copy button. Returns whether it was copied.
pub fn copy_box(ui: &mut Ui, text: &str, copied: bool) -> bool {
    let mut clicked = false;
    Frame::new()
        .fill(theme::WELL)
        .stroke(Stroke::new(1.0, theme::BORDER_SUBTLE))
        .corner_radius(theme::RADIUS_SM)
        .inner_margin(Margin {
            left: 10,
            right: 4,
            top: 4,
            bottom: 4,
        })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_top(|ui| {
                let (icon, label, tooltip) = if copied {
                    (Icon::Check, "Copied", "Copied")
                } else {
                    (Icon::Copy, "Copy", "Copy to the clipboard")
                };
                let text_width = ui.available_width() - 32.0;
                ui.allocate_ui_with_layout(
                    vec2(text_width, 24.0),
                    Layout::top_down(Align::Min),
                    |ui| {
                        ui.add_space(4.0);
                        ui.add(
                            egui::Label::new(
                                RichText::new(text)
                                    .font(FontId::monospace(12.0))
                                    .color(theme::TEXT_SECONDARY),
                            )
                            .wrap(),
                        );
                    },
                );
                ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                    clicked = sized_icon_button(ui, icon, label, copied, tooltip, 24.0).clicked();
                });
            });
        });
    if clicked {
        ui.ctx().copy_text(text.to_owned());
    }
    clicked
}

/// A thin progress bar.
pub fn progress_bar(ui: &mut Ui, width: f32, fraction: f32) {
    let (rect, _) = ui.allocate_exact_size(vec2(width, 6.0), Sense::hover());
    ui.painter().rect_filled(rect, 3.0, theme::CONTROL);
    let fill = Rect::from_min_size(
        rect.min,
        vec2(rect.width() * fraction.clamp(0.0, 1.0), rect.height()),
    );
    ui.painter().rect_filled(fill, 3.0, theme::TEXT);
}
