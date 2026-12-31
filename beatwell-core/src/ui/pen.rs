//! Draws in the interface's own coordinates: a fixed [`WIDTH`] by [`HEIGHT`] page with y going
//! down, scaled to fit the window. agg-gui's y goes up, so every shape is flipped here, once.

use agg_gui::draw_ctx::{GradientSpread, GradientStop, LinearGradientPaint, RadialGradientPaint};
use agg_gui::{Color, DrawCtx, Font, LineCap, Size, TransAffine};
use std::sync::Arc;

pub const WIDTH: f64 = 1440.0;
pub const HEIGHT: f64 = 900.0;

pub const INK: Color = Color::from_rgb8(232, 236, 248);
pub const DIM: Color = Color::from_rgb8(132, 140, 166);
pub const FAINT: Color = Color::from_rgb8(74, 80, 102);
pub const ACCENT: Color = Color::from_rgb8(76, 201, 240);
pub const RED: Color = Color::from_rgb8(255, 77, 109);
pub const GREEN: Color = Color::from_rgb8(46, 230, 166);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Area {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl Area {
    pub const fn new(x: f64, y: f64, w: f64, h: f64) -> Self {
        Self { x, y, w, h }
    }
    pub fn contains(&self, (x, y): (f64, f64)) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }
    pub fn center(&self) -> (f64, f64) {
        (self.x + self.w / 2.0, self.y + self.h / 2.0)
    }
    pub fn grow(&self, by: f64) -> Self {
        Self::new(
            self.x - by,
            self.y - by,
            self.w + by * 2.0,
            self.h + by * 2.0,
        )
    }
}

/// Where the page sits in the window.
#[derive(Clone, Copy, Debug)]
pub struct Fit {
    pub scale: f64,
    left: f64,
    bottom: f64,
}

impl Fit {
    pub fn new(window: Size) -> Self {
        let scale = (window.width / WIDTH).min(window.height / HEIGHT).max(0.01);
        Self {
            scale,
            left: (window.width - WIDTH * scale) / 2.0,
            bottom: (window.height - HEIGHT * scale) / 2.0,
        }
    }

    /// A point of the widget (y up) on the page (y down).
    pub fn page(&self, x: f64, y: f64) -> (f64, f64) {
        (
            (x - self.left) / self.scale,
            HEIGHT - (y - self.bottom) / self.scale,
        )
    }
}

#[derive(Clone)]
pub struct Fonts {
    pub ui: Arc<Font>,
    pub mono: Arc<Font>,
    pub icons: Arc<Font>,
}

