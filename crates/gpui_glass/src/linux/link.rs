//! GPUI's own Wayland connection, shared through libwayland: a subsurface's parent and a blurred
//! surface have to be on the connection their object is made on. Its queue holds only what the
//! glass asks for.

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::ptr::NonNull;
use std::rc::{Rc, Weak};

use gpui::Window;
use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};
use wayland_backend::client::{Backend, ObjectId};
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::{
    wl_compositor::WlCompositor, wl_region::WlRegion, wl_registry::WlRegistry,
    wl_subcompositor::WlSubcompositor, wl_subsurface::WlSubsurface, wl_surface::WlSurface,
};
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum, delegate_noop};
use wayland_protocols::ext::background_effect::v1::client::{
    ext_background_effect_manager_v1::{self as effects, ExtBackgroundEffectManagerV1},
    ext_background_effect_surface_v1::ExtBackgroundEffectSurfaceV1,
};
use wayland_protocols::wp::viewporter::client::{
    wp_viewport::WpViewport, wp_viewporter::WpViewporter,
};

use gpui_util::ResultExt as _;

thread_local! {
    /// Shared by every window's glass, and gone with the last of them.
    static LINK: RefCell<Weak<Link>> = const { RefCell::new(Weak::new()) };
}

/// A window's `wl_surface` and the `wl_display` it is on.
#[derive(Clone, Copy)]
pub(super) struct Parent {
    pub surface: NonNull<c_void>,
    pub display: NonNull<c_void>,
}

impl Parent {
    /// None on X11.
    pub(super) fn of(window: &Window) -> Option<Self> {
        let surface = HasWindowHandle::window_handle(window).ok()?.as_raw();
        let display = HasDisplayHandle::display_handle(window).ok()?.as_raw();
        match (surface, display) {
            (RawWindowHandle::Wayland(surface), RawDisplayHandle::Wayland(display)) => Some(Self {
                surface: surface.surface,
                display: display.display,
            }),
            _ => None,
        }
    }
}

pub(super) struct Link {
    connection: Connection,
    queue: RefCell<EventQueue<Heard>>,
    pub display: NonNull<c_void>,
    pub handle: QueueHandle<Heard>,
    pub compositor: WlCompositor,
    pub subcompositor: Option<WlSubcompositor>,
    pub viewporter: Option<WpViewporter>,
    effects: Option<ExtBackgroundEffectManagerV1>,
    blurs: Cell<bool>,
}

/// What the compositor has said on the glass's queue.
#[derive(Default)]
pub(super) struct Heard {
    /// Whether it blurs behind a window now; it may stop, as KWin does with the effect turned off.
    blurs: Option<bool>,
}

impl Link {
    pub(super) fn shared(parent: Parent) -> Option<Rc<Self>> {
        LINK.with_borrow_mut(|link| {
            if let Some(link) = link.upgrade() {
                return Some(link);
            }
            let made = Rc::new(Self::new(parent.display)?);
            *link = Rc::downgrade(&made);
            Some(made)
        })
    }

    fn new(display: NonNull<c_void>) -> Option<Self> {
        // SAFETY: GPUI's `wl_display`, which outlives every window of the app.
        let backend = unsafe { Backend::from_foreign_display(display.as_ptr().cast()) };
        let connection = Connection::from_backend(backend);
        let (globals, mut queue) = registry_queue_init::<Heard>(&connection).log_err()?;
        let handle = queue.handle();
        let effects = globals.bind(&handle, 1..=1, ()).ok();
        let mut heard = Heard::default();
        if effects.is_some() {
            queue.roundtrip(&mut heard).log_err()?;
        }
        Some(Self {
            compositor: globals.bind(&handle, 1..=4, ()).log_err()?,
            subcompositor: globals.bind(&handle, 1..=1, ()).ok(),
            viewporter: globals.bind(&handle, 1..=1, ()).ok(),
            effects,
            blurs: Cell::new(heard.blurs.unwrap_or(false)),
            connection,
            queue: RefCell::new(queue),
            display,
            handle,
        })
    }

    /// GPUI's surface of `parent`.
    pub(super) fn surface(&self, parent: Parent) -> Option<WlSurface> {
        // SAFETY: a live window's `wl_surface`, from GPUI's window handle.
        let id =
            unsafe { ObjectId::from_ptr(WlSurface::interface(), parent.surface.as_ptr().cast()) }
                .log_err()?;
        WlSurface::from_id(&self.connection, id).log_err()
    }

    /// Whether the compositor blurs what is behind a window, as last heard.
    pub(super) fn blurs(&self) -> bool {
        let mut heard = Heard::default();
        (self.queue.borrow_mut())
            .dispatch_pending(&mut heard)
            .log_err();
        if let Some(blurs) = heard.blurs {
            self.blurs.set(blurs);
        }
        self.blurs.get()
    }

    pub(super) fn effect(&self, surface: &WlSurface) -> Option<ExtBackgroundEffectSurfaceV1> {
        let effects = self.effects.as_ref()?;
        Some(effects.get_background_effect(surface, &self.handle, ()))
    }

    pub(super) fn flush(&self) {
        self.connection.flush().log_err();
    }
}

impl Dispatch<ExtBackgroundEffectManagerV1, ()> for Heard {
    fn event(
        heard: &mut Self,
        _: &ExtBackgroundEffectManagerV1,
        event: effects::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let effects::Event::Capabilities { flags } = event {
            heard.blurs = Some(match flags {
                WEnum::Value(flags) => flags.contains(effects::Capability::Blur),
                WEnum::Unknown(bits) => bits & effects::Capability::Blur.bits() != 0,
            });
        }
    }
}

impl Dispatch<WlRegistry, GlobalListContents> for Heard {
    fn event(
        _: &mut Self,
        _: &WlRegistry,
        _: <WlRegistry as Proxy>::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

delegate_noop!(Heard: WlCompositor);
delegate_noop!(Heard: WlSubcompositor);
delegate_noop!(Heard: WlSubsurface);
delegate_noop!(Heard: WlRegion);
delegate_noop!(Heard: WpViewporter);
delegate_noop!(Heard: WpViewport);
delegate_noop!(Heard: ExtBackgroundEffectSurfaceV1);
delegate_noop!(Heard: ignore WlSurface);
