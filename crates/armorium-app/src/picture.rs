//! The headset in the Lighting preview and in the sidebar: the built-in
//! picture, or your own. No code and no build: put the files in Armorium's
//! folder, `headset\` next to the settings (`%APPDATA%\Armorium\headset` on
//! Windows), and press Reload in Settings.
//!
//! - `headset.png`: the headset, transparent background (needed).
//! - `glow-l.png`, `glow-r.png`: same size, white where the left / right
//!   cup lights up; Armorium paints them in the zone colours (optional).
//! - `glow.txt`: soft halos over the logos (optional), lines like
//!   `left=0.25,0.72`, `right=0.75,0.72`, `size=0.42`, `strength=0.85`,
//!   `halos=on|off`. Positions are fractions of the picture (0..1).
//!   `area-l=x,y,w,h` and `area-r=…` say where in the masks the logos are
//!   (pixels); without them Armorium finds that out when it loads them.
//! - `icon.png`: a square picture for the sidebar (optional), with
//!   `icon-glow.png`, same size, white where the logo is, painted in the
//!   left zone's colour (optional). Works without `headset.png` too.

use std::path::{Path, PathBuf};

use armorium_ui::{Image, Rect};

/// The masks that light up, and where in them the logos are.
pub struct Masks {
    pub left: Image,
    pub right: Image,
    /// The lit part of each, in the mask's own pixels: only that is drawn.
    pub area_l: Rect,
    pub area_r: Rect,
}

/// Halos over the logos.
#[derive(Clone, Debug, PartialEq)]
pub struct Halos {
    /// Centre of the left cup's halo, as fractions of the picture.
    pub left: (f32, f32),
    /// Centre of the right cup's halo.
    pub right: (f32, f32),
    /// Diameter as a fraction of the picture's width.
    pub size: f32,
    /// Brightness in the centre, 0..1.
    pub strength: f32,
}

/// The pictures the window draws.
pub struct Headset {
    /// The headset.
    pub photo: Image,
    pub masks: Option<Masks>,
    pub halos: Option<Halos>,
    /// The sidebar picture, and the part of it that lights up.
    pub icon: Image,
    pub icon_glow: Option<Image>,
}

/// Which picture is shown, for Settings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    Builtin,
    Yours,
    /// Yours is there but can't be used: why.
    Broken(String),
}

/// What `glow.txt` says.
#[derive(Clone, Debug, PartialEq)]
struct Glow {
    halos: Halos,
    /// Show the halos. `None`: only when there are no masks.
    on: Option<bool>,
    area_l: Option<Rect>,
    area_r: Option<Rect>,
}

impl Default for Glow {
    fn default() -> Self {
        Self {
            halos: Halos {
                left: (0.25, 0.72),
                right: (0.75, 0.72),
                size: 0.42,
                strength: 0.85,
            },
            on: None,
            area_l: None,
            area_r: None,
        }
    }
}

impl Glow {
    /// Reads `glow.txt`; lines it doesn't understand keep the defaults.
    fn parse(text: &str) -> Self {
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
        let area = |s: &str| {
            let v: Vec<u32> = s
                .split(',')
                .map(|n| n.trim().parse().ok())
                .collect::<Option<_>>()?;
            match v[..] {
                [x, y, w, h] if w > 0 && h > 0 => {
                    Some(Rect::new(x as f32, y as f32, w as f32, h as f32))
                }
                _ => None,
            }
        };
        let h = &mut g.halos;
        for line in text.lines() {
            let Some((k, v)) = line.split_once('=') else {
                continue;
            };
            match k.trim() {
                "left" => h.left = point(v).unwrap_or(h.left),
                "right" => h.right = point(v).unwrap_or(h.right),
                "size" => h.size = unit(v).unwrap_or(h.size),
                "strength" => h.strength = unit(v).unwrap_or(h.strength),
                "area-l" => g.area_l = area(v).or(g.area_l),
                "area-r" => g.area_r = area(v).or(g.area_r),
                "halos" => match v.trim() {
                    "on" => g.on = Some(true),
                    "off" => g.on = Some(false),
                    _ => {}
                },
                _ => {}
            }
        }
        g
    }

    /// The halos to draw, with or without masks.
    fn halos(&self, masks: bool) -> Option<Halos> {
        self.on.unwrap_or(!masks).then(|| self.halos.clone())
    }
}

/// The masks with their lit parts: from `glow.txt`, else found in them.
fn masks(left: Image, right: Image, glow: &Glow) -> Masks {
    let area = |img: &Image, given: Option<Rect>| {
        given.or_else(|| img.lit_area()).unwrap_or_else(|| {
            let (w, h) = img.size();
            Rect::new(0.0, 0.0, w, h)
        })
    };
    Masks {
        area_l: area(&left, glow.area_l),
        area_r: area(&right, glow.area_r),
        left,
        right,
    }
}

