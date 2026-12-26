//! Reading the screen on X11, against an X server (Xvfb is enough): see tests/lens.rs.
#![cfg(target_os = "linux")]

use gpui_glass::Rect;
use gpui_glass::capture::{Backend, read};
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{ChangeWindowAttributesAux, ConnectionExt};
use x11rb::wrapper::ConnectionExt as _;

#[test]
fn x11_reads_what_is_on_the_root_window() {
    let Ok((connection, number)) = x11rb::connect(None) else {
        assert!(
            std::env::var_os("GLASS_LIVE_TESTS").is_none(),
            "no X server"
        );
        eprintln!("skipped, no X server");
        return;
    };
    let root = connection.setup().roots[number].root;
    connection
        .change_window_attributes(
            root,
            &ChangeWindowAttributesAux::new().background_pixel(0x0040_80ff),
        )
        .unwrap();
    connection.clear_area(false, root, 0, 0, 0, 0).unwrap();
    connection.sync().unwrap();

    let rect = Rect {
        left: 10,
        top: 20,
        right: 110,
        bottom: 70,
    };
    let image = read(Backend::X11, rect).unwrap();
    assert_eq!((image.width, image.height), (100, 50));
    // 0x4080ff is R=0x40, G=0x80, B=0xff.
    assert_eq!(image.bgra[..4], [0xff, 0x80, 0x40, 0xff]);
    assert_eq!(image.bgra[image.bgra.len() - 4..], [0xff, 0x80, 0x40, 0xff]);

    // Past the screen's edge the rectangle keeps its size, its extra rows and columns repeating
    // the edge.
    let spilled = Rect {
        left: -20,
        top: -20,
        right: 30,
        bottom: 30,
    };
    let image = read(Backend::X11, spilled).unwrap();
    assert_eq!((image.width, image.height), (50, 50));
    assert_eq!(image.bgra[..4], [0xff, 0x80, 0x40, 0xff]);
}
