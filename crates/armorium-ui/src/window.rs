//! The window: opens it, turns its events into frames, shows the pixels.
//!
//! Nothing is drawn while nothing happens. Input redraws the window (or
//! only the two controls the mouse moved between); an animation redraws
//! just its own rectangle when its next step is due ([`Ui::wake`]).

use std::{
    num::NonZeroU32,
    rc::Rc,
    time::{Duration, Instant},
};

use tiny_skia::Pixmap;
use winit::{
    application::ApplicationHandler,
    dpi::{LogicalSize, PhysicalSize},
    event::{ElementState, KeyEvent, MouseButton, MouseScrollDelta, StartCause, WindowEvent},
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy},
    keyboard::{Key as WinitKey, KeyCode, ModifiersState, NamedKey, PhysicalKey},
    window::{CursorIcon, ResizeDirection, Window, WindowId},
};

use crate::{
    canvas::{to_px, Canvas},
    geom::Rect,
    text::Text,
    ui::{Input, Key, Memory, Stroke, Ui, WindowCommand},
};

/// Two presses closer than this, in time and place, are a double click.
const DOUBLE_CLICK: Duration = Duration::from_millis(400);
/// How near the window's edge the mouse resizes it (the window has no
/// system frame).
const RESIZE_EDGE: f32 = 6.0;
/// A frame may ask for another one ([`Ui::changed`]); this many in a row
/// at most, so a mistake in the app can't spin forever.
const MAX_PASSES: usize = 4;
/// How far one notch of the mouse wheel scrolls, in units.
const WHEEL_NOTCH: f32 = 48.0;
/// Where the mouse is when it is not over the window.
const NOWHERE: (f32, f32) = (-1.0e6, -1.0e6);

/// What the app gives the window.
pub trait App {
    /// Describes the whole window: draws it and reacts to input. Runs for
    /// every frame, also when only a part of the window is redrawn.
    fn frame(&mut self, ui: &mut Ui<'_>);
}

/// How the window starts.
pub struct Options {
    /// Title (shown in the taskbar; the window draws its own title bar).
    pub title: String,
    /// Size in units: pixels on a display at 100 %, more of them on a
    /// scaled one (see [`Ui::size`]).
    pub size: (u32, u32),
    /// Smallest size the user can resize to.
    pub min_size: (u32, u32),
    /// Font files for [`Text`].
    pub fonts: Vec<&'static [u8]>,
    /// The app's own magnification on top of the display's: 1.0 draws a
    /// unit as the display's scale says, 1.25 a quarter bigger.
    pub zoom: f32,
    /// What shows behind the window. Only Windows draws Acrylic and Mica;
    /// elsewhere the window is solid.
    pub backdrop: Backdrop,
    /// Start without showing the window: it waits (in the tray) for
    /// [`WindowCommand::Show`].
    pub hidden: bool,
    /// The window's icon as a PNG (taskbar and Alt+Tab on Linux; on
    /// Windows the exe's own icon is used when this is `None`).
    pub icon: Option<&'static [u8]>,
}

/// What shows behind the window.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Backdrop {
    /// The app's own background.
    #[default]
    Solid,
    /// The blurred desktop with a graphite tint (Windows 10 1809 and
    /// later).
    Acrylic,
    /// The wallpaper's colours, faintly (Windows 11).
    Mica,
}

/// A window icon from a PNG; `None` (no icon) if it can't be read.
fn icon(png: &[u8]) -> Option<winit::window::Icon> {
    let p = Pixmap::decode_png(png).ok()?;
    // tiny-skia keeps premultiplied alpha; the icon wants it straight.
    let rgba = p
        .pixels()
        .iter()
        .flat_map(|c| {
            let c = c.demultiply();
            [c.red(), c.green(), c.blue(), c.alpha()]
        })
        .collect();
    winit::window::Icon::from_rgba(rgba, p.width(), p.height()).ok()
}

type Surface = softbuffer::Surface<Rc<Window>, Rc<Window>>;

