//! Armorium UI: the small toolkit Armorium's window is built with.
//!
//! It is made for this one app, not as a general library: a window without
//! a GPU ([`window`], on winit and softbuffer), drawing ([`canvas`], on
//! tiny-skia), text ([`text`], on cosmic-text), translations ([`i18n`]) and
//! the frame model ([`ui`]): the app describes the window in one function
//! that runs for every frame, and only the changed part is drawn again.
//!
//! The app's own controls (plates, chips, sliders) live with the app; this
//! crate only knows rectangles, colours, text and the mouse.

pub mod canvas;
pub mod clipboard;
pub mod edit;
pub mod geom;
pub mod i18n;
pub mod text;
pub mod ui;
#[cfg(windows)]
mod win32;
pub mod window;

pub use canvas::{Canvas, Image, Layer};
pub use edit::{Done, TextEdit};
pub use geom::{Color, Rect};
pub use i18n::Catalog;
pub use text::{Align, Fit, Font, Text};
pub use ui::{id, key, Id, Input, Key, Memory, Response, Stroke, Thumb, Ui, WindowCommand};
pub use window::{run, run_with, App, Backdrop, Options, Waker};
