//! A window's picture as the compositor wrote it, shrunk to a card's size.

use std::io;

use wayland_client::protocol::wl_shm::Format;

use crate::linux::capture::Image;

/// The formats read, best first: one with alpha keeps a window's rounded corners and shadow clear.
const PREFERRED: [Format; 4] = [
    Format::Argb8888,
    Format::Abgr8888,
    Format::Xrgb8888,
    Format::Xbgr8888,
];

/// The first of [`PREFERRED`] among `offered`.
pub(super) fn choose(offered: &[Format]) -> Option<Format> {
    (PREFERRED.into_iter()).find(|format| offered.contains(format))
}

/// Samples across and down averaged into each pixel, where it covers that many.
const SAMPLES: usize = 3;

/// Shrink a picture of `size` pixels in `format`, whose rows `read` fills (tightly packed), to fit
/// in `most` pixels, never larger than it is. BGRA out, its colours not premultiplied.
pub(crate) fn shrink(
    format: Format,
    size: (u32, u32),
    most: (u32, u32),
    mut read: impl FnMut(u32, &mut [u8]) -> io::Result<()>,
) -> io::Result<Image> {
    let fits = (most.0.max(1) as f32 / size.0 as f32)
        .min(most.1.max(1) as f32 / size.1 as f32)
        .min(1.0);
    let fitted = |length: u32| ((length as f32 * fits).round() as u32).max(1);
    let (width, height) = (fitted(size.0), fitted(size.1));
    // The source pixels averaged into each of `count` along one side.
    let samples = |length: u32, count: u32| -> Vec<[usize; SAMPLES]> {
        let step = length as f32 / count as f32;
        (0..count)
            .map(|at| {
                std::array::from_fn(|sample| {
                    let into = (sample as f32 + 0.5) / SAMPLES as f32;
                    (((at as f32 + into) * step) as usize).min(length as usize - 1)
                })
            })
            .collect()
    };
    let (columns, rows) = (samples(size.0, width), samples(size.1, height));
    let (red, blue) = match format {
        Format::Abgr8888 | Format::Xbgr8888 => (0, 2),
        _ => (2, 0),
    };
    let opaque = matches!(format, Format::Xrgb8888 | Format::Xbgr8888);
    let mut line = vec![0; size.0 as usize * 4];
    let mut sums = vec![[0u32; 4]; width as usize];
    let mut bgra = Vec::with_capacity(width as usize * height as usize * 4);
    for rows in rows {
        sums.fill([0; 4]);
        for row in rows {
            read(row as u32, &mut line)?;
            let (pixels, _) = line.as_chunks::<4>();
            for (sum, columns) in sums.iter_mut().zip(&columns) {
                for &column in columns {
                    let pixel = pixels[column];
                    sum[0] += u32::from(pixel[blue]);
                    sum[1] += u32::from(pixel[1]);
                    sum[2] += u32::from(pixel[red]);
                    sum[3] += if opaque { 255 } else { u32::from(pixel[3]) };
                }
            }
        }
        for [blue, green, red, alpha] in &sums {
            // Premultiplied, a colour over its alpha is the colour itself.
            let straight = |sum: &u32| (sum * 255).checked_div(*alpha).unwrap_or(0).min(255) as u8;
            let alpha = (alpha / (SAMPLES * SAMPLES) as u32) as u8;
            bgra.extend([straight(blue), straight(green), straight(red), alpha]);
        }
    }
    Ok(Image {
        width,
        height,
        bgra,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shrunk(format: Format, size: (u32, u32), most: (u32, u32), bytes: &[u8]) -> Image {
        shrink(format, size, most, |row, line| {
            let stride = size.0 as usize * 4;
            line.copy_from_slice(&bytes[row as usize * stride..][..stride]);
            Ok(())
        })
        .unwrap()
    }

    #[test]
    fn a_picture_shrinks_to_fit_and_keeps_its_shape() {
        let bytes = [10, 20, 30, 255].repeat(600 * 200);
        let image = shrunk(Format::Argb8888, (600, 200), (300, 300), &bytes);
        assert_eq!((image.width, image.height), (300, 100));
        assert!(
            image
                .bgra
                .as_chunks::<4>()
                .0
                .iter()
                .all(|p| *p == [10, 20, 30, 255])
        );
    }

    #[test]
    fn a_small_picture_keeps_its_size_and_pixels() {
        let bytes = [1, 2, 3, 255, 4, 5, 6, 255];
        let image = shrunk(Format::Argb8888, (2, 1), (100, 100), &bytes);
        assert_eq!((image.width, image.height), (2, 1));
        assert_eq!(image.bgra, bytes);
    }

    #[test]
    fn clear_pixels_stay_clear_and_colours_are_not_premultiplied() {
        // Half-clear red, premultiplied, and a clear pixel.
        let bytes = [0, 0, 128, 128, 0, 0, 0, 0];
        let image = shrunk(Format::Argb8888, (2, 1), (2, 1), &bytes);
        assert_eq!(image.bgra, [0, 0, 255, 128, 0, 0, 0, 0]);
    }

    #[test]
    fn a_format_without_alpha_is_opaque_and_channels_are_swapped() {
        let image = shrunk(Format::Xbgr8888, (1, 1), (1, 1), &[200, 100, 50, 0]);
        assert_eq!(image.bgra, [50, 100, 200, 255]);
    }
}