struct Shown {
    window: Rc<Window>,
    surface: Surface,
    /// The window's picture; parts of it are redrawn and shown.
    frame: Pixmap,
    /// Pixels per unit on the window's display (1.5 at 150 %).
    scale: f32,
}

struct Runner<A: App> {
    app: A,
    options: Options,
    shown: Option<Shown>,
    text: Text,
    memory: Memory,
    input: Input,
    /// Ctrl, Alt, Shift and Win as they are held now.
    mods: ModifiersState,
    /// Redraw everything on the next frame.
    full: bool,
    /// Parts to redraw on the next frame, in units.
    damage: Vec<Rect>,
    last_press: Option<(Instant, (f32, f32))>,
    cursor: CursorIcon,
    error: Option<String>,
}

/// Asks the window for a new frame from any thread: something the window
/// shows changed outside it (a device answered, the PC woke up).
#[derive(Clone)]
pub struct Waker(EventLoopProxy<()>);

impl Waker {
    /// Draws the whole window again soon. Does nothing once it is closed.
    pub fn wake(&self) {
        let _ = self.0.send_event(());
    }
}

/// Opens the window and runs until it is closed.
///
/// # Errors
///
/// When the window or its drawing surface can't be created.
pub fn run(app: impl App, options: Options) -> Result<(), String> {
    run_with(options, |_| app)
}

/// Like [`run`], for an app with threads of its own: `make` gets the
/// [`Waker`] they call when the window should show something new.
///
/// # Errors
///
/// When the window or its drawing surface can't be created.
pub fn run_with<A: App>(options: Options, make: impl FnOnce(Waker) -> A) -> Result<(), String> {
    let event_loop = EventLoop::new().map_err(|e| e.to_string())?;
    let app = make(Waker(event_loop.create_proxy()));
    let mut runner = Runner {
        text: Text::new(&options.fonts),
        app,
        options,
        shown: None,
        memory: Memory::default(),
        input: Input {
            mouse: NOWHERE,
            ..Input::default()
        },
        mods: ModifiersState::empty(),
        full: true,
        damage: Vec::new(),
        last_press: None,
        cursor: CursorIcon::Default,
        error: None,
    };
    event_loop.run_app(&mut runner).map_err(|e| e.to_string())?;
    runner.error.map_or(Ok(()), Err)
}

impl<A: App> Runner<A> {
    fn open(&mut self, event_loop: &ActiveEventLoop) -> Result<Shown, String> {
        let (w, h) = self.options.size;
        let (mw, mh) = self.options.min_size;
        let zoom = self.options.zoom;
        // On Windows the backdrop can be switched while the window is
        // open, so the window can always show what is behind it.
        let glass = cfg!(windows);
        let attrs = Window::default_attributes()
            .with_title(&self.options.title)
            .with_decorations(false)
            // The pixels' own transparency reaches the screen.
            .with_transparent(glass)
            .with_visible(!self.options.hidden)
            // In units: the system makes the window bigger on a scaled
            // display, and we draw everything bigger to match.
            .with_inner_size(LogicalSize::new(w as f32 * zoom, h as f32 * zoom))
            .with_min_inner_size(LogicalSize::new(mw as f32 * zoom, mh as f32 * zoom));
        let attrs = attrs.with_window_icon(self.options.icon.and_then(icon));
        let window = Rc::new(event_loop.create_window(attrs).map_err(|e| e.to_string())?);
        #[cfg(windows)]
        {
            crate::win32::install(&window);
            self.memory.glass = crate::win32::backdrop(&window, self.options.backdrop);
        }
        let context = softbuffer::Context::new(window.clone()).map_err(|e| e.to_string())?;
        let mut surface = Surface::new(&context, window.clone()).map_err(|e| e.to_string())?;
        let size = window.inner_size();
        if let (Some(w), Some(h)) = (NonZeroU32::new(size.width), NonZeroU32::new(size.height)) {
            surface.resize(w, h).map_err(|e| e.to_string())?;
        }
        let frame =
            Pixmap::new(size.width.max(1), size.height.max(1)).ok_or("the window has no size")?;
        let scale = window.scale_factor() as f32 * zoom;
        self.text.scale = scale;
        self.memory.hidden = self.options.hidden;
        Ok(Shown {
            window,
            surface,
            frame,
            scale,
        })
    }

