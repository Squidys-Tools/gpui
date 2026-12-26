//! How a switch moves, for an app that holds its state itself, as one whose whole row flips it does.

use gpui::{
    App, IntoElement, MouseButton, MouseMoveEvent, MouseUpEvent, Pixels, Styled, Window, canvas,
};

use super::switch::{SWITCH_KNOB, SWITCH_TRAVEL};
use super::{Drawn, Knob};

/// A pressed switch. What holds it steps it, and draws it with [`super::switch_face`].
#[derive(Clone, Copy, Debug)]
pub struct Flip {
    knob: Knob,
    on: bool,
}

impl Flip {
    /// A switch, `on` or not, pressed with the pointer at `x`.
    pub fn press(on: bool, x: Pixels) -> Self {
        let mut flip = Self {
            knob: Knob::new(share(on), SWITCH_TRAVEL, SWITCH_KNOB.0),
            on,
        };
        flip.press_again(x);
        flip
    }

    /// Pressed again, perhaps before it landed.
    pub fn press_again(&mut self, x: Pixels) {
        self.knob.press(x.into(), None);
    }

    pub fn drag(&mut self, x: Pixels) {
        self.knob.drag(x.into());
    }

    /// The pointer let go: what a drag turned the switch to, if it did.
    pub fn let_go(&mut self) -> Option<bool> {
        if !self.knob.is_held() {
            return None;
        }
        let was = self.on;
        if self.knob.was_dragged() {
            self.on = self.knob.place() >= 0.5;
        }
        self.knob.release(share(self.on));
        (self.on != was).then_some(self.on)
    }

    /// Clicked: what it turns to, unless the click was the end of a drag.
    pub fn click(&mut self) -> Option<bool> {
        if self.knob.was_dragged() {
            return None;
        }
        self.on = !self.on;
        self.knob.release(share(self.on));
        Some(self.on)
    }

    pub fn is_on(&self) -> bool {
        self.on
    }

    pub fn is_held(&self) -> bool {
        self.knob.is_held()
    }

    pub fn step(&mut self, dt: f32) -> bool {
        self.knob.step(dt)
    }

    pub fn drawn(&self) -> Drawn {
        self.knob.drawn()
    }
}

fn share(on: bool) -> f32 {
    f32::from(u8::from(on))
}

/// Hears the pointer wherever it goes while a control is held: `moved` with its x, and `ended` when
/// the button is up again. For as long as the control is held, and not after.
pub fn pointer(
    moved: impl Fn(Pixels, &mut Window, &mut App) + 'static,
    ended: impl Fn(&mut Window, &mut App) + Clone + 'static,
) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |_, (), window, _| {
            let up = ended.clone();
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                if !phase.bubble() {
                    return;
                }
                match event.pressed_button {
                    Some(MouseButton::Left) => moved(event.position.x, window, cx),
                    // The button went up where this window couldn't hear it.
                    Some(_) | None => ended(window, cx),
                }
            });
            window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                if phase.bubble() && event.button == MouseButton::Left {
                    up(window, cx);
                }
            });
        },
    )
    .absolute()
    .size_0()
}
