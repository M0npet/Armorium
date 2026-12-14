//! One frame of the window: input in, drawing out.
//!
//! The app describes its whole window in one function that runs for every
//! frame ("immediate mode"): `if ui.interact(id, rect).clicked { ... }`.
//! There is no tree of widget objects to keep in step with the app's data.
//! Between frames only [`Memory`] survives: which control the mouse is on,
//! which is being dragged, where the controls were.

use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

use tiny_skia::Pixmap;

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
    /// Delete.
    Delete,
    /// Arrow left.
    Left,
    /// Arrow right.
    Right,
    /// Home.
    Home,
    /// End.
    End,
    /// Arrow up.
    Up,
    /// Arrow down.
    Down,
    /// Page up.
    PageUp,
    /// Page down.
    PageDown,
}

/// A key pressed together with the modifiers held at that moment, for
/// controls that ask the user for a key combination.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stroke {
    /// The key by its place on a US keyboard, whatever the layout: `M`,
    /// `7`, `F9`, `Space`, `PageUp`, `PageDown`, `End`, `Home`, `Left`,
    /// `Up`, `Right`, `Down`, `Insert`, `Delete`, `Pause`.
    pub key: String,
    /// Ctrl was held.
    pub ctrl: bool,
    /// Alt was held.
    pub alt: bool,
    /// Shift was held.
    pub shift: bool,
    /// The Windows (Super) key was held.
    pub win: bool,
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
    /// How far the mouse wheel turned, in units; down the page is
    /// positive.
    pub wheel: f32,
    /// Text typed.
    pub typed: String,
    /// Other keys pressed.
    pub keys: Vec<Key>,
    /// Letters, digits, function and navigation keys pressed, with their
    /// modifiers.
    pub strokes: Vec<Stroke>,
    /// The system asked to close the window (Alt+F4, the taskbar). The
    /// app answers with [`WindowCommand::Close`] or
    /// [`WindowCommand::Hide`]; the window stays as it is otherwise.
    pub close: bool,
}

/// Something the app asks of the window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum WindowCommand {
    /// Start moving the window with the mouse.
    Drag,
    /// Minimise.
    Minimize,
    /// Maximise or restore.
    ToggleMaximize,
    /// Close the window.
    Close,
    /// Hide the window without closing it: frames still run (for what
    /// the app does without being seen) but nothing is shown.
    /// [`Memory::hidden`] says so.
    Hide,
    /// Show the window again, in front.
    Show,
    /// Draw everything this much bigger from now on (see
    /// [`Options::zoom`](crate::Options)); the window keeps its size in
    /// units, so it grows or shrinks on screen.
    Zoom(f32),
    /// Put another backdrop behind the window. [`Memory::glass`] says in
    /// the next frame whether the desktop shows through.
    Backdrop(crate::Backdrop),
}

/// Where a scrolled area is.
struct Scroll {
    /// How far the content is moved up now.
    at: f32,
    /// Where it is going (the wheel sets this; `at` follows smoothly).
    to: f32,
    /// When `at` last moved.
    seen: Instant,
    /// While the thumb is dragged: how far below its top it was taken.
    grab: f32,
}

/// A value on its way somewhere ([`Ui::animate`]).
struct Anim {
    /// Where it is now.
    at: f32,
    /// Where it is going.
    to: f32,
    /// When `at` last moved.
    seen: Instant,
}

/// The scroll thumb of a scrolled area, for the app to draw.
#[derive(Clone, Copy, Debug)]
pub struct Thumb {
    /// Where it goes.
    pub rect: Rect,
    /// The mouse is over it or dragging it.
    pub hot: bool,
}

/// How quickly a scrolled area catches up with the wheel: the distance
/// left shrinks by e in this many seconds.
const SCROLL_EASE: f32 = 0.055;
/// Time between the steps of that movement.
const SCROLL_FRAME: Duration = Duration::from_millis(16);
/// The scroll thumb: width, gap to the area's edge, smallest length.
const THUMB: (f32, f32, f32) = (4.0, 3.0, 28.0);
/// Time between the steps of an [`Ui::animate`] transition.
const ANIM_FRAME: Duration = Duration::from_millis(16);

