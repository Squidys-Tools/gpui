//! Turning what a compositor wrote into a shared memory buffer into the [`Image`] the lens
//! samples, and laying one output's reading into the desktop rectangle that was asked for.

use crate::Rect;
use wayland_client::protocol::wl_shm::Format;

use super::super::Image;
use crate::linux::Error;

/// The formats read, best first: 8 bits a channel needs no rounding.
pub(super) const PREFERRED: [Format; 8] = [
    Format::Xrgb8888,
    Format::Argb8888,
    Format::Xbgr8888,
    Format::Abgr8888,
    Format::Xrgb2101010,
    Format::Argb2101010,
    Format::Xbgr2101010,
    Format::Abgr2101010,
];

/// The first of [`PREFERRED`] among `offered`.
pub(super) fn choose(offered: &[Format]) -> Option<Format> {
    PREFERRED
        .into_iter()
        .find(|format| offered.contains(format))
}

/// Convert `bytes` (rows of `stride` bytes, 4 bytes a pixel, little endian) in `format` to
/// top-down BGRA with alpha 255. A buffer the compositor flagged `y_invert` has its rows
/// bottom-up.
pub(super) fn convert(
    format: Format,
    bytes: &[u8],
    width: u32,
    height: u32,
    stride: u32,
    y_invert: bool,
) -> Result<Image, Error> {
    let (width_px, height_px, stride_bytes) = (width as usize, height as usize, stride as usize);
    if stride_bytes < width_px * 4 || bytes.len() < stride_bytes * height_px {
        return Err(Error::Capture(format!(
            "the compositor's {width}x{height} buffer (stride {stride}) is smaller than its size says"
        )));
    }
    let pixel: fn([u8; 4]) -> [u8; 4] = match format {
        Format::Argb8888 | Format::Xrgb8888 => |p| [p[0], p[1], p[2], 255],
        Format::Abgr8888 | Format::Xbgr8888 => |p| [p[2], p[1], p[0], 255],
        Format::Argb2101010 | Format::Xrgb2101010 => |p| {
            let word = u32::from_le_bytes(p);
            [deep(word), deep(word >> 10), deep(word >> 20), 255]
        },
        Format::Abgr2101010 | Format::Xbgr2101010 => |p| {
            let word = u32::from_le_bytes(p);
            [deep(word >> 20), deep(word >> 10), deep(word), 255]
        },
        other => {
            return Err(Error::Capture(format!(
                "the compositor wrote the screen as {other:?}, which is not read"
            )));
        }
    };
    let mut bgra = Vec::with_capacity(width_px * height_px * 4);
    for row in 0..height_px {
        let source_row = if y_invert { height_px - 1 - row } else { row };
        let line = &bytes[source_row * stride_bytes..][..width_px * 4];
        let (pixels, _) = line.as_chunks::<4>();
        for chunk in pixels {
            bgra.extend_from_slice(&pixel(*chunk));
        }
    }
    Ok(Image {
        width,
        height,
        bgra,
    })
}

/// The top 8 of the low 10 bits.
fn deep(word: u32) -> u8 {
    ((word & 0x3ff) >> 2) as u8
}

/// A reading of `rect` that outputs are laid into, opaque black where none reaches.
pub(super) struct Canvas {
    rect: Rect,
    image: Image,
}

impl Canvas {
    pub(super) fn new(rect: Rect) -> Self {
        let width = (rect.right - rect.left).max(0) as u32;
        let height = (rect.bottom - rect.top).max(0) as u32;
        let black = [0, 0, 0, 255];
        Self {
            rect,
            image: Image {
                width,
                height,
                bgra: black.repeat((width * height) as usize),
            },
        }
    }

    /// Lay `shot`, whose top-left pixel is at `origin` of the desktop, over the canvas where
    /// they overlap.
    pub(super) fn lay(&mut self, shot: &Image, origin: (i32, i32)) {
        let left = origin.0.max(self.rect.left);
        let top = origin.1.max(self.rect.top);
        let right = (origin.0 + shot.width as i32).min(self.rect.right);
        let bottom = (origin.1 + shot.height as i32).min(self.rect.bottom);
        if right <= left || bottom <= top {
            return;
        }
        let run = (right - left) as usize * 4;
        for y in top..bottom {
            let from =
                (((y - origin.1) as usize * shot.width as usize) + (left - origin.0) as usize) * 4;
            let to = (((y - self.rect.top) as usize * self.image.width as usize)
                + (left - self.rect.left) as usize)
                * 4;
            self.image.bgra[to..to + run].copy_from_slice(&shot.bgra[from..from + run]);
        }
    }

