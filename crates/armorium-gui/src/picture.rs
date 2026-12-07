//! Your own picture of the headset in the Lighting preview, instead of the
//! drawn one. No code and no build: put the files in Armorium's folder,
//! `headset\` next to the settings (`%APPDATA%\Armorium\headset` on
//! Windows), and press Reload in Settings.
//!
//! - `headset.png`: the headset, square, transparent background (needed).
//! - `glow-l.png`, `glow-r.png`: same size, white where the left / right
//!   cup lights up; Armorium paints them in the zone colours (optional).
//! - `glow.txt`: soft halos over the logos (optional), lines like
//!   `left=0.25,0.72`, `right=0.75,0.72`, `size=0.42`, `strength=0.85`,
//!   `halos=on|off`. Positions are fractions of the picture (0..1).
//!   `area-l=x,y,w,h` and `area-r=…` say where in the masks the logos are
//!   (pixels); without them Armorium finds that out itself when it loads
//!   the picture. Only that part of a mask is drawn.
//! - `icon.png`: a square picture for the device in the sidebar
//!   (optional; without it the sidebar shows the headset above, small).
//!   `icon-glow.png`, same size, white where the logo is: painted in the
//!   left zone's colour (optional). Works without `headset.png` too.

use std::path::{Path, PathBuf};

/// Halos over the logos.
#[derive(Clone, Debug, PartialEq)]
pub struct Glow {
    /// Centre of the left cup's halo, as fractions of the picture.
    pub left: (f32, f32),
    /// Centre of the right cup's halo.
    pub right: (f32, f32),
    /// Halo diameter as a fraction of the picture width.
    pub size: f32,
    /// Halo brightness in its centre, 0..1.
    pub strength: f32,
    /// Show the halos. `None`: only when there are no masks.
    pub halos: Option<bool>,
    /// The lit part of `glow-l.png` (see [`lit_area`]), when given.
    pub area_l: Option<Area>,
    /// The lit part of `glow-r.png`, when given.
    pub area_r: Option<Area>,
}

/// A rectangle in a picture's pixels: x, y, width, height.
pub type Area = (u32, u32, u32, u32);

impl Default for Glow {
    fn default() -> Self {
        Self {
            left: (0.25, 0.72),
            right: (0.75, 0.72),
            size: 0.42,
            strength: 0.85,
            halos: None,
            area_l: None,
            area_r: None,
        }
    }
}

impl Glow {
    /// Reads `glow.txt`; lines it doesn't understand keep the defaults.
    pub fn parse(text: &str) -> Self {
        let mut g = Self::default();
        let unit = |s: &str| {
            s.trim()
                .parse::<f32>()
                .ok()
                .filter(|v| v.is_finite())
                .map(|v| v.clamp(0.0, 1.0))
        };
        let point = |s: &str| {
            let (x, y) = s.split_once(',')?;
            Some((unit(x)?, unit(y)?))
        };
        let area = |s: &str| -> Option<Area> {
            let v: Vec<u32> = s
                .split(',')
                .map(|n| n.trim().parse().ok())
                .collect::<Option<_>>()?;
            match v[..] {
                [x, y, w, h] if w > 0 && h > 0 => Some((x, y, w, h)),
                _ => None,
            }
        };
        for line in text.lines() {
            let Some((k, v)) = line.split_once('=') else {
                continue;
            };
            match k.trim() {
                "left" => g.left = point(v).unwrap_or(g.left),
                "right" => g.right = point(v).unwrap_or(g.right),
                "size" => g.size = unit(v).unwrap_or(g.size),
                "strength" => g.strength = unit(v).unwrap_or(g.strength),
                "area-l" => g.area_l = area(v).or(g.area_l),
                "area-r" => g.area_r = area(v).or(g.area_r),
                "halos" => match v.trim() {
                    "on" => g.halos = Some(true),
                    "off" => g.halos = Some(false),
                    _ => {}
                },
                _ => {}
            }
        }
        g
    }
}

/// The smallest rectangle around the pixels of `mask` that aren't fully
/// transparent, as `(x, y, width, height)` in the mask's pixels. Only that
/// part is drawn in the preview, so an animation frame repaints the logos
/// instead of the whole picture (see `MaskImage` in `ui/headset.slint`).
/// Reading the pixels costs a few MB while the app runs, so the built-in
/// picture names its areas in `glow.txt` instead.
/// `None` when the pixels can't be read or every pixel is transparent:
/// then the whole mask is drawn.
pub fn lit_area(mask: &slint::Image) -> Option<Area> {
    let pixels = mask.to_rgba8()?;
    let width = pixels.width() as usize;
    if width == 0 {
        return None;
    }
    let (mut x0, mut y0, mut x1, mut y1) = (usize::MAX, usize::MAX, 0, 0);
    for (y, row) in pixels.as_slice().chunks_exact(width).enumerate() {
        let Some(first) = row.iter().position(|p| p.a != 0) else {
            continue;
        };
        let last = row.iter().rposition(|p| p.a != 0).unwrap_or(first);
        x0 = x0.min(first);
        x1 = x1.max(last);
        y0 = y0.min(y);
        y1 = y;
    }
    if x0 == usize::MAX {
        return None;
    }
    let to = |v: usize| u32::try_from(v).ok();
    Some((to(x0)?, to(y0)?, to(x1 - x0 + 1)?, to(y1 - y0 + 1)?))
}

