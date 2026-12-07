//! The window itself: language, the headset picture, the backdrop
//! (Acrylic / Mica / Solid on Windows), the custom title bar, and showing
//! or hiding the window.

use crate::app::{save_settings, App};
#[cfg(windows)]
use crate::app::{toast, Toast};
use crate::desktop::{sync_tray, to_tray};
use crate::lighting::show_music_outputs;
use crate::picture;
use crate::settings::{Backdrop, Language};
use crate::ui::{AppWindow, BuiltinHeadset, BuiltinIcon, HeadsetPicture, MaskArea, Theme};
use slint::{ComponentHandle, Timer};
use std::rc::Rc;
use std::time::Duration;

/// The language from Settings, and switching it from the window.
pub(crate) fn language(ui: &AppWindow, app: &Rc<App>) {
    let lang = app.settings.borrow().language;
    ui.set_language(lang.index());
    // With "System" Slint has already picked the system language at start.
    if lang != Language::System {
        select_language(lang);
    }
    ui.on_language_changed({
        let (weak, app) = (ui.as_weak(), app.clone());
        move |index| {
            let Some(ui) = weak.upgrade() else { return };
            let lang = Language::from_index(index);
            select_language(lang);
            sync_tray(&ui);
            show_music_outputs(&ui, &app);
            app.settings.borrow_mut().language = lang;
            save_settings(&ui, &app);
        }
    });
}

/// Switches the bundled translation; the window updates at once.
pub(crate) fn select_language(lang: Language) {
    let code = match lang {
        Language::System => sys_locale::get_locale()
            .map(|l| {
                l.split(['-', '_', '.', '@'])
                    .next()
                    .unwrap_or("")
                    .to_string()
            })
            .unwrap_or_default(),
        l => l.code().to_string(),
    };
    // A language we don't have falls back to English.
    if slint::select_bundled_translation(&code).is_err() {
        let _ = slint::select_bundled_translation("en");
    }
}

/// Your own headset picture (see [`picture`]): loaded at start and on
/// Reload; Open folder creates and shows the folder.
pub(crate) fn headset_picture(ui: &AppWindow) {
    let load = {
        let weak = ui.as_weak();
        move || {
            let Some(ui) = weak.upgrade() else { return };
            let g = ui.global::<HeadsetPicture>();
            // The built-in picture, unless yours loads.
            let builtin = |g: &HeadsetPicture| {
                let b = ui.global::<BuiltinHeadset>();
                g.set_photo(b.get_photo());
                g.set_masks(true);
                let gl = picture::Glow::parse(picture::BUILTIN_GLOW);
                set_masks(g, b.get_mask_l(), b.get_mask_r(), &gl);
                g.set_halos(gl.halos.unwrap_or(false));
                g.set_l_x(gl.left.0);
                g.set_l_y(gl.left.1);
                g.set_r_x(gl.right.0);
                g.set_r_y(gl.right.1);
                g.set_size(gl.size);
                g.set_strength(gl.strength);
            };
            let Some(dir) = picture::folder() else {
                builtin(&g);
                builtin_icon(&ui, &g);
                g.set_status(3);
                return;
            };
            match picture::load_icon(&dir) {
                Ok(Some(icon)) => {
                    g.set_has_icon_glow(icon.glow.is_some());
                    if let Some(glow) = icon.glow {
                        g.set_icon_glow(glow);
                    }
                    g.set_icon(icon.image);
                    g.set_has_icon(true);
                }
                // No icon of yours (or a broken one): the built-in one if
                // the repository has it, else the small picture. The
                // headset picture's own errors are what Settings shows.
                Ok(None) | Err(_) => builtin_icon(&ui, &g),
            }
            g.set_folder(dir.display().to_string().into());
            match picture::load(&dir) {
                Ok(None) => {
                    builtin(&g);
                    g.set_status(3);
                }
                Ok(Some(p)) => {
                    g.set_photo(p.photo);
                    g.set_masks(p.masks.is_some());
                    let gl = p.glow;
                    if let Some((l, r)) = p.masks {
                        set_masks(&g, l, r, &gl);
                    }
                    g.set_halos(gl.halos.unwrap_or_else(|| !g.get_masks()));
                    g.set_l_x(gl.left.0);
                    g.set_l_y(gl.left.1);
                    g.set_r_x(gl.right.0);
                    g.set_r_y(gl.right.1);
                    g.set_size(gl.size);
                    g.set_strength(gl.strength);
                    g.set_status(1);
                }
                Err(e) => {
                    builtin(&g);
                    g.set_error(e.into());
                    g.set_status(2);
                }
            }
        }
    };
    load();
    ui.on_picture_reload(load);
    ui.on_picture_open_folder(|| {
        let Some(dir) = picture::folder() else { return };
        let _ = std::fs::create_dir_all(&dir);
        let opener = if cfg!(windows) {
            "explorer.exe"
        } else if cfg!(target_os = "macos") {
            "open"
        } else {
            "xdg-open"
        };
        let _ = std::process::Command::new(opener).arg(&dir).spawn();
    });
}

