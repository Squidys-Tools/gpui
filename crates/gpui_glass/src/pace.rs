//! How often a lens that follows the screen redraws.

/// Clean frames at full rate before a live glass slows down: about half a second at 30.
const SETTLE: u32 = 12;
/// While slowed, every this many clean frames is drawn anyway, in case a change went unreported.
const REFRESH: u32 = 5;

/// A live glass's pace: it follows what is behind at full rate while that changes, and slowly
/// once it has held still, redrawing only frames that changed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Pace {
    /// Frames in a row that reported no change.
    clean: u32,
}

/// What to do with a frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Step {
    /// Copy it in and redraw.
    pub(crate) draw: bool,
    /// The rate changes: [`Pace::is_still`] says to which.
    pub(crate) repace: bool,
}

impl Pace {
    /// A frame arrived; `dirty` if anything in it changed, or if that can't be told.
    pub(crate) fn frame(&mut self, dirty: bool) -> Step {
        if dirty {
            let repace = self.is_still();
            self.clean = 0;
            return Step { draw: true, repace };
        }
        self.clean = self.clean.saturating_add(1);
        Step {
            draw: self.clean > SETTLE && (self.clean - SETTLE).is_multiple_of(REFRESH),
            repace: self.clean == SETTLE,
        }
    }

    /// Whether what is behind has held still long enough to follow it slowly.
    pub(crate) fn is_still(&self) -> bool {
        self.clean >= SETTLE
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changes_are_drawn_and_still_frames_are_not() {
        let mut pace = Pace::default();
        assert!(pace.frame(true).draw);
        let step = pace.frame(false);
        assert!(!step.draw && !step.repace);
    }

    #[test]
    fn slows_once_still_and_speeds_up_on_the_next_change() {
        let mut pace = Pace::default();
        let mut repaced = 0;
        for _ in 0..SETTLE {
            repaced += u32::from(pace.frame(false).repace);
        }
        assert_eq!(repaced, 1);
        assert!(pace.is_still());
        let step = pace.frame(true);
        assert_eq!(
            step,
            Step {
                draw: true,
                repace: true
            }
        );
        assert!(!pace.is_still());
        assert!(!pace.frame(true).repace, "already at full rate");
    }

    #[test]
    fn still_glass_still_refreshes_now_and_then() {
        let mut pace = Pace::default();
        let drawn = (0..SETTLE + 4 * REFRESH)
            .filter(|_| pace.frame(false).draw)
            .count();
        assert_eq!(drawn, 4);
    }
}
