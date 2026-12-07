//! Text: shaping, measuring and drawing (cosmic-text).

use std::collections::HashMap;

use cosmic_text::{
    Attrs, Buffer, Ellipsize, EllipsizeHeightLimit, Family, FontSystem, Metrics, Shaping,
    SwashCache, Weight, Wrap,
};

use crate::{
    canvas::Canvas,
    geom::{Color, Rect},
};

/// Line height as a multiple of the font size.
const LINE: f32 = 1.3;
/// Shaped texts kept between frames; when there are more, all are dropped
/// (the visible ones are shaped again on the next frame).
const CACHE_LIMIT: usize = 600;

/// How a text looks.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Font {
    /// Family name, as inside the font file.
    pub family: &'static str,
    /// Size in window units (pixels at 100 % display scale).
    pub size: f32,
    /// Weight: 400 regular, 500 medium, 600 semibold.
    pub weight: u16,
}

impl Font {
    /// A font.
    pub const fn new(family: &'static str, size: f32, weight: u16) -> Self {
        Self {
            family,
            size,
            weight,
        }
    }
}

/// Where something sits inside its box, along one axis.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    /// Left or top.
    Start,
    /// Middle.
    Center,
    /// Right or bottom.
    End,
}

/// What to do with a text wider than its box.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Fit {
    /// One line, as wide as it is.
    Line,
    /// One line, cut with "…" at the box's width.
    Elide,
    /// Several lines, broken between words, at most this many (the last
    /// one cut with "…").
    Wrap(u8),
}

#[derive(PartialEq, Eq, Hash)]
struct Key {
    text: String,
    family: &'static str,
    size: u32,
    weight: u16,
    width: u32,
    fit: Fit,
}

struct Shaped {
    buffer: Buffer,
    w: f32,
    h: f32,
}

/// The fonts and everything shaped with them so far.
pub struct Text {
    fonts: FontSystem,
    glyphs: SwashCache,
    shaped: HashMap<Key, Shaped>,
    /// Pixels per window unit: text is shaped at its real pixel size, so
    /// it is as sharp on a scaled display as on a plain one.
    pub(crate) scale: f32,
}

impl Text {
    /// Loads the given font files (TTF/OTF); system fonts are not used, so
    /// the window looks the same everywhere.
    pub fn new(font_files: &[&[u8]]) -> Self {
        let mut db = cosmic_text::fontdb::Database::new();
        for f in font_files {
            db.load_font_data(f.to_vec());
        }
        Self {
            fonts: FontSystem::new_with_locale_and_db("en-US".into(), db),
            glyphs: SwashCache::new(),
            shaped: HashMap::new(),
            scale: 1.0,
        }
    }

    /// Size of `text` on one line.
    pub fn measure(&mut self, text: &str, font: Font) -> (f32, f32) {
        let s = shape(
            &mut self.shaped,
            &mut self.fonts,
            text,
            font,
            0.0,
            Fit::Line,
            self.scale,
        );
        (s.w / self.scale, s.h / self.scale)
    }

    /// Height of `text` wrapped at `width`, at most `lines` lines.
    pub fn wrapped_height(&mut self, text: &str, font: Font, width: f32, lines: u8) -> f32 {
        shape(
            &mut self.shaped,
            &mut self.fonts,
            text,
            font,
            width,
            Fit::Wrap(lines),
            self.scale,
        )
        .h / self.scale
    }

    /// Draws `text` inside `r`.
    #[allow(clippy::too_many_arguments)] // a text has that many properties
    pub fn draw(
        &mut self,
        canvas: &mut Canvas<'_>,
        text: &str,
        font: Font,
        color: Color,
        r: Rect,
        ax: Align,
        ay: Align,
        fit: Fit,
    ) {
        if !canvas.sees(r) || color.a == 0 || text.is_empty() {
            return;
        }
        let k = canvas.scale();
        let s = shape(&mut self.shaped, &mut self.fonts, text, font, r.w, fit, k);
        // From here on in pixels.
        let r = crate::canvas::to_px(r, k);
        let x = match ax {
            Align::Start => r.x,
            Align::Center => r.x + (r.w - s.w) / 2.0,
            Align::End => r.right() - s.w,
        }
        .round() as i32;
        let y = match ay {
            Align::Start => r.y,
            Align::Center => r.y + (r.h - s.h) / 2.0,
            Align::End => r.bottom() - s.h,
        }
        .round() as i32;
        let ink = cosmic_text::Color::rgba(color.r, color.g, color.b, color.a);
        s.buffer
            .draw(&mut self.fonts, &mut self.glyphs, ink, |gx, gy, w, h, c| {
                // Glyphs arrive as small spans; `c.a()` is the coverage.
                for dy in 0..h as i32 {
                    for dx in 0..w as i32 {
                        canvas.pixel(x + gx + dx, y + gy + dy, color, u32::from(c.a()));
                    }
                }
            });
    }
}

/// Shapes `text`, or finds it shaped already. `font.size` and `width` are
/// in units; the result is in pixels.
fn shape<'a>(
    shaped: &'a mut HashMap<Key, Shaped>,
    fonts: &mut FontSystem,
    text: &str,
    font: Font,
    width: f32,
    fit: Fit,
    scale: f32,
) -> &'a mut Shaped {
    if shaped.len() > CACHE_LIMIT {
        shaped.clear();
    }
    let bounded = fit != Fit::Line;
    let (size, width) = (font.size * scale, width * scale);
    let key = Key {
        text: text.to_owned(),
        family: font.family,
        size: size.to_bits(),
        weight: font.weight,
        width: if bounded { width.to_bits() } else { 0 },
        fit,
    };
    shaped.entry(key).or_insert_with(|| {
        let mut buffer = Buffer::new(fonts, Metrics::new(size, size * LINE));
        match fit {
            Fit::Line => buffer.set_wrap(Wrap::None),
            Fit::Elide => {
                buffer.set_wrap(Wrap::None);
                buffer.set_ellipsize(Ellipsize::End(EllipsizeHeightLimit::Lines(1)));
            }
            Fit::Wrap(lines) => {
                buffer.set_wrap(Wrap::Word);
                buffer.set_ellipsize(Ellipsize::End(EllipsizeHeightLimit::Lines(usize::from(
                    lines,
                ))));
            }
        }
        buffer.set_size(bounded.then_some(width), None);
        let attrs = Attrs::new()
            .family(Family::Name(font.family))
            .weight(Weight(font.weight));
        buffer.set_text(text, &attrs, Shaping::Advanced, None);
        buffer.shape_until_scroll(fonts, false);
        let (mut w, mut h) = (0f32, 0f32);
        for run in buffer.layout_runs() {
            w = w.max(run.line_w);
            h = h.max(run.line_top + run.line_height);
        }
        Shaped { buffer, w, h }
    })
}
