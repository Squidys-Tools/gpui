//! breve: glass, a lens over what the window has painted before it. A [`Glass`] is a child that fills
//! its parent, or is painted with [`Window::paint_glass`]. The D3D11 and wgpu renderers draw it: they
//! copy the frame drawn so far from under it and draw it back bent. Metal's draws none.

use std::sync::Arc;

use crate::{
    Bounds, Canvas, ContentMask, DrawOrder, Hsla, IntoElement, Pixels, Point, Rgba, ScaledPixels,
    Styled, Window, canvas, px,
};

/// How far a glass reaches past its bounds, in logical pixels: room for its shadow, and for what
/// its edge shows from around it.
const HALO: f32 = 10.0;

/// The most corners an outline has; the shaders' array is this long.
const CORNERS: usize = 64;

/// How glass treats what shows through it. Each is a share of how it is made, 1 for that and 0 for
/// none, and most past 2 is drawn as 2.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Finish {
    /// How far its edges bend what is behind them, at most 1.4.
    pub bend: f32,
    /// How much colours split where it bends.
    pub fringe: f32,
    /// How lit its rim is.
    pub light: f32,
    /// How much its thickness, its smoke and its shadow darken.
    pub shade: f32,
    /// How vivid colours behind it are, 0 for grey.
    pub color: f32,
}

impl Finish {
    /// Glass as it is made.
    pub const MADE: Self = Self {
        bend: 1.0,
        fringe: 1.0,
        light: 1.0,
        shade: 1.0,
        color: 1.0,
    };

    /// Within what the shaders draw well.
    pub fn limited(self) -> Self {
        Self {
            bend: self.bend.clamp(0.0, 1.4),
            fringe: self.fringe.clamp(0.0, 2.0),
            light: self.light.clamp(0.0, 2.0),
            shade: self.shade.clamp(0.0, 2.0),
            color: self.color.clamp(0.0, 2.0),
        }
    }
}

impl Default for Finish {
    fn default() -> Self {
        Self::MADE
    }
}

/// The look of a glass. As made it is a clear pill with nothing of its own.
#[derive(Clone, Debug, PartialEq)]
pub struct Glass {
    outline: Option<Arc<[Point<Pixels>]>>,
    magnify: f32,
    corner_radius: Pixels,
    tint: Hsla,
    frost: f32,
    squeeze: f32,
    opacity: f32,
    finish: Finish,
}

impl Default for Glass {
    fn default() -> Self {
        Self {
            outline: None,
            magnify: 1.0,
            corner_radius: Pixels::MAX,
            tint: Hsla::transparent_black(),
            frost: 0.0,
            squeeze: 0.0,
            opacity: 1.0,
            finish: Finish::MADE,
        }
    }
}

impl Glass {
    /// Its corners, at most half its smaller side. It bends what is behind it as far in as they
    /// are round, and is flat past that.
    pub fn corner_radius(mut self, radius: impl Into<Pixels>) -> Self {
        self.corner_radius = radius.into();
        self
    }

    /// Any shape instead of a rounded rectangle: points round it, in order either way, from the top
    /// left of what it fills. It curves smoothly through them, but where it turns by more than about
    /// 35 degrees, which is a corner. Past 64 points some are left out. [`Self::corner_radius`] is then
    /// only how far in it bends.
    pub fn outline(mut self, corners: impl IntoIterator<Item = Point<Pixels>>) -> Self {
        let mut corners: Vec<_> = corners.into_iter().collect();
        // The shaders take them clockwise.
        let area: f32 = (corners.iter().zip(corners.iter().cycle().skip(1)))
            .map(|(from, to)| {
                f32::from(from.x) * f32::from(to.y) - f32::from(to.x) * f32::from(from.y)
            })
            .sum();
        if area < 0.0 {
            corners.reverse();
        }
        let every = corners.len().div_ceil(CORNERS).max(1);
        self.outline = (corners.len() > 2).then(|| corners.into_iter().step_by(every).collect());
        self
    }

    /// How many times larger its middle shows what is behind it, 1 being as it is.
    pub fn magnify(mut self, times: f32) -> Self {
        self.magnify = times.max(1.0);
        self
    }

    /// A colour over what shows through it.
    pub fn tint(mut self, tint: impl Into<Hsla>) -> Self {
        self.tint = tint.into();
        self
    }

    /// How much it blurs what shows through it, from clear (0) to frosted (1).
    pub fn frost(mut self, frost: f32) -> Self {
        self.frost = frost;
        self
    }

    /// How much its edges show of what is around it, as a share of its corners.
    pub fn squeeze(mut self, squeeze: f32) -> Self {
        self.squeeze = squeeze;
        self
    }

    /// How much of it shows, its shadow too, from none (0) to all (1).
    pub fn opacity(mut self, opacity: f32) -> Self {
        self.opacity = opacity;
        self
    }

    /// How it bends, lights and shades what is behind it.
    pub fn finish(mut self, finish: Finish) -> Self {
        self.finish = finish;
        self
    }
}

