//! A panel of glass over the desktop, with a drop of glass over its own text, and controls that change
//! how all of it looks. Escape closes it.
//!
//! Usage: `cargo run -p gpui_glass --example panel`, on Windows 11 or a wlroots-style Wayland
//! compositor (Sway, Hyprland, COSMIC).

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
        Bounds, Context, FocusHandle, KeyDownEvent, Pixels, SharedString, Window, div, point,
        prelude::*, px, rgba, size, white,
    };
    use gpui_glass::controls::{Track, slider, switch};
    use gpui_glass::{Bar, DesktopGlass, Finish, Kind, Look, Outline, Rect, look, set_look};

    use crate::desktop;

    const RADIUS: f32 = 32.0;

    struct Panel {
        glass: Option<DesktopGlass>,
        still: Rect,
        scale: f32,
        focus: FocusHandle,
    }

    impl Panel {
        fn new(at: Bounds<Pixels>, window: &mut Window, cx: &mut Context<Self>) -> Self {
            let (place, still) = desktop::place(at, window, cx);
            let glass = DesktopGlass::new(window, Kind::Live, place, cx)
                .map(|glass| {
                    let reach = (f32::from(at.size.width), f32::from(at.size.height));
                    glass.with_panel_lens(reach, false, cx)
                })
                .inspect_err(|why| eprintln!("no glass: {why}"))
                .ok();
            let panel = Self {
                glass,
                still,
                scale: place.scale,
                focus: cx.focus_handle(),
            };
            panel.focus.focus(window, cx);
            panel.shape(cx);
            panel
        }

        /// From a task and never inside a draw: on Windows it may move the lens's window.
        fn shape(&self, cx: &mut Context<Self>) {
            let (still, scale) = (self.still, self.scale);
            if let Some(shape) = self.glass.as_ref().map(DesktopGlass::shape) {
                cx.spawn(async move |_, _| {
                    let size = (still.right - still.left, still.bottom - still.top);
                    let outline = Outline {
                        x: 0.0,
                        y: 0.0,
                        width: size.0 as f32,
                        height: size.1 as f32,
                        radius: RADIUS * scale,
                    };
                    let origin = (still.left, still.top);
                    shape.set(origin, size, scale, outline, Bar::default(), true);
                })
                .detach();
            }
        }

        fn restyle(&self, look: Look, cx: &mut Context<Self>) {
            set_look(look);
            self.shape(cx);
        }

        /// A slider for one share of the look's finish, up to twice what it is made with.
        fn share(
            &self,
            name: &'static str,
            share: fn(&mut Finish) -> &mut f32,
            cx: &mut Context<Self>,
        ) -> impl IntoElement + use<> {
            let value = *share(&mut look().finish) / 2.0;
            let track = Track {
                thickness: 4.0,
                fill: rgba(0xffffffd9),
                knob: true,
            };
            let set = cx.listener(move |panel, value: &f32, _, cx| {
                let mut look = look();
                *share(&mut look.finish) = value * 2.0;
                panel.restyle(look, cx);
            });
            let slider = slider(name, value, 150.0, track, move |value, window, cx| {
                set(&value, window, cx);
            });
            row(name).child(slider)
        }
    }

    impl Render for Panel {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            // With nothing to soften what is behind, a denser tint keeps the text readable.
            let bare = (self.glass.as_ref()).is_none_or(|glass| glass.is_bare(true));
            let tint = look().tint(rgba(0x00000040));
            let flip = cx.listener(|panel, frosted: &bool, _, cx| {
                let kind = if *frosted { Look::FROSTED } else { Look::CLEAR };
                let finish = look().finish;
                panel.restyle(Look { finish, ..kind }, cx);
            });
            let frosted = look().density > 0.0;
            div()
                .id("panel")
                .track_focus(&self.focus)
                .on_key_down(|event: &KeyDownEvent, _, cx| {
                    if event.keystroke.key == "escape" {
                        cx.quit();
                    }
                })
                .size_full()
                .relative()
                .rounded(px(RADIUS))
                .bg(if bare { rgba(0x202024f0) } else { tint })
                .p_6()
                .text_color(white())
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .text_xl()
                        .child("Glass over the desktop,")
                        .child(div().child("and a drop of it over this text.")),
                )
                .child(
                    row("Frosted").child(switch("frosted", frosted, move |on, window, cx| {
                        flip(&on, window, cx)
                    })),
                )
                .child(self.share("Bend", |finish| &mut finish.bend, cx))
                .child(self.share("Light", |finish| &mut finish.light, cx))
                .child(self.share("Shade", |finish| &mut finish.shade, cx))
                .child(self.share("Colour", |finish| &mut finish.color, cx))
                .child(
                    div()
                        .absolute()
                        .left(px(150.0))
                        .top(px(28.0))
                        .size(px(76.0))
                        .child(look().glass().magnify(1.4)),
                )
        }
    }

    fn row(name: impl Into<SharedString>) -> gpui::Div {
        div()
            .flex()
            .justify_between()
            .items_center()
            .text_sm()
            .child(name.into())
    }

    pub(crate) fn main() {
        let at = Bounds::new(point(px(240.0), px(160.0)), size(px(460.0), px(250.0)));
        desktop::open(at, move |window, cx| {
            cx.new(|cx| Panel::new(at, window, cx))
        });
    }
}