/// What survives between frames.
#[derive(Default)]
pub struct Memory {
    /// Scrolled areas.
    scrolls: HashMap<Id, Scroll>,
    /// Transitions under way or at rest.
    anims: HashMap<Id, Anim>,
    /// The open popup and what it hangs from.
    pub(crate) popup: Option<(Id, Rect)>,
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
    /// Whether the window is hidden (started so, or after
    /// [`WindowCommand::Hide`]; set by the window). A frame then has
    /// nothing to draw.
    pub hidden: bool,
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
    /// Size of the window in units. A unit is a pixel on a display at
    /// 100 %; on a scaled display the window has more pixels and draws
    /// everything bigger, the numbers the app works with stay the same.
    pub size: (f32, f32),
    /// When this frame started.
    pub now: Instant,
    /// Inside a scrolled area: the part of it that shows. Controls take
    /// the mouse only there.
    pub(crate) clip: Option<Rect>,
}

impl Ui<'_> {
    /// The whole window.
    pub fn bounds(&self) -> Rect {
        Rect::new(0.0, 0.0, self.size.0, self.size.1)
    }

    /// Registers a clickable area and tells how it is being touched.
    pub fn interact(&mut self, id: Id, r: Rect) -> Response {
        // What is scrolled out of sight can't be touched.
        let r = self.clip.map_or(r, |c| c.intersect(&r));
        if r.is_empty() {
            return Response::default();
        }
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

    /// How far the keys pressed this frame scroll an area `view_h` tall
    /// that can move `max`: only the one under the mouse, and not while a
    /// field or a popup takes the keys.
    fn scroll_keys(&self, seen: Rect, view_h: f32, max: f32) -> f32 {
        let (mx, my) = self.input.mouse;
        if !seen.contains(mx, my) || self.memory.popup.is_some() || self.memory.focus.is_some() {
            return 0.0;
        }
        let page = (view_h - 40.0).max(40.0);
        self.input.keys.iter().fold(0.0, |d, k| match k {
            Key::Up => d - 40.0,
            Key::Down => d + 40.0,
            Key::PageUp => d - page,
            Key::PageDown => d + page,
            Key::Home => d - max,
            Key::End => d + max,
            _ => d,
        })
    }

    /// An area that scrolls up and down with the mouse wheel. `body`
    /// draws the content, `content_h` units tall, with its top at the `y`
    /// it is given; what falls outside `view` is not drawn and takes no
    /// clicks.
    ///
    /// Returns the scroll thumb when the content is taller than `view`,
    /// for the app to draw in its own colours. The thumb can be dragged
    /// with the mouse.
    pub fn scroll(
        &mut self,
        id: Id,
        view: Rect,
        content_h: f32,
        body: impl FnOnce(&mut Ui<'_>, f32),
    ) -> Option<Thumb> {
        let max = (content_h - view.h).max(0.0);
        let (mx, my) = self.input.mouse;
        let (thumb_w, thumb_gap, thumb_min) = THUMB;
        let thumb_id = id ^ 0x7468_756D;
        let thumb_h = (view.h * view.h / content_h.max(1.0))
            .max(thumb_min)
            .min(view.h);
        // How far the thumb's top can travel.
        let track = view.h - thumb_h;
        let dragged = self.memory.active == Some(thumb_id) && self.input.down;
        let seen = self.clip.map_or(view, |c| c.intersect(&view));
        // A popup takes the wheel away from what is under it.
        let wheel = if seen.contains(mx, my) && self.memory.popup.is_none() {
            self.input.wheel
        } else {
            0.0
        };
        let wheel = wheel + self.scroll_keys(seen, view.h, max);
        let now = self.now;
        let st = self.memory.scrolls.entry(id).or_insert(Scroll {
            at: 0.0,
            to: 0.0,
            seen: now,
            grab: 0.0,
        });
        if dragged && track > 0.0 {
            // The content follows the thumb at once, without easing.
            st.to = ((my - st.grab - view.y) / track * max).clamp(0.0, max);
            st.at = st.to;
        }
        if st.at == st.to {
            st.seen = now; // at rest: the movement starts from this frame
        }
        st.to = (st.to + wheel).clamp(0.0, max);
        let left = st.to - st.at;
        if left.abs() < 0.5 {
            st.at = st.to;
        } else {
            let dt = (now - st.seen).as_secs_f32();
            st.at += left * (1.0 - (-dt / SCROLL_EASE).exp());
        }
        st.seen = now;
        let moving = st.at != st.to;
        // On whole pixels, or the text would shimmer as it moves.
        let k = self.canvas.scale();
        let at = (st.at * k).round() / k;
        if moving {
            self.wake(view, SCROLL_FRAME);
        }

        // The content is drawn on a copy of the pixels under `view` and
        // put back, so nothing spills over the area's edges. Outside the
        // part being redrawn there is nothing to copy, but `body` still
        // runs: its controls must be found by the mouse.
        let cut = self.canvas.cut(seen);
        let visible = cut.is_some();
        let nowhere = Rect::new(-1.0, -1.0, 1.0, 1.0);
        if let Some((mut pm, px)) = cut.or_else(|| Some((Pixmap::new(1, 1)?, nowhere))) {
            let mut inner = Ui {
                canvas: Canvas::new(pm.as_mut(), px, k),
                text: &mut *self.text,
                input: self.input,
                memory: &mut *self.memory,
                size: self.size,
                now,
                clip: Some(seen),
            };
            body(&mut inner, view.y - at);
            if visible {
                self.canvas.put(&pm, px);
            }
        }

        if max <= 0.0 {
            return None;
        }
        let rect = Rect::new(
            view.right() - thumb_gap - thumb_w,
            view.y + track * at / max,
            thumb_w,
            thumb_h,
        );
        // Easier to catch than the thin bar that is drawn.
        let grip = Rect::new(
            rect.x - thumb_gap,
            rect.y,
            thumb_w + 2.0 * thumb_gap,
            thumb_h,
        );
        let resp = self.interact_plain(thumb_id, grip);
        if resp.pressed {
            if let Some(st) = self.memory.scrolls.get_mut(&id) {
                st.grab = my - rect.y;
            }
        }
        Some(Thumb {
            rect,
            hot: resp.hovered || resp.held,
        })
    }

    /// A value that follows `to` (0.0-1.0) smoothly: it gets there in
    /// `time` and eases in and out. Give it where the control is drawn;
    /// only that part of the window is redrawn while the value moves.
    ///
    /// For what should not jump: a hover highlight fading in, a switch's
    /// knob sliding across. The first time an `id` is seen the value is
    /// already at `to`.
    pub fn animate(&mut self, id: Id, r: Rect, to: f32, time: Duration) -> f32 {
        let now = self.now;
        let a = self.memory.anims.entry(id).or_insert(Anim {
            at: to,
            to,
            seen: now,
        });
        if a.at == a.to {
            a.seen = now; // at rest: the movement starts from this frame
        }
        a.to = to;
        let step = (now - a.seen).as_secs_f32() / time.as_secs_f32().max(0.001);
        a.at = if a.at < to {
            (a.at + step).min(to)
        } else {
            (a.at - step).max(to)
        };
        a.seen = now;
        let at = a.at;
        if at != to {
            self.wake(r, ANIM_FRAME);
        }
        at * at * (3.0 - 2.0 * at)
    }

    /// [`Ui::animate`] for something that is on or off.
    pub fn fade(&mut self, id: Id, r: Rect, on: bool, time: Duration) -> f32 {
        self.animate(id, r, if on { 1.0 } else { 0.0 }, time)
    }

    /// Opens the popup `id`, hanging from `anchor` (the control that
    /// opens it). One popup is open at a time.
    pub fn open_popup(&mut self, id: Id, anchor: Rect) {
        self.memory.popup = Some((id, anchor));
        self.changed();
    }

    /// Closes the open popup.
    pub fn close_popup(&mut self) {
        if self.memory.popup.take().is_some() {
            self.changed();
        }
    }

    /// Whether the popup `id` is open.
    pub fn popup_open(&self, id: Id) -> bool {
        self.memory.popup.is_some_and(|(p, _)| p == id)
    }

    /// Call at the end of the frame, after everything else is drawn: when
    /// the popup `id` is open, returns what it hangs from, and the app
    /// draws the popup there, on top of the window.
    ///
    /// While it is open nothing under it takes the mouse; a press outside
    /// it or Escape closes it.
    pub fn popup(&mut self, id: Id) -> Option<Rect> {
        let (_, anchor) = self.memory.popup.filter(|(p, _)| *p == id)?;
        // Covers the window; the popup's own controls come after it and
        // so are found first.
        let outside = self.interact_plain(id ^ 0x706F_7075, self.bounds());
        if outside.pressed || self.input.keys.contains(&Key::Escape) {
            self.close_popup();
            return None;
        }
        Some(anchor)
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

    /// Asks the window to move, minimise, maximise, hide, show or close.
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

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs one frame 100x100 at `now` with the mouse as given.
    fn frame<R>(
        memory: &mut Memory,
        input: &Input,
        now: Instant,
        f: impl FnOnce(&mut Ui<'_>) -> R,
    ) -> R {
        let mut pm = Pixmap::new(100, 100).unwrap();
        let mut text = Text::new(&[]);
        memory.hits.clear();
        let mut ui = Ui {
            canvas: Canvas::new(pm.as_mut(), Rect::new(0.0, 0.0, 100.0, 100.0), 1.0),
            text: &mut text,
            input,
            memory,
            size: (100.0, 100.0),
            now,
            clip: None,
        };
        let out = f(&mut ui);
        // What the window does between frames.
        let (x, y) = input.mouse;
        if input.released {
            memory.active = None;
        }
        if memory.active.is_none() {
            memory.hot = memory.at(x, y).map(|(_, id)| id);
        }
        out
    }

    #[test]
    fn a_value_moves_smoothly_and_then_rests() {
        let mut memory = Memory::default();
        let input = Input::default();
        let r = Rect::new(0.0, 0.0, 10.0, 10.0);
        let time = Duration::from_millis(100);
        let start = Instant::now();
        let at = |memory: &mut Memory, ms: u64, to: f32| {
            let now = start + Duration::from_millis(ms);
            frame(memory, &input, now, |ui| ui.animate(1, r, to, time))
        };
        // First seen: already there, nothing to redraw.
        assert_eq!(at(&mut memory, 0, 0.0), 0.0);
        assert!(memory.wakes.is_empty());
        // Long after, it is switched on: the movement starts now.
        assert_eq!(at(&mut memory, 5000, 1.0), 0.0);
        assert_eq!(memory.wakes.len(), 1);
        assert!((at(&mut memory, 5050, 1.0) - 0.5).abs() < 0.01);
        // Turned back half way: returns from where it is.
        assert!(at(&mut memory, 5075, 0.0) < 0.5);
        memory.wakes.clear();
        assert_eq!(at(&mut memory, 5200, 0.0), 0.0);
        assert!(memory.wakes.is_empty());
    }

    #[test]
    fn the_scroll_thumb_is_dragged_with_the_mouse() {
        let mut memory = Memory::default();
        let now = Instant::now();
        let view = Rect::new(0.0, 0.0, 100.0, 100.0);
        // Content four times the view: the thumb is 28 high (the least),
        // its top travels 72, the content 300.
        let run = |memory: &mut Memory, input: &Input| {
            let mut top = 0.0;
            let thumb = frame(memory, input, now, |ui| {
                ui.scroll(7, view, 400.0, |_, y| top = y)
            });
            (thumb.unwrap(), top)
        };
        let mut input = Input {
            mouse: (95.0, 10.0),
            ..Input::default()
        };
        let (thumb, top) = run(&mut memory, &input);
        assert_eq!((thumb.rect.y, top), (0.0, 0.0));
        run(&mut memory, &input); // the mouse is found over the thumb
        input.pressed = true;
        input.down = true;
        assert!(run(&mut memory, &input).0.hot);
        input.pressed = false;
        input.mouse = (95.0, 46.0); // 36 down: half the way
        let (thumb, top) = run(&mut memory, &input);
        assert_eq!((thumb.rect.y, top), (36.0, -150.0));
        input.mouse = (300.0, 900.0); // far past the end, off the bar
        let (thumb, top) = run(&mut memory, &input);
        assert_eq!((thumb.rect.y, top), (72.0, -300.0));
        input.down = false;
        input.released = true;
        run(&mut memory, &input);
        input.released = false;
        input.mouse = (95.0, 10.0);
        assert_eq!(run(&mut memory, &input).1, -300.0);
    }
}
