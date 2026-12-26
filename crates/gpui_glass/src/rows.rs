//! A shape as the rectangles a compositor's blur region takes.

use crate::Rect;

/// A rounded box as whole rectangles, for a blur that takes its shape as those: every pixel in
/// them is wholly inside the box, so no blur shows past its smooth edge. Rows of one width are one
/// rectangle.
pub(crate) fn rows(at: (f32, f32), size: (f32, f32), radius: f32) -> Vec<Rect> {
    let (right, bottom) = (at.0 + size.0, at.1 + size.1);
    let radius = radius.min(size.0 / 2.0).min(size.1 / 2.0).max(0.0);
    let mut rows: Vec<Rect> = Vec::new();
    for top in at.1.ceil() as i32..bottom.floor() as i32 {
        // How far the row's narrower edge is into a corner's curve.
        let above = at.1 + radius - top as f32;
        let below = (top + 1) as f32 - (bottom - radius);
        let into = above.max(below).clamp(0.0, radius);
        let inset = radius - (radius * radius - into * into).sqrt();
        let row = Rect {
            left: (at.0 + inset).ceil() as i32,
            top,
            right: (right - inset).floor() as i32,
            bottom: top + 1,
        };
        if row.left >= row.right {
            continue;
        }
        match rows.last_mut() {
            Some(last) if (last.left, last.right) == (row.left, row.right) => {
                last.bottom = row.bottom;
            }
            Some(_) | None => rows.push(row),
        }
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rounded_box_in_rows_stays_inside_its_corners() {
        let rows = rows((10.0, 0.0), (100.0, 60.0), 20.0);
        let widest = rows.iter().max_by_key(|row| row.right - row.left);
        assert_eq!(
            widest.map(|row| (row.left, row.top, row.right, row.bottom)),
            Some((10, 20, 110, 40))
        );
        assert!((rows.iter()).all(|row| {
            [(row.left, row.top), (row.left, row.bottom)]
                .iter()
                .all(|&(x, y)| {
                    let (dx, dy) = (30.0 - x as f32, (y as f32 - 30.0).abs() - 10.0);
                    dx <= 0.0 || dy <= 0.0 || dx.hypot(dy) <= 20.01
                })
        }));
    }

    #[test]
    fn a_box_cut_off_by_its_window_keeps_square_corners_there() {
        // A shape whose round top corners sit above the window, which clips the region.
        let rows = rows((0.0, -20.0), (100.0, 80.0), 20.0);
        let top = rows.iter().find(|row| row.top <= 0 && row.bottom > 0);
        assert_eq!(top.map(|row| (row.left, row.right)), Some((0, 100)));
        assert!(rows.iter().all(|row| row.bottom <= 60));
    }

    #[test]
    fn a_box_of_no_height_has_no_rows() {
        assert!(rows((0.0, 0.0), (100.0, 0.0), 20.0).is_empty());
        assert!(rows((0.2, 0.2), (0.5, 0.5), 0.0).is_empty());
    }
}
