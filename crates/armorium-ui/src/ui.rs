//! One frame of the window: input in, drawing out.
//!
//! The app describes its whole window in one function that runs for every
//! frame ("immediate mode"): `if ui.interact(id, rect).clicked { ... }`.
//! There is no tree of widget objects to keep in step with the app's data.
//! Between frames only [`Memory`] survives: which control the mouse is on,
//! which is being dragged, where the controls were.

use std::time::{Duration, Instant};

use crate::{
    canvas::Canvas,
    geom::{Color, Rect},
    text::{Align, Fit, Font, Text},
};

/// Names a control across frames. Any number unique within the window.
pub type Id = u64;

/// Makes an [`Id`] from a name and an index (for controls in a list).
pub fn id(name: &str, index: usize) -> Id {
    // FNV-1a: tiny, stable, good enough to tell a few hundred controls apart.
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in name.bytes().chain(index.to_le_bytes()) {
        h = (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
    }
    h
}

/// A [`Layer`](crate::Layer) key: a hash of everything its drawing
/// depends on.
pub fn key(parts: &impl std::hash::Hash) -> u64 {
    use std::hash::{DefaultHasher, Hasher};
    let mut h = DefaultHasher::new();
    parts.hash(&mut h);
    h.finish()
}

/// A key the window reacts to besides typed text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    /// Enter / Return.
    Enter,
    /// Escape.
    Escape,
    /// Backspace.
    Backspace,
}

/// What the user did since the previous frame.
#[derive(Clone, Debug, Default)]
pub struct Input {
    /// Mouse position, or far outside the window when it left.
    pub mouse: (f32, f32),
    /// The left button is held.
    pub down: bool,
    /// The left button went down just now.
    pub pressed: bool,
    /// The left button went up just now.
    pub released: bool,
    /// The press was the second of a double click.
    pub double: bool,
    /// Text typed.
    pub typed: String,
    /// Other keys pressed.
    pub keys: Vec<Key>,
}

/// Something the app asks of the window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowCommand {
    /// Start moving the window with the mouse.
    Drag,
    /// Minimise.
    Minimize,
    /// Maximise or restore.
    ToggleMaximize,
    /// Close the window.
    Close,
}

/// What survives between frames.
#[derive(Default)]
pub struct Memory {
    /// The control under the mouse.
    pub(crate) hot: Option<Id>,
    /// The control being pressed or dragged.
    pub(crate) active: Option<Id>,
    /// The text field that receives typing.
    pub(crate) focus: Option<Id>,
    /// Where the controls were in the last frame, in drawing order.
    pub(crate) hits: Vec<(Rect, Id)>,
    /// Parts of the window that move it when dragged (title bars), from
    /// the last frame. On Windows the system itself moves the window over
    /// them; elsewhere a press there starts the move.
    pub(crate) captions: Vec<Rect>,
    /// Parts of the window to draw again at a given time (animations).
    pub(crate) wakes: Vec<(Rect, Instant)>,
    /// The app changed something drawn earlier in this frame: draw again.
    pub(crate) again: bool,
    /// Requests for the window.
    pub(crate) commands: Vec<WindowCommand>,
    /// The mouse is over something clickable.
    pub(crate) pointer: bool,
    /// Whether the window is maximised (set by the window).
    pub maximized: bool,
    /// Whether the desktop shows through the window (Acrylic / Mica, set
    /// by the window): the app then paints its background translucent.
    pub glass: bool,
}

impl Memory {
    /// The control at a point: the last drawn one wins.
    pub(crate) fn at(&self, x: f32, y: f32) -> Option<(Rect, Id)> {
        self.hits
            .iter()
            .rev()
            .find(|(r, _)| r.contains(x, y))
            .copied()
    }
}

/// How a control was touched in this frame.
#[derive(Clone, Copy, Debug, Default)]
pub struct Response {
    /// The mouse is over it.
    pub hovered: bool,
    /// The button is held on it (a press that started on it).
    pub held: bool,
    /// The button went down on it just now.
    pub pressed: bool,
    /// Pressed and released on it: a click.
    pub clicked: bool,
    /// The press was a double click.
    pub double: bool,
}