    fn request_redraw(&self) {
        if let Some(s) = &self.shown {
            s.window.request_redraw();
        }
    }

    /// A frame is due. A hidden window gets no redraw requests from the
    /// system, so its frame runs right away.
    fn redraw(&mut self) {
        if self.memory.hidden {
            self.render();
        } else {
            self.request_redraw();
        }
    }

    /// The mouse moved: redraw the control it left and the one it entered.
    fn retarget(&mut self) {
        let (x, y) = self.input.mouse;
        if self.memory.active.is_some() {
            self.full = true;
            self.request_redraw();
            return;
        }
        let new = self.memory.at(x, y);
        let new_id = new.map(|(_, id)| id);
        if new_id == self.memory.hot {
            return;
        }
        let old = self.memory.hot;
        if let Some((r, _)) = self
            .memory
            .hits
            .iter()
            .rev()
            .find(|(_, id)| Some(*id) == old)
        {
            self.damage.push(*r);
        }
        if let Some((r, _)) = new {
            self.damage.push(r);
        }
        self.memory.hot = new_id;
        self.request_redraw();
    }

    /// The edge or corner of the window under the mouse, if any.
    fn resize_edge(&self) -> Option<ResizeDirection> {
        let s = self.shown.as_ref()?;
        // On Windows the system resizes the window (see `win32`).
        if cfg!(windows) || self.memory.maximized {
            return None;
        }
        let (x, y) = self.input.mouse;
        let (w, h) = (
            s.frame.width() as f32 / s.scale,
            s.frame.height() as f32 / s.scale,
        );
        let (l, r) = (x < RESIZE_EDGE, x >= w - RESIZE_EDGE);
        let (t, b) = (y < RESIZE_EDGE, y >= h - RESIZE_EDGE);
        Some(match (l, r, t, b) {
            (true, _, true, _) => ResizeDirection::NorthWest,
            (_, true, true, _) => ResizeDirection::NorthEast,
            (true, _, _, true) => ResizeDirection::SouthWest,
            (_, true, _, true) => ResizeDirection::SouthEast,
            (true, ..) => ResizeDirection::West,
            (_, true, ..) => ResizeDirection::East,
            (_, _, true, _) => ResizeDirection::North,
            (_, _, _, true) => ResizeDirection::South,
            _ => return None,
        })
    }

    fn set_cursor(&mut self, icon: CursorIcon) {
        if icon != self.cursor {
            self.cursor = icon;
            if let Some(s) = &self.shown {
                s.window.set_cursor(icon);
            }
        }
    }

    /// Runs the app's frame function over one part of the window (given
    /// in pixels).
    fn pass(&mut self, area: Rect) {
        let Some(shown) = self.shown.as_mut() else {
            return;
        };
        let scale = shown.scale;
        let whole = Rect::new(
            0.0,
            0.0,
            shown.frame.width() as f32,
            shown.frame.height() as f32,
        );
        let size = (whole.w / scale, whole.h / scale);
        let area = area.snap_out().intersect(&whole);
        if area.is_empty() {
            return;
        }
        self.memory.hits.clear();
        self.memory.captions.clear();
        self.memory.pointer = false;
        let is_whole = area == whole;
        // A part is drawn on its own small picture, then copied in.
        let mut part = if is_whole {
            // A translucent background must not pile up on the last frame.
            shown.frame.fill(tiny_skia::Color::TRANSPARENT);
            None
        } else {
            Pixmap::new(area.w as u32, area.h as u32)
        };
        let target = match part.as_mut() {
            Some(p) => p.as_mut(),
            None => shown.frame.as_mut(),
        };
        let mut ui = Ui {
            canvas: Canvas::new(target, if is_whole { whole } else { area }, scale),
            text: &mut self.text,
            input: &self.input,
            memory: &mut self.memory,
            size,
            now: Instant::now(),
            clip: None,
        };
        self.app.frame(&mut ui);
        if let Some(p) = part {
            let stride = shown.frame.width() as usize * 4;
            let (x, y, w) = (area.x as usize, area.y as usize, area.w as usize * 4);
            let dst = shown.frame.data_mut();
            for (row, line) in p.data().chunks_exact(w).enumerate() {
                let at = (y + row) * stride + x * 4;
                dst[at..at + w].copy_from_slice(line);
            }
        }
    }