impl Fonts {
    pub fn load() -> Self {
        let mono = Font::from_slice(include_bytes!("../../assets/CascadiaCode.ttf"));
        let ui = Arc::new(agg_gui::fonts::standard_ui_font());
        Self {
            mono: mono.map(Arc::new).unwrap_or_else(|_| Arc::clone(&ui)),
            ui,
            icons: agg_gui::icon_font::type_face(),
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Align {
    Left,
    Center,
    Right,
}

pub struct Pen<'a> {
    pub ctx: &'a mut dyn DrawCtx,
    pub fonts: Fonts,
}

impl<'a> Pen<'a> {
    pub fn new(ctx: &'a mut dyn DrawCtx, fonts: Fonts, fit: Fit) -> Self {
        ctx.save();
        ctx.translate(fit.left, fit.bottom);
        ctx.scale(fit.scale, fit.scale);
        Self { ctx, fonts }
    }

    pub fn finish(self) {
        self.ctx.restore();
    }

    fn path(&mut self, a: Area, radius: f64) {
        self.ctx.begin_path();
        self.ctx
            .rounded_rect(a.x, HEIGHT - a.y - a.h, a.w, a.h, radius);
    }

    pub fn fill(&mut self, a: Area, radius: f64, color: Color) {
        self.path(a, radius);
        self.ctx.set_fill_color(color);
        self.ctx.fill();
    }

    pub fn outline(&mut self, a: Area, radius: f64, width: f64, color: Color) {
        self.path(a, radius);
        self.ctx.set_stroke_color(color);
        self.ctx.set_line_width(width);
        self.ctx.stroke();
    }

    /// Top colour to bottom colour.
    pub fn shade(&mut self, a: Area, radius: f64, top: Color, bottom: Color) {
        self.path(a, radius);
        let stop = |offset, color| GradientStop { offset, color };
        self.ctx.set_fill_linear_gradient(LinearGradientPaint {
            x1: 0.0,
            y1: HEIGHT - a.y,
            x2: 0.0,
            y2: HEIGHT - a.y - a.h,
            transform: TransAffine::default(),
            spread: GradientSpread::Pad,
            stops: vec![stop(0.0, top), stop(1.0, bottom)],
        });
        self.ctx.fill();
        // Setting a colour drops the gradient, which would otherwise colour the next fill.
        self.ctx.set_fill_color(top);
    }

    pub fn disc(&mut self, (x, y): (f64, f64), r: f64, color: Color) {
        self.ctx.begin_path();
        self.ctx.circle(x, HEIGHT - y, r);
        self.ctx.set_fill_color(color);
        self.ctx.fill();
    }

    /// Light that fades out towards `r`.
    pub fn glow(&mut self, (x, y): (f64, f64), r: f64, color: Color) {
        self.ctx.begin_path();
        self.ctx.circle(x, HEIGHT - y, r);
        let at = |t: f32| color.with_alpha(color.a * t);
        self.ctx
            .set_fill_radial_gradient(RadialGradientPaint::centered(
                x,
                HEIGHT - y,
                r,
                &[
                    (0.0, at(1.0)),
                    (0.35, at(0.45)),
                    (0.7, at(0.1)),
                    (1.0, at(0.0)),
                ],
            ));
        self.ctx.fill();
        self.ctx.set_fill_color(color);
    }

    pub fn ring(&mut self, (x, y): (f64, f64), r: f64, width: f64, color: Color) {
        self.ctx.begin_path();
        self.ctx.circle(x, HEIGHT - y, r);
        self.ctx.set_stroke_color(color);
        self.ctx.set_line_width(width);
        self.ctx.stroke();
    }

    pub fn lines(&mut self, points: &[(f64, f64)], closed: bool, width: f64, color: Color) {
        let Some(((x, y), rest)) = points.split_first() else {
            return;
        };
        self.ctx.begin_path();
        self.ctx.move_to(*x, HEIGHT - y);
        for (x, y) in rest {
            self.ctx.line_to(*x, HEIGHT - y);
        }
        if closed {
            self.ctx.close_path();
        }
        self.ctx.set_line_cap(LineCap::Round);
        self.ctx.set_stroke_color(color);
        self.ctx.set_line_width(width);
        self.ctx.stroke();
    }

    #[allow(clippy::too_many_arguments)]
    fn write(&mut self, font: Arc<Font>, s: &str, x: f64, y: f64, size: f64, c: Color, a: Align) {
        self.ctx.set_font(font);
        self.ctx.set_font_size(size);
        self.ctx.set_fill_color(c);
        let width = self.ctx.measure_text(s).map_or(0.0, |m| m.width);
        let x = match a {
            Align::Left => x,
            Align::Center => x - width / 2.0,
            Align::Right => x - width,
        };
        self.ctx.fill_text(s, x, HEIGHT - y);
    }

    /// `y` is the baseline.
    pub fn text(&mut self, s: &str, x: f64, y: f64, size: f64, color: Color, align: Align) {
        self.write(Arc::clone(&self.fonts.ui), s, x, y, size, color, align);
    }

    pub fn mono(&mut self, s: &str, x: f64, y: f64, size: f64, color: Color, align: Align) {
        self.write(Arc::clone(&self.fonts.mono), s, x, y, size, color, align);
    }

    pub fn icon(&mut self, glyph: char, (x, y): (f64, f64), size: f64, color: Color) {
        let mut buffer = [0; 4];
        let glyph = glyph.encode_utf8(&mut buffer);
        // Font Awesome's glyphs are centred about 0.36 em above the baseline.
        let font = Arc::clone(&self.fonts.icons);
        self.write(font, glyph, x, y + size * 0.36, size, color, Align::Center);
    }

    /// A panel other things sit on.
    pub fn card(&mut self, a: Area) {
        self.shade(
            a,
            14.0,
            Color::from_rgb8(25, 28, 41),
            Color::from_rgb8(18, 20, 31),
        );
        self.outline(a, 14.0, 1.0, Color::from_rgba8(255, 255, 255, 18));
    }

    /// A panel over the others, for as long as it is open.
    pub fn popup(&mut self, a: Area) {
        self.fill(a.grow(8.0), 20.0, Color::from_rgba8(0, 0, 0, 130));
        self.fill(a, 14.0, Color::from_rgb8(27, 30, 44));
        self.outline(a, 14.0, 1.0, Color::from_rgba8(255, 255, 255, 50));
    }

    /// A push button; `lit` is its colour when on.
    pub fn button(&mut self, a: Area, on: bool, hover: bool, lit: Color) {
        let base = if hover { 58 } else { 44 };
        let face = Color::from_rgb8(base, base + 5, base + 20);
        if on {
            self.fill(a.grow(3.0), 9.0, lit.with_alpha(0.22));
            self.shade(a, 6.0, face.lerp(lit, 0.85), face.lerp(lit, 0.6));
        } else {
            self.shade(a, 6.0, face, face.lerp(Color::black(), 0.25));
        }
        self.outline(
            a,
            6.0,
            1.0,
            Color::from_rgba8(255, 255, 255, if on { 70 } else { 24 }),
        );
    }
}