/// The sidebar picture built into the app (`assets/headset/icon.png`), when
/// there is one.
fn builtin_icon(ui: &AppWindow, g: &HeadsetPicture) {
    let b = ui.global::<BuiltinIcon>();
    g.set_has_icon(b.get_present());
    g.set_has_icon_glow(b.get_has_glow());
    g.set_icon(b.get_icon());
    g.set_icon_glow(b.get_glow());
}

/// Shows the glow masks; only their lit part is drawn (from `glow.txt`, or
/// found in the pixels).
fn set_masks(g: &HeadsetPicture, left: slint::Image, right: slint::Image, glow: &picture::Glow) {
    let area = |mask: &slint::Image, given: Option<picture::Area>| {
        given
            .or_else(|| picture::lit_area(mask))
            .map_or_else(MaskArea::default, |(x, y, w, h)| {
                let int = |v: u32| i32::try_from(v).unwrap_or(0);
                MaskArea {
                    x: int(x),
                    y: int(y),
                    w: int(w),
                    h: int(h),
                }
            })
    };
    g.set_area_l(area(&left, glow.area_l));
    g.set_area_r(area(&right, glow.area_r));
    g.set_mask_l(left);
    g.set_mask_r(right);
}

/// The window backdrop from Settings: shown once the window exists, and
/// changed (and saved) when the user picks another one.
pub(crate) fn backdrop(ui: &AppWindow, app: &Rc<App>) {
    let wanted = app.settings.borrow().backdrop;
    // Glass panels only where a backdrop can be drawn.
    let shown = if cfg!(windows) {
        wanted
    } else {
        Backdrop::Solid
    };
    ui.global::<Theme>().set_backdrop(shown.index());

    // The native window only exists once the event loop runs.
    Timer::single_shot(Duration::from_millis(50), {
        let (weak, app) = (ui.as_weak(), app.clone());
        move || {
            if let Some(ui) = weak.upgrade() {
                apply_backdrop(&ui, &app, shown);
            }
        }
    });

    ui.set_glow_anim(app.settings.borrow().glow_anim);
    ui.on_glow_anim_changed({
        let (weak, app) = (ui.as_weak(), app.clone());
        move |on| {
            let Some(ui) = weak.upgrade() else { return };
            app.settings.borrow_mut().glow_anim = on;
            save_settings(&ui, &app);
        }
    });
    ui.on_backdrop_changed({
        let (weak, app) = (ui.as_weak(), app.clone());
        move |index| {
            let Some(ui) = weak.upgrade() else { return };
            let b = Backdrop::from_index(index);
            apply_backdrop(&ui, &app, b);
            app.settings.borrow_mut().backdrop = b;
            save_settings(&ui, &app);
        }
    });
}

