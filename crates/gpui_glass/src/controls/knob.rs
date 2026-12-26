//! A switch's or slider's knob: held, it melts from solid into a bigger drop of clear glass; it
//! follows the pointer, stretches with its speed and wobbles as it stops, and gives a little when
//! pulled past an end. Let go, it springs to its place and is solid again as it lands.

use crate::spring::{Spring, SpringConfig};

/// The springs run 0 to 100: their rest thresholds suit pixels, not shares.
const FULL: f32 = 100.0;

/// Held to the pointer: close behind it, never past it.
const HELD: SpringConfig = SpringConfig {
    stiffness: 1000.0,
    damping: 63.0,
    mass: 1.0,
};
/// Let go, across to its place: a slight overshoot.
const LOOSE: SpringConfig = SpringConfig {
    stiffness: 340.0,
    damping: 28.0,
    mass: 1.0,
};
/// Growing and shrinking: bounces, as something soft does.
const SOFT: SpringConfig = SpringConfig {
    stiffness: 260.0,
    damping: 19.0,
    mass: 1.0,
};
/// Stretching: wobbles once or twice after it stops.
const JELLY: SpringConfig = SpringConfig {
    stiffness: 320.0,
    damping: 15.0,
    mass: 1.0,
};

/// How much bigger a held knob is.
const GROWN: f32 = 0.58;
/// How much a knob stretches for each of its own widths it moves in a second, and the most.
const STRETCH: f32 = 0.026;
const MOST_STRETCH: f32 = 0.3;
/// The furthest a knob is pulled past an end, in logical pixels.
const GIVE: f32 = 5.0;
/// A press that moves less than this, in logical pixels, is a click.
const SLOP: f32 = 3.0;
/// How near its place, of the whole way, a loose knob turns solid.
const NEAR: f32 = 0.12;

#[derive(Clone, Copy, Debug)]
struct Grab {
    /// Where the pointer went down, and where the knob was then.
    x: f32,
    at: f32,
    dragged: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct Knob {
    /// How far it travels, in logical pixels, and how wide it is.
    travel: f32,
    width: f32,
    at: Spring,
    melt: Spring,
    grown: Spring,
    stretch: Spring,
    grab: Option<Grab>,
    dragged: bool,
}

/// How a knob is drawn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Drawn {
    /// Its place, 0 to 1 along its travel, and a little past either end.
    pub at: f32,
    /// 0 solid to 1 glass.
    pub glass: f32,
    /// Its width and height, as shares of its own at rest.
    pub width: f32,
    pub height: f32,
}

impl Drawn {
    pub fn resting(at: f32) -> Self {
        Self {
            at,
            glass: 0.0,
            width: 1.0,
            height: 1.0,
        }
    }
}

impl Knob {
    /// A resting knob `width` wide, `at` of the way (0 to 1) along `travel`, in logical pixels.
    pub fn new(at: f32, travel: f32, width: f32) -> Self {
        Self {
            travel: travel.max(1.0),
            width: width.max(1.0),
            at: Spring::new(at * FULL, LOOSE),
            melt: Spring::new(0.0, HELD),
            grown: Spring::new(0.0, SOFT),
            stretch: Spring::new(0.0, JELLY),
            grab: None,
            dragged: false,
        }
    }

    /// The pointer went down at `x`, on the knob or, with `place`, on its track, which brings
    /// the knob there.
    pub fn press(&mut self, x: f32, place: Option<f32>) {
        let at = place.unwrap_or(self.at.target / FULL).clamp(0.0, 1.0);
        self.at.set_target(at * FULL);
        self.grab = Some(Grab {
            x,
            at,
            dragged: false,
        });
        self.dragged = false;
        self.melt.set_target(FULL);
        self.grown.set_target(FULL);
    }

    /// The pointer moved to `x`: the place it asks for now, if it holds the knob and has moved
    /// enough to drag it.
    pub fn drag(&mut self, x: f32) -> Option<f32> {
        let grab = self.grab.as_mut()?;
        if !grab.dragged && (x - grab.x).abs() < SLOP {
            return None;
        }
        grab.dragged = true;
        self.dragged = true;
        let wanted = grab.at + (x - grab.x) / self.travel;
        let place = wanted.clamp(0.0, 1.0);
        let past = (wanted - place) * self.travel;
        let give = GIVE * past / (past.abs() + 6.0 * GIVE);
        self.at.set_config(HELD);
        self.at.set_target((place + give / self.travel) * FULL);
        Some(place)
    }

    /// The pointer let go, and the knob goes to `at`.
    pub fn release(&mut self, at: f32) {
        self.grab = None;
        self.at.set_config(LOOSE);
        self.at.set_target(at * FULL);
        self.land();
    }

    pub fn is_held(&self) -> bool {
        self.grab.is_some()
    }

    /// Whether the press under way, or the last one, moved the knob: then its end is no click.
    pub fn was_dragged(&self) -> bool {
        self.dragged
    }

    /// Where it is going, 0 to 1.
    pub fn place(&self) -> f32 {
        (self.at.target / FULL).clamp(0.0, 1.0)
    }

