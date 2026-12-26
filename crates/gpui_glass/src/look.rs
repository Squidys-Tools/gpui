//! How glass looks: clear, frosted, or an app's own.

use std::sync::RwLock;

use gpui::{Finish, Glass, Rgba};

/// How every glass of an app looks. Start from [`Look::CLEAR`] or [`Look::FROSTED`] and change what
/// should differ:
///
/// ```ignore
/// set_look(Look {
///     finish: Finish { bend: 0.7, ..Finish::MADE },
///     ..Look::CLEAR
/// });
/// ```
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Look {
    /// The blur behind windows.
    pub blur: Blur,
    /// How glass bends, lights and shades, behind windows and in [`Look::glass`].
    pub finish: Finish,
    /// How much of the way to opaque [`Look::tint`] takes a tint, 0 to 1: text over busy glass
    /// stays legible.
    pub density: f32,
    /// What a held knob is tinted with, and how much it blurs, 0 to 1.
    pub drop_tint: Rgba,
    pub drop_frost: f32,
}

/// How much glass blurs what is behind it: standard deviations, in logical pixels.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Blur {
    /// A window's own shape.
    pub window: f32,
    /// A panel of clear glass ([`crate::DesktopGlass::with_panel_lens`]).
    pub panel: f32,
    /// A [`crate::Bar`].
    pub capsule: f32,
}

impl Blur {
    pub(crate) fn lens(self, panel: bool) -> f32 {
        if panel { self.panel } else { self.window }
    }
}

const FAINT_WHITE: Rgba = Rgba {
    r: 1.0,
    g: 1.0,
    b: 1.0,
    a: 20.0 / 255.0,
};

impl Look {
    /// Light: what is behind stays recognisable, though a panel's titles aren't read along with it.
    pub const CLEAR: Self = Self {
        blur: Blur {
            window: 4.0,
            panel: 2.0,
            capsule: 0.7,
        },
        finish: Finish::MADE,
        density: 0.0,
        drop_tint: FAINT_WHITE,
        drop_frost: 0.0,
    };
    /// Heavier blur under a denser tint.
    pub const FROSTED: Self = Self {
        blur: Blur {
            window: 12.0,
            panel: 12.0,
            capsule: 6.0,
        },
        density: 0.35,
        drop_frost: 1.0,
        ..Self::CLEAR
    };

    /// `tint`, painted over glass, as dense as this look has it.
    pub fn tint(&self, tint: Rgba) -> Rgba {
        Rgba {
            a: tint.a + (1.0 - tint.a) * self.density.clamp(0.0, 1.0),
            ..tint
        }
    }

    /// Glass over the window's own content, with nothing of its own but the finish.
    pub fn glass(&self) -> Glass {
        Glass::default().finish(self.finish)
    }

    /// The same, tinted as what is held is.
    pub fn drop(&self) -> Glass {
        self.glass().tint(self.drop_tint)
    }
}

impl Default for Look {
    fn default() -> Self {
        Self::CLEAR
    }
}

static LOOK: RwLock<Look> = RwLock::new(Look::CLEAR);

/// Set how every glass of the app looks. One behind a window takes it when it is next shaped, and
/// one inside a window when it is next drawn.
pub fn set_look(look: Look) {
    *LOOK
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = look;
}

/// How every glass of the app looks now.
pub fn look() -> Look {
    *LOOK.read().unwrap_or_else(|poisoned| poisoned.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_denser_look_only_takes_a_tint_nearer_to_opaque() {
        let tint = Rgba {
            r: 0.1,
            g: 0.2,
            b: 0.3,
            a: 0.4,
        };
        assert_eq!(Look::CLEAR.tint(tint), tint);
        let dense = Look::FROSTED.tint(tint);
        assert_eq!((dense.r, dense.g, dense.b), (0.1, 0.2, 0.3));
        assert!((dense.a - 0.61).abs() < 0.001, "{}", dense.a);
        let solid = Rgba { a: 1.0, ..tint };
        assert_eq!(Look::FROSTED.tint(solid), solid);
    }
}
