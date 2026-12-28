//! The lens's window: one that never takes a click or activates, either just under the owner
//! or a child of a floating window.

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CombineRgn, CreateRoundRectRgn, DeleteObject, GetMonitorInfoW, HMONITOR, HRGN,
    MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromPoint,
    MonitorFromWindow, RGN_OR, SetWindowRgn,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, HTTRANSPARENT, IsWindow, RegisterClassW,
    SET_WINDOW_POS_FLAGS, SWP_HIDEWINDOW, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER,
    SWP_SHOWWINDOW, SetWindowPos, WM_NCHITTEST, WNDCLASSW, WS_CHILD, WS_EX_NOACTIVATE,
    WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};
use windows::core::w;

use super::Placed;
use crate::Outline;
use crate::Rect;
use gpui_util::ResultExt as _;

unsafe extern "system" fn lens_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_NCHITTEST {
        return LRESULT(HTTRANSPARENT as isize);
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

/// The lens's window: a topmost tool window, or a child of `parent`. Either answers
/// `HTTRANSPARENT`, so clicks go to the window it is behind. (A layered, click-through window
/// would too, but DirectComposition content on one doesn't show.) A child's content shows
/// between its parent's compositor glass and GPUI's content, which is the parent's topmost tree.
pub(super) fn create(parent: Option<HWND>) -> windows::core::Result<HWND> {
    unsafe {
        let instance = GetModuleHandleW(None)?;
        let class = w!("gpui glass lens");
        // Fails harmlessly for the second lens: the class is already there.
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(lens_proc),
            hInstance: instance.into(),
            lpszClassName: class,
            ..Default::default()
        });
        let (ex_style, style) = match parent {
            Some(_) => (WS_EX_NOREDIRECTIONBITMAP, WS_CHILD),
            None => (
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP,
                WS_POPUP,
            ),
        };
        CreateWindowExW(
            ex_style,
            class,
            w!("gpui glass lens"),
            style,
            0,
            0,
            1,
            1,
            parent,
            None,
            Some(instance.into()),
            None,
        )
    }
}

/// Destroy the lens's window, unless it went with the parent it is a child of.
pub(super) fn destroy(window: HWND) {
    if unsafe { IsWindow(Some(window)) }.as_bool() {
        unsafe { DestroyWindow(window) }.log_err();
    }
}

/// Just under `owner`, wherever it is in the topmost band, with a region of the shape
/// and the capsule, which the owner covers.
pub(super) fn place_under(
    window: HWND,
    owner: HWND,
    placed: Placed,
    opening: bool,
) -> windows::core::Result<()> {
    let (x, y) = placed.origin;
    let (width, height) = placed.size;
    unsafe {
        SetWindowPos(
            window,
            Some(owner),
            x,
            y,
            width,
            height,
            SWP_NOACTIVATE | shown(opening),
        )?;
        let region = region_of(placed.outline);
        for part in [placed.capsule.outline, placed.capsule.drop] {
            if part.height > 0.0 {
                let part = region_of(part);
                CombineRgn(Some(region), Some(region), Some(part), RGN_OR);
                DeleteObject(part.into()).ok().log_err();
            }
        }
        // The window owns the region from here on.
        SetWindowRgn(window, Some(region), true);
    }
    Ok(())
}

fn region_of(outline: Outline) -> HRGN {
    let Outline {
        x,
        y,
        width,
        height,
        radius,
    } = outline;
    let corner = (2.0 * radius).round() as i32;
    unsafe {
        CreateRoundRectRgn(
            x.floor() as i32,
            y.floor() as i32,
            (x + width).ceil() as i32 + 1,
            (y + height).ceil() as i32 + 1,
            corner,
            corner,
        )
    }
}

/// A child lens fills its parent, whose region shapes it.
pub(super) fn fill(window: HWND, size: (i32, i32), opening: bool) -> windows::core::Result<()> {
    let flags = SWP_NOACTIVATE | SWP_NOZORDER | shown(opening);
    unsafe { SetWindowPos(window, None, 0, 0, size.0, size.1, flags) }
}

fn shown(opening: bool) -> SET_WINDOW_POS_FLAGS {
    if opening {
        SWP_SHOWWINDOW
    } else {
        Default::default()
    }
}

pub(super) fn restack(window: HWND, owner: HWND) {
    let keep = SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE;
    unsafe { SetWindowPos(window, Some(owner), 0, 0, 0, 0, keep) }.log_err();
}

pub(super) fn hide(window: HWND) {
    let flags = SWP_HIDEWINDOW | SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER;
    unsafe { SetWindowPos(window, None, 0, 0, 0, 0, flags) }.log_err();
}

/// The monitor `window` is on, in physical screen pixels.
pub(super) fn monitor_of(window: HWND) -> windows::core::Result<Rect> {
    bounds(unsafe { MonitorFromWindow(window, MONITOR_DEFAULTTOPRIMARY) })
}

/// The monitor nearest `point` (physical screen pixels).
pub(super) fn monitor_at(point: (i32, i32)) -> windows::core::Result<Rect> {
    let point = POINT {
        x: point.0,
        y: point.1,
    };
    bounds(unsafe { MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST) })
}

fn bounds(monitor: HMONITOR) -> windows::core::Result<Rect> {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    unsafe { GetMonitorInfoW(monitor, &mut info) }.ok()?;
    let r = info.rcMonitor;
    Ok(Rect {
        left: r.left,
        top: r.top,
        right: r.right,
        bottom: r.bottom,
    })
}
