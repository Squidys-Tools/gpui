//! A slider: a track filled up to its value, and a glass knob that is dragged along it.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Instant;

use gpui::{
    App, Bounds, ElementId, Entity, MouseButton, MouseDownEvent, Pixels, Rgba, Window, canvas, div,
    linear_color_stop, linear_gradient, prelude::*, px, rgba,
};

use super::{Knob, pointer};

/// A solid knob's size.
const KNOB: (f32, f32) = (22.0, 14.0);
const HEIGHT: f32 = 16.0;
/// A value this near the knob's is the same one, back through its owner's arithmetic.
const SAME: f32 = 0.005;

/// How a slider is drawn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Track {
    /// The track's thickness.
    pub thickness: f32,
    /// The filled part's colour.
    pub fill: Rgba,
    /// Whether it has a knob, or only fills.
    pub knob: bool,
}

type Set = Rc<dyn Fn(f32, &mut Window, &mut App)>;

/// A slider to use as it is; see [`slider`].
#[derive(IntoElement)]
pub struct Slider {
    id: ElementId,
    value: f32,
    width: f32,
    track: Track,
    set: Set,
}

/// A slider from 0 to 1, `width` wide; `set` hears new values while it is held.
pub fn slider(
    id: impl Into<ElementId>,
    value: f32,
    width: f32,
    track: Track,
    set: impl Fn(f32, &mut Window, &mut App) + 'static,
) -> Slider {
    Slider {
        id: id.into(),
        value: value.clamp(0.0, 1.0),
        width,
        track,
        set: Rc::new(set),
    }
}

struct Hold {
    knob: Knob,
    /// When it was last stepped, while it moves.
    moving: Option<Instant>,
}

impl Hold {
    fn step(&mut self, value: f32) -> bool {
        if !self.knob.is_held() && (self.knob.place() - value).abs() > SAME {
            self.knob.release(value);
        }
        let now = Instant::now();
        let dt = (self.moving).map_or(1.0 / 60.0, |last| (now - last).as_secs_f32());
        self.moving = self.knob.step(dt).then_some(now);
        self.moving.is_some()
    }
}

impl RenderOnce for Slider {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Self {
            id,
            value,
            width,
            track,
            set,
        } = self;
        let knob = if track.knob { KNOB.0 } else { 0.0 };
        let travel = width - knob;
        let hold = window.use_keyed_state(id.clone(), cx, |_, _| Hold {
            knob: Knob::new(value, travel, KNOB.0),
            moving: None,
        });
        let (drawn, held) = hold.update(cx, |hold, _| {
            if hold.step(value) && track.knob {
                window.request_animation_frame();
            }
            (hold.knob.drawn(), hold.knob.is_held())
        });
        let filled = match track.knob {
            true => (knob / 2.0 + travel * drawn.at).clamp(0.0, width),
            false => width * value,
        };
        let bounds: Rc<Cell<Bounds<Pixels>>> = Rc::default();
        let seen = bounds.clone();
        let bar = div()
            .w_full()
            .h(px(track.thickness))
            .rounded_full()
            .bg(linear_gradient(
                180.0,
                linear_color_stop(rgba(0xffffff1f), 0.0),
                linear_color_stop(rgba(0xffffff33), 1.0),
            ))
            .child((div().w(px(filled)).h_full()).rounded_full().bg(track.fill));
        let pressed = (hold.clone(), set.clone());
        div()
            .id(id)
            .relative()
            .w(px(width))
            .h(px(HEIGHT))
            .flex()
            .items_center()
            .child(
                canvas(move |bounds, _, _| seen.set(bounds), |_, (), _, _| {})
                    .absolute()
                    .size_full(),
            )
            .child(bar)
            .when(track.knob, |slider| {
                let centre = (knob / 2.0 + travel * drawn.at, HEIGHT / 2.0);
                slider.child(super::knob(KNOB, centre, drawn, 0.0))
            })
            .on_mouse_down(
                MouseButton::Left,
                move |event: &MouseDownEvent, window, cx| {
                    let (hold, set) = &pressed;
                    let x = event.position.x;
                    let along = f32::from(x - bounds.get().origin.x) - knob / 2.0;
                    let to = (along / travel).clamp(0.0, 1.0);
                    let on_knob = (along - value * travel).abs() <= knob / 2.0;
                    hold.update(cx, |hold, cx| {
                        hold.knob.press(x.into(), (!on_knob).then_some(to));
                        cx.notify();
                    });
                    if !on_knob {
                        set(to, window, cx);
                    }
                },
            )
            // A click so quick that no frame came between its press and its end.
            .on_mouse_up(MouseButton::Left, {
                let hold = hold.clone();
                move |_, _, cx| let_go(&hold, cx)
            })
            .when(held, |slider| {
                let (dragged, ended) = (hold.clone(), hold);
                slider.child(pointer(
                    move |x, window, cx| {
                        let place = dragged.update(cx, |hold, cx| {
                            cx.notify();
                            hold.knob.drag(x.into())
                        });
                        if let Some(place) = place {
                            set(place, window, cx);
                        }
                    },
                    move |_, cx| let_go(&ended, cx),
                ))
            })
    }
}

fn let_go(hold: &Entity<Hold>, cx: &mut App) {
    hold.update(cx, |hold, cx| {
        if hold.knob.is_held() {
            let place = hold.knob.place();
            hold.knob.release(place);
            cx.notify();
        }
    });
}
