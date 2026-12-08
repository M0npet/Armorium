//! Rectangles and colours: the two value types everything else uses.

/// A rectangle in window pixels (x to the right, y down).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    /// Left edge.
    pub x: f32,
    /// Top edge.
    pub y: f32,
    /// Width.
    pub w: f32,
    /// Height.
    pub h: f32,
}

impl Rect {
    /// A rectangle from its top-left corner and size.
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    /// Right edge.
    pub fn right(&self) -> f32 {
        self.x + self.w
    }

    /// Bottom edge.
    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }

    /// Whether the point is inside.
    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && x < self.right() && y >= self.y && y < self.bottom()
    }

    /// Whether the two rectangles share any area.
    pub fn intersects(&self, o: &Self) -> bool {
        self.x < o.right() && o.x < self.right() && self.y < o.bottom() && o.y < self.bottom()
    }

    /// The shared area (empty when there is none).
    pub fn intersect(&self, o: &Self) -> Self {
        let x = self.x.max(o.x);
        let y = self.y.max(o.y);
        let r = self.right().min(o.right());
        let b = self.bottom().min(o.bottom());
        Self::new(x, y, (r - x).max(0.0), (b - y).max(0.0))
    }

    /// The smallest rectangle holding both.
    pub fn union(&self, o: &Self) -> Self {
        if self.is_empty() {
            return *o;
        }
        if o.is_empty() {
            return *self;
        }
        let x = self.x.min(o.x);
        let y = self.y.min(o.y);
        Self::new(
            x,
            y,
            self.right().max(o.right()) - x,
            self.bottom().max(o.bottom()) - y,
        )
    }

    /// No area.
    pub fn is_empty(&self) -> bool {
        self.w <= 0.0 || self.h <= 0.0
    }

    /// Shrunk by `d` on every side (grown when `d` is negative).
    pub fn inset(&self, d: f32) -> Self {
        Self::new(self.x + d, self.y + d, self.w - 2.0 * d, self.h - 2.0 * d)
    }

    /// Grown outwards to whole pixels.
    pub fn snap_out(&self) -> Self {
        let x = self.x.floor();
        let y = self.y.floor();
        Self::new(x, y, self.right().ceil() - x, self.bottom().ceil() - y)
    }

    /// Cuts `h` pixels off the top and returns them; `self` keeps the rest.
    pub fn take_top(&mut self, h: f32) -> Self {
        let top = Self::new(self.x, self.y, self.w, h);
        self.y += h;
        self.h -= h;
        top
    }

    /// Cuts `w` pixels off the left and returns them.
    pub fn take_left(&mut self, w: f32) -> Self {
        let left = Self::new(self.x, self.y, w, self.h);
        self.x += w;
        self.w -= w;
        left
    }

    /// Cuts `w` pixels off the right and returns them.
    pub fn take_right(&mut self, w: f32) -> Self {
        self.w -= w;
        Self::new(self.right(), self.y, w, self.h)
    }

    /// Cell `i` of `n` equal columns with `gap` between them.
    pub fn column(&self, i: usize, n: usize, gap: f32) -> Self {
        let w = (self.w - gap * (n as f32 - 1.0)) / n as f32;
        Self::new(self.x + i as f32 * (w + gap), self.y, w, self.h)
    }
}

/// A colour with straight (not premultiplied) alpha.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Color {
    /// Red.
    pub r: u8,
    /// Green.
    pub g: u8,
    /// Blue.
    pub b: u8,
    /// Opacity, 255 = solid.
    pub a: u8,
}

impl Color {
    /// Fully transparent.
    pub const NONE: Self = Self::rgba(0, 0, 0, 0);
    /// White.
    pub const WHITE: Self = Self::rgb(255, 255, 255);

