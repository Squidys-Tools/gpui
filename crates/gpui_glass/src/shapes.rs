//! Glass of any shape. A [`Form`] is one: a [`Form::heart`] or another of those here, or points of an
//! app's own ([`Form::through`], [`Form::rounded`]). It shapes both kinds of glass: [`Form::glass`] is a
//! lens over the window's own content, and a [`Cut`] of it the glass behind the window.

use std::f32::consts::{PI, TAU};

use gpui::{Background, Canvas, Glass, Pixels, Size, Styled, canvas, point, px, size};

use crate::look;
use crate::petals::shape::evenly;
use crate::petals::{HELD, Packed, Petals, fill, packed, polar};

/// What the glass behind a panel is cut to, round the middle of its outline
/// ([`crate::Shape::set_cut`]).
#[derive(Clone, Debug, PartialEq)]
pub enum Cut {
    Petals(Petals),
    Form(Form),
}

impl Cut {
    pub fn packed(&self, scale: f32) -> Packed {
        match self {
            Self::Petals(petals) => petals.packed(scale),
            Self::Form(form) => {
                let mut cut = packed(&form.points, scale);
                cut[1][1] = form.bend * scale;
                cut
            }
        }
    }
}

impl From<Petals> for Cut {
    fn from(petals: Petals) -> Self {
        Self::Petals(petals)
    }
}

impl From<Form> for Cut {
    fn from(form: Form) -> Self {
        Self::Form(form)
    }
}

/// How far in a form bends, unless it is too small for that or told otherwise, in logical pixels.
const BEND: f32 = 30.0;

/// A closed shape in logical pixels. Its edge is a smooth curve through a few points, but where it
/// turns by more than about 35 degrees at one, which is a sharp corner.
#[derive(Clone, Debug, PartialEq)]
pub struct Form {
    /// Clockwise, from the middle of the box they fill.
    points: Vec<(f32, f32)>,
    bend: f32,
}

impl Form {
    /// Any shape: a curve through `points`, in order either way round. Past 64 of them it goes
    /// through 64 as far apart as each other.
    pub fn through(points: impl IntoIterator<Item = (f32, f32)>) -> Self {
        let mut points: Vec<_> = points.into_iter().collect();
        let area: f32 = (points.iter().zip(points.iter().cycle().skip(1)))
            .map(|(from, to)| from.0 * to.1 - to.0 * from.1)
            .sum();
        if area < 0.0 {
            points.reverse();
        }
        let near = |from: &(f32, f32), to: &(f32, f32)| (from.0 - to.0).hypot(from.1 - to.1) < 0.01;
        points.dedup_by(|to, from| near(from, to));
        while points.len() > 1 && near(&points[0], &points[points.len() - 1]) {
            points.pop();
        }
        if points.len() > HELD {
            points = evenly(&points, HELD);
        }
        let ends = |axis: fn(&(f32, f32)) -> f32| {
            (points.iter().map(axis)).fold((f32::MAX, f32::MIN), |(least, most), at| {
                (least.min(at), most.max(at))
            })
        };
        let ((left, right), (top, bottom)) = (ends(|at| at.0), ends(|at| at.1));
        let middle = ((left + right) / 2.0, (top + bottom) / 2.0);
        for point in &mut points {
            *point = (point.0 - middle.0, point.1 - middle.1);
        }
        Self {
            points,
            bend: BEND.min((right - left).min(bottom - top) / 2.0),
        }
    }

    /// Straight sides between `corners`, in order either way round, each rounded by `radius` or as
    /// far as its sides let it.
    pub fn rounded(corners: &[(f32, f32)], radius: f32) -> Self {
        let count = corners.len();
        let turns: Vec<_> = (0..count)
            .map(|at| {
                let [before, corner, after] =
                    [count - 1, 0, 1].map(|by| corners[(at + by) % count]);
                Turn::new(before, corner, after, radius)
            })
            .collect();
        let sides: usize = turns.iter().map(|turn| turn.sides + 1).sum();
        // A point on each side near its ends keeps the curve from bowing it, if there is room.
        let straight = sides + 2 * count <= HELD;
        Self::through(turns.iter().flat_map(|turn| turn.points(straight)))
    }

