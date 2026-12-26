//! Glass for GPUI apps, in one place. [`Glass`] is GPUI's own: a lens over what the window has
//! drawn under it. [`DesktopGlass`] is the glass behind a whole window, over whatever the desktop
//! has there, bent, blurred and lit in any rounded shape, or in separate [`Petals`].
//!
//! The window has to be transparent (`WindowBackgroundAppearance::Transparent`), and draws its tint
//! and content over the glass itself. On Windows 11 the compositor blurs the desktop live and a
//! Direct3D lens bends it. On Linux the lens is drawn with wgpu on a Wayland subsurface, over one
//! reading of the screen, and the compositor's own blur is used where it has one. X11 and GNOME
//! give an app neither, so [`DesktopGlass::is_bare`] tells a window to draw itself denser.
//!
//! The crate is empty on every other system.
#![cfg(any(target_os = "windows", target_os = "linux"))]

mod area;
#[cfg(target_os = "windows")]
mod pace;
mod petals;
#[cfg(target_os = "linux")]
mod rows;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
use linux as platform;
#[cfg(target_os = "windows")]
#[path = "windows/mod.rs"]
mod platform;

use std::sync::RwLock;

pub use self::petals::{Packed as PackedPetals, Petals};
pub use self::platform::{A_FRAME_BEHIND, CapsuleShape, DesktopGlass, Shape};
#[cfg(target_os = "linux")]
pub use self::platform::{
    Error, capture,
    gpu::{Gpu, Painter, Placed, Source},
    window_pictures,
};
#[cfg(target_os = "windows")]
pub use self::platform::{ready_petals, snapshot};
pub use gpui::Glass;

/// A rectangle of the desktop, in physical pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

/// Which glass of the compositor's to try. Linux has only one.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    /// The live copy, falling back to the host backdrop.
    Live,
    /// Only the host backdrop, whose blur is fixed.
    Host,
}

/// Where a window opens, for the systems that can't be asked before it has.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Place {
    pub display: Rect,
    pub scale: f32,
    /// The window itself, if it stays there until it closes. On Linux with no blur to be had, it
    /// gets a lens over what is there now, whether or not it asks for one.
    pub still: Option<Rect>,
}

/// A rounded rectangle in physical pixels of the window. Parts outside the window are cut off with
/// it, which is how a window hanging from the top edge gets a square top: its rounded top corners
/// sit above the window.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Outline {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub radius: f32,
}

/// A second glass in the window, such as a bar under it: clear, bent at its rim and mirrored there.
/// It can hold a drop of glass, such as a highlight being dragged. What isn't there has no height.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Bar {
    pub outline: Outline,
    pub drop: Outline,
    /// How far the drop has melted from solid (0) to glass (1).
    pub melted: f32,
}

/// How much glass blurs what is behind it: standard deviations, in logical pixels.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Blur {
    /// A window's own shape.
    pub window: f32,
    /// A panel of clear glass ([`DesktopGlass::with_panel_lens`]).
    pub panel: f32,
    /// A [`Bar`].
    pub capsule: f32,
}

impl Blur {
    pub const CLEAR: Blur = Blur {
        window: 4.0,
        panel: 2.0,
        capsule: 0.7,
    };
    pub const FROSTED: Blur = Blur {
        window: 12.0,
        panel: 12.0,
        capsule: 6.0,
    };

    fn lens(self, panel: bool) -> f32 {
        if panel { self.panel } else { self.window }
    }
}

static BLUR: RwLock<Blur> = RwLock::new(Blur::CLEAR);

/// Set how much every glass of the app blurs. Each takes it when it is next shaped.
pub fn set_blur(blur: Blur) {
    *BLUR
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = blur;
}

fn blur() -> Blur {
    *BLUR.read().unwrap_or_else(|poisoned| poisoned.into_inner())
}
