//! Reading the part of one output that is wanted through KWin.

use crate::Rect;
use wayland_client::protocol::wl_shm::Format;

use super::pixels::convert;
use crate::linux::kwin::KWin;
use crate::linux::window_pictures::shrink;
use crate::linux::{Error, capture::Image};

/// Read what `wanted` (desktop pixels) covers of the output that is `logical` in KWin's own pixels
/// and `desktop` in ours: the picture, and where on the desktop its corner is.
pub(super) fn read(
    kwin: &KWin,
    (logical, desktop): (Rect, Rect),
    wanted: Rect,
) -> Result<(Image, (i32, i32)), Error> {
    let (asked, at) = part(logical, desktop, wanted);
    let reading = kwin.area(asked)?;
    let (width, height) = (reading.width, reading.height);
    let image = convert(
        reading.format,
        &reading.bytes,
        width,
        height,
        reading.stride,
        false,
    )?;
    let most = ((at.right - at.left) as u32, (at.bottom - at.top) as u32);
    if width <= most.0 + 1 && height <= most.1 + 1 {
        return Ok((image, (at.left, at.top)));
    }
    // Drawn at the scale of another output, which is higher.
    let row = width as usize * 4;
    let image = shrink(Format::Xrgb8888, (width, height), most, |y, line| {
        line.copy_from_slice(&image.bgra[y as usize * row..][..row]);
        Ok(())
    });
    let image = image.map_err(|why| Error::Capture(why.to_string()))?;
    Ok((image, (at.left, at.top)))
}

/// The whole logical pixels of an output that cover `wanted`, one more on each side for the
/// rounding, and those on the desktop.
fn part(logical: Rect, desktop: Rect, wanted: Rect) -> (Rect, Rect) {
    let across = span(
        (logical.left, logical.right),
        (desktop.left, desktop.right),
        (wanted.left, wanted.right),
    );
    let down = span(
        (logical.top, logical.bottom),
        (desktop.top, desktop.bottom),
        (wanted.top, wanted.bottom),
    );
    let rect = |across: (i32, i32), down: (i32, i32)| Rect {
        left: across.0,
        top: down.0,
        right: across.1,
        bottom: down.1,
    };
    (rect(across.0, down.0), rect(across.1, down.1))
}

/// [`part`] along one side: the logical span, and the desktop's.
fn span(logical: (i32, i32), desktop: (i32, i32), wanted: (i32, i32)) -> ((i32, i32), (i32, i32)) {
    let scale = f64::from(desktop.1 - desktop.0) / f64::from(logical.1 - logical.0);
    let inward = |at: i32| f64::from(at.clamp(desktop.0, desktop.1) - desktop.0) / scale;
    let start = (logical.0 + inward(wanted.0).floor() as i32 - 1).max(logical.0);
    let end = (logical.0 + inward(wanted.1).ceil() as i32 + 1).min(logical.1);
    let outward = |at: i32| desktop.0 + (f64::from(at - logical.0) * scale).round() as i32;
    ((start, end), (outward(start), outward(end)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_span_covers_what_is_wanted_and_stays_on_the_output() {
        // An output 1707 logical pixels across at 150%, right of one 1920 wide.
        let (logical, desktop) = ((1920, 3627), (2880, 5440));
        let (asked, at) = span(logical, desktop, (3001, 3500));
        assert!(at.0 <= 3001 && at.1 >= 3500, "{at:?}");
        assert!(asked.1 - asked.0 <= 500 * 2 / 3 + 4, "{asked:?}");
        assert_eq!(span(logical, desktop, (0, 9000)), (logical, desktop));
    }

    #[test]
    fn at_one_to_one_a_span_is_what_is_wanted_and_a_pixel_more() {
        let (asked, at) = span((0, 1920), (0, 1920), (100, 200));
        assert_eq!((asked, at), ((99, 201), (99, 201)));
    }
}
