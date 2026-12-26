//! A Wayland subsurface under a window, for the lens to draw on.

use std::ffi::c_void;
use std::ptr::NonNull;
use std::rc::Rc;

use raw_window_handle::{
    DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, RawDisplayHandle,
    RawWindowHandle, WaylandDisplayHandle, WaylandWindowHandle, WindowHandle,
};
use wayland_client::Proxy;
use wayland_client::protocol::{wl_subsurface::WlSubsurface, wl_surface::WlSurface};
use wayland_protocols::wp::viewporter::client::wp_viewport::WpViewport;

use super::link::{Link, Parent};

pub(super) struct Subsurface {
    link: Rc<Link>,
    surface: WlSurface,
    subsurface: WlSubsurface,
    viewport: WpViewport,
}

impl Subsurface {
    /// A surface under `parent`'s that takes no input.
    pub(super) fn new(link: Rc<Link>, parent: Parent) -> Option<Self> {
        let parent = link.surface(parent)?;
        let handle = &link.handle;
        let subcompositor = link.subcompositor.as_ref()?;
        let viewporter = link.viewporter.as_ref()?;
        let surface = link.compositor.create_surface(handle, ());
        let subsurface = subcompositor.get_subsurface(&surface, &parent, handle, ());
        subsurface.place_below(&parent);
        // Synchronised: a lens drawn for a new size shows with the window's buffer of that size.
        subsurface.set_sync();
        let viewport = viewporter.get_viewport(&surface, handle, ());
        let region = link.compositor.create_region(handle, ());
        surface.set_input_region(Some(&region));
        region.destroy();
        surface.commit();
        link.flush();
        Some(Self {
            link,
            surface,
            subsurface,
            viewport,
        })
    }

    /// The raw handles the lens's painter draws through.
    pub(super) fn target(&self) -> Option<Target> {
        Some(Target {
            display: self.link.display,
            surface: NonNull::new(self.surface.id().as_ptr().cast())?,
        })
    }

    /// Show the top left `size` pixels of the painter's buffer, which only grows, at `scale`
    /// pixels to a point, whole or not. Applied with the painter's next frame.
    pub(super) fn show(&self, size: (u32, u32), scale: f32) {
        let points = |v: u32| ((v as f32 / scale).round() as i32).max(1);
        (self.viewport).set_source(0.0, 0.0, f64::from(size.0), f64::from(size.1));
        (self.viewport).set_destination(points(size.0), points(size.1));
        self.link.flush();
    }
}

impl Drop for Subsurface {
    fn drop(&mut self) {
        self.viewport.destroy();
        self.subsurface.destroy();
        self.surface.destroy();
        self.link.flush();
    }
}

/// A subsurface's handles, as wgpu takes them.
pub(super) struct Target {
    display: NonNull<c_void>,
    surface: NonNull<c_void>,
}

// SAFETY: libwayland proxies may be used from any thread; wgpu only presents to them.
unsafe impl Send for Target {}
// SAFETY: as above.
unsafe impl Sync for Target {}

impl HasWindowHandle for Target {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        let raw = RawWindowHandle::Wayland(WaylandWindowHandle::new(self.surface));
        // SAFETY: the subsurface outlives its painter, which is dropped first.
        Ok(unsafe { WindowHandle::borrow_raw(raw) })
    }
}

impl HasDisplayHandle for Target {
    fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
        let raw = RawDisplayHandle::Wayland(WaylandDisplayHandle::new(self.display));
        // SAFETY: GPUI's display lives as long as the app.
        Ok(unsafe { DisplayHandle::borrow_raw(raw) })
    }
}