impl IntoElement for Glass {
    type Element = Canvas<()>;

    fn into_element(self) -> Self::Element {
        canvas(
            |_, _, _| {},
            move |bounds, (), window, _| window.paint_glass(bounds, self),
        )
        .absolute()
        .inset_0()
    }
}

/// A glass in a scene, in device pixels.
#[derive(Clone, Debug, PartialEq)]
#[expect(missing_docs)]
pub struct PaintedGlass {
    pub order: DrawOrder,
    /// All it reads and draws: its shape and what is close around it.
    pub bounds: Bounds<ScaledPixels>,
    pub content_mask: ContentMask<ScaledPixels>,
    pub shape: Bounds<ScaledPixels>,
    pub outline: Arc<[Point<ScaledPixels>]>,
    pub glass: Glass,
    pub scale: f32,
}

/// What a renderer's glass shader takes, laid out as its uniforms are: the shape, the copy's place
/// in the frame and its size, the tint, then squeeze, scale, frost and opacity, then the corner
/// radius, how many corners the outline has, how much it magnifies and its [`Finish`]'s fringe, then
/// the rest of that, then those corners.
pub type GlassParams = [f32; HEAD + 2 * CORNERS];

/// What comes before the corners.
const HEAD: usize = 24;

/// A part of a frame, in whole device pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
#[expect(missing_docs)]
pub struct GlassArea {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

/// What a renderer does for one glass.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GlassDraw {
    /// For its shader.
    pub params: GlassParams,
    /// The part of the frame it copies.
    pub source: GlassArea,
    /// The part it draws.
    pub visible: GlassArea,
}

impl PaintedGlass {
    /// `glass` filling `shape`, or its outline from the top left of that.
    pub fn new(
        mut shape: Bounds<ScaledPixels>,
        content_mask: ContentMask<ScaledPixels>,
        scale: f32,
        glass: Glass,
    ) -> Self {
        let outline: Arc<[_]> = (glass.outline.as_deref().unwrap_or_default().iter())
            .map(|corner| shape.origin + corner.scale(scale))
            .collect();
        if let Some(first) = outline.first() {
            let (least, most) = outline
                .iter()
                .fold((*first, *first), |(least, most), corner| {
                    (least.min(corner), most.max(corner))
                });
            shape = Bounds::from_corners(least, most);
        }
        Self {
            order: 0,
            bounds: shape.dilate(px(HALO).scale(scale)),
            content_mask,
            shape,
            outline,
            glass,
            scale,
        }
    }

    /// How to draw it in a `frame` this many pixels across, unless none of it shows.
    pub fn draw(&self, frame: [u32; 2]) -> Option<GlassDraw> {
        let source = area(self.bounds, frame)?;
        let visible = area(self.bounds.intersect(&self.content_mask.bounds), frame)?;
        let Bounds { origin, size } = self.shape;
        let (width, height) = (size.width.0, size.height.0);
        let radius = self.glass.corner_radius.scale(self.scale).0;
        let tint = Rgba::from(self.glass.tint);
        let finish = self.glass.finish.limited();
        let mut params = [0.0; HEAD + 2 * CORNERS];
        params[..HEAD].copy_from_slice(&[
            origin.x.0,
            origin.y.0,
            width,
            height,
            source.x as f32,
            source.y as f32,
            source.width as f32,
            source.height as f32,
            tint.r,
            tint.g,
            tint.b,
            tint.a,
            self.glass.squeeze,
            self.scale,
            self.glass.frost,
            self.glass.opacity,
            radius.min(width.min(height) / 2.0).max(1.0),
            self.outline.len() as f32,
            self.glass.magnify,
            finish.fringe,
            finish.bend,
            finish.light,
            finish.shade,
            finish.color,
        ]);
        for (slot, corner) in params[HEAD..].chunks_exact_mut(2).zip(self.outline.iter()) {
            slot[0] = corner.x.0;
            slot[1] = corner.y.0;
        }
        Some(GlassDraw {
            params,
            source,
            visible,
        })
    }
}

fn area(bounds: Bounds<ScaledPixels>, frame: [u32; 2]) -> Option<GlassArea> {
    let x = bounds.left().0.max(0.0) as u32;
    let y = bounds.top().0.max(0.0) as u32;
    let right = (bounds.right().0.max(0.0).ceil() as u32).min(frame[0]);
    let bottom = (bounds.bottom().0.max(0.0).ceil() as u32).min(frame[1]);
    (right > x && bottom > y).then(|| GlassArea {
        x,
        y,
        width: right - x,
        height: bottom - y,
    })
}

impl Window {
    /// Paint `glass` filling `bounds`, over what has been painted so far.
    ///
    /// This method should only be called as part of the paint phase of element drawing.
    pub fn paint_glass(&mut self, bounds: Bounds<Pixels>, glass: Glass) {
        let opacity = glass.opacity * self.element_opacity();
        if opacity > 0.0 && !bounds.is_empty() {
            self.insert_glass(bounds, glass.opacity(opacity));
        }
    }
}
