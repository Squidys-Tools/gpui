//! Where each output sits on the desktop. The lens asks for physical pixels of the whole
//! desktop; Wayland describes outputs in logical coordinates, so each output's desktop rectangle
//! is its logical origin scaled by its own physical-to-logical ratio, at its physical size. On
//! one output that is exact; where outputs have different scales the rectangles are an
//! approximation that can overlap, and an output later in the list wins where they do.

use crate::Rect;
use wayland_client::protocol::wl_output::{self, Transform, WlOutput};
use wayland_client::{Connection, Dispatch, QueueHandle, WEnum};
use wayland_protocols::xdg::xdg_output::zv1::client::zxdg_output_v1::{self, ZxdgOutputV1};

use super::State;

#[derive(Default)]
pub(super) struct Output {
    pub(super) proxy: Option<WlOutput>,
    /// As the compositor names it ("DP-1"), from `wl_output` 4 on.
    pub(super) name: Option<String>,
    /// Where `wl_output.geometry` puts it, which is logical.
    position: (i32, i32),
    transform: Option<Transform>,
    scale: i32,
    /// The current mode, in physical pixels before the transform.
    mode: Option<(i32, i32)>,
    /// What xdg-output says, which is logical and preferred where the compositor has it.
    logical_position: Option<(i32, i32)>,
    logical_size: Option<(i32, i32)>,
}

impl Output {
    pub(super) fn new(proxy: WlOutput) -> Self {
        Self {
            proxy: Some(proxy),
            ..Self::default()
        }
    }

    /// Its physical pixels to one of its logical ones.
    pub(super) fn ratio(&self) -> Option<f32> {
        let width = self.desktop_rect().map(|rect| rect.right - rect.left)?;
        Some(match self.logical_size {
            Some((logical, _)) => width as f32 / logical as f32,
            None => self.scale.max(1) as f32,
        })
    }

    /// Its rectangle of the desktop in physical pixels, or `None` before its mode is known.
    pub(super) fn desktop_rect(&self) -> Option<Rect> {
        self.rects().map(|(_, desktop)| desktop)
    }

    /// Its rectangle in logical pixels, and of the desktop.
    pub(super) fn rects(&self) -> Option<(Rect, Rect)> {
        let (mode_width, mode_height) = self.mode?;
        let (width, height) = match self.transform {
            Some(
                Transform::_90 | Transform::_270 | Transform::Flipped90 | Transform::Flipped270,
            ) => (mode_height, mode_width),
            _ => (mode_width, mode_height),
        };
        let logical = self.logical_rect(width, height)?;
        let left = ratio(logical.left, width, logical.right - logical.left);
        let top = ratio(logical.top, height, logical.bottom - logical.top);
        Some((
            logical,
            Rect {
                left,
                top,
                right: left + width,
                bottom: top + height,
            },
        ))
    }

    /// The same for one shown `width` by `height` pixels large, in logical ones.
    fn logical_rect(&self, width: i32, height: i32) -> Option<Rect> {
        let scale = self.scale.max(1);
        let (left, top) = self.logical_position.unwrap_or(self.position);
        let (across, down) = self.logical_size.unwrap_or((width / scale, height / scale));
        (across > 0 && down > 0).then_some(Rect {
            left,
            top,
            right: left + across,
            bottom: top + down,
        })
    }
}

/// `value * numerator / denominator`, rounded.
fn ratio(value: i32, numerator: i32, denominator: i32) -> i32 {
    (i64::from(value) * i64::from(numerator) / i64::from(denominator)) as i32
}

impl Dispatch<WlOutput, usize> for State {
    fn event(
        state: &mut Self,
        _: &WlOutput,
        event: wl_output::Event,
        index: &usize,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let Some(output) = state.outputs.get_mut(*index) else {
            return;
        };
        match event {
            wl_output::Event::Geometry {
                x, y, transform, ..
            } => {
                output.position = (x, y);
                output.transform = transform.into_result().ok();
            }
            wl_output::Event::Mode {
                flags,
                width,
                height,
                ..
            } => {
                let current = match flags {
                    WEnum::Value(flags) => flags.contains(wl_output::Mode::Current),
                    WEnum::Unknown(_) => false,
                };
                if current {
                    output.mode = Some((width, height));
                }
            }
            wl_output::Event::Scale { factor } => output.scale = factor,
            wl_output::Event::Name { name } => output.name = Some(name),
            _ => {}
        }
    }
}

impl Dispatch<ZxdgOutputV1, usize> for State {
    fn event(
        state: &mut Self,
        _: &ZxdgOutputV1,
        event: zxdg_output_v1::Event,
        index: &usize,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let Some(output) = state.outputs.get_mut(*index) else {
            return;
        };
        match event {
            zxdg_output_v1::Event::LogicalPosition { x, y } => {
                output.logical_position = Some((x, y))
            }
            zxdg_output_v1::Event::LogicalSize { width, height } => {
                output.logical_size = Some((width, height));
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn output(mode: (i32, i32), scale: i32, logical: Option<((i32, i32), (i32, i32))>) -> Output {
        Output {
            mode: Some(mode),
            scale,
            logical_position: logical.map(|(position, _)| position),
            logical_size: logical.map(|(_, size)| size),
            ..Output::default()
        }
    }

    #[test]
    fn a_scaled_output_sits_at_its_logical_origin_times_its_scale() {
        // 3840x2160 shown at 200%: logical 1920x1080, to the right of a 1920-wide logical output.
        let right = output((3840, 2160), 2, Some(((1920, 0), (1920, 1080))));
        assert_eq!(
            right.desktop_rect(),
            Some(Rect {
                left: 3840,
                top: 0,
                right: 7680,
                bottom: 2160
            })
        );
    }

    #[test]
    fn a_fractional_scale_comes_from_the_logical_size() {
        // 2560x1440 at 150%: logical 1706x960, placed at logical x 1706.
        let panel = output((2560, 1440), 2, Some(((1706, 0), (1706, 960))));
        let rect = panel.desktop_rect();
        assert_eq!(rect.map(|rect| rect.right - rect.left), Some(2560));
        assert_eq!(rect.map(|rect| rect.left), Some(2560));
        assert_eq!(panel.ratio(), Some(2560.0 / 1706.0));
    }

    #[test]
    fn without_xdg_output_the_geometry_and_integer_scale_stand_in() {
        let mut plain = output((3840, 2160), 2, None);
        plain.position = (100, 50);
        assert_eq!(
            plain.desktop_rect(),
            Some(Rect {
                left: 200,
                top: 100,
                right: 4040,
                bottom: 2260
            })
        );
    }

    #[test]
    fn a_rotated_output_swaps_its_mode() {
        let mut rotated = output((1920, 1080), 1, None);
        rotated.transform = Some(Transform::_90);
        assert_eq!(
            rotated.desktop_rect(),
            Some(Rect {
                left: 0,
                top: 0,
                right: 1080,
                bottom: 1920
            })
        );
    }

    #[test]
    fn an_output_without_a_mode_has_no_rectangle() {
        assert_eq!(Output::default().desktop_rect(), None);
    }
}