    pub(super) fn finish(self) -> Image {
        self.image
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_8_bit_formats_become_bgra_with_alpha_255() {
        // One pixel of red (0xff0000), green (0x00ff00) and blue (0x0000ff).
        let xrgb = [0, 0, 255, 7, 0, 255, 0, 7, 255, 0, 0, 7];
        let image = convert(Format::Xrgb8888, &xrgb, 3, 1, 12, false).unwrap();
        assert_eq!(image.bgra, [0, 0, 255, 255, 0, 255, 0, 255, 255, 0, 0, 255]);
        let xbgr = [255, 0, 0, 7, 0, 255, 0, 7, 0, 0, 255, 7];
        let image = convert(Format::Xbgr8888, &xbgr, 3, 1, 12, false).unwrap();
        assert_eq!(image.bgra, [0, 0, 255, 255, 0, 255, 0, 255, 255, 0, 0, 255]);
    }

    #[test]
    fn the_10_bit_formats_keep_their_top_8_bits() {
        let red = (0x3ffu32 << 20).to_le_bytes();
        let blue_half = 0x200u32.to_le_bytes();
        let image = convert(
            Format::Xrgb2101010,
            &[red, blue_half].concat(),
            2,
            1,
            8,
            false,
        )
        .unwrap();
        assert_eq!(image.bgra, [0, 0, 255, 255, 128, 0, 0, 255]);
        let image = convert(Format::Xbgr2101010, &red, 1, 1, 4, false).unwrap();
        assert_eq!(image.bgra, [255, 0, 0, 255]);
    }

    #[test]
    fn stride_padding_is_skipped_and_y_invert_flips_the_rows() {
        // Two 1-pixel rows, 8 bytes apart: the first row is blue, the second red.
        let bytes = [255, 0, 0, 0, 9, 9, 9, 9, 0, 0, 255, 0, 9, 9, 9, 9];
        let upright = convert(Format::Xrgb8888, &bytes, 1, 2, 8, false).unwrap();
        assert_eq!(upright.bgra, [255, 0, 0, 255, 0, 0, 255, 255]);
        let flipped = convert(Format::Xrgb8888, &bytes, 1, 2, 8, true).unwrap();
        assert_eq!(flipped.bgra, [0, 0, 255, 255, 255, 0, 0, 255]);
    }

    #[test]
    fn a_short_buffer_is_refused() {
        assert!(convert(Format::Xrgb8888, &[0; 7], 2, 1, 8, false).is_err());
        assert!(convert(Format::Xrgb8888, &[0; 16], 2, 1, 4, false).is_err());
    }

    #[test]
    fn the_best_offered_format_wins() {
        assert_eq!(
            choose(&[Format::Argb8888, Format::Xrgb2101010, Format::Xrgb8888]),
            Some(Format::Xrgb8888)
        );
        assert_eq!(choose(&[Format::Rgb565]), None);
    }

    #[test]
    fn outputs_are_laid_where_they_overlap_the_rect_and_the_rest_stays_black() {
        let shot = Image {
            width: 2,
            height: 2,
            bgra: [10, 20, 30, 255].repeat(4),
        };
        // The rect covers x 1..4, y 0..2; the shot sits at x 2..4, y 1..3 of the desktop.
        let mut canvas = Canvas::new(Rect {
            left: 1,
            top: 0,
            right: 4,
            bottom: 2,
        });
        canvas.lay(&shot, (2, 1));
        let image = canvas.finish();
        let at = |x: usize, y: usize| image.bgra[(y * 3 + x) * 4..][..4].to_vec();
        assert_eq!(at(0, 0), [0, 0, 0, 255]);
        assert_eq!(at(1, 1), [10, 20, 30, 255]);
        assert_eq!(at(2, 1), [10, 20, 30, 255]);
        assert_eq!(at(2, 0), [0, 0, 0, 255]);
    }
}
