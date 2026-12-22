//! breve: which layer surface has the keyboard, and changing whether one may, after it is mapped.

use std::ffi::c_void;

use gpui::layer_shell::KeyboardInteractivity;
use wayland_client::Proxy;

use super::layer_move;

/// Let a layer surface have the keyboard, or not. Nothing for any other window.
pub fn set(surface: *mut c_void, interactivity: KeyboardInteractivity) {
    if let Some(window) = layer_move::window(surface) {
        window.set_keyboard_interactivity(interactivity);
    }
}

/// The `wl_surface` of this app's window with the keyboard.
pub fn focused() -> Option<*mut c_void> {
    let client = layer_move::client()?;
    let state = client.try_borrow().ok()?;
    let window = state.keyboard_focused_window.as_ref()?;
    Some(window.surface().id().as_ptr().cast())
}
