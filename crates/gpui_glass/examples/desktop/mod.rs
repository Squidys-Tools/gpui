//! What the examples share: a window over the desktop that knows where it is.

use gpui::{
    App, Bounds, Entity, Pixels, Render, Window, WindowBackgroundAppearance, WindowBounds,
    WindowKind, WindowOptions,
};
use gpui_glass::{Place, Rect};

/// Run an app of one transparent window, `at` a place on the first display.
pub(crate) fn open<V: Render>(
    at: Bounds<Pixels>,
    build: impl FnOnce(&mut Window, &mut App) -> Entity<V> + 'static,
) {
    gpui_platform::application().run(move |cx: &mut App| {
        let options = WindowOptions {
            titlebar: None,
            window_bounds: Some(WindowBounds::Windowed(at)),
            window_background: WindowBackgroundAppearance::Transparent,
            kind: kind(at),
            ..Default::default()
        };
        let opened = cx.open_window(options, build);
        cx.spawn(async move |cx| {
            if let Err(why) = opened.await {
                eprintln!("no window: {why}");
                cx.update(|cx| cx.quit());
            }
        })
        .detach();
    });
}

/// Where a window that stays `at` a place is, for its glass, and in physical pixels.
pub(crate) fn place(at: Bounds<Pixels>, window: &Window, cx: &App) -> (Place, Rect) {
    let (display, scale) = display(window, cx);
    let still = physical(at, scale);
    let place = Place {
        display: display.unwrap_or(still),
        scale,
        still: Some(still),
    };
    (place, still)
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
    use gpui::layer_shell::{Anchor, KeyboardInteractivity, Layer, LayerShellOptions};
    use gpui::px;
    WindowKind::LayerShell(LayerShellOptions {
        namespace: "glass".into(),
        keyboard_interactivity: KeyboardInteractivity::OnDemand,
        layer: Layer::Overlay,
        anchor: Anchor::TOP | Anchor::LEFT,
        margin: Some((at.top(), px(0.0), px(0.0), at.left())),
        ..Default::default()
    })
}
