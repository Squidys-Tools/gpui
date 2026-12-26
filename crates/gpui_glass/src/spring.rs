//! Damped spring, the same model Framer Motion uses for `type: "spring"`.
//!
//! Integrated with fixed sub-steps so the result doesn't depend on frame rate and
//! a long frame (window dragged, GPU stall) can't blow the simulation up.

#[derive(Clone, Copy, Debug)]
pub(crate) struct SpringConfig {
    pub(crate) stiffness: f32,
    pub(crate) damping: f32,
    pub(crate) mass: f32,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Spring {
    pub(crate) value: f32,
    pub(crate) velocity: f32,
    pub(crate) target: f32,
    config: SpringConfig,
}

const SUBSTEP: f32 = 1.0 / 240.0;
/// The most of a spring's motion one frame may cover. A frame that comes late (the first draw
/// of a page, a busy machine) pauses the motion for its length instead of jumping it ahead.
const MAX_FRAME: f32 = 1.0 / 30.0;
const REST_DELTA: f32 = 0.05;
const REST_SPEED: f32 = 0.5;

impl Spring {
    pub(crate) fn new(value: f32, config: SpringConfig) -> Self {
        Self {
            value,
            velocity: 0.0,
            target: value,
            config,
        }
    }

    pub(crate) fn set_target(&mut self, target: f32) {
        self.target = target;
    }

    /// Move with `config` from now on, keeping the value and speed it has.
    pub(crate) fn set_config(&mut self, config: SpringConfig) {
        self.config = config;
    }

    pub(crate) fn is_settled(&self) -> bool {
        (self.target - self.value).abs() < REST_DELTA && self.velocity.abs() < REST_SPEED
    }

    /// Advance by `dt` seconds. Returns true while still moving.
    pub(crate) fn step(&mut self, dt: f32) -> bool {
        if self.is_settled() {
            self.value = self.target;
            self.velocity = 0.0;
            return false;
        }
        let mut remaining = dt.clamp(0.0, MAX_FRAME);
        while remaining > 0.0 {
            let h = remaining.min(SUBSTEP);
            let displacement = self.value - self.target;
            let accel = (-self.config.stiffness * displacement
                - self.config.damping * self.velocity)
                / self.config.mass;
            // Semi-implicit Euler: stable for stiff springs at this step size.
            self.velocity += accel * h;
            self.value += self.velocity * h;
            remaining -= h;
        }
        if self.is_settled() {
            self.value = self.target;
            self.velocity = 0.0;
            return false;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIVELY: SpringConfig = SpringConfig {
        stiffness: 420.0,
        damping: 28.0,
        mass: 1.0,
    };

    #[test]
    fn it_lands_exactly_and_the_same_at_any_frame_rate() {
        let after = |frame: f32, frames: usize| {
            let mut spring = Spring::new(0.0, LIVELY);
            spring.set_target(100.0);
            (0..frames).for_each(|_| {
                spring.step(frame);
            });
            spring.value
        };
        assert!((after(1.0 / 60.0, 9) - after(1.0 / 120.0, 18)).abs() < 2.0);
        assert_eq!(after(1.0 / 60.0, 600), 100.0);
    }

    #[test]
    fn a_late_frame_pauses_the_motion_instead_of_jumping_it() {
        let after = |dt: f32| {
            let mut spring = Spring::new(0.0, LIVELY);
            spring.set_target(100.0);
            spring.step(dt);
            spring.value
        };
        assert_eq!(after(5.0), after(MAX_FRAME));
    }
}
