//! Glass in separate petals, as a radial menu has them: the lens's [`Petals`] behind the window, and the
//! shapes of a petal and of the drop that flows into one, for GPUI's [`gpui::Glass`] over them.

pub(crate) mod shape;

pub use self::shape::{Wedge, curved, fill, flowing, polar};

/// Glass petals round a round one, and the drop that runs into those it passes.
/// Logical pixels from the ring's middle.
#[derive(Clone, Debug, PartialEq)]
pub struct Petals {
    pub count: usize,
    /// The first petal's angle.
    pub turn: f32,
    /// The petals' band, and half the gap between two and their corners.
    pub band: (f32, f32),
    pub half_gap: f32,
    pub corner: f32,
    /// The middle one's radius, and how far it runs into the petals.
    pub middle: f32,
    pub joins: f32,
    /// The drop's outline, and how far it runs into what is round it.
    pub held: Vec<(f32, f32)>,
    pub runs: f32,
}

/// A [`crate::Cut`] as the lens's shaders take it: `petals`, `petal`, `held`, `held_round` and
/// `outline_held` of their parameters, in physical pixels.
pub type Packed = [[f32; 4]; 4 + HELD / 2];

/// The most corners an outline can have; more are left out.
pub(crate) const HELD: usize = 64;

impl Petals {
    pub fn packed(&self, scale: f32) -> Packed {
        let mut packed = packed(&self.held, scale);
        packed[0] = [
            self.count as f32,
            self.turn,
            self.band.0 * scale,
            self.band.1 * scale,
        ];
        packed[1] = [self.half_gap, self.corner, self.middle, self.joins].map(|v| v * scale);
        packed[2][1] = self.runs * scale;
        packed
    }
}

/// An outline alone, as `held` of the shaders' parameters.
pub(crate) fn packed(outline: &[(f32, f32)], scale: f32) -> Packed {
    let held: Vec<_> = (outline.iter().take(HELD))
        .map(|&(x, y)| (x * scale, y * scale))
        .collect();
    let ends = |axis: fn(&(f32, f32)) -> f32| {
        (held.iter().map(axis)).fold((f32::MAX, f32::MIN), |(least, most), at| {
            (least.min(at), most.max(at))
        })
    };
    let ((left, right), (top, bottom)) = (ends(|at| at.0), ends(|at| at.1));
    let mut packed = [[0.0; 4]; 4 + HELD / 2];
    packed[2] = [held.len() as f32, 0.0, 0.0, 0.0];
    packed[3] = [
        (left + right) / 2.0,
        (top + bottom) / 2.0,
        (right - left).hypot(bottom - top) / 2.0,
        0.0,
    ];
    for (pair, corners) in packed[4..].iter_mut().zip(held.chunks(2)) {
        for (at, &(x, y)) in corners.iter().enumerate() {
            pair[at * 2] = x;
            pair[at * 2 + 1] = y;
        }
    }
    packed
}
