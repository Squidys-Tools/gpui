//! One of a few choices in a row, the chosen one under a white pill. Held, the pill is a drop of
//! glass over the labels that can be dragged to another choice.

use std::rc::Rc;
use std::time::Instant;

use gpui::{
    App, Div, ElementId, FontWeight, MouseButton, MouseDownEvent, Rgba, SharedString, TextRun,
    Window, div, prelude::*, px, rgb, rgba,
};

use super::{self as controls, Drawn, Knob, fade_in, pointer};
use crate::look;

const TEXT: f32 = 11.0;
const HEIGHT: f32 = 24.0;
/// Beside the longest label, and round the choices, which are all as wide as each other.
const PAD: f32 = 8.0;
const INSET: f32 = 2.0;
/// How far the drop swells, for each of its own heights a knob would: as much every way.
const SWELL: f32 = 14.0;
const INK: u32 = 0x000000;
const TRACK: u32 = 0xffffff1f;

type Choose = Rc<dyn Fn(usize, &mut Window, &mut App)>;

/// A picker to use as it is; see [`picker`].
#[derive(IntoElement)]
pub struct Picker {
    id: ElementId,
    labels: Vec<SharedString>,
    chosen: usize,
    choose: Choose,
}

/// A picker of `labels`; `choose` hears another one chosen.
pub fn picker(
    id: impl Into<ElementId>,
    labels: Vec<SharedString>,
    chosen: usize,
    choose: impl Fn(usize, &mut Window, &mut App) + 'static,
) -> Picker {
    Picker {
        id: id.into(),
        labels,
        chosen,
        choose: Rc::new(choose),
    }
}

struct Hold {
    knob: Knob,
    moving: Option<Instant>,
}

impl Hold {
    /// Step it, toward `place` if that was chosen elsewhere.
    fn step(&mut self, place: f32) -> bool {
        if !self.knob.is_held() && self.knob.place() != place {
            self.knob.release(place);
        }
        let now = Instant::now();
        let dt = (self.moving).map_or(1.0 / 60.0, |last| (now - last).as_secs_f32());
        self.moving = self.knob.step(dt).then_some(now);
        self.moving.is_some()
    }
}

/// Where the choices are, in logical pixels.
#[derive(Clone, Copy)]
struct Slots {
    count: usize,
    width: f32,
}

impl Slots {
    fn new(labels: &[SharedString], window: &Window) -> Self {
        let longest = labels.iter().map(|label| measure(label, window));
        Self {
            count: labels.len(),
            width: longest.fold(0.0, f32::max) + 2.0 * PAD,
        }
    }

    fn whole(self) -> f32 {
        self.width * self.count as f32 + 2.0 * INSET
    }

    fn left(self, at: usize) -> f32 {
        INSET + self.width * at as f32
    }

    fn last(self) -> f32 {
        self.count.saturating_sub(1).max(1) as f32
    }

    fn travel(self) -> f32 {
        self.width * self.last()
    }

    /// How far choice `at` is from the first to the last, 0 to 1.
    fn place(self, at: usize) -> f32 {
        at as f32 / self.last()
    }

    fn nearest(self, place: f32) -> usize {
        ((place * self.last()).round().max(0.0) as usize).min(self.count.saturating_sub(1))
    }
}

