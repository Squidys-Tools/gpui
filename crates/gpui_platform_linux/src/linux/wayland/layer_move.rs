//! breve: placing layer surfaces after they are mapped, and dragging them. The protocol lets a margin
//! change at any time, and a compositor's own window move is for toplevels only. All positions are
//! logical pixels from the top left of the surface's own output.

use std::cell::RefCell;
use std::ffi::c_void;
use std::rc::Rc;

use gpui::{Bounds, DisplayId, MouseButton, Pixels, Point, point, px};
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle, delegate_noop};
use wayland_protocols::wp::relative_pointer::zv1::client::{
    zwp_relative_pointer_manager_v1::ZwpRelativePointerManagerV1,
    zwp_relative_pointer_v1::{self, ZwpRelativePointerV1},
};

use super::client::{WaylandClientState, WaylandClientStatePtr};
use super::window::WaylandWindowStatePtr;

thread_local! {
    static CLIENT: RefCell<Option<WaylandClientStatePtr>> = const { RefCell::new(None) };
}

pub(super) fn register(client: WaylandClientStatePtr) {
    CLIENT.set(Some(client));
}

/// Where the layer surface behind a `wl_surface` pointer is, or `None` if it isn't one.
pub fn bounds(surface: *mut c_void) -> Option<Bounds<Pixels>> {
    window(surface)?.layer_bounds()
}

/// The output a layer surface is on and the scale it draws at. The origin is as GPUI's displays
/// give it; the size is in the surface's own logical pixels, right at a fractional scale too.
pub fn output(surface: *mut c_void) -> Option<(Bounds<Pixels>, f32)> {
    window(surface)?.output()
}

/// Move a layer surface anchored to its output's top left. A resize not drawn yet takes the move
/// along with its buffer, so both show at once.
pub fn place(surface: *mut c_void, origin: Point<Pixels>) {
    if let Some(window) = window(surface) {
        window.place_layer(origin);
    }
}

/// What the compositor names each display GPUI knows ("DP-1").
pub fn display_names() -> Vec<(DisplayId, String)> {
    let Some(client) = client() else {
        return Vec::new();
    };
    let Ok(state) = client.try_borrow() else {
        return Vec::new();
    };
    (state.outputs.iter())
        .filter_map(|(id, output)| {
            let id = DisplayId::new(id.protocol_id() as u64);
            Some((id, output.name.clone()?))
        })
        .collect()
}

/// Where the pointer is, while a layer surface of this app has it.
pub fn pointer() -> Option<Point<Pixels>> {
    client()?.try_borrow().ok()?.pointer_on_output()
}

/// The `wl_surface` of the layer surface of this app that has the pointer.
pub fn under_pointer() -> Option<*mut c_void> {
    let client = client()?;
    let state = client.try_borrow().ok()?;
    let window = state.mouse_focused_window.as_ref()?;
    window.layer_bounds()?;
    Some(window.surface().id().as_ptr().cast())
}

pub(super) fn client() -> Option<Rc<RefCell<WaylandClientState>>> {
    CLIENT.with_borrow(|client| client.as_ref()?.try_get_client())
}

pub(super) fn window(surface: *mut c_void) -> Option<WaylandWindowStatePtr> {
    let client = client()?;
    let state = client.try_borrow().ok()?;
    (state.windows.values())
        .find(|window| window.surface().id().as_ptr().cast() == surface)
        .cloned()
}

/// A layer surface following the pointer. Relative motion moves it: surface coordinates shift
/// with the surface itself, and the press may have been on another surface.
pub(super) struct LayerDrag {
    window: WaylandWindowStatePtr,
    motion: ZwpRelativePointerV1,
    pointer: Point<Pixels>,
    /// From the surface's top left to the pointer.
    grip: Point<Pixels>,
}

impl LayerDrag {
    pub(super) fn moves(&self, window: &WaylandWindowStatePtr) -> bool {
        self.window.ptr_eq(window)
    }
}

impl Drop for LayerDrag {
    fn drop(&mut self) {
        self.motion.destroy();
    }
}

impl WaylandClientState {
    fn pointer_on_output(&self) -> Option<Point<Pixels>> {
        let window = self.mouse_focused_window.as_ref()?;
        Some(window.layer_bounds()?.origin + self.mouse_location?)
    }

    /// Let `window` follow the pointer until the button that is down comes up.
    pub(super) fn start_layer_drag(&mut self, window: WaylandWindowStatePtr) {
        if self.button_pressed != Some(MouseButton::Left) {
            return;
        }
        let (Some(manager), Some(wl_pointer), Some(pointer), Some(bounds)) = (
            self.globals.relative_pointer_manager.as_ref(),
            self.wl_pointer.as_ref(),
            self.pointer_on_output(),
            window.layer_bounds(),
        ) else {
            return;
        };
        self.layer_drag = Some(LayerDrag {
            motion: manager.get_relative_pointer(wl_pointer, &self.globals.qh, ()),
            window,
            pointer,
            grip: pointer - bounds.origin,
        });
    }
}

impl Dispatch<ZwpRelativePointerV1, ()> for WaylandClientStatePtr {
    fn event(
        this: &mut Self,
        motion: &ZwpRelativePointerV1,
        event: zwp_relative_pointer_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let zwp_relative_pointer_v1::Event::RelativeMotion { dx, dy, .. } = event else {
            return;
        };
        let client = this.get_client();
        let mut state = client.borrow_mut();
        let Some(drag) = (state.layer_drag.as_mut()).filter(|drag| drag.motion == *motion) else {
            return;
        };
        drag.pointer += point(px(dx as f32), px(dy as f32));
        // The real pointer stops at the output's edges while the motion goes on.
        if let Some(output) = drag.window.output().map(|(output, _)| output.size) {
            drag.pointer = (drag.pointer)
                .max(&Point::default())
                .min(&point(output.width, output.height));
        }
        let (window, origin) = (drag.window.clone(), drag.pointer - drag.grip);
        drop(state);
        if window.place_layer(origin) {
            window.notify_moved();
        }
    }
}

delegate_noop!(WaylandClientStatePtr: ignore ZwpRelativePointerManagerV1);
