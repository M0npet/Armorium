//! Drawing: shapes, gradients and pictures on a pixel buffer (tiny-skia).
//!
//! A [`Canvas`] covers one rectangle of the window, the part being redrawn.
//! Everything is given in window coordinates; what falls outside is skipped
//! early, so redrawing a small part of the window costs little.
//!
//! Window coordinates are the app's units: on a display scaled to 150 %
//! one unit is 1.5 pixels. The canvas does the multiplying, so shapes and
//! text stay sharp at any scale; only [`Canvas::pixel`] counts real pixels.

use std::cell::RefCell;

use tiny_skia::{
    FillRule, FilterQuality, GradientStop, LineCap, LinearGradient, Paint, PathBuilder, Pixmap,
    PixmapMut, PixmapPaint, Point, RadialGradient, Shader, SpreadMode, Stroke, Transform,
};

use crate::geom::{Color, Rect};

fn sk(c: Color) -> tiny_skia::Color {
    tiny_skia::Color::from_rgba8(c.r, c.g, c.b, c.a)
}

fn solid(c: Color) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color(sk(c));
    p.anti_alias = true;
    p
}

/// A picture that is drawn at one size most of the time: the scaled copy is
/// kept until the size changes.
pub struct Image {
    src: Pixmap,
    scaled: RefCell<Option<Pixmap>>,
}

impl Image {
    /// Decodes a PNG file.
    ///
    /// # Errors
    ///
    /// When `png` is not a PNG picture.
    pub fn from_png(png: &[u8]) -> Result<Self, String> {
        let src = Pixmap::decode_png(png).map_err(|e| e.to_string())?;
        Ok(Self {
            src,
            scaled: RefCell::new(None),
        })
    }

    /// Width divided by height.
    pub fn aspect(&self) -> f32 {
        self.src.width() as f32 / self.src.height() as f32
    }

    /// Size of the file's picture in its own pixels.
    pub fn size(&self) -> (f32, f32) {
        (self.src.width() as f32, self.src.height() as f32)
    }

    /// Runs `f` with the picture scaled to `w` x `h` pixels.
    fn with_scaled<R>(&self, w: u32, h: u32, f: impl FnOnce(&Pixmap) -> R) -> Option<R> {
        let mut slot = self.scaled.borrow_mut();
        let fresh = slot
            .as_ref()
            .is_some_and(|p| p.width() == w && p.height() == h);
        if !fresh {
            let mut pm = Pixmap::new(w, h)?;
            let paint = PixmapPaint {
                quality: FilterQuality::Bilinear,
                ..PixmapPaint::default()
            };
            // Halve first while the picture is more than twice too big:
            // bilinear filtering alone would skip pixels and look jagged.
            let mut src = self.src.clone();
            while src.width() >= w * 2 && src.height() >= h * 2 {
                let mut half = Pixmap::new(src.width() / 2, src.height() / 2)?;
                half.draw_pixmap(
                    0,
                    0,
                    src.as_ref(),
                    &paint,
                    Transform::from_scale(0.5, 0.5),
                    None,
                );
                src = half;
            }
            let ts = Transform::from_scale(
                w as f32 / src.width() as f32,
                h as f32 / src.height() as f32,
            );
            pm.draw_pixmap(0, 0, src.as_ref(), &paint, ts, None);
            *slot = Some(pm);
        }
        slot.as_ref().map(f)
    }
}

/// A drawing kept as a picture: something costly that rarely changes (a
/// backdrop of gradients) is drawn once and copied from then on.
#[derive(Default)]
pub struct Layer {
    kept: Option<(u64, Rect, Pixmap)>,
}

/// A drawing surface over one part of the window.
pub struct Canvas<'a> {
    pm: PixmapMut<'a>,
    /// The part of the window this canvas covers, in pixels.
    px: Rect,
    /// Pixels per unit.
    scale: f32,
}