    /// Draws what is due and shows it.
    fn render(&mut self) {
        let mut shown_damage: Vec<Rect> = Vec::new();
        let mut all = false;
        for _ in 0..MAX_PASSES {
            if self.full {
                self.full = false;
                self.damage.clear();
                all = true;
                let whole = self.whole();
                self.pass(whole);
            } else {
                let scale = self.shown.as_ref().map_or(1.0, |s| s.scale);
                for r in std::mem::take(&mut self.damage) {
                    let r = to_px(r, scale).snap_out();
                    self.pass(r);
                    shown_damage.push(r);
                }
            }
            // One-shot input was seen by this pass.
            if self.input.released {
                self.memory.active = None;
            }
            self.input.pressed = false;
            self.input.released = false;
            self.input.double = false;
            self.input.wheel = 0.0;
            self.input.typed.clear();
            self.input.keys.clear();
            self.input.strokes.clear();
            self.input.close = false;
            // The frame may have moved controls under the mouse.
            let (x, y) = self.input.mouse;
            let hot = if self.memory.active.is_some() {
                self.memory.hot
            } else {
                self.memory.at(x, y).map(|(_, id)| id)
            };
            if hot != self.memory.hot {
                self.memory.hot = hot;
                self.memory.again = true;
            }
            if std::mem::take(&mut self.memory.again) {
                self.full = true;
            }
            if !self.full && self.damage.is_empty() {
                break;
            }
        }
        if !self.memory.hidden {
            self.present(all, &shown_damage);
        }
        #[cfg(windows)]
        crate::win32::publish(
            self.shown.as_ref().map_or(1.0, |s| s.scale),
            &self.memory.captions,
            self.memory.hits.iter().map(|&(r, _)| r),
        );
        self.after_frame();
    }

    /// The whole window, in pixels.
    fn whole(&self) -> Rect {
        self.shown.as_ref().map_or(Rect::default(), |s| {
            Rect::new(0.0, 0.0, s.frame.width() as f32, s.frame.height() as f32)
        })
    }

    /// Copies the redrawn parts (in pixels) to the window.
    fn present(&mut self, all: bool, parts: &[Rect]) {
        let whole = self.whole();
        let Some(shown) = self.shown.as_mut() else {
            return;
        };
        let width = shown.frame.width() as usize;
        let Ok(mut buffer) = shown.surface.buffer_mut() else {
            return;
        };
        if buffer.len() != width * shown.frame.height() as usize {
            return; // the surface is being resized; a new frame follows
        }
        // Only a buffer that holds our previous frame can be patched.
        let parts: Vec<Rect> = if all || buffer.age() != 1 {
            vec![whole]
        } else {
            parts
                .iter()
                .map(|r| r.snap_out().intersect(&whole))
                .filter(|r| !r.is_empty())
                .collect()
        };
        let src = shown.frame.data();
        // A window that can show the desktop takes premultiplied alpha in
        // the top byte (a solid background is opaque there); otherwise
        // that byte stays 0, as softbuffer wants.
        let alpha = cfg!(windows);
        for r in &parts {
            for y in r.y as usize..r.bottom() as usize {
                let row = y * width;
                for x in r.x as usize..r.right() as usize {
                    let p = &src[(row + x) * 4..(row + x) * 4 + 4];
                    let a = if alpha { u32::from(p[3]) << 24 } else { 0 };
                    buffer[row + x] =
                        a | u32::from(p[0]) << 16 | u32::from(p[1]) << 8 | u32::from(p[2]);
                }
            }
        }
        let damage: Vec<softbuffer::Rect> = parts
            .iter()
            .filter_map(|r| {
                Some(softbuffer::Rect {
                    x: r.x as u32,
                    y: r.y as u32,
                    width: NonZeroU32::new(r.w as u32)?,
                    height: NonZeroU32::new(r.h as u32)?,
                })
            })
            .collect();
        // Nothing useful can be done when showing fails; the next frame
        // tries again.
        let _ = buffer.present_with_damage(&damage);
    }

