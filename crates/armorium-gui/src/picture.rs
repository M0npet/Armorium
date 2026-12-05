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
}

impl Default for Glow {
    fn default() -> Self {
        Self {
            left: (0.25, 0.72),
            right: (0.75, 0.72),
            size: 0.42,
            strength: 0.85,
            halos: None,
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
        for line in text.lines() {
            let Some((k, v)) = line.split_once('=') else {
                continue;
            };
            match k.trim() {
                "left" => g.left = point(v).unwrap_or(g.left),
                "right" => g.right = point(v).unwrap_or(g.right),
                "size" => g.size = unit(v).unwrap_or(g.size),
                "strength" => g.strength = unit(v).unwrap_or(g.strength),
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