    /// Advance by `dt` seconds. True while still moving: never for one held still.
    pub fn step(&mut self, dt: f32) -> bool {
        let moving = self.at.step(dt);
        let widths = self.at.velocity.abs() / FULL * self.travel / self.width;
        self.stretch
            .set_target((widths * STRETCH).min(MOST_STRETCH) * FULL);
        self.land();
        self.melt.step(dt) | self.grown.step(dt) | self.stretch.step(dt) | moving
    }

    pub fn drawn(&self) -> Drawn {
        let size = 1.0 + GROWN * self.grown.value / FULL;
        let stretch = self.stretch.value / FULL;
        Drawn {
            at: self.at.value / FULL,
            glass: (self.melt.value / FULL).clamp(0.0, 1.0),
            width: size * (1.0 + stretch),
            height: size * (1.0 - stretch * 0.6),
        }
    }

    /// Solid and its own size again once let go and nearly there, and glass on the way.
    fn land(&mut self) {
        if self.grab.is_none() {
            let near = (self.at.target - self.at.value).abs() < FULL * NEAR;
            let glass = if near { 0.0 } else { FULL };
            self.melt.set_target(glass);
            self.grown.set_target(glass);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FRAME: f32 = 1.0 / 60.0;

    fn switch(at: f32) -> Knob {
        Knob::new(at, 14.0, 22.0)
    }

    fn settle(knob: &mut Knob) {
        for _ in 0..600 {
            if !knob.step(FRAME) {
                return;
            }
        }
        panic!("still moving after ten seconds: {knob:?}");
    }

    #[test]
    fn a_held_press_grows_into_glass_and_rests() {
        let mut knob = switch(0.0);
        knob.press(50.0, None);
        settle(&mut knob);
        let held = Drawn {
            at: 0.0,
            glass: 1.0,
            width: 1.0 + GROWN,
            height: 1.0 + GROWN,
        };
        assert_eq!(knob.drawn(), held);
        assert!(!knob.was_dragged());
        knob.release(0.0);
        settle(&mut knob);
        assert_eq!(knob.drawn(), Drawn::resting(0.0));
    }

    #[test]
    fn a_click_is_glass_on_the_way_across_and_solid_once_there() {
        // So quick that no frame came between the press and its end.
        let mut knob = switch(0.0);
        knob.press(50.0, None);
        // The release is heard before the click it makes.
        knob.release(0.0);
        knob.release(1.0);
        let mut most: f32 = 0.0;
        while knob.drawn().at < 0.7 {
            assert!(knob.step(FRAME));
            most = most.max(knob.drawn().glass);
        }
        assert!(most > 0.7, "melted only {most}");
        settle(&mut knob);
        assert_eq!(knob.drawn(), Drawn::resting(1.0));
    }

    #[test]
    fn it_follows_the_pointer_and_gives_a_little_past_an_end() {
        let mut knob = switch(0.0);
        knob.press(50.0, None);
        assert_eq!(knob.drag(52.0), None, "still a click");
        assert_eq!(knob.drag(57.0), Some(0.5));
        settle(&mut knob);
        assert_eq!(knob.drawn().at, 0.5);
        assert_eq!(knob.drag(500.0), Some(1.0));
        settle(&mut knob);
        let past = (knob.drawn().at - 1.0) * 14.0;
        assert!((3.0..GIVE).contains(&past), "{past} px past the end");
        assert!(knob.was_dragged());
        knob.release(1.0);
        settle(&mut knob);
        assert_eq!(knob.drawn(), Drawn::resting(1.0));
    }

    #[test]
    fn moving_stretches_it_and_stopping_makes_it_wobble() {
        let mut knob = Knob::new(0.0, 100.0, 22.0);
        knob.press(0.0, None);
        settle(&mut knob);
        let (mut widest, mut shortest) = (0.0f32, f32::MAX);
        for x in 1..=10 {
            knob.drag(x as f32 * 8.0);
            knob.step(FRAME);
            widest = widest.max(knob.drawn().width);
            shortest = shortest.min(knob.drawn().height);
        }
        assert!(widest > 1.75 && shortest < 1.5, "{widest} by {shortest}");
        let mut narrowest = f32::MAX;
        while knob.step(FRAME) {
            narrowest = narrowest.min(knob.drawn().width);
        }
        assert!(narrowest < 1.55, "never wobbled: {narrowest}");
    }

    #[test]
    fn a_press_on_the_track_brings_it_there() {
        let mut knob = Knob::new(0.0, 100.0, 22.0);
        knob.press(40.0, Some(0.4));
        assert_eq!(knob.place(), 0.4);
        assert_eq!(knob.drag(60.0), Some(0.6));
    }

    #[test]
    fn flipped_back_midway_it_turns_round_from_where_it_is() {
        let mut knob = switch(0.0);
        knob.press(50.0, None);
        knob.release(1.0);
        for _ in 0..5 {
            knob.step(FRAME);
        }
        let midway = knob.drawn().at;
        knob.press(50.0, None);
        knob.release(0.0);
        assert_eq!(knob.drawn().at, midway);
        settle(&mut knob);
        assert_eq!(knob.drawn(), Drawn::resting(0.0));
    }
}