/// Puts `b` behind the window. If Windows refuses (Mica before Windows 11,
/// Acrylic before 10 v1809) the window falls back to solid and says why.
#[cfg(windows)]
pub(crate) fn apply_backdrop(ui: &AppWindow, app: &App, b: Backdrop) {
    use slint::winit_030::WinitWindowAccessor;
    use window_vibrancy::{apply_acrylic, apply_mica, clear_acrylic, clear_mica};

    let result = ui.window().with_winit_window(|w| {
        // Only one backdrop at a time; clearing one that is not set is fine.
        let _ = clear_acrylic(w);
        let _ = clear_mica(w);
        match b {
            Backdrop::Solid => Ok(()),
            // Graphite tint over the blur, matching the plates.
            Backdrop::Acrylic => apply_acrylic(w, Some((27, 29, 34, 150))),
            Backdrop::Mica => apply_mica(w, Some(true)),
        }
    });
    if let Some(Err(e)) = result {
        ui.global::<Theme>().set_backdrop(Backdrop::Solid.index());
        toast(ui, app, Toast::BackdropUnavailable, &e.to_string());
    }
}

/// Elsewhere the window system decides about blur: always solid.
#[cfg(not(windows))]
pub(crate) fn apply_backdrop(ui: &AppWindow, _app: &App, _b: Backdrop) {
    ui.global::<Theme>().set_backdrop(Backdrop::Solid.index());
}

/// The window has no system frame: our title bar moves it, the edges
/// resize it and the three buttons do the usual.
pub(crate) fn window_chrome(ui: &AppWindow) {
    use slint::winit_030::{winit::window::ResizeDirection, WinitWindowAccessor};

    ui.on_drag_window({
        let weak = ui.as_weak();
        move || {
            if let Some(ui) = weak.upgrade() {
                ui.window().with_winit_window(|w| w.drag_window());
            }
        }
    });
    ui.on_resize_window({
        let weak = ui.as_weak();
        move |edge| {
            let dir = match edge {
                0 => ResizeDirection::North,
                1 => ResizeDirection::South,
                2 => ResizeDirection::East,
                3 => ResizeDirection::West,
                4 => ResizeDirection::NorthEast,
                5 => ResizeDirection::NorthWest,
                6 => ResizeDirection::SouthEast,
                _ => ResizeDirection::SouthWest,
            };
            if let Some(ui) = weak.upgrade() {
                ui.window().with_winit_window(|w| w.drag_resize_window(dir));
            }
        }
    });
    ui.on_minimize({
        let weak = ui.as_weak();
        move || {
            if let Some(ui) = weak.upgrade() {
                ui.window().set_minimized(true);
            }
        }
    });
    ui.on_toggle_maximize({
        let weak = ui.as_weak();
        move || {
            if let Some(ui) = weak.upgrade() {
                let max = !ui.window().is_maximized();
                ui.window().set_maximized(max);
                ui.set_win_maximized(max);
            }
        }
    });
}

/// The close button: to the tray, or quit.
pub(crate) fn close_window(ui: &AppWindow, app: &App) {
    if to_tray(app) {
        let _ = ui.hide();
    } else {
        let _ = slint::quit_event_loop();
    }
}

/// Shows the window again (from the tray, or a second Armorium) in front.
pub(crate) fn show_window(ui: &AppWindow, app: &Rc<App>) {
    use slint::winit_030::WinitWindowAccessor;

    let _ = ui.show();
    ui.window().set_minimized(false);
    ui.window().with_winit_window(|w| w.focus_window());
    // A window shown again may have a new native window: backdrop again.
    Timer::single_shot(Duration::from_millis(50), {
        let (weak, app) = (ui.as_weak(), app.clone());
        move || {
            if let Some(ui) = weak.upgrade() {
                let b = app.settings.borrow().backdrop;
                apply_backdrop(&ui, &app, if cfg!(windows) { b } else { Backdrop::Solid });
            }
        }
    });
}
