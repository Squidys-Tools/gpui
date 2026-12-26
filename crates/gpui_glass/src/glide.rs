//! A highlight that glides to what is chosen. Its leading edges run ahead of its trailing ones, so
//! it stretches as it leaves, as a drop does, and gathers itself as it arrives.

use crate::spring::{Spring, SpringConfig};

/// The edges ahead, and the edges behind.
const LEAD: SpringConfig = SpringConfig {
    stiffness: 620.0,
    damping: 40.0,
    mass: 1.0,
};
const TRAIL: SpringConfig = SpringConfig {
    stiffness: 330.0,
    damping: 31.0,
    mass: 1.0,
};

/// A box in logical pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Place {
    pub left: f32,
    pub top: f32,
    pub width: f32,
    pub height: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct Glide {
    /// Its near and far edges, across and down.
    across: [Spring; 2],
    down: [Spring; 2],
}

impl Glide {
    /// Resting at `place`.
    pub fn new(place: Place) -> Self {
        let edges = |from: f32, length: f32| [from, from + length].map(|at| Spring::new(at, LEAD));
        Self {
            across: edges(place.left, place.width),
            down: edges(place.top, place.height),
        }
    }

    /// Glide to `place` from where it is.
    pub fn to(&mut self, place: Place) {
        send(&mut self.across, place.left, place.width);
        send(&mut self.down, place.top, place.height);
    }

    /// Advance by `dt` seconds. True while still moving.
    pub fn step(&mut self, dt: f32) -> bool {
        (self.across.iter_mut().chain(&mut self.down))
            .fold(false, |moving, edge| edge.step(dt) | moving)
    }

    pub fn place(&self) -> Place {
        let ([left, right], [top, bottom]) = (self.across, self.down);
        Place {
            left: left.value,
            top: top.value,
            width: (right.value - left.value).max(0.0),
            height: (bottom.value - top.value).max(0.0),
        }
    }
}

fn send(edges: &mut [Spring; 2], from: f32, length: f32) {
    let [near, far] = edges;
    if (near.target, far.target) == (from, from + length) {
        return;
    }
    let forward = from + length / 2.0 > (near.value + far.value) / 2.0;
    near.set_config(if forward { TRAIL } else { LEAD });
    far.set_config(if forward { LEAD } else { TRAIL });
    near.set_target(from);
    far.set_target(from + length);
}

#[cfg(test)]
mod tests {
    use super::*;

    const FRAME: f32 = 1.0 / 60.0;

    fn at(left: f32, top: f32) -> Place {
        Place {
            left,
            top,
            width: 100.0,
            height: 60.0,
        }
    }

    #[test]
    fn it_stretches_the_way_it_goes_and_lands_exactly() {
        for target in [at(300.0, 0.0), at(-300.0, 0.0)] {
            let mut glide = Glide::new(at(0.0, 0.0));
            glide.to(target);
            let mut widest: f32 = 0.0;
            for _ in 0..240 {
                if !glide.step(FRAME) {
                    break;
                }
                let place = glide.place();
                assert_eq!((place.top, place.height), (0.0, 60.0), "moved down");
                widest = widest.max(place.width);
            }
            assert!((130.0..220.0).contains(&widest), "stretched to {widest}");
            assert_eq!(glide.place(), target);
            assert!(!glide.step(FRAME));
        }
    }

    #[test]
    fn sent_back_midway_it_turns_round_without_a_jump() {
        let mut glide = Glide::new(at(0.0, 0.0));
        glide.to(at(300.0, 0.0));
        for _ in 0..5 {
            glide.step(FRAME);
        }
        let midway = glide.place();
        glide.to(at(0.0, 0.0));
        assert_eq!(glide.place(), midway);
        while glide.step(FRAME) {
            assert!(glide.place().width > 60.0, "folded up: {:?}", glide.place());
        }
        assert_eq!(glide.place(), at(0.0, 0.0));
    }
}
