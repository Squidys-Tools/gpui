#![cfg(any(target_os = "linux", target_os = "freebsd"))]
#![doc = include_str!("../README.md")]

mod linux;

/// breve: placing and dragging layer surfaces.
#[cfg(feature = "wayland")]
pub use linux::layer_move;
#[cfg(feature = "test-support")]
pub use linux::visual_test_platform;
pub use linux::{current_platform, hide_pointer, linux_platform};