    pub fn circle(across: f32) -> Self {
        Self::ellipse(across, across)
    }

    pub fn ellipse(width: f32, height: f32) -> Self {
        Self::round(|angle| {
            let (x, y) = polar(0.5, angle);
            (x * width, y * height)
        })
    }

    /// A rectangle with round corners; a pill, if they are as round as they can be.
    pub fn rectangle(width: f32, height: f32, radius: f32) -> Self {
        Self::rounded(
            &[(0.0, 0.0), (width, 0.0), (width, height), (0.0, height)],
            radius,
        )
    }

    /// Between a rectangle and an ellipse, as app icons are.
    pub fn squircle(width: f32, height: f32) -> Self {
        Self::round(|angle| {
            let (x, y) = polar(1.0, angle);
            let out = (x.powi(4) + y.powi(4)).powf(-0.25) / 2.0;
            (x * out * width, y * out * height)
        })
    }

    /// An even polygon with a corner at the top, that fits a circle `across`.
    pub fn polygon(sides: usize, across: f32, radius: f32) -> Self {
        let sides = sides.max(3);
        let corner = |at| polar(across / 2.0, at as f32 / sides as f32 * TAU);
        Self::rounded(&(0..sides).map(corner).collect::<Vec<_>>(), radius)
    }

    /// A star with a point at the top, that fits a circle `across`. Its inner corners are `depth` of
    /// the way in to the middle, 0 to 1.
    pub fn star(points: usize, across: f32, depth: f32, radius: f32) -> Self {
        let points = points.max(3);
        let inner = 1.0 - depth.clamp(0.0, 0.95);
        let corner = |at: usize| {
            let out = if at.is_multiple_of(2) { 1.0 } else { inner };
            polar(across / 2.0 * out, at as f32 / points as f32 * PI)
        };
        Self::rounded(&(0..2 * points).map(corner).collect::<Vec<_>>(), radius)
    }

    /// Round lobes, as a flower or a cookie has, that fit a circle `across`; `depth` as a star's.
    /// Past about six lobes, or deep ones, their tips are sharp.
    pub fn flower(lobes: usize, across: f32, depth: f32) -> Self {
        let half = depth.clamp(0.0, 0.95) / 2.0;
        Self::round(|angle| {
            let out = 1.0 - half + half * (angle * lobes as f32).cos();
            polar(across / 2.0 * out, angle)
        })
    }

    /// Two round tops and a round tip, with straight sides between.
    pub fn heart(width: f32) -> Self {
        // Its tops are circles of radius 1 beside the middle, and its tip one below it.
        const BESIDE: f32 = 0.92;
        const BELOW: f32 = 1.95;
        const TIP: f32 = 0.32;
        let scale = width / (2.0 * (BESIDE + 1.0));
        // Which way a side that touches both circles faces, and where the tops meet.
        let side = PI + BESIDE.atan2(BELOW) - ((1.0 - TIP) / BESIDE.hypot(BELOW)).acos();
        let meet = -BESIDE.asin();
        let arc = |middle: (f32, f32), radius: f32, from: f32, to: f32| {
            const FINE: usize = 128;
            (0..=FINE).map(move |at| {
                let (x, y) = polar(radius, from + (to - from) * at as f32 / FINE as f32);
                ((middle.0 + x) * scale, (middle.1 + y) * scale)
            })
        };
        let right: Vec<_> = arc((BESIDE, 0.0), 1.0, meet, side)
            .chain(arc((0.0, BELOW), TIP, side, PI))
            .collect();
        let left = right[1..right.len() - 1]
            .iter()
            .rev()
            .map(|&(x, y)| (-x, y));
        Self::through(evenly(
            &right.iter().copied().chain(left).collect::<Vec<_>>(),
            HELD,
        ))
    }

    /// A drop of water with its point at the top.
    pub fn drop(width: f32, height: f32) -> Self {
        // The most that `across` gets below.
        let widest = 4.0 / 27.0_f32.sqrt();
        Self::round(|angle| {
            let across = angle.sin() * (angle / 2.0).sin() / widest;
            (across * width / 2.0, -angle.cos() * height / 2.0)
        })
    }