/// `r` in pixels at `scale` pixels per unit.
pub(crate) fn to_px(r: Rect, scale: f32) -> Rect {
    Rect::new(r.x * scale, r.y * scale, r.w * scale, r.h * scale)
}

/// `r` in pixels, its edges moved to the nearest pixel edge: two shapes
/// that touch in units still touch in pixels.
fn round_px(r: Rect, scale: f32) -> Rect {
    let (x, y) = ((r.x * scale).round(), (r.y * scale).round());
    Rect::new(
        x,
        y,
        (r.right() * scale).round() - x,
        (r.bottom() * scale).round() - y,
    )
}

impl<'a> Canvas<'a> {
    /// A canvas over `pm`, which shows the part `px` of the window (in
    /// whole pixels, the same size as `pm`) at `scale` pixels per unit.
    pub fn new(pm: PixmapMut<'a>, px: Rect, scale: f32) -> Self {
        Self { pm, px, scale }
    }

    /// The part of the window being drawn.
    pub fn area(&self) -> Rect {
        to_px(self.px, 1.0 / self.scale)
    }

    /// Pixels per unit.
    pub fn scale(&self) -> f32 {
        self.scale
    }

    /// Whether anything in `r` would be visible.
    pub fn sees(&self, r: Rect) -> bool {
        to_px(r, self.scale).intersects(&self.px)
    }

    /// From units to this canvas's pixels.
    fn ts(&self) -> Transform {
        Transform::from_scale(self.scale, self.scale).post_translate(-self.px.x, -self.px.y)
    }

    /// A copy of the pixels under `r` (cut to this canvas) with the place
    /// they came from, for drawing that must not spill outside `r`: draw
    /// on a canvas over the copy, then [`Canvas::put`] it back.
    pub(crate) fn cut(&self, r: Rect) -> Option<(Pixmap, Rect)> {
        let at = to_px(r, self.scale).snap_out().intersect(&self.px);
        if at.is_empty() {
            return None;
        }
        let mut pm = Pixmap::new(at.w as u32, at.h as u32)?;
        let stride = self.pm.width() as usize * 4;
        let (x, y) = ((at.x - self.px.x) as usize, (at.y - self.px.y) as usize);
        let w = at.w as usize * 4;
        let src = self.pm.as_ref().data();
        for (row, line) in pm.data_mut().chunks_exact_mut(w).enumerate() {
            let from = (y + row) * stride + x * 4;
            line.copy_from_slice(&src[from..from + w]);
        }
        Some((pm, at))
    }

    /// Puts back what [`Canvas::cut`] gave.
    pub(crate) fn put(&mut self, pm: &Pixmap, at: Rect) {
        let stride = self.pm.width() as usize * 4;
        let (x, y) = ((at.x - self.px.x) as usize, (at.y - self.px.y) as usize);
        let w = at.w as usize * 4;
        let dst = self.pm.data_mut();
        for (row, line) in pm.data().chunks_exact(w).enumerate() {
            let to = (y + row) * stride + x * 4;
            dst[to..to + w].copy_from_slice(line);
        }
    }