/// The picture built into the app.
///
/// # Errors
///
/// A built-in file that isn't a PNG (a broken build).
pub fn builtin() -> Result<Headset, String> {
    let glow = Glow::parse(include_str!("../../armorium-gui/assets/headset/glow.txt"));
    let png = Image::from_png;
    let left = png(include_bytes!(
        "../../armorium-gui/assets/headset/glow-l.png"
    ))?;
    let right = png(include_bytes!(
        "../../armorium-gui/assets/headset/glow-r.png"
    ))?;
    Ok(Headset {
        photo: png(include_bytes!(
            "../../armorium-gui/assets/headset/headset.png"
        ))?,
        halos: glow.halos(true),
        masks: Some(masks(left, right, &glow)),
        icon: png(include_bytes!("../../armorium-gui/assets/headset/icon.png"))?,
        icon_glow: Some(png(include_bytes!(
            "../../armorium-gui/assets/headset/icon-glow.png"
        ))?),
    })
}

/// The folder with your picture's files.
pub fn folder() -> Option<PathBuf> {
    Some(crate::settings::Settings::dir()?.join("headset"))
}

/// Reads a PNG file.
fn image(path: &Path) -> Result<Image, String> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let bytes = std::fs::read(path).map_err(|e| format!("{name}: {e}"))?;
    Image::from_png(&bytes).map_err(|_| format!("{name} can't be read (use PNG)"))
}

/// Your picture from `dir` over `base` (the built-in one): the headset
/// when `headset.png` is there, the sidebar picture when `icon.png` is.
/// A broken icon keeps the built-in one; what Settings shows is about the
/// headset.
pub fn load_from(dir: &Path, mut base: Headset) -> (Headset, Source) {
    if let Ok(icon) = image(&dir.join("icon.png")) {
        let glow = dir.join("icon-glow.png");
        base.icon_glow = image(&glow).ok();
        base.icon = icon;
    }
    let photo_path = dir.join("headset.png");
    if !photo_path.is_file() {
        return (base, Source::Builtin);
    }
    let yours = || -> Result<(Image, Option<Masks>, Option<Halos>), String> {
        let photo = image(&photo_path)?;
        let glow = std::fs::read_to_string(dir.join("glow.txt"))
            .map(|t| Glow::parse(&t))
            .unwrap_or_default();
        let (l, r) = (dir.join("glow-l.png"), dir.join("glow-r.png"));
        let masks = match (l.is_file(), r.is_file()) {
            (true, true) => Some(masks(image(&l)?, image(&r)?, &glow)),
            (false, false) => None,
            _ => return Err("put both glow-l.png and glow-r.png, or neither".into()),
        };
        let halos = glow.halos(masks.is_some());
        Ok((photo, masks, halos))
    };
    match yours() {
        Ok((photo, masks, halos)) => {
            base.photo = photo;
            base.masks = masks;
            base.halos = halos;
            (base, Source::Yours)
        }
        Err(e) => (base, Source::Broken(e)),
    }
}

/// The picture to show: yours if there is one that loads, else the
/// built-in one.
///
/// # Errors
///
/// See [`builtin`].
pub fn load() -> Result<(Headset, Source), String> {
    let base = builtin()?;
    Ok(match folder() {
        Some(dir) => load_from(&dir, base),
        None => (base, Source::Builtin),
    })
}

/// Makes the folder and shows it in the file manager.
pub fn open_folder() {
    let Some(dir) = folder() else { return };
    let _ = std::fs::create_dir_all(&dir);
    let opener = if cfg!(windows) {
        "explorer.exe"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    let _ = std::process::Command::new(opener).arg(&dir).spawn();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glow_file() {
        let g = Glow::parse("left = 0.3, 0.7\nright=2,0.5\nsize=0.5\nhalos=off\nnoise\nstrength=x");
        assert_eq!(g.halos.left, (0.3, 0.7));
        assert_eq!(g.halos.right, (1.0, 0.5));
        assert_eq!(g.halos.size, 0.5);
        assert_eq!(g.halos.strength, 0.85);
        assert_eq!(g.on, Some(false));
        assert_eq!(Glow::parse(""), Glow::default());
        let a = Glow::parse("area-l=1, 2,3,4\narea-r=1,2,0,4");
        assert_eq!(a.area_l, Some(Rect::new(1.0, 2.0, 3.0, 4.0)));
        assert_eq!(a.area_r, None);
        // Halos by default only without masks.
        assert!(Glow::default().halos(false).is_some());
        assert!(Glow::default().halos(true).is_none());
    }

    #[test]
    fn your_picture_over_the_builtin_one() {
        let dir = std::env::temp_dir().join(format!("armorium-pic-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // Nothing there: the built-in picture.
        let (_, s) = load_from(&dir, builtin().unwrap());
        assert_eq!(s, Source::Builtin);
        // Not a PNG: the built-in picture, and why.
        std::fs::write(dir.join("headset.png"), b"not a png").unwrap();
        let (h, s) = load_from(&dir, builtin().unwrap());
        assert!(matches!(s, Source::Broken(e) if e.contains("headset.png")));
        assert!(h.masks.is_some());
        // A real one without masks: yours, with halos.
        let png = include_bytes!("../../armorium-gui/assets/headset/icon.png");
        std::fs::write(dir.join("headset.png"), png).unwrap();
        let (h, s) = load_from(&dir, builtin().unwrap());
        assert_eq!(s, Source::Yours);
        assert!(h.masks.is_none() && h.halos.is_some());
        // Only one mask: refused.
        std::fs::write(dir.join("glow-l.png"), png).unwrap();
        let (_, s) = load_from(&dir, builtin().unwrap());
        assert!(matches!(s, Source::Broken(e) if e.contains("glow-r.png")));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
