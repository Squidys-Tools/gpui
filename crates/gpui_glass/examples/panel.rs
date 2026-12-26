//! A panel of glass over the desktop, with a drop of glass over its own text. A click
//! closes it.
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
mod example {
    use gpui::{
        App, Bounds, Context, Pixels, Window, WindowBackgroundAppearance, WindowBounds, WindowKind,
        WindowOptions, div, point, prelude::*, px, rgba, size, white,
    };
    use gpui_glass::{Bar, DesktopGlass, Glass, Kind, Outline, Place, Rect};

    const RADIUS: f32 = 32.0;

    struct Panel {
        glass: Option<DesktopGlass>,
    }

    impl Panel {
        fn new(at: Bounds<Pixels>, window: &mut Window, cx: &mut Context<Self>) -> Self {
            let (display, scale) = display(window, cx);
            let still = physical(at, scale);
            let place = Place {
                display: display.unwrap_or(still),
                scale,
                still: Some(still),
            };
            let glass = DesktopGlass::new(window, Kind::Live, place, cx)
                .map(|glass| {
                    let reach = (f32::from(at.size.width), f32::from(at.size.height));
                    glass.with_panel_lens(reach, false, cx)
                })
                .inspect_err(|why| eprintln!("no glass: {why}"))
                .ok();
            // Shaped from a task and never inside a draw: on Windows it may move the lens's window.
            if let Some(shape) = glass.as_ref().map(DesktopGlass::shape) {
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
            Self { glass }
        }
    }

    impl Render for Panel {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            // With nothing to soften what is behind, a denser tint keeps the text readable.
            let bare = (self.glass.as_ref()).is_none_or(|glass| glass.is_bare(true));
            div()
                .id("panel")
                .size_full()
                .relative()
                .rounded(px(RADIUS))
                .bg(rgba(if bare { 0x202024f0 } else { 0x00000040 }))
                .p_6()
                .text_color(white())
                .text_xl()
                .child("Glass over the desktop,")
                .child(div().child("and a drop of it over this text."))
                .child(
                    div()
                        .absolute()
                        .left(px(150.0))
                        .top(px(28.0))
                        .size(px(76.0))
                        .child(Glass::default().magnify(1.4)),
                )
                .on_click(|_, _, cx| cx.quit())
        }
    }

    fn physical(bounds: Bounds<Pixels>, scale: f32) -> Rect {
        let px = |v: Pixels| (f32::from(v) * scale).round() as i32;
        Rect {
            left: px(bounds.left()),
            top: px(bounds.top()),
            right: px(bounds.right()),
            bottom: px(bounds.bottom()),
        }
    }

    /// The first display and its scale.
    #[cfg(target_os = "windows")]
    fn display(window: &Window, cx: &App) -> (Option<Rect>, f32) {
        let scale = window.scale_factor();
        let bounds = cx.primary_display().map(|display| display.bounds());
        (bounds.map(|bounds| physical(bounds, scale)), scale)
    }

    /// The same, from the compositor: a window on Wayland learns its scale only once it shows.
    #[cfg(target_os = "linux")]
    fn display(window: &Window, _: &App) -> (Option<Rect>, f32) {
        let displays = gpui_glass::capture::displays().unwrap_or_default();
        (displays.first()).map_or((None, window.scale_factor()), |display| {
            (Some(display.area), display.scale)
        })
    }

    #[cfg(target_os = "windows")]
    fn kind(_: Bounds<Pixels>) -> WindowKind {
        WindowKind::PopUp
    }

    /// A layer surface, since only its place is known to the app.
    #[cfg(target_os = "linux")]
    fn kind(at: Bounds<Pixels>) -> WindowKind {
        use gpui::layer_shell::{Anchor, Layer, LayerShellOptions};
        WindowKind::LayerShell(LayerShellOptions {
            namespace: "glass".into(),
            layer: Layer::Overlay,
            anchor: Anchor::TOP | Anchor::LEFT,
            margin: Some((at.top(), px(0.0), px(0.0), at.left())),
            ..Default::default()
        })
    }

    pub(crate) fn main() {
        gpui_platform::application().run(|cx: &mut App| {
            let at = Bounds::new(point(px(240.0), px(160.0)), size(px(460.0), px(200.0)));
            let options = WindowOptions {
                titlebar: None,
                window_bounds: Some(WindowBounds::Windowed(at)),
                window_background: WindowBackgroundAppearance::Transparent,
                kind: kind(at),
                ..Default::default()
            };
            let opened = cx.open_window(options, move |window, cx| {
                cx.new(|cx| Panel::new(at, window, cx))
            });
            cx.spawn(async move |cx| {
                if let Err(why) = opened.await {
                    eprintln!("no window: {why}");
                    cx.update(|cx| cx.quit());
                }
            })
            .detach();
        });
    }
}