    /// Carries out what the frame asked of the window.
    fn after_frame(&mut self) {
        let pointer = self.memory.pointer;
        if self.resize_edge().is_none() {
            self.set_cursor(if pointer {
                CursorIcon::Pointer
            } else {
                CursorIcon::Default
            });
        }
        let Some(w) = self.shown.as_ref().map(|s| s.window.clone()) else {
            return;
        };
        for c in std::mem::take(&mut self.memory.commands) {
            match c {
                WindowCommand::Drag => {
                    // The system takes the mouse; we never see the release.
                    self.input.down = false;
                    self.memory.active = None;
                    let _ = w.drag_window();
                }
                WindowCommand::Minimize => w.set_minimized(true),
                WindowCommand::ToggleMaximize => w.set_maximized(!w.is_maximized()),
                WindowCommand::Close => {
                    self.shown = None;
                    return;
                }
                WindowCommand::Hide => {
                    w.set_visible(false);
                    self.memory.hidden = true;
                    // Nothing is under the mouse of a window that isn't
                    // there.
                    self.input.mouse = NOWHERE;
                    self.input.down = false;
                    self.memory.active = None;
                    self.memory.hot = None;
                }
                WindowCommand::Show => {
                    w.set_visible(true);
                    w.set_minimized(false);
                    w.focus_window();
                    self.memory.hidden = false;
                    self.full = true;
                    w.request_redraw();
                }
                WindowCommand::Zoom(zoom) => self.zoom(zoom),
                WindowCommand::Backdrop(b) => {
                    self.options.backdrop = b;
                    #[cfg(windows)]
                    {
                        self.memory.glass = crate::win32::backdrop(&w, b);
                    }
                    self.full = true;
                    w.request_redraw();
                }
            }
        }
    }

    /// Draws everything `zoom` times the display's scale from now on. The
    /// window keeps its size in units.
    fn zoom(&mut self, zoom: f32) {
        let Some(s) = self.shown.as_mut() else { return };
        let units = (
            s.frame.width() as f32 / s.scale,
            s.frame.height() as f32 / s.scale,
        );
        self.options.zoom = zoom;
        s.scale = s.window.scale_factor() as f32 * zoom;
        self.text.scale = s.scale;
        let (mw, mh) = self.options.min_size;
        s.window
            .set_min_inner_size(Some(LogicalSize::new(mw as f32 * zoom, mh as f32 * zoom)));
        if !s.window.is_maximized() {
            // `Resized` follows and draws the frame.
            let _ = s.window.request_inner_size(PhysicalSize::new(
                (units.0 * s.scale).round() as u32,
                (units.1 * s.scale).round() as u32,
            ));
        }
        self.full = true;
        s.window.request_redraw();
    }

    fn press(&mut self) {
        if let Some(dir) = self.resize_edge() {
            if let Some(s) = &self.shown {
                let _ = s.window.drag_resize_window(dir);
            }
            return;
        }
        let now = Instant::now();
        let (x, y) = self.input.mouse;
        self.input.double = self.last_press.is_some_and(|(t, (px, py))| {
            now - t < DOUBLE_CLICK && (px - x).abs() < 4.0 && (py - y).abs() < 4.0
        });
        self.last_press = (!self.input.double).then_some((now, (x, y)));
        self.input.down = true;
        self.input.pressed = true;
        self.full = true;
        self.request_redraw();
    }
}

