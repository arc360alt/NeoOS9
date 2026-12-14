//! Platinum: the NeoOS 9 look, as pure drawing code.
//!
//! Everything here draws into a software [`Canvas`]; the window manager,
//! the shell and applications share it so every part of the desktop looks
//! and measures the same. The measurements follow Apple's Mac OS 8 Human
//! Interface Guidelines figures (see docs/ in the ZacOS 9 project, whose
//! measured references and original artwork NeoOS 9 builds on).

pub mod canvas;
pub mod cursors;
pub mod font;
pub mod frame;
pub mod icons;
pub mod menu;
pub mod scale;
pub mod sound;
pub mod theme;
pub mod widgets;

pub use canvas::{gray, rgb, Canvas, Color, Image, Rect, BLACK, WHITE};
pub use scale::Scale;
pub use theme::{Accent, Settings};
