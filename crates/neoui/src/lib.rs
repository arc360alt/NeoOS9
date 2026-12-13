//! neoui: the NeoOS 9 application toolkit for X11.
//!
//! Applications implement [`App`] and draw their windows in immediate
//! mode through [`Ui`]. Menus are published to the global menu bar; the
//! runtime routes menu choices and ⌘-shortcuts back to the app.

pub mod app;
pub mod dialogs;
pub mod drag;
pub mod menutrack;
pub mod text;
pub mod ui;
pub mod x;
pub mod xdg;

pub use app::{run, std_menus, App, Cx, DragResult, WinId, WinKind, WindowSpec};
pub use platinum;
pub use platinum::menu::{Menu, MenuItem};
pub use dialogs::FileOpts;
pub use text::TextBuf;
pub use ui::{FieldResp, ListResp, ListRow, ListState, Ui};
pub use x::{Key, KeyEvent, Mods, Waker, X};
