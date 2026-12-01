//! VT backend type boundary.
//!
//! Every crate outside `twitty-core` imports terminal mode, cell-flag, color, cursor, selection,
//! and terminal-event types from `twitty_core::vt` rather than depending on `alacritty_terminal`
//! directly. This isolates the VT engine strictly inside `twitty-core` so a future backend swap
//! (e.g. for native Kitty Graphics or Mode 2027 grapheme clustering) never leaks into UI, scene,
//! rendering, or app layers.

pub use alacritty_terminal::event::{Event as TermEvent, WindowSize};
pub use alacritty_terminal::index::{Direction, Side};
pub use alacritty_terminal::term::cell::Flags as CellFlags;
pub use alacritty_terminal::term::TermMode;
pub use alacritty_terminal::vte::ansi::{Color as AnsiColor, CursorShape, NamedColor, Rgb};