    /// A curve that `at` gives a point of for each angle, clockwise from the top.
    fn round(at: impl Fn(f32) -> (f32, f32)) -> Self {
        const FINE: usize = 512;
        let fine: Vec<_> = (0..FINE)
            .map(|step| at(step as f32 / FINE as f32 * TAU))
            .collect();
        Self::through(evenly(&fine, HELD))
    }

    /// Bend this far in from the edge, in logical pixels, rather than up to 30.
    pub fn bend(mut self, depth: f32) -> Self {
        self.bend = depth.max(1.0);
        self
    }

    /// Turned clockwise by `angle`, in radians.
    pub fn turned(self, angle: f32) -> Self {
        let (sin, cos) = angle.sin_cos();
        let points = (self.points.iter()).map(|&(x, y)| (x * cos - y * sin, x * sin + y * cos));
        Self {
            bend: self.bend,
            ..Self::through(points)
        }
    }

    /// The box it fills, which the element that holds [`Form::glass`] should be the size of.
    pub fn size(&self) -> Size<Pixels> {
        let most = |axis: fn(&(f32, f32)) -> f32| self.points.iter().map(axis).fold(0.0, f32::max);
        size(px(most(|at| at.0) * 2.0), px(most(|at| at.1) * 2.0))
    }

    /// Its edge, clockwise from the middle of its box.
    pub fn points(&self) -> &[(f32, f32)] {
        &self.points
    }

    /// Glass of this shape over the window's own content, in the app's [`crate::Look`].
    pub fn glass(&self) -> Glass {
        let half = self.size() / 2.0;
        let corners =
            (self.points.iter()).map(|&(x, y)| point(half.width + px(x), half.height + px(y)));
        look()
            .glass()
            .outline(corners.collect::<Vec<_>>())
            .corner_radius(px(self.bend))
    }

    /// A fill of this shape in the middle of its parent, such as a window's tint over glass that is
    /// cut to it.
    pub fn face(&self, color: impl Into<Background>) -> Canvas<()> {
        let (points, color) = (self.points.clone(), color.into());
        canvas(
            |_, _, _| {},
            move |bounds, (), window, _| {
                let middle = bounds.center();
                let corners: Vec<_> = (points.iter())
                    .map(|&(x, y)| point(middle.x + px(x), middle.y + px(y)))
                    .collect();
                fill(&corners, color, window);
            },
        )
        .absolute()
        .inset_0()
    }
}

/// A corner of [`Form::rounded`], as an arc between its sides.
struct Turn {
    corner: (f32, f32),
    /// The way it is come to and left by, and how far along each the arc reaches.
    along: [(f32, f32); 2],
    reach: f32,
    /// How much further it is to the middle of each side.
    room: [f32; 2],
    /// How far it turns, clockwise more than none, and in how many straight parts.
    angle: f32,
    sides: usize,
}

/// The most a rounded corner turns at a point, well under what is drawn as a corner.
const STEP: f32 = 25.0 / 180.0 * PI;

impl Turn {
    fn new(before: (f32, f32), corner: (f32, f32), after: (f32, f32), radius: f32) -> Self {
        let way = |from: (f32, f32), to: (f32, f32)| {
            let (x, y) = (to.0 - from.0, to.1 - from.1);
            let length = x.hypot(y).max(0.001);
            ((x / length, y / length), length)
        };
        let ((come, one), (leave, other)) = (way(before, corner), way(corner, after));
        let angle =
            (come.0 * leave.1 - come.1 * leave.0).atan2(come.0 * leave.0 + come.1 * leave.1);
        let reach = (radius.max(0.0) * (angle.abs() / 2.0).tan()).min(one.min(other) / 2.0);
        Self {
            corner,
            along: [come, leave],
            reach,
            room: [one, other].map(|side| side / 2.0 - reach),
            angle,
            sides: ((angle.abs() / STEP).ceil() as usize).max(1),
        }
    }

