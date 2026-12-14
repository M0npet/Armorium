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
    FillRule, GradientStop, LineCap, LinearGradient, Paint, PathBuilder, Pixmap, PixmapMut, Point,
    RadialGradient, Shader, SpreadMode, Stroke, Transform,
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
    scaled: RefCell<Option<Scaled>>,
}

/// A scaled copy of an [`Image`].
struct Scaled {
    /// The size the whole picture was scaled to.
    size: (u32, u32),
    /// The part of that which was made.
    part: Rect,
    pm: Pixmap,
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

    /// A picture from straight (not premultiplied) RGBA pixels, top row
    /// first: an icon taken from a program, say.
    ///
    /// # Errors
    ///
    /// When the size is zero or `rgba` isn't `w * h * 4` bytes.
    pub fn from_rgba(w: u32, h: u32, rgba: &[u8]) -> Result<Self, String> {
        let mut src = Pixmap::new(w, h).ok_or("empty picture")?;
        if rgba.len() != src.data().len() {
            return Err(format!("{} bytes for {w}x{h} pixels", rgba.len()));
        }
        let (pixels, _) = src.data_mut().as_chunks_mut::<4>();
        let (given, _) = rgba.as_chunks::<4>();
        for (to, from) in pixels.iter_mut().zip(given) {
            let a = u16::from(from[3]);
            let pre = |c: u8| ((u16::from(c) * a + 127) / 255) as u8;
            to.copy_from_slice(&[pre(from[0]), pre(from[1]), pre(from[2]), from[3]]);
        }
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

    /// The smallest box around the pixels that aren't fully transparent,
    /// in the picture's own pixels; `None` when every pixel is. For a mask
    /// it is the `part` that [`Canvas::mask`] has to look at.
    pub fn lit_area(&self) -> Option<Rect> {
        let width = self.src.width() as usize;
        let (mut x0, mut y0, mut x1, mut y1) = (usize::MAX, usize::MAX, 0, 0);
        for (y, row) in self.src.pixels().chunks_exact(width.max(1)).enumerate() {
            let Some(first) = row.iter().position(|p| p.alpha() != 0) else {
                continue;
            };
            let last = row.iter().rposition(|p| p.alpha() != 0).unwrap_or(first);
            x0 = x0.min(first);
            x1 = x1.max(last);
            y0 = y0.min(y);
            y1 = y;
        }
        (x0 != usize::MAX).then(|| {
            Rect::new(
                x0 as f32,
                y0 as f32,
                (x1 - x0 + 1) as f32,
                (y1 - y0 + 1) as f32,
            )
        })
    }

    /// Runs `f` with the `part` (whole pixels) of the picture scaled to
    /// `w` x `h` pixels. Only that part is made.
    fn with_scaled<R>(
        &self,
        (w, h): (u32, u32),
        part: Rect,
        f: impl FnOnce(&Pixmap) -> R,
    ) -> Option<R> {
        let mut slot = self.scaled.borrow_mut();
        let fresh = slot
            .as_ref()
            .is_some_and(|s| s.size == (w, h) && s.part == part);
        if !fresh {
            let (sw, sh) = (self.src.width() as f32, self.src.height() as f32);
            let (kx, ky) = (sw / w as f32, sh / h as f32);
            let mut from = Rect::new(part.x * kx, part.y * ky, part.w * kx, part.h * ky);
            // Work on the part alone (with a margin for the filtering).
            let near = from.inset(-2.0).snap_out();
            let near = near.intersect(&Rect::new(0.0, 0.0, sw, sh));
            let mut small = None;
            if near.w < sw || near.h < sh {
                small = Some(crop(&self.src, near)?);
                (from.x, from.y) = (from.x - near.x, from.y - near.y);
            }
            // Halve first while the picture is more than twice too big:
            // bilinear filtering alone would skip pixels and look jagged.
            while from.w >= part.w * 2.0 && from.h >= part.h * 2.0 {
                let src = small.as_ref().unwrap_or(&self.src);
                let (hw, hh) = (src.width() / 2, src.height() / 2);
                let even = Rect::new(0.0, 0.0, (hw * 2) as f32, (hh * 2) as f32);
                small = Some(stretch(src, even, hw.max(1), hh.max(1))?);
                from = to_px(from, 0.5);
            }
            let src = small.as_ref().unwrap_or(&self.src);
            let pm = stretch(src, from, part.w as u32, part.h as u32)?;
            let size = (w, h);
            *slot = Some(Scaled { size, part, pm });
        }
        slot.as_ref().map(|s| f(&s.pm))
    }
}

/// A copy of the part `r` (whole pixels, inside the picture) of `src`.
fn crop(src: &Pixmap, r: Rect) -> Option<Pixmap> {
    let mut out = Pixmap::new(r.w as u32, r.h as u32)?;
    let stride = src.width() as usize * 4;
    let n = r.w as usize * 4;
    let rows = src.data().chunks_exact(stride).skip(r.y as usize);
    for (line, row) in out.data_mut().chunks_exact_mut(n).zip(rows) {
        line.copy_from_slice(&row[r.x as usize * 4..][..n]);
    }
    Some(out)
}

/// The part `from` of `src` (in its pixels, fractions allowed) stretched
/// to `w` x `h` pixels, smoothly (bilinear). Much quicker than drawing
/// through a transform, which matters while the window is being resized.
fn stretch(src: &Pixmap, from: Rect, w: u32, h: u32) -> Option<Pixmap> {
    /// Where an output row or column lies in the source: the two source
    /// pixels around it and the second one's weight out of 256.
    fn taps(n: u32, start: f32, span: f32, len: u32) -> Vec<(usize, usize, u32)> {
        // Never outside the part: its first pixel, and the last one that
        // lies wholly inside it.
        let first = start.floor().max(0.0);
        let last = ((((start + span).floor() as u32).clamp(1, len) - 1) as f32).max(first);
        (0..n)
            .map(|i| {
                let at = (start + (i as f32 + 0.5) * span / n as f32 - 0.5).clamp(first, last);
                let a = at.floor() as u32;
                let k = ((at - a as f32) * 256.0) as u32;
                (a as usize, (a + 1).min(last as u32) as usize, k)
            })
            .collect()
    }
    /// One RGBA pixel as a number.
    fn load(row: &[u8], x: usize) -> u32 {
        u32::from_le_bytes([row[x * 4], row[x * 4 + 1], row[x * 4 + 2], row[x * 4 + 3]])
    }
    /// `k`/256 of the way from pixel `a` to pixel `b`, two channels at a
    /// time.
    fn mix(a: u32, b: u32, k: u32) -> u32 {
        const M: u32 = 0x00FF_00FF;
        let lo = ((a & M) * (256 - k) + (b & M) * k) >> 8 & M;
        let hi = ((a >> 8 & M) * (256 - k) + (b >> 8 & M) * k) & !M;
        lo | hi
    }
    let mut out = Pixmap::new(w, h)?;
    let xs = taps(w, from.x, from.w, src.width());
    let ys = taps(h, from.y, from.h, src.height());
    // Across first (every source row that is looked at), then down: the
    // second pass touches each output pixel once, in order.
    let first = ys.first().map_or(0, |y| y.0);
    let rows = ys.last().map_or(0, |y| y.1 + 1) - first;
    let width = w as usize;
    let mut wide = vec![0u32; rows * width];
    let stride = src.width() as usize * 4;
    let source = src.data().chunks_exact(stride).skip(first);
    for (line, row) in wide.chunks_exact_mut(width).zip(source) {
        for (o, &(x0, x1, kx)) in line.iter_mut().zip(&xs) {
            *o = mix(load(row, x0), load(row, x1), kx);
        }
    }
    let lines = out.data_mut().chunks_exact_mut(width * 4);
    for (line, &(y0, y1, ky)) in lines.zip(&ys) {
        let (y0, y1) = (y0 - first, y1 - first);
        let top = &wide[y0 * width..(y0 + 1) * width];
        let bottom = &wide[y1 * width..(y1 + 1) * width];
        let pixels = line.as_chunks_mut::<4>().0;
        for ((px, &t), &u) in pixels.iter_mut().zip(top).zip(bottom) {
            *px = mix(t, u, ky).to_le_bytes();
        }
    }
    Some(out)
}

/// Lays `src` over `dst` with its corner at (`x`, `y`): plain source-over
/// of premultiplied pixels, several times quicker than tiny-skia's general
/// path, and full-window pictures go through here on every frame.
fn blit(dst: &mut PixmapMut<'_>, x: i32, y: i32, src: &Pixmap) {
    const M: u32 = 0x00FF_00FF;
    /// Two channels of `d` times `k`/255, rounded.
    fn scale(d: u32, k: u32) -> u32 {
        let t = (d & M) * k + 0x0080_0080;
        ((t + (t >> 8 & M)) >> 8) & M
    }
    let (dw, dh) = (dst.width() as i32, dst.height() as i32);
    let (sw, sh) = (src.width() as i32, src.height() as i32);
    // The part of `src` that lands on `dst`.
    let (x0, y0) = ((-x).max(0), (-y).max(0));
    let (x1, y1) = (sw.min(dw - x), sh.min(dh - y));
    if x0 >= x1 || y0 >= y1 {
        return;
    }
    let n = (x1 - x0) as usize * 4;
    let from = src.data();
    let to = dst.data_mut();
    for row in y0..y1 {
        let s = (row * sw + x0) as usize * 4;
        let d = ((row + y) * dw + x0 + x) as usize * 4;
        let under = to[d..d + n].as_chunks_mut::<4>().0;
        let over = from[s..s + n].as_chunks::<4>().0;
        for (o, i) in under.iter_mut().zip(over) {
            match i[3] {
                0 => {}
                255 => *o = *i,
                a => {
                    let k = 255 - u32::from(a);
                    let (u, v) = (u32::from_le_bytes(*o), u32::from_le_bytes(*i));
                    *o = (v + (scale(u, k) | scale(u >> 8, k) << 8)).to_le_bytes();
                }
            }
        }
    }
}

/// How much smaller than the window a soft layer is drawn.
const SOFT: f32 = 0.25;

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
        self.layer_at(layer, r, key, 1.0, draw);
    }

    /// [`Canvas::layer`] for drawings without sharp edges inside (glows,
    /// plain fills): drawn at a quarter of the size and stretched, which
    /// takes a fraction of the time. Use it for what fills the window and
    /// must be drawn again at every step of a resize.
    pub fn soft_layer(
        &mut self,
        layer: &mut Layer,
        r: Rect,
        key: u64,
        draw: impl FnOnce(&mut Canvas<'_>),
    ) {
        self.layer_at(layer, r, key, SOFT, draw);
    }

    fn layer_at(
        &mut self,
        layer: &mut Layer,
        r: Rect,
        key: u64,
        detail: f32,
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
            // The small picture's corner may fall between pixels: nothing
            // sharp is drawn on it.
            let small = to_px(r, detail);
            let Some(mut pm) = Pixmap::new(small.w.ceil() as u32, small.h.ceil() as u32) else {
                return;
            };
            draw(&mut Canvas::new(pm.as_mut(), small, self.scale * detail));
            if detail != 1.0 {
                let Some(big) = stretch(
                    &pm,
                    Rect::new(0.0, 0.0, small.w, small.h),
                    r.w as u32,
                    r.h as u32,
                ) else {
                    return;
                };
                pm = big;
            }
            layer.kept = Some((key, r, pm));
        }
        if !visible {
            return;
        }
        if let Some((_, _, pm)) = &layer.kept {
            let (x, y) = ((r.x - self.px.x) as i32, (r.y - self.px.y) as i32);
            blit(&mut self.pm, x, y, pm);
        }
    }

    /// A soft shadow under the rounded rectangle `r`: `c` at its edge,
    /// fading out over `blur`, a third of it lower than the shape. Draw it
    /// before the shape; it reaches [`Canvas::shadow_bounds`].
    pub fn shadow(&mut self, r: Rect, radius: f32, blur: f32, c: Color) {
        const STEPS: u8 = 10;
        if !self.sees(Self::shadow_bounds(r, blur)) {
            return;
        }
        let r = Rect::new(r.x, r.y + blur / 3.0, r.w, r.h);
        // Rings, the widest first; where they overlap the shadow darkens.
        let ring = c.fade(1.0 / f32::from(STEPS));
        for i in (1..=STEPS).rev() {
            let grow = blur * f32::from(i) / f32::from(STEPS);
            let g = Rect::new(r.x - grow, r.y - grow, r.w + 2.0 * grow, r.h + 2.0 * grow);
            self.round(g, radius + grow, ring, Color::NONE, 0.0);
        }
    }

    /// What [`Canvas::shadow`] of `r` with `blur` covers.
    pub fn shadow_bounds(r: Rect, blur: f32) -> Rect {
        Rect::new(
            r.x - blur,
            r.y - blur * 2.0 / 3.0,
            r.w + 2.0 * blur,
            r.h + 2.0 * blur,
        )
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
        let all = Rect::new(0.0, 0.0, r.w, r.h);
        img.with_scaled((r.w as u32, r.h as u32), all, |scaled| {
            blit(pm, x, y, scaled);
        });
    }

    /// A white-on-transparent mask stretched to `r` and painted in `c`.
    /// Only the mask's `part` (in the mask file's own pixels) is looked at:
    /// pass the box around its lit pixels to keep this cheap.
    pub fn mask(&mut self, img: &Image, r: Rect, part: Rect, c: Color) {
        let r = to_px(r, self.scale).snap_out();
        let (iw, ih) = img.size();
        // The lit part on the window, whole; and what of it shows now.
        let lit = Rect::new(
            r.x + part.x / iw * r.w,
            r.y + part.y / ih * r.h,
            part.w / iw * r.w,
            part.h / ih * r.h,
        )
        .snap_out()
        .intersect(&r);
        let seen = lit.intersect(&self.px);
        if seen.is_empty() || c.a == 0 {
            return;
        }
        let (ox, oy) = (self.px.x, self.px.y);
        let stride = self.pm.width() as usize * 4;
        let out = self.pm.data_mut();
        let within = Rect::new(lit.x - r.x, lit.y - r.y, lit.w, lit.h);
        img.with_scaled((r.w as u32, r.h as u32), within, |scaled| {
            let src = scaled.data();
            let src_stride = scaled.width() as usize * 4;
            for y in seen.y as usize..seen.bottom() as usize {
                for x in seen.x as usize..seen.right() as usize {
                    let s = (y - lit.y as usize) * src_stride + (x - lit.x as usize) * 4;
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
    fn lit_area_is_the_box_around_visible_pixels() {
        let mut pm = Pixmap::new(8, 6).unwrap();
        let w = pm.width() as usize;
        for (x, y) in [(2, 1), (5, 4), (3, 2)] {
            pm.pixels_mut()[y * w + x] =
                tiny_skia::PremultipliedColorU8::from_rgba(40, 40, 40, 40).unwrap();
        }
        let img = Image::from_png(&pm.encode_png().unwrap()).unwrap();
        assert_eq!(img.lit_area(), Some(Rect::new(2.0, 1.0, 4.0, 4.0)));
        let empty = Image::from_png(&Pixmap::new(3, 3).unwrap().encode_png().unwrap()).unwrap();
        assert_eq!(empty.lit_area(), None);
    }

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

    #[test]
    fn stretching_keeps_flat_colour_and_follows_the_part() {
        // Left half red, right half blue, 8x4.
        let mut pm = Pixmap::new(8, 4).unwrap();
        for (i, px) in pm.data_mut().as_chunks_mut::<4>().0.iter_mut().enumerate() {
            *px = if i % 8 < 4 {
                [255, 0, 0, 255]
            } else {
                [0, 0, 255, 255]
            };
        }
        let all = Rect::new(0.0, 0.0, 8.0, 4.0);
        let big = stretch(&pm, all, 16, 8).unwrap();
        assert_eq!(big.pixel(0, 0).unwrap().red(), 255);
        assert_eq!(big.pixel(15, 7).unwrap().blue(), 255);
        let half = stretch(&pm, all, 4, 2).unwrap();
        assert_eq!(half.pixel(1, 1).unwrap().red(), 255);
        assert_eq!(half.pixel(2, 0).unwrap().blue(), 255);
        // Only the blue half.
        let right = stretch(&pm, Rect::new(4.0, 0.0, 4.0, 4.0), 6, 6).unwrap();
        assert!(right
            .pixels()
            .iter()
            .all(|p| p.blue() == 255 && p.red() == 0));
    }

    #[test]
    fn blitting_blends_and_clips() {
        let mut under = Pixmap::new(4, 4).unwrap();
        under.fill(tiny_skia::Color::WHITE);
        let mut over = Pixmap::new(4, 4).unwrap();
        // Half-opaque black (premultiplied), and one clear pixel.
        over.fill(tiny_skia::Color::from_rgba8(0, 0, 0, 128));
        over.data_mut()[..4].copy_from_slice(&[0, 0, 0, 0]);
        blit(&mut under.as_mut(), 2, -1, &over);
        assert_eq!(under.pixel(0, 0).unwrap().red(), 255); // not covered
        assert_eq!(under.pixel(3, 3).unwrap().red(), 255); // below the picture
        assert_eq!(under.pixel(3, 0).unwrap().red(), 127);
        assert_eq!(under.pixel(3, 0).unwrap().alpha(), 255);
    }
}