    /// Draws `draw` over `r` through `layer`: it only runs when `key` (a
    /// hash of everything the drawing depends on) or `r` changed since the
    /// last time; otherwise the kept picture is copied.
    pub fn layer(
        &mut self,
        layer: &mut Layer,
        r: Rect,
        key: u64,
        draw: impl FnOnce(&mut Canvas<'_>),
    ) {
        let visible = self.sees(r);
        let r = to_px(r, self.scale).snap_out();
        if r.is_empty() {
            return;
        }
        let fresh = layer
            .kept
            .as_ref()
            .is_some_and(|(k, at, _)| *k == key && *at == r);
        if !fresh {
            let Some(mut pm) = Pixmap::new(r.w as u32, r.h as u32) else {
                return;
            };
            draw(&mut Canvas::new(pm.as_mut(), r, self.scale));
            layer.kept = Some((key, r, pm));
        }
        if !visible {
            return;
        }
        if let Some((_, _, pm)) = &layer.kept {
            self.pm.draw_pixmap(
                (r.x - self.px.x) as i32,
                (r.y - self.px.y) as i32,
                pm.as_ref(),
                &PixmapPaint::default(),
                Transform::identity(),
                None,
            );
        }
    }

    /// A filled rectangle with square corners, on whole pixels.
    pub fn fill(&mut self, r: Rect, c: Color) {
        if c.a == 0 || !self.sees(r) {
            return;
        }
        let r = round_px(r, self.scale);
        if let Some(rect) = tiny_skia::Rect::from_xywh(r.x, r.y, r.w, r.h) {
            let mut p = solid(c);
            p.anti_alias = false;
            let ts = Transform::from_translate(-self.px.x, -self.px.y);
            self.pm.fill_rect(rect, &p, ts, None);
        }
    }

    /// A rounded rectangle: filled, outlined (the line lies inside the
    /// rectangle), or both.
    pub fn round(&mut self, r: Rect, radius: f32, fill: Color, line: Color, line_w: f32) {
        if !self.sees(r) {
            return;
        }
        if fill.a != 0 {
            if let Some(path) = round_path(r, radius) {
                self.pm
                    .fill_path(&path, &solid(fill), FillRule::Winding, self.ts(), None);
            }
        }
        if line.a != 0 && line_w > 0.0 {
            let inner = r.inset(line_w / 2.0);
            if let Some(path) = round_path(inner, (radius - line_w / 2.0).max(0.0)) {
                let stroke = Stroke {
                    width: line_w,
                    ..Stroke::default()
                };
                self.pm
                    .stroke_path(&path, &solid(line), &stroke, self.ts(), None);
            }
        }
    }

    /// A rounded rectangle filled with colours running left to right;
    /// `stops` are (position 0.0-1.0, colour).
    pub fn round_gradient(&mut self, r: Rect, radius: f32, stops: &[(f32, Color)]) {
        if !self.sees(r) {
            return;
        }
        let stops = stops
            .iter()
            .map(|&(t, c)| GradientStop::new(t, sk(c)))
            .collect();
        let shader = LinearGradient::new(
            Point::from_xy(r.x, r.y),
            Point::from_xy(r.right(), r.y),
            stops,
            SpreadMode::Pad,
            Transform::identity(),
        );
        self.shaded(round_path(r, radius), shader);
    }

    /// A soft round light filling the square `r`: `stops` run from the
    /// centre (0.0) to the edge of the inscribed circle (1.0).
    pub fn radial(&mut self, r: Rect, stops: &[(f32, Color)]) {
        if !self.sees(r) {
            return;
        }
        let stops = stops
            .iter()
            .map(|&(t, c)| GradientStop::new(t, sk(c)))
            .collect();
        let centre = Point::from_xy(r.x + r.w / 2.0, r.y + r.h / 2.0);
        let shader = RadialGradient::new(
            centre,
            0.0,
            centre,
            r.w.min(r.h) / 2.0,
            stops,
            SpreadMode::Pad,
            Transform::identity(),
        );
        self.shaded(round_path(r, 0.0), shader);
    }

    fn shaded(&mut self, path: Option<tiny_skia::Path>, shader: Option<Shader<'_>>) {
        let (Some(path), Some(shader)) = (path, shader) else {
            return;
        };
        let paint = Paint {
            shader,
            anti_alias: true,
            ..Paint::default()
        };
        self.pm
            .fill_path(&path, &paint, FillRule::Winding, self.ts(), None);
    }

    /// A closed shape through `points`, filled and/or outlined.
    pub fn polygon(&mut self, points: &[(f32, f32)], fill: Color, line: Color, line_w: f32) {
        let Some(path) = poly_path(points, true) else {
            return;
        };
        if fill.a != 0 {
            self.pm
                .fill_path(&path, &solid(fill), FillRule::Winding, self.ts(), None);
        }
        if line.a != 0 {
            let stroke = Stroke {
                width: line_w,
                ..Stroke::default()
            };
            self.pm
                .stroke_path(&path, &solid(line), &stroke, self.ts(), None);
        }
    }

    /// An open line through `points`.
    pub fn polyline(&mut self, points: &[(f32, f32)], line: Color, line_w: f32) {
        let Some(path) = poly_path(points, false) else {
            return;
        };
        let stroke = Stroke {
            width: line_w,
            ..Stroke::default()
        };
        self.pm
            .stroke_path(&path, &solid(line), &stroke, self.ts(), None);
    }

    /// A line icon: SVG-like path commands (`M L H V C Z`, absolute) drawn
    /// in a `view` x `view` box that is scaled to fill `r`.
    pub fn icon(&mut self, r: Rect, commands: &str, view: f32, line: Color, line_w: f32) {
        if !self.sees(r) {
            return;
        }
        let Some(path) = parse_path(commands) else {
            return;
        };
        let stroke = Stroke {
            // The line keeps its width whatever the icon's size.
            width: line_w * view / r.w,
            line_cap: LineCap::Round,
            ..Stroke::default()
        };
        let ts = Transform::from_scale(r.w / view, r.h / view)
            .post_translate(r.x, r.y)
            .post_concat(self.ts());
        self.pm.stroke_path(&path, &solid(line), &stroke, ts, None);
    }

    /// A picture stretched to `r`.
    pub fn image(&mut self, img: &Image, r: Rect) {
        if !self.sees(r) {
            return;
        }
        let r = to_px(r, self.scale).snap_out();
        if r.is_empty() {
            return;
        }
        let (x, y) = ((r.x - self.px.x) as i32, (r.y - self.px.y) as i32);
        let pm = &mut self.pm;
        img.with_scaled(r.w as u32, r.h as u32, |scaled| {
            pm.draw_pixmap(
                x,
                y,
                scaled.as_ref(),
                &PixmapPaint::default(),
                Transform::identity(),
                None,
            );
        });
    }

    /// A white-on-transparent mask stretched to `r` and painted in `c`.
    /// Only the mask's `part` (in the mask file's own pixels) is looked at:
    /// pass the box around its lit pixels to keep this cheap.
    pub fn mask(&mut self, img: &Image, r: Rect, part: Rect, c: Color) {
        let r = to_px(r, self.scale).snap_out();
        let (iw, ih) = img.size();
        let lit = Rect::new(
            r.x + part.x / iw * r.w,
            r.y + part.y / ih * r.h,
            part.w / iw * r.w,
            part.h / ih * r.h,
        )
        .snap_out()
        .intersect(&r)
        .intersect(&self.px);
        if lit.is_empty() || c.a == 0 {
            return;
        }
        let (ox, oy) = (self.px.x, self.px.y);
        let stride = self.pm.width() as usize * 4;
        let out = self.pm.data_mut();
        img.with_scaled(r.w as u32, r.h as u32, |scaled| {
            let src = scaled.data();
            let src_stride = scaled.width() as usize * 4;
            for y in lit.y as usize..lit.bottom() as usize {
                for x in lit.x as usize..lit.right() as usize {
                    let s = (y - r.y as usize) * src_stride + (x - r.x as usize) * 4;
                    // The mask is white: its alpha is how lit the pixel is.
                    let a = u32::from(src[s + 3]) * u32::from(c.a) / 255;
                    if a == 0 {
                        continue;
                    }
                    let d = (y - oy as usize) * stride + (x - ox as usize) * 4;
                    blend(&mut out[d..d + 4], c, a);
                }
            }
        });
    }

    /// Blends one pixel of colour `c` with coverage `a` (0-255): the way
    /// text is drawn. `x` and `y` count the window's real pixels.
    pub fn pixel(&mut self, x: i32, y: i32, c: Color, a: u32) {
        let (px, py) = (x - self.px.x as i32, y - self.px.y as i32);
        if px < 0 || py < 0 || px >= self.pm.width() as i32 || py >= self.pm.height() as i32 {
            return;
        }
        let d = (py as usize * self.pm.width() as usize + px as usize) * 4;
        blend(&mut self.pm.data_mut()[d..d + 4], c, a);
    }
}

/// Source-over of `c` at opacity `a` (0-255) onto a premultiplied RGBA pixel.
fn blend(px: &mut [u8], c: Color, a: u32) {
    let inv = 255 - a;
    for (p, s) in px.iter_mut().zip([c.r, c.g, c.b, 255]) {
        *p = ((u32::from(s) * a + u32::from(*p) * inv + 127) / 255) as u8;
    }
}

fn round_path(r: Rect, radius: f32) -> Option<tiny_skia::Path> {
    if r.w <= 0.0 || r.h <= 0.0 {
        return None;
    }
    let rad = radius.min(r.w / 2.0).min(r.h / 2.0);
    let mut pb = PathBuilder::new();
    if rad <= 0.0 {
        pb.push_rect(tiny_skia::Rect::from_xywh(r.x, r.y, r.w, r.h)?);
        return pb.finish();
    }
    // 0.5523 of the radius: the usual cubic approximation of a quarter circle.
    let k = rad * 0.5523;
    let (x0, y0, x1, y1) = (r.x, r.y, r.right(), r.bottom());
    pb.move_to(x0 + rad, y0);
    pb.line_to(x1 - rad, y0);
    pb.cubic_to(x1 - rad + k, y0, x1, y0 + rad - k, x1, y0 + rad);
    pb.line_to(x1, y1 - rad);
    pb.cubic_to(x1, y1 - rad + k, x1 - rad + k, y1, x1 - rad, y1);
    pb.line_to(x0 + rad, y1);
    pb.cubic_to(x0 + rad - k, y1, x0, y1 - rad + k, x0, y1 - rad);
    pb.line_to(x0, y0 + rad);
    pb.cubic_to(x0, y0 + rad - k, x0 + rad - k, y0, x0 + rad, y0);
    pb.close();
    pb.finish()
}

fn poly_path(points: &[(f32, f32)], close: bool) -> Option<tiny_skia::Path> {
    let (&(x, y), rest) = points.split_first()?;
    let mut pb = PathBuilder::new();
    pb.move_to(x, y);
    for &(x, y) in rest {
        pb.line_to(x, y);
    }
    if close {
        pb.close();
    }
    pb.finish()
}

/// Parses the small subset of SVG path data our icons use: absolute
/// `M L H V C Z` with numbers separated by spaces or commas.
fn parse_path(commands: &str) -> Option<tiny_skia::Path> {
    let spaced: String = commands
        .chars()
        .flat_map(|c| {
            if c.is_ascii_alphabetic() {
                vec![' ', c, ' ']
            } else if c == ',' {
                vec![' ']
            } else {
                vec![c]
            }
        })
        .collect();
    let mut pb = PathBuilder::new();
    let (mut cmd, mut nums) = (' ', Vec::<f32>::new());
    let (mut x, mut y) = (0.0, 0.0);
    for tok in spaced.split_whitespace().chain(["Z"]) {
        if let Ok(n) = tok.parse::<f32>() {
            nums.push(n);
        } else {
            cmd = tok.chars().next()?;
            nums.clear();
            if cmd == 'Z' {
                pb.close();
            }
            continue;
        }
        let need = match cmd {
            'M' | 'L' => 2,
            'H' | 'V' => 1,
            'C' => 6,
            _ => return None,
        };
        if nums.len() < need {
            continue;
        }
        match cmd {
            'M' => {
                (x, y) = (nums[0], nums[1]);
                pb.move_to(x, y);
                // Further pairs after a move are lines.
                cmd = 'L';
            }
            'L' => {
                (x, y) = (nums[0], nums[1]);
                pb.line_to(x, y);
            }
            'H' => {
                x = nums[0];
                pb.line_to(x, y);
            }
            'V' => {
                y = nums[0];
                pb.line_to(x, y);
            }
            _ => {
                pb.cubic_to(nums[0], nums[1], nums[2], nums[3], nums[4], nums[5]);
                (x, y) = (nums[4], nums[5]);
            }
        }
        nums.clear();
    }
    pb.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icon_paths_parse() {
        let p = parse_path("M4 7 H20 M4 12 H20 M4 17 H20").unwrap();
        assert_eq!(p.bounds().width(), 16.0);
        assert!(parse_path("M6.5 6.5 L17.5 17.5 M17.5 6.5 L6.5 17.5").is_some());
        assert!(parse_path("M12 9 C13.7 9 15 10.3 15 12 Z").is_some());
        assert!(parse_path("Q1 2").is_none());
    }

    #[test]
    fn drawing_outside_the_area_is_skipped() {
        let mut pm = Pixmap::new(10, 10).unwrap();
        let mut c = Canvas::new(pm.as_mut(), Rect::new(100.0, 100.0, 10.0, 10.0), 1.0);
        c.fill(Rect::new(0.0, 0.0, 50.0, 50.0), Color::WHITE);
        c.fill(Rect::new(105.0, 105.0, 50.0, 50.0), Color::WHITE);
        c.pixel(100, 100, Color::WHITE, 255);
        c.pixel(5, 5, Color::WHITE, 255);
        assert_eq!(pm.pixel(0, 0).unwrap().alpha(), 255);
        assert_eq!(pm.pixel(1, 1).unwrap().alpha(), 0);
        assert_eq!(pm.pixel(6, 6).unwrap().alpha(), 255);
    }

    #[test]
    fn a_scaled_canvas_draws_in_units() {
        // The window's pixels 30..50 at 150 %: units 20..33.3.
        let mut pm = Pixmap::new(20, 20).unwrap();
        let mut c = Canvas::new(pm.as_mut(), Rect::new(30.0, 30.0, 20.0, 20.0), 1.5);
        assert!(c.sees(Rect::new(21.0, 21.0, 1.0, 1.0)));
        assert!(!c.sees(Rect::new(10.0, 10.0, 9.0, 9.0)));
        // Units 22..24 are pixels 33..36: 3..6 on this canvas.
        c.fill(Rect::new(22.0, 22.0, 2.0, 2.0), Color::WHITE);
        assert_eq!(pm.pixel(2, 2).unwrap().alpha(), 0);
        assert_eq!(pm.pixel(3, 3).unwrap().alpha(), 255);
        assert_eq!(pm.pixel(5, 5).unwrap().alpha(), 255);
        assert_eq!(pm.pixel(6, 6).unwrap().alpha(), 0);
    }

    #[test]
    fn a_cut_goes_back_where_it_came_from() {
        let mut pm = Pixmap::new(10, 10).unwrap();
        let mut c = Canvas::new(pm.as_mut(), Rect::new(0.0, 0.0, 10.0, 10.0), 1.0);
        let (mut part, at) = c.cut(Rect::new(4.0, 4.0, 20.0, 2.0)).unwrap();
        assert_eq!(at, Rect::new(4.0, 4.0, 6.0, 2.0));
        Canvas::new(part.as_mut(), at, 1.0).fill(Rect::new(0.0, 0.0, 99.0, 99.0), Color::WHITE);
        c.put(&part, at);
        assert_eq!(pm.pixel(4, 4).unwrap().alpha(), 255);
        assert_eq!(pm.pixel(9, 5).unwrap().alpha(), 255);
        assert_eq!(pm.pixel(3, 4).unwrap().alpha(), 0);
        assert_eq!(pm.pixel(4, 6).unwrap().alpha(), 0);
    }
}