impl<A: App> ApplicationHandler for Runner<A> {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.shown.is_some() {
            return;
        }
        match self.open(event_loop) {
            Ok(s) => {
                s.window.request_redraw();
                self.shown = Some(s);
            }
            Err(e) => {
                self.error = Some(e);
                event_loop.exit();
            }
        }
    }

    fn user_event(&mut self, _: &ActiveEventLoop, (): ()) {
        self.full = true;
        self.redraw();
    }

    fn new_events(&mut self, _: &ActiveEventLoop, _: StartCause) {
        // Animation steps that are due.
        let now = Instant::now();
        let before = self.damage.len();
        let damage = &mut self.damage;
        self.memory.wakes.retain(|&(r, at)| {
            if at <= now {
                damage.push(r);
            }
            at > now
        });
        if self.damage.len() != before {
            self.redraw();
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if self.shown.is_none() {
            event_loop.exit();
            return;
        }
        let next = self.memory.wakes.iter().map(|&(_, at)| at).min();
        event_loop.set_control_flow(next.map_or(ControlFlow::Wait, ControlFlow::WaitUntil));
    }

    fn window_event(&mut self, _: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        match event {
            // The app decides: close, or hide in the tray.
            WindowEvent::CloseRequested => {
                self.input.close = true;
                self.full = true;
                self.redraw();
            }
            WindowEvent::RedrawRequested => self.render(),
            WindowEvent::Resized(size) => {
                let (Some(w), Some(h)) =
                    (NonZeroU32::new(size.width), NonZeroU32::new(size.height))
                else {
                    return; // minimised
                };
                if let Some(s) = self.shown.as_mut() {
                    let _ = s.surface.resize(w, h);
                    if let Some(frame) = Pixmap::new(w.get(), h.get()) {
                        s.frame = frame;
                    }
                    self.memory.maximized = s.window.is_maximized();
                }
                self.full = true;
                self.request_redraw();
            }
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                // Moved to a display with another scale (or the user
                // changed it). The system resizes the window to match;
                // `Resized` follows and draws the frame.
                if let Some(s) = self.shown.as_mut() {
                    s.scale = scale_factor as f32 * self.options.zoom;
                    self.text.scale = s.scale;
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let scale = self.shown.as_ref().map_or(1.0, |s| s.scale);
                // Down the page is positive.
                self.input.wheel -= match delta {
                    MouseScrollDelta::LineDelta(_, y) => y * WHEEL_NOTCH,
                    MouseScrollDelta::PixelDelta(p) => p.y as f32 / scale,
                };
                self.full = true;
                self.request_redraw();
            }
            WindowEvent::CursorMoved { position, .. } => {
                let scale = self.shown.as_ref().map_or(1.0, |s| s.scale);
                self.input.mouse = (position.x as f32 / scale, position.y as f32 / scale);
                if !self.input.down {
                    if let Some(dir) = self.resize_edge() {
                        self.set_cursor(dir.into());
                    } else if self.cursor != CursorIcon::Default
                        && self.cursor != CursorIcon::Pointer
                    {
                        self.set_cursor(CursorIcon::Default);
                    }
                }
                self.retarget();
            }
            WindowEvent::CursorLeft { .. } => {
                self.input.mouse = NOWHERE;
                self.retarget();
            }
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } => {
                if state == ElementState::Pressed {
                    self.press();
                } else if self.input.down {
                    self.input.down = false;
                    self.input.released = true;
                    self.full = true;
                    self.request_redraw();
                }
            }
            WindowEvent::ModifiersChanged(mods) => self.mods = mods.state(),
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                self.key_pressed(&event);
            }
            _ => {}
        }
    }
}

