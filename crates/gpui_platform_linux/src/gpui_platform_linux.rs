#![cfg(any(target_os = "linux", target_os = "freebsd"))]
mod linux;

pub use linux::{current_platform, hide_pointer, linux_platform};
/// breve: placing and dragging layer surfaces.
#[cfg(feature = "wayland")]
pub use linux::layer_move;
