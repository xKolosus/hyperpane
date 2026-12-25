//! A small retained UI toolkit built only from permissively licensed parts: tiny-skia,
//! rustybuzz/ttf-parser, png, `windows-sys`, and krilla for the optional PDF canvas.
//! It knows nothing about any app: fonts, colours and content come from the caller.
//!
//! - [`canvas`]: the drawing seam every widget uses; [`skia`] and (feature `pdf`) `pdf`
//!   implement it.
//! - [`text`]: font registration and shaping.
//! - [`theme`]: the colours and fonts the library's own drawing uses.
//! - [`widgets`]: the retained tree, layout, damage, focus and input handling.
//! - [`textedit`]: the text field's model (caret, selection, pre-edit, undo).
//! - [`platform`]: window, event loop, presenting, DPI, IME, clipboard (Win32 today).
//! - [`chart`], [`image`]: a bar chart and PNG thumbnails, drawn through the canvas.
//! - `access` (feature `access`, on by default): the tree for screen readers (AccessKit).
//! - [`gpu`]: the GPU device's lifetime for GPU layers (made when wanted, on a worker thread).
//! - [`layers`]: where each paint node is drawn (CPU, or a GPU layer), from measured frame times.
//! - [`table`]: editable tables from rows of nodes: columns, header, moving between cells.

// On Android the lint also asks for `const` where it already is.
#![cfg_attr(target_os = "android", allow(clippy::missing_const_for_thread_local))]

#[cfg(feature = "access")]
pub mod access;
pub mod canvas;
pub mod anim;
pub mod chart;
pub mod damage;
pub mod gpu;
pub mod image;
pub mod layers;
pub mod menu;
#[cfg(feature = "pdf")]
pub mod pdf;
pub mod platform;
pub mod pool;
mod record;
pub mod select;
pub mod skia;
mod stroke;
pub mod table;
pub mod text;
pub mod textedit;
pub mod theme;
pub mod touch;
#[doc(hidden)]
pub mod typing;
pub mod widgets;

pub use canvas::{Canvas, Color, Fill, Rect, Transform};
pub use menu::{ContextMenuHandle, ContextMenuStyle, MenuEntry, MenuItem};
pub use theme::{SystemColors, Theme};
pub use widgets::{place_popup_point, Align, Id, Len, Style, Ui, UiEvent};