impl<A: App> Runner<A> {
    /// A key went down: text, the keys the window knows by name, and the
    /// key with its modifiers for controls that listen for combinations.
    fn key_pressed(&mut self, event: &KeyEvent) {
        if let (false, PhysicalKey::Code(code)) = (event.repeat, event.physical_key) {
            if let Some(key) = key_name(code) {
                self.input.strokes.push(Stroke {
                    key,
                    ctrl: self.mods.control_key(),
                    alt: self.mods.alt_key(),
                    shift: self.mods.shift_key(),
                    win: self.mods.super_key(),
                });
            }
        }
        match &event.logical_key {
            WinitKey::Named(NamedKey::Enter) => self.input.keys.push(Key::Enter),
            WinitKey::Named(NamedKey::Escape) => self.input.keys.push(Key::Escape),
            WinitKey::Named(NamedKey::Backspace) => self.input.keys.push(Key::Backspace),
            WinitKey::Named(NamedKey::Delete) => self.input.keys.push(Key::Delete),
            WinitKey::Named(NamedKey::ArrowLeft) => self.input.keys.push(Key::Left),
            WinitKey::Named(NamedKey::ArrowRight) => self.input.keys.push(Key::Right),
            WinitKey::Named(NamedKey::Home) => self.input.keys.push(Key::Home),
            WinitKey::Named(NamedKey::End) => self.input.keys.push(Key::End),
            WinitKey::Named(NamedKey::ArrowUp) => self.input.keys.push(Key::Up),
            WinitKey::Named(NamedKey::ArrowDown) => self.input.keys.push(Key::Down),
            WinitKey::Named(NamedKey::PageUp) => self.input.keys.push(Key::PageUp),
            WinitKey::Named(NamedKey::PageDown) => self.input.keys.push(Key::PageDown),
            _ => {
                // Ctrl+letter is a command, not text (X11 gives the letter
                // too); Ctrl+Alt is AltGr on Windows and types.
                let command = self.mods.control_key() && !self.mods.alt_key();
                if let (Some(t), false) = (&event.text, command) {
                    self.input
                        .typed
                        .extend(t.chars().filter(|c| !c.is_control()));
                }
            }
        }
        // A field or a popup takes keys; any named key may scroll.
        if self.memory.focus.is_some() || self.memory.popup.is_some() || !self.input.keys.is_empty()
        {
            self.full = true;
            self.request_redraw();
        }
    }
}

/// The name [`Stroke`] gives a key, if it is one a combination can end
/// with.
fn key_name(code: KeyCode) -> Option<String> {
    let named = match code {
        KeyCode::Space => "Space",
        KeyCode::PageUp => "PageUp",
        KeyCode::PageDown => "PageDown",
        KeyCode::End => "End",
        KeyCode::Home => "Home",
        KeyCode::ArrowLeft => "Left",
        KeyCode::ArrowUp => "Up",
        KeyCode::ArrowRight => "Right",
        KeyCode::ArrowDown => "Down",
        KeyCode::Insert => "Insert",
        KeyCode::Delete => "Delete",
        KeyCode::Pause => "Pause",
        _ => {
            // winit names the rest `KeyM`, `Digit7`, `F9`.
            let name = format!("{code:?}");
            let key = name
                .strip_prefix("Key")
                .or_else(|| name.strip_prefix("Digit"))
                .filter(|k| k.len() == 1)
                .or_else(|| {
                    let n = name.strip_prefix('F')?.parse::<u8>().ok()?;
                    (1..=24).contains(&n).then_some(name.as_str())
                })?;
            return Some(key.to_owned());
        }
    };
    Some(named.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_get_their_hotkey_names() {
        let name = |c| key_name(c);
        assert_eq!(name(KeyCode::KeyM).as_deref(), Some("M"));
        assert_eq!(name(KeyCode::Digit7).as_deref(), Some("7"));
        assert_eq!(name(KeyCode::F9).as_deref(), Some("F9"));
        assert_eq!(name(KeyCode::F24).as_deref(), Some("F24"));
        assert_eq!(name(KeyCode::ArrowLeft).as_deref(), Some("Left"));
        assert_eq!(name(KeyCode::Pause).as_deref(), Some("Pause"));
        // Not keys to end a combination with.
        assert_eq!(name(KeyCode::ControlLeft), None);
        assert_eq!(name(KeyCode::F25), None);
        assert_eq!(name(KeyCode::Enter), None);
        assert_eq!(name(KeyCode::Fn), None);
    }
}