/// Halos of the built-in picture (`assets/headset/glow.txt`).
pub const BUILTIN_GLOW: &str = include_str!("../assets/headset/glow.txt");

/// The picture found in the folder.
pub struct Picture {
    /// `headset.png`.
    pub photo: slint::Image,
    /// `glow-l.png` and `glow-r.png`, when both are there.
    pub masks: Option<(slint::Image, slint::Image)>,
    /// From `glow.txt`.
    pub glow: Glow,
}

/// The folder with the picture files.
pub fn folder() -> Option<PathBuf> {
    Some(crate::settings::Settings::dir()?.join("headset"))
}

fn image(path: &Path) -> Result<slint::Image, String> {
    slint::Image::load_from_path(path).map_err(|_| {
        format!(
            "{} can't be read (use PNG)",
            path.file_name().unwrap_or_default().to_string_lossy()
        )
    })
}

/// Loads the picture. `Ok(None)`: there is no `headset.png`.
pub fn load(dir: &Path) -> Result<Option<Picture>, String> {
    let photo_path = dir.join("headset.png");
    if !photo_path.is_file() {
        return Ok(None);
    }
    let photo = image(&photo_path)?;
    let (l, r) = (dir.join("glow-l.png"), dir.join("glow-r.png"));
    let masks = match (l.is_file(), r.is_file()) {
        (true, true) => Some((image(&l)?, image(&r)?)),
        (false, false) => None,
        _ => return Err("put both glow-l.png and glow-r.png, or neither".into()),
    };
    let glow = std::fs::read_to_string(dir.join("glow.txt"))
        .map(|t| Glow::parse(&t))
        .unwrap_or_default();
    Ok(Some(Picture { photo, masks, glow }))
}

/// The sidebar picture: `icon.png` and its optional `icon-glow.png`.
pub struct Icon {
    /// `icon.png`.
    pub image: slint::Image,
    /// `icon-glow.png`, when it is there.
    pub glow: Option<slint::Image>,
}

/// Loads the sidebar picture. `Ok(None)`: there is no `icon.png`.
pub fn load_icon(dir: &Path) -> Result<Option<Icon>, String> {
    let path = dir.join("icon.png");
    if !path.is_file() {
        return Ok(None);
    }
    let glow = dir.join("icon-glow.png");
    Ok(Some(Icon {
        image: image(&path)?,
        glow: if glow.is_file() {
            Some(image(&glow)?)
        } else {
            None
        },
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glow_file() {
        let g = Glow::parse("left = 0.3, 0.7\nright=2,0.5\nsize=0.5\nhalos=off\nnoise\nstrength=x");
        assert_eq!(g.left, (0.3, 0.7));
        assert_eq!(g.right, (1.0, 0.5));
        assert_eq!(g.size, 0.5);
        assert_eq!(g.strength, 0.85);
        assert_eq!(g.halos, Some(false));
        assert_eq!(Glow::parse(""), Glow::default());
        let a = Glow::parse("area-l=1, 2,3,4\narea-r=1,2,0,4");
        assert_eq!((a.area_l, a.area_r), (Some((1, 2, 3, 4)), None));
        let b = Glow::parse(BUILTIN_GLOW);
        assert!(b.area_l.is_some() && b.area_r.is_some());
    }

    #[test]
    fn lit_area_is_the_box_around_visible_pixels() {
        use slint::{Rgba8Pixel, SharedPixelBuffer};
        let mut buf = SharedPixelBuffer::<Rgba8Pixel>::new(8, 6);
        let w = buf.width() as usize;
        for (x, y) in [(2, 1), (5, 4), (3, 2)] {
            buf.make_mut_slice()[y * w + x] = Rgba8Pixel::new(255, 255, 255, 40);
        }
        assert_eq!(lit_area(&slint::Image::from_rgba8(buf)), Some((2, 1, 4, 4)));
        let empty = SharedPixelBuffer::<Rgba8Pixel>::new(4, 4);
        assert_eq!(lit_area(&slint::Image::from_rgba8(empty)), None);
    }

    #[test]
    fn missing_or_half_files() {
        let dir = std::env::temp_dir().join(format!("armorium-pic-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert!(matches!(load(&dir), Ok(None)));
        std::fs::write(dir.join("headset.png"), b"not a png").unwrap();
        assert!(load(&dir).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