    fn points(&self, straight: bool) -> Vec<(f32, f32)> {
        if self.reach < 0.05 {
            return vec![self.corner];
        }
        let [come, leave] = self.along;
        let start = (
            self.corner.0 - come.0 * self.reach,
            self.corner.1 - come.1 * self.reach,
        );
        // Each part of the arc is a chord, turned on from the last.
        let step = self.angle / self.sides as f32;
        let radius = self.reach / (self.angle.abs() / 2.0).tan().max(0.001);
        let chord = 2.0 * radius * (step.abs() / 2.0).sin();
        let from = come.1.atan2(come.0);
        let mut points = Vec::with_capacity(self.sides + 3);
        let [before, after] = self.room.map(|room| room.min(0.1 * self.reach));
        if straight {
            points.push((start.0 - come.0 * before, start.1 - come.1 * before));
        }
        points.push(start);
        let mut at = start;
        for part in 0..self.sides {
            let (sin, cos) = (from + step * (part as f32 + 0.5)).sin_cos();
            at = (at.0 + cos * chord, at.1 + sin * chord);
            points.push(at);
        }
        if straight {
            points.push((at.0 + leave.0 * after, at.1 + leave.1 * after));
        }
        points
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn forms() -> Vec<(&'static str, Form, (f32, f32))> {
        vec![
            ("circle", Form::circle(100.0), (100.0, 100.0)),
            ("ellipse", Form::ellipse(160.0, 90.0), (160.0, 90.0)),
            ("pill", Form::rectangle(160.0, 60.0, 999.0), (160.0, 60.0)),
            (
                "rectangle",
                Form::rectangle(160.0, 90.0, 20.0),
                (160.0, 90.0),
            ),
            ("squircle", Form::squircle(100.0, 100.0), (100.0, 100.0)),
            ("hexagon", Form::polygon(6, 100.0, 12.0), (86.6, 100.0)),
            ("star", Form::star(5, 100.0, 0.5, 6.0), (95.1, 90.5)),
            ("flower", Form::flower(6, 100.0, 0.2), (89.7, 100.0)),
            ("heart", Form::heart(100.0), (100.0, 85.2)),
            ("drop", Form::drop(70.0, 100.0), (70.0, 100.0)),
        ]
    }

    #[test]
    fn every_form_fits_what_glass_takes_and_is_as_large_as_it_was_asked_to_be() {
        for (name, form, (width, height)) in forms() {
            assert!(
                (8..=HELD).contains(&form.points.len()),
                "{name}: {}",
                form.points.len()
            );
            let size = form.size();
            let off = (
                f32::from(size.width) - width,
                f32::from(size.height) - height,
            );
            // Rounding a corner takes a little off its tip.
            let less = if ["hexagon", "star"].contains(&name) {
                14.0
            } else {
                1.0
            };
            assert!(
                (-less..0.5).contains(&off.0),
                "{name} is {} wide",
                size.width
            );
            assert!(
                (-less..0.5).contains(&off.1),
                "{name} is {} tall",
                size.height
            );
        }
    }

    /// How far each point turns, in degrees.
    fn turns(form: &Form) -> Vec<f32> {
        let count = form.points.len();
        (0..count)
            .map(|at| {
                let [before, corner, after] =
                    [count - 1, 0, 1].map(|by| form.points[(at + by) % count]);
                Turn::new(before, corner, after, 0.0).angle.to_degrees()
            })
            .collect()
    }

    #[test]
    fn only_the_heart_and_the_drop_have_a_sharp_corner() {
        for (name, form, _) in forms() {
            let turns = turns(&form);
            let sharp = turns.iter().filter(|turn| turn.abs() > 34.0).count();
            let expected = match name {
                "heart" | "drop" => 1,
                _ => 0,
            };
            assert_eq!(sharp, expected, "{name}: {turns:?}");
            let whole: f32 = turns.iter().sum();
            assert!((whole - 360.0).abs() < 1.0, "{name} turns {whole}");
        }
    }

    #[test]
    fn points_the_other_way_round_make_the_same_kind_of_form() {
        let square = [(0.0, 0.0), (0.0, 50.0), (50.0, 50.0), (50.0, 0.0)];
        assert!(turns(&Form::through(square)).iter().all(|turn| *turn > 0.0));
        assert_eq!(Form::rounded(&square, 0.0).points.len(), 4);
    }
}