/// `label`'s width in its heaviest weight, so nothing moves as it is chosen.
fn measure(label: &SharedString, window: &Window) -> f32 {
    let mut font = window.text_style().font();
    font.weight = FontWeight::SEMIBOLD;
    let run = TextRun {
        len: label.len(),
        font,
        color: rgb(INK).into(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let line = (window.text_system()).layout_line(label, px(TEXT), &[run], None);
    f32::from(line.width).ceil()
}

/// Every label in its slot, in `color`.
fn row(labels: &[SharedString], slots: Slots, color: Rgba, weight: FontWeight) -> Div {
    let labels = labels.iter().enumerate().map(|(at, label)| {
        div()
            .absolute()
            .left(px(slots.left(at)))
            .w(px(slots.width))
            .h(px(HEIGHT))
            .flex()
            .items_center()
            .justify_center()
            .child(label.clone())
    });
    div()
        .absolute()
        .top_0()
        .left_0()
        .w(px(slots.whole()))
        .h(px(HEIGHT))
        .text_color(color)
        .font_weight(weight)
        .children(labels)
}

impl RenderOnce for Picker {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Self {
            id,
            labels,
            chosen,
            choose,
        } = self;
        let slots = Slots::new(&labels, window);
        let place = slots.place(chosen);
        let hold = window.use_keyed_state(id.clone(), cx, |_, _| Hold {
            knob: Knob::new(place, slots.travel(), HEIGHT * 2.0),
            moving: None,
        });
        let (drawn, held) = hold.update(cx, |hold, _| {
            if hold.step(place) {
                window.request_animation_frame();
            }
            (hold.knob.drawn(), hold.knob.is_held())
        });
        let pressed = (0..labels.len()).map(|at| {
            let (hold, place) = (hold.clone(), slots.place(at));
            div()
                .id(at)
                .absolute()
                .left(px(slots.left(at)))
                .w(px(slots.width))
                .h_full()
                .cursor_pointer()
                .on_mouse_down(MouseButton::Left, move |event: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    hold.update(cx, |hold, cx| {
                        hold.knob.press(event.position.x.into(), Some(place));
                        cx.notify();
                    });
                })
        });
        let let_go = Rc::new({
            let hold = hold.clone();
            move |window: &mut Window, cx: &mut App| {
                let to = hold.update(cx, |hold, cx| {
                    if !hold.knob.is_held() {
                        return None;
                    }
                    let to = slots.nearest(hold.knob.place());
                    hold.knob.release(slots.place(to));
                    cx.notify();
                    Some(to)
                });
                if let Some(to) = to.filter(|to| *to != chosen) {
                    choose(to, window, cx);
                }
            }
        });
        div()
            .id(id)
            .relative()
            .flex_none()
            .w(px(slots.whole()))
            .h(px(HEIGHT))
            .rounded_full()
            .bg(rgba(TRACK))
            .text_size(px(TEXT))
            .child(row(&labels, slots, rgb(0xffffff), FontWeight::NORMAL))
            .child(pill(&labels, slots, drawn))
            .children(pressed)
            // A click so quick that no frame came between its press and its end.
            .on_mouse_up(MouseButton::Left, {
                let let_go = let_go.clone();
                move |_, window, cx| let_go(window, cx)
            })
            .when(held, |picker| {
                picker.child(pointer(
                    move |x, _, cx| {
                        hold.update(cx, |hold, cx| {
                            hold.knob.drag(x.into());
                            cx.notify();
                        });
                    },
                    move |window, cx| let_go(window, cx),
                ))
            })
    }
}

/// The pill over the labels, with its own in black, and the drop of glass it melts into.
fn pill(labels: &[SharedString], slots: Slots, drawn: Drawn) -> Div {
    let width = slots.width + (drawn.width - 1.0) * SWELL;
    let height = HEIGHT - 2.0 * INSET + (drawn.height - 1.0) * SWELL;
    let centre = slots.left(0) + slots.width / 2.0 + slots.travel() * drawn.at;
    let (left, top) = (centre - width / 2.0, (HEIGHT - height) / 2.0);
    let solid = 1.0 - drawn.glass;
    let face = (solid > 0.0).then(|| {
        let lit = row(labels, slots, rgb(INK), FontWeight::SEMIBOLD);
        controls::chosen(div())
            .absolute()
            .size_full()
            .rounded_full()
            .overflow_hidden()
            .opacity(solid)
            .child(lit.left(px(-left)).top(px(-top)))
    });
    let glass = (drawn.glass > 0.0).then(|| look().drop().opacity(fade_in(drawn.glass)));
    div()
        .absolute()
        .left(px(left))
        .top(px(top))
        .w(px(width))
        .h(px(height))
        .children(face)
        .children(glass)
}
