//! Reading the screen on X11: the root window's pixels, through the core protocol. With no
//! compositing manager the root holds the desktop as drawn; with one, `GetImage` on the root still
//! returns the composited screen on every common server (it reads the front buffer).

use crate::Rect;
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{ConnectionExt, ImageFormat};

use super::Image;
use crate::linux::Error;

fn failed(what: &str, why: impl std::fmt::Display) -> Error {
    Error::Capture(format!("X11 {what}: {why}"))
}

pub(super) fn read(rect: Rect) -> Result<Image, Error> {
    let (connection, screen_number) = x11rb::connect(None).map_err(|why| failed("connect", why))?;
    let screen = connection
        .setup()
        .roots
        .get(screen_number)
        .ok_or_else(|| failed("screen", "no such screen"))?;
    let (width, height) = (
        screen.width_in_pixels as i32,
        screen.height_in_pixels as i32,
    );
    // Keep to the screen: GetImage fails outright for a rectangle that leaves it.
    let left = rect.left.clamp(0, width);
    let top = rect.top.clamp(0, height);
    let right = rect.right.clamp(left, width);
    let bottom = rect.bottom.clamp(top, height);
    let (cols, rows) = ((right - left) as u32, (bottom - top) as u32);
    if cols == 0 || rows == 0 {
        return Err(Error::Capture("nothing of the screen to read".into()));
    }
    let reply = connection
        .get_image(
            ImageFormat::Z_PIXMAP,
            screen.root,
            left as i16,
            top as i16,
            cols as u16,
            rows as u16,
            u32::MAX,
        )
        .map_err(|why| failed("GetImage", why))?
        .reply()
        .map_err(|why| failed("GetImage", why))?;
    let format = connection
        .setup()
        .pixmap_formats
        .iter()
        .find(|format| format.depth == reply.depth)
        .ok_or_else(|| failed("pixmap format", format!("depth {}", reply.depth)))?;
    if format.bits_per_pixel != 32 {
        return Err(failed(
            "pixmap format",
            format!("{} bits a pixel", format.bits_per_pixel),
        ));
    }
    let visual = screen
        .allowed_depths
        .iter()
        .flat_map(|depth| &depth.visuals)
        .find(|visual| visual.visual_id == reply.visual)
        .ok_or_else(|| failed("visual", "unknown"))?;
    let bgra = to_bgra(
        &reply.data,
        (visual.red_mask, visual.green_mask, visual.blue_mask),
        connection.setup().image_byte_order == x11rb::protocol::xproto::ImageOrder::MSB_FIRST,
    )?;
    let mut image = Image {
        width: cols,
        height: rows,
        bgra,
    };
    // A rectangle that left the screen gets its missing edges from the nearest row and column,
    // so the lens's clamped taps and this agree.
    if (cols as i32, rows as i32) != (rect.right - rect.left, rect.bottom - rect.top) {
        image = pad(image, rect, (left, top));
    }
    Ok(image)
}

/// Pixels of 4 bytes in the server's byte order into B, G, R, A with A = 255, by the visual's
/// colour masks (which are `ff0000`, `ff00` and `ff` on every common server).
fn to_bgra(data: &[u8], masks: (u32, u32, u32), big_endian: bool) -> Result<Vec<u8>, Error> {
    let channel =
        |mask: u32| (mask != 0).then(|| (mask.trailing_zeros(), mask >> mask.trailing_zeros()));
    let (Some(red), Some(green), Some(blue)) =
        (channel(masks.0), channel(masks.1), channel(masks.2))
    else {
        return Err(failed("visual", "no colour masks"));
    };
    let scale = |value: u32, (_, max): (u32, u32)| (value * 255 / max.max(1)) as u8;
    let mut out = Vec::with_capacity(data.len());
    let (pixels, _) = data.as_chunks::<4>();
    for bytes in pixels.iter().copied() {
        let value = if big_endian {
            u32::from_be_bytes(bytes)
        } else {
            u32::from_le_bytes(bytes)
        };
        let part = |(shift, max): (u32, u32)| (value >> shift) & max;
        out.extend_from_slice(&[
            scale(part(blue), blue),
            scale(part(green), green),
            scale(part(red), red),
            255,
        ]);
    }
    Ok(out)
}

/// `image` (the part of `rect` that lay on the screen, starting at `at`) grown to all of `rect`
/// by repeating its edge pixels.
fn pad(image: Image, rect: Rect, at: (i32, i32)) -> Image {
    let (width, height) = (
        (rect.right - rect.left) as usize,
        (rect.bottom - rect.top) as usize,
    );
    let mut bgra = Vec::with_capacity(width * height * 4);
    for row in 0..height {
        let y = ((rect.top + row as i32 - at.1).clamp(0, image.height as i32 - 1)) as usize;
        for column in 0..width {
            let x = ((rect.left + column as i32 - at.0).clamp(0, image.width as i32 - 1)) as usize;
            let from = (y * image.width as usize + x) * 4;
            bgra.extend_from_slice(&image.bgra[from..from + 4]);
        }
    }
    Image {
        width: width as u32,
        height: height as u32,
        bgra,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_standard_visual_is_already_bgra() {
        let out = to_bgra(&[1, 2, 3, 0, 4, 5, 6, 0], (0xff0000, 0xff00, 0xff), false).unwrap();
        assert_eq!(out, [1, 2, 3, 255, 4, 5, 6, 255]);
    }

    #[test]
    fn a_big_endian_server_is_swapped() {
        let out = to_bgra(&[0, 3, 2, 1], (0xff0000, 0xff00, 0xff), true).unwrap();
        assert_eq!(out, [1, 2, 3, 255]);
    }

    #[test]
    fn a_five_bit_channel_is_stretched_to_the_full_range() {
        // 0x1f in the top five bits of a 15-bit pixel.
        let out = to_bgra(&[0, 0x7c, 0, 0], (0x7c00, 0x3e0, 0x1f), false).unwrap();
        assert_eq!(out, [0, 0, 255, 255]);
    }

    #[test]
    fn padding_repeats_the_edge() {
        let image = Image {
            width: 1,
            height: 1,
            bgra: vec![9, 8, 7, 255],
        };
        let rect = Rect {
            left: -1,
            top: 0,
            right: 1,
            bottom: 1,
        };
        let padded = pad(image, rect, (0, 0));
        assert_eq!(padded.bgra, [9, 8, 7, 255, 9, 8, 7, 255]);
    }
}
