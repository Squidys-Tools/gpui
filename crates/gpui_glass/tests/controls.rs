//! The controls, pressed and dragged in a test window.
#![cfg(any(target_os = "windows", target_os = "linux"))]

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{
    Context, Modifiers, MouseButton, Render, TestAppContext, Window, div, point, prelude::*, px,
};
use gpui_glass::controls::switch;

struct Row {
    on: bool,
    heard: Rc<RefCell<Vec<bool>>>,
}

impl Render for Row {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let set = cx.listener(|row, on: &bool, _, cx| {
            row.on = *on;
            row.heard.borrow_mut().push(*on);
            cx.notify();
        });
        div()
            .size_full()
            .child(switch("switch", self.on, move |on, window, cx| {
                set(&on, window, cx);
            }))
    }
}

#[gpui::test]
fn a_switch_is_flipped_once_by_a_click_and_once_by_a_drag(cx: &mut TestAppContext) {
    let heard: Rc<RefCell<Vec<bool>>> = Rc::default();
    let (_, mut cx) = cx.add_window_view(|_, _| Row {
        on: false,
        heard: heard.clone(),
    });
    let (near, far) = (point(px(8.0), px(9.0)), point(px(30.0), px(9.0)));
    cx.simulate_click(near, Modifiers::none());
    assert_eq!(*heard.borrow(), [true]);

    cx.simulate_mouse_down(far, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(near, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(near, MouseButton::Left, Modifiers::none());
    assert_eq!(*heard.borrow(), [true, false]);

    // Dragged there and back it stays as it was.
    cx.simulate_mouse_down(near, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(far, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(near, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(near, MouseButton::Left, Modifiers::none());
    assert_eq!(*heard.borrow(), [true, false]);
}
