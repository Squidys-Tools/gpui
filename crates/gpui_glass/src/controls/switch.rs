//! A switch: its knob melts into glass under the pointer, and is dragged across or clicked over.

use std::rc::Rc;
use std::time::Instant;

use gpui::{
    App, Div, ElementId, Entity, MouseButton, MouseDownEvent, Rgba, Window, div, prelude::*, px,
};

use super::{Drawn, Flip, knob, pointer};

/// A switch's track and its solid knob, in logical pixels, and how far the knob travels.
const SWITCH: (f32, f32) = (38.0, 18.0);
pub(super) const SWITCH_KNOB: (f32, f32) = (22.0, 14.0);
pub(super) const SWITCH_TRAVEL: f32 = SWITCH.0 - SWITCH_KNOB.0 - 2.0 * SWITCH_INSET;
/// A held knob covers its track, whose edges show in it all the same.
const SWITCH_SQUEEZE: f32 = 0.2;
const SWITCH_INSET: f32 = (SWITCH.1 - SWITCH_KNOB.1) / 2.0;

/// How a [`switch`] is drawn, its knob as `drawn`, for one that a [`Flip`] moves: the track fills with colour as it goes across.
pub fn switch_face(drawn: Drawn) -> Div {
    let on = drawn.at.clamp(0.0, 1.0);
    let mix = |off: f32, lit: f32| off + (lit - off) * on;
    let track = Rgba {
        r: mix(1.0, 0.04),
        g: mix(1.0, 0.52),
        b: 1.0,
        a: mix(0.2, 1.0),
    };
    let centre = SWITCH_INSET + SWITCH_KNOB.0 / 2.0 + SWITCH_TRAVEL * drawn.at;
    div()
        .w(px(SWITCH.0))
        .h(px(SWITCH.1))
        .flex_none()
        .relative()
        .rounded_full()
        .bg(track)
        .child(knob(
            SWITCH_KNOB,
            (centre, SWITCH.1 / 2.0),
            drawn,
            SWITCH_SQUEEZE,
        ))
}

type Set = Rc<dyn Fn(bool, &mut Window, &mut App)>;

/// A switch to use as it is; see [`switch`].
#[derive(IntoElement)]
pub struct Switch {
    id: ElementId,
    on: bool,
    set: Set,
}

/// A switch, `on` or not; `set` hears it flipped, by a click or a drag.
pub fn switch(
    id: impl Into<ElementId>,
    on: bool,
    set: impl Fn(bool, &mut Window, &mut App) + 'static,
) -> Switch {
    Switch {
        id: id.into(),
        on,
        set: Rc::new(set),
    }
}

/// The switch as last pressed, if it was, and when it was last stepped, while it moves.
#[derive(Default)]
struct Hold {
    flip: Option<Flip>,
    moving: Option<Instant>,
}

impl Hold {
    fn step(&mut self) -> bool {
        let now = Instant::now();
        let dt = (self.moving).map_or(1.0 / 60.0, |last| (now - last).as_secs_f32());
        let moves = self.flip.as_mut().is_some_and(|flip| flip.step(dt));
        self.moving = moves.then_some(now);
        moves
    }
}

impl RenderOnce for Switch {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Self { id, on, set } = self;
        let hold = window.use_keyed_state(id.clone(), cx, |_, _| Hold::default());
        let (drawn, held) = hold.update(cx, |hold, _| {
            // Its owner has it another way than it was left.
            if hold
                .flip
                .is_some_and(|flip| !flip.is_held() && flip.is_on() != on)
            {
                hold.flip = None;
            }
            if hold.step() {
                window.request_animation_frame();
            }
            hold.flip.map_or_else(
                || (Drawn::resting(f32::from(u8::from(on))), false),
                |flip| (flip.drawn(), flip.is_held()),
            )
        });
        let pressed = hold.clone();
        switch_face(drawn)
            .id(id)
            .cursor_pointer()
            .on_mouse_down(MouseButton::Left, move |event: &MouseDownEvent, _, cx| {
                cx.stop_propagation();
                let x = event.position.x;
                pressed.update(cx, |hold, cx| {
                    match &mut hold.flip {
                        Some(flip) => flip.press_again(x),
                        None => hold.flip = Some(Flip::press(on, x)),
                    }
                    cx.notify();
                });
            })
            .on_click({
                let (hold, set) = (hold.clone(), set.clone());
                move |_, window, cx| {
                    tell(&hold, &set, Flip::click, window, cx);
                }
            })
            .when(held, |switch| {
                let dragged = hold.clone();
                switch.child(pointer(
                    move |x, _, cx| {
                        dragged.update(cx, |hold, cx| {
                            if let Some(flip) = &mut hold.flip {
                                flip.drag(x);
                            }
                            cx.notify();
                        });
                    },
                    move |window, cx| tell(&hold, &set, Flip::let_go, window, cx),
                ))
            })
    }
}

/// `end` the press, and tell `set` what that turned the switch to, if anything.
fn tell(
    hold: &Entity<Hold>,
    set: &Set,
    end: fn(&mut Flip) -> Option<bool>,
    window: &mut Window,
    cx: &mut App,
) {
    let to = hold.update(cx, |hold, cx| {
        cx.notify();
        hold.flip.as_mut().and_then(end)
    });
    if let Some(on) = to {
        set(on, window, cx);
    }
}