/// Everything a frame needs: where to draw, what the user did.
pub struct Ui<'a> {
    /// Drawing.
    pub canvas: Canvas<'a>,
    /// Text.
    pub text: &'a mut Text,
    /// Input since the last frame.
    pub input: &'a Input,
    /// State kept between frames.
    pub memory: &'a mut Memory,
    /// Size of the window.
    pub size: (f32, f32),
    /// When this frame started.
    pub now: Instant,
}

impl Ui<'_> {
    /// The whole window.
    pub fn bounds(&self) -> Rect {
        Rect::new(0.0, 0.0, self.size.0, self.size.1)
    }

    /// Registers a clickable area and tells how it is being touched.
    pub fn interact(&mut self, id: Id, r: Rect) -> Response {
        self.memory.hits.push((r, id));
        let (mx, my) = self.input.mouse;
        let free = self.memory.active.is_none() || self.memory.active == Some(id);
        let hovered = self.memory.hot == Some(id) && r.contains(mx, my) && free;
        let mut resp = Response {
            hovered,
            ..Response::default()
        };
        if hovered {
            self.memory.pointer = true;
        }
        if hovered && self.input.pressed {
            self.memory.active = Some(id);
            self.memory.focus = None;
            resp.pressed = true;
            resp.double = self.input.double;
        }
        if self.memory.active == Some(id) {
            resp.held = self.input.down || self.input.pressed;
            if self.input.released {
                resp.clicked = hovered;
            }
        }
        resp
    }

    /// Registers an area that takes the mouse but doesn't show the hand
    /// cursor (a title bar, a plate that must not let clicks through).
    pub fn interact_plain(&mut self, id: Id, r: Rect) -> Response {
        let before = self.memory.pointer;
        let resp = self.interact(id, r);
        self.memory.pointer = before;
        resp
    }

    /// A title bar: dragging it moves the window, a double click maximises
    /// or restores it. Controls drawn over it (the window buttons) still
    /// get their clicks.
    ///
    /// On Windows the system does the moving (the window answers
    /// `WM_NCHITTEST` with "caption" there), so snapping to screen edges
    /// and the other usual moves work too.
    pub fn caption(&mut self, id: Id, r: Rect) {
        self.memory.captions.push(r);
        if cfg!(windows) {
            return;
        }
        let bar = self.interact_plain(id, r);
        if bar.pressed {
            self.window(if bar.double {
                WindowCommand::ToggleMaximize
            } else {
                WindowCommand::Drag
            });
        }
    }

    /// The app changed something that was already drawn in this frame;
    /// the window draws one more frame right away.
    pub fn changed(&mut self) {
        self.memory.again = true;
    }

    /// Draw `r` again after `after` (the next step of an animation). Only
    /// that part of the window is redrawn then.
    pub fn wake(&mut self, r: Rect, after: Duration) {
        let at = self.now + after;
        if let Some(w) = self.memory.wakes.iter_mut().find(|(wr, _)| *wr == r) {
            w.1 = w.1.min(at);
        } else {
            self.memory.wakes.push((r, at));
        }
    }

    /// Asks the window to move, minimise, maximise or close.
    pub fn window(&mut self, c: WindowCommand) {
        self.memory.commands.push(c);
    }

    /// Whether the text field `id` has the keyboard.
    pub fn focused(&self, id: Id) -> bool {
        self.memory.focus == Some(id)
    }

    /// Gives the keyboard to the text field `id` (or to none).
    pub fn focus(&mut self, id: Option<Id>) {
        self.memory.focus = id;
    }

    /// One line of text.
    pub fn label(&mut self, r: Rect, s: &str, font: Font, c: Color, ax: Align) {
        self.text.draw(
            &mut self.canvas,
            s,
            font,
            c,
            r,
            ax,
            Align::Center,
            Fit::Elide,
        );
    }

    /// Text broken into at most `lines` lines, from the top of `r`.
    pub fn paragraph(&mut self, r: Rect, s: &str, font: Font, c: Color, lines: u8) {
        self.text.draw(
            &mut self.canvas,
            s,
            font,
            c,
            r,
            Align::Start,
            Align::Start,
            Fit::Wrap(lines),
        );
    }

    /// Width of one line of text.
    pub fn text_width(&mut self, s: &str, font: Font) -> f32 {
        self.text.measure(s, font).0
    }
}