    /// A solid colour.
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b, a: 255 }
    }

    /// A colour with opacity.
    pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }

    /// From `0xRRGGBB`.
    pub const fn hex(v: u32) -> Self {
        Self::rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
    }

    /// From `0xRRGGBBAA`.
    pub const fn hexa(v: u32) -> Self {
        Self::rgba((v >> 24) as u8, (v >> 16) as u8, (v >> 8) as u8, v as u8)
    }

    /// The same colour with opacity `a` (0.0-1.0).
    pub fn alpha(self, a: f32) -> Self {
        Self {
            a: (a.clamp(0.0, 1.0) * 255.0).round() as u8,
            ..self
        }
    }

    /// The same colour, `k` times as opaque.
    pub fn fade(self, k: f32) -> Self {
        self.alpha(f32::from(self.a) / 255.0 * k)
    }

    /// The colour `k` of the way from this one to `to` (0.0-1.0). A
    /// transparent end only lends its transparency, not its hue.
    pub fn mix(self, to: Self, k: f32) -> Self {
        let k = k.clamp(0.0, 1.0);
        let (wa, wb) = (f32::from(self.a) * (1.0 - k), f32::from(to.a) * k);
        let a = wa + wb;
        if a <= 0.0 {
            return Self::NONE;
        }
        let ch = |x: u8, y: u8| ((f32::from(x) * wa + f32::from(y) * wb) / a).round() as u8;
        Self {
            r: ch(self.r, to.r),
            g: ch(self.g, to.g),
            b: ch(self.b, to.b),
            a: a.round() as u8,
        }
    }

    /// From hue, saturation, value (each 0.0-1.0).
    pub fn hsv(h: f32, s: f32, v: f32) -> Self {
        let h = h.rem_euclid(1.0) * 6.0;
        let i = h.floor();
        let f = h - i;
        let (p, q, t) = (v * (1.0 - s), v * (1.0 - s * f), v * (1.0 - s * (1.0 - f)));
        let (r, g, b) = match i as u8 {
            0 => (v, t, p),
            1 => (q, v, p),
            2 => (p, v, t),
            3 => (p, q, v),
            4 => (t, p, v),
            _ => (v, p, q),
        };
        Self::rgb(
            (r * 255.0).round() as u8,
            (g * 255.0).round() as u8,
            (b * 255.0).round() as u8,
        )
    }

    /// Hue of the colour, 0.0-1.0 (0 for greys).
    pub fn hue(self) -> f32 {
        let (r, g, b) = (f32::from(self.r), f32::from(self.g), f32::from(self.b));
        let max = r.max(g).max(b);
        let d = max - r.min(g).min(b);
        if d <= 0.0 {
            return 0.0;
        }
        let h = if max == r {
            ((g - b) / d).rem_euclid(6.0)
        } else if max == g {
            (b - r) / d + 2.0
        } else {
            (r - g) / d + 4.0
        };
        h / 6.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rect_cuts_and_columns() {
        let mut r = Rect::new(0.0, 0.0, 100.0, 50.0);
        let top = r.take_top(10.0);
        assert_eq!(top, Rect::new(0.0, 0.0, 100.0, 10.0));
        assert_eq!(r, Rect::new(0.0, 10.0, 100.0, 40.0));
        let right = r.take_right(30.0);
        assert_eq!(right, Rect::new(70.0, 10.0, 30.0, 40.0));
        let c = Rect::new(0.0, 0.0, 108.0, 10.0).column(1, 5, 8.0);
        assert_eq!(c, Rect::new(23.2, 0.0, 15.2, 10.0));
    }

    #[test]
    fn rect_union_and_intersection() {
        let a = Rect::new(0.0, 0.0, 10.0, 10.0);
        let b = Rect::new(5.0, 5.0, 10.0, 10.0);
        assert_eq!(a.intersect(&b), Rect::new(5.0, 5.0, 5.0, 5.0));
        assert_eq!(a.union(&b), Rect::new(0.0, 0.0, 15.0, 15.0));
        assert!(!a.intersects(&Rect::new(10.0, 0.0, 5.0, 5.0)));
        assert_eq!(Rect::default().union(&b), b);
    }

    #[test]
    fn hue_round_trip() {
        for h in [0.0, 0.2, 0.5, 0.8] {
            assert!((Color::hsv(h, 1.0, 1.0).hue() - h).abs() < 0.01);
        }
        assert_eq!(Color::hex(0x00FF_8040), Color::rgb(255, 128, 64));
    }

    #[test]
    fn mix_keeps_the_hue_of_the_visible_end() {
        let red = Color::rgb(255, 0, 0);
        assert_eq!(Color::NONE.mix(red, 0.5), Color::rgba(255, 0, 0, 128));
        assert_eq!(red.mix(Color::rgb(0, 0, 255), 0.0), red);
        assert_eq!(red.mix(Color::rgb(0, 0, 255), 1.0), Color::rgb(0, 0, 255));
        assert_eq!(Color::NONE.mix(Color::NONE, 0.3), Color::NONE);
    }
}
