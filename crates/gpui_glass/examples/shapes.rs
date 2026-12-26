//! Glass cut to the shape that is picked, over the desktop, with a small one of the same shape over its
//! text. Escape closes it.
//!
//! Usage: `cargo run -p gpui_glass --example shapes`, where the `panel` example runs.

#[cfg(not(any(target_os = "windows", target_os = "linux")))]
fn main() {
    eprintln!("this example runs on Windows and Linux only");
}

#[cfg(any(target_os = "windows", target_os = "linux"))]
fn main() {
    example::main()
}

#[cfg(any(target_os = "windows", target_os = "linux"))]
mod desktop;

#[cfg(any(target_os = "windows", target_os = "linux"))]
mod example {
    use gpui::{
        Bounds, Context, FocusHandle, KeyDownEvent, Pixels, Window, div, point, prelude::*, px,
        rgba, size, white,
    };
    use gpui_glass::controls::picker;
    use gpui_glass::{Bar, DesktopGlass, Form, Kind, Outline, look};

    use crate::desktop;

    /// The window, whose glass is cut above the picker.
    const SIZE: (f32, f32) = (600.0, 420.0);
    const PICKER: f32 = 40.0;
    const ACROSS: f32 = 370.0;

    /// The shapes to pick from, `across` in size.
    const SHAPES: [(&str, fn(f32) -> Form); 7] = [
        ("Circle", Form::circle),
        ("Squircle", |across| Form::squircle(across, across)),
        ("Hexagon", |across| Form::polygon(6, across, across * 0.12)),
        ("Star", |across| Form::star(5, across, 0.42, across * 0.05)),
        ("Flower", |across| Form::flower(6, across, 0.2)),
        ("Heart", Form::heart),
        ("Drop", |across| Form::drop(across * 0.75, across)),
    ];

    struct Shapes {
        glass: Option<DesktopGlass>,
        chosen: usize,
        focus: FocusHandle,
    }

    impl Shapes {
        fn new(at: Bounds<Pixels>, window: &mut Window, cx: &mut Context<Self>) -> Self {
            let (place, still) = desktop::place(at, window, cx);
            let glass = DesktopGlass::new(window, Kind::Live, place, cx)
                .map(|glass| glass.with_panel_lens(SIZE, false, cx))
                .inspect_err(|why| eprintln!("no glass: {why}"))
                .ok();
            let shapes = Self {
                glass,
                chosen: 0,
                focus: cx.focus_handle(),
            };
            shapes.focus.focus(window, cx);
            shapes.cut(cx);
            if let Some(shape) = shapes.glass.as_ref().map(DesktopGlass::shape) {
                cx.spawn(async move |_, _| {
                    let size = (still.right - still.left, still.bottom - still.top);
                    let outline = Outline {
                        x: 0.0,
                        y: 0.0,
                        width: size.0 as f32,
                        height: size.1 as f32 - PICKER * place.scale,
                        radius: 0.0,
                    };
                    let origin = (still.left, still.top);
                    shape.set(origin, size, place.scale, outline, Bar::default(), true);
                })
                .detach();
            }
            shapes
        }

        fn form(&self, across: f32) -> Form {
            SHAPES[self.chosen].1(across)
        }

        fn cut(&self, cx: &mut Context<Self>) {
            if let Some(glass) = &self.glass {
                let form = self.form(ACROSS);
                glass.shape().set_cut(Some(form.into()), cx);
            }
            cx.notify();
        }
    }

    impl Render for Shapes {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            // Only the lens can be cut.
            let cut = self.glass.as_ref().is_some_and(DesktopGlass::can_cut);
            let tint = match cut {
                true => look().tint(rgba(0x00000038)),
                false => rgba(0x202024f0),
            };
            let small = self.form(84.0);
            let labels = SHAPES.iter().map(|(name, _)| (*name).into()).collect();
            let choose = cx.listener(|shapes, at: &usize, _, cx| {
                shapes.chosen = *at;
                shapes.cut(cx);
            });
            div()
                .id("shapes")
                .track_focus(&self.focus)
                .on_key_down(|event: &KeyDownEvent, _, cx| {
                    if event.keystroke.key == "escape" {
                        cx.quit();
                    }
                })
                .size_full()
                .relative()
                .text_color(white())
                .child(
                    div()
                        .absolute()
                        .w_full()
                        .h(px(SIZE.1 - PICKER))
                        .child(self.form(ACROSS).face(tint)),
                )
                .child(
                    div()
                        .absolute()
                        .w_full()
                        .h(px(SIZE.1 - PICKER))
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .text_xl()
                        .child("Any shape"),
                )
                .child(
                    div()
                        .absolute()
                        .left(px(SIZE.0 / 2.0 + 4.0))
                        .top(px((SIZE.1 - PICKER) / 2.0 - 60.0))
                        .w(small.size().width)
                        .h(small.size().height)
                        .child(small.glass().magnify(1.3)),
                )
                .child(
                    div()
                        .absolute()
                        .bottom(px(4.0))
                        .w_full()
                        .flex()
                        .justify_center()
                        .child(div().rounded_full().bg(rgba(0x202024f0)).child(picker(
                            "shape",
                            labels,
                            self.chosen,
                            move |at, window, cx| {
                                choose(&at, window, cx);
                            },
                        ))),
                )
        }
    }

    pub(crate) fn main() {
        let at = Bounds::new(point(px(260.0), px(140.0)), size(px(SIZE.0), px(SIZE.1)));
        desktop::open(at, move |window, cx| {
            cx.new(|cx| Shapes::new(at, window, cx))
        });
    }
}
