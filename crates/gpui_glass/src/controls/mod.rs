//! Controls that turn to glass while they are held, as macOS's do: a [`switch`], a [`slider`] and a
//! [`picker`] to use as they are, and the parts to make others from. A [`Knob`] is the motion and
//! [`knob`] draws it. They look right on a dark background, and draw nothing at rest that moves.

mod flip;
mod knob;
mod picker;
mod slider;
mod switch;

use gpui::{
    BoxShadow, Div, ParentElement, Styled, div, hsla, linear_color_stop, linear_gradient, point,
    px, rgb, rgba,
};

use crate::look;

pub use self::flip::{Flip, pointer};
pub use self::knob::{Drawn, Knob};
pub use self::picker::{Picker, picker};
pub use self::slider::{Slider, Track, slider};
pub use self::switch::{Switch, switch, switch_face};

/// What is chosen or on: a bright frosted face, for dark text.
pub fn chosen<E: Styled>(element: E) -> E {
    element
        .bg(linear_gradient(
            180.0,
            linear_color_stop(rgba(0xfffffff7), 0.0),
            linear_color_stop(rgba(0xe4e6ecf0), 1.0),
        ))
        .shadow(vec![lift(0.35)])
}

/// How much of a lens shows, `melted` from solid (0) to glass (1): it is there early, under the
/// solid face that still clears.
pub fn fade_in(melted: f32) -> f32 {
    (melted * 4.0).min(1.0)
}

/// A knob `size` at rest, its middle at `centre` of its parent: solid white, melting into a clear
/// lens over what its parent has drawn, with its edges showing `squeeze` more of that.
pub fn knob(size: (f32, f32), centre: (f32, f32), drawn: Drawn, squeeze: f32) -> Div {
    let (width, height) = (size.0 * drawn.width, size.1 * drawn.height);
    let solid = 1.0 - drawn.glass;
    let look = look();
    let lens = (drawn.glass > 0.0).then(|| {
        // It clears as it melts.
        (look.drop().squeeze(squeeze))
            .frost(solid.max(look.drop_frost))
            .opacity(fade_in(drawn.glass))
    });
    let face = (solid > 0.0).then(|| {
        div()
            .size_full()
            .rounded_full()
            .bg(linear_gradient(
                180.0,
                linear_color_stop(rgb(0xffffff), 0.0),
                linear_color_stop(rgb(0xe9eaee), 1.0),
            ))
            .opacity(solid)
    });
    div()
        .absolute()
        .left(px(centre.0 - width / 2.0))
        .top(px(centre.1 - height / 2.0))
        .w(px(width))
        .h(px(height))
        .rounded_full()
        .shadow(vec![lift(0.35 * solid)])
        .children(lens)
        .children(face)
}

fn lift(alpha: f32) -> BoxShadow {
    BoxShadow {
        color: hsla(0.0, 0.0, 0.0, alpha),
        offset: point(px(0.0), px(1.0)),
        blur_radius: px(3.0),
        spread_radius: px(0.0),
        inset: false,
    }
}
