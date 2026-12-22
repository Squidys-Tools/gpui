#![cfg(any(target_os = "linux", target_os = "freebsd"))]
mod linux;

pub use linux::{current_platform, hide_pointer, linux_platform};
/// breve: placing and dragging layer surfaces, and giving them the keyboard.
#[cfg(feature = "wayland")]
pub use linux::{layer_keyboard, layer_move};
