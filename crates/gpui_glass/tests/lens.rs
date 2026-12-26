//! The lens shader, checked on a GPU (software Vulkan is enough) and, for the screen read, on an
//! X server. Without either they are skipped, unless `GLASS_LIVE_TESTS` is set (CI, and
//! `scripts/check-glass-linux.sh`), where a missing GPU or display is a failure.
#![cfg(target_os = "linux")]

use gpui_glass::{Cut, Finish, Form, Gpu, Look, Outline, Petals, Placed, capture::Image};

/// `out` from the centre at `angle`, clockwise from the top.
fn polar(out: f32, angle: f32) -> (f32, f32) {
    (out * angle.sin(), -out * angle.cos())
}

fn live_required() -> bool {
    std::env::var_os("GLASS_LIVE_TESTS").is_some()
}

fn gpu() -> Option<Gpu> {
    match Gpu::new() {
        Ok(gpu) => Some(gpu),
        Err(why) if live_required() => panic!("no GPU: {why}"),
        Err(why) => {
            eprintln!("skipped, no GPU: {why}");
            None
        }
    }
}

fn solid(width: u32, height: u32, bgr: [u8; 3]) -> Image {
    filled(width, height, |_, _| bgr)
}

fn filled(width: u32, height: u32, color: impl Fn(u32, u32) -> [u8; 3]) -> Image {
    let mut bgra = Vec::new();
    for y in 0..height {
        for x in 0..width {
            let [b, g, r] = color(x, y);
            bgra.extend_from_slice(&[b, g, r, 255]);
        }
    }
    Image {
        width,
        height,
        bgra,
    }
}

fn pixel(image: &Image, x: u32, y: u32) -> [u8; 4] {
    let at = ((y * image.width + x) * 4) as usize;
    image.bgra[at..at + 4].try_into().unwrap()
}

/// A 400x160 window 100 px in from the reading's left, the notch's body 210 px tall so its top
/// corners are cut off above the window, as on the island.
fn placed() -> Placed {
    Placed {
        origin: (100, 20),
        size: (400, 160),
        scale: 1.0,
        outline: Outline {
            x: 0.0,
            y: -50.0,
            width: 400.0,
            height: 210.0,
            radius: 30.0,
        },
        blur: Look::CLEAR.blur.window,
        panel: false,
        capsule: Outline::default(),
        capsule_blur: Look::CLEAR.blur.capsule,
        drop: Outline::default(),
        melted: 0.0,
        cut: None,
        finish: Finish::MADE,
    }
}

#[test]
fn the_shaders_are_valid_wgsl() {
    for (name, source) in [
        ("lens.wgsl", include_str!("../src/shaders/lens.wgsl")),
        ("mips.wgsl", include_str!("../src/shaders/mips.wgsl")),
    ] {
        let module = naga::front::wgsl::parse_str(source)
            .unwrap_or_else(|why| panic!("{name}: {}", why.emit_to_string(source)));
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::all(),
        )
        .validate(&module)
        .unwrap_or_else(|why| panic!("{name}: {why:?}"));
    }
}

#[test]
fn a_flat_backdrop_shows_through_whole_inside_and_not_at_all_outside() {
    let Some(gpu) = gpu() else { return };
    let source = gpu.source(&solid(600, 300, [90, 90, 90])).unwrap();
    let lens = gpu.render(&source, placed()).unwrap();
    assert_eq!((lens.width, lens.height), (400, 160));
    // The face, well in from every edge: the backdrop unchanged (it is grey, so saturating it
    // does nothing).
    for channel in &pixel(&lens, 200, 80)[..3] {
        assert!(
            (i32::from(*channel) - 90).abs() <= 2,
            "{:?}",
            pixel(&lens, 200, 80)
        );
    }
    assert_eq!(pixel(&lens, 200, 80)[3], 255);
    // The bottom-left corner is rounded away: nothing there for the desktop to show through.
    assert_eq!(pixel(&lens, 0, 159), [0, 0, 0, 0]);
    // The rim is lit: brighter than the face at the bottom edge, where the light is from above left.
    assert!(pixel(&lens, 200, 157)[1] > 90);
}

#[test]
fn the_edge_bends_in_what_is_beside_the_window() {
    let Some(gpu) = gpu() else { return };
    // White left of the window, black under it.
    let beside = filled(600, 300, |x, _| if x < 100 { [255; 3] } else { [0; 3] });
    let bent = gpu.render(&gpu.source(&beside).unwrap(), placed()).unwrap();
    let dark = gpu
        .render(&gpu.source(&solid(600, 300, [0; 3])).unwrap(), placed())
        .unwrap();
    // At the left edge the bevel pulls the white in; far from it nothing changes.
    let at_edge = (pixel(&bent, 3, 80)[1], pixel(&dark, 3, 80)[1]);
    assert!(at_edge.0 > at_edge.1 + 100, "{at_edge:?}");
    assert_eq!(pixel(&bent, 200, 80), pixel(&dark, 200, 80));
}

#[test]
fn stripes_behind_are_blurred_and_saturated_colour_survives() {
    let Some(gpu) = gpu() else { return };
    let stripes = filled(
        600,
        300,
        |x, _| if (x / 6) % 2 == 0 { [0; 3] } else { [255; 3] },
    );
    let source = gpu.source(&stripes).unwrap();
    let contrast = |blur: gpui_glass::Blur| {
        let placed = Placed {
            blur: blur.window,
            ..placed()
        };
        let lens = gpu.render(&source, placed).unwrap();
        let row: Vec<u8> = (150..250).map(|x| pixel(&lens, x, 80)[1]).collect();
        f32::from(row.iter().max().copied().unwrap() - row.iter().min().copied().unwrap()) / 255.0
    };
    // The Windows lens keeps 0.21 of 6 px stripes; the same blur here.
    let clear = contrast(Look::CLEAR.blur);
    assert!(clear < 0.4, "contrast {clear}");
    // Frosted keeps well under half of that.
    let frosted = contrast(Look::FROSTED.blur);
    assert!(frosted < clear / 2.0, "frosted {frosted}, clear {clear}");

    let red = gpu
        .render(
            &gpu.source(&solid(600, 300, [0, 0, 200])).unwrap(),
            placed(),
        )
        .unwrap();
    let [b, _, r, _] = pixel(&red, 200, 80);
    assert!(r >= 200 && b == 0, "{:?}", pixel(&red, 200, 80));
}

#[test]
fn the_capsule_is_clear_and_mirrors_what_is_near_its_edge() {
    let Some(gpu) = gpu() else { return };
    let capsule = Outline {
        x: 100.0,
        y: 100.0,
        width: 200.0,
        height: 40.0,
        radius: 20.0,
    };
    let notch = Outline {
        y: -50.0,
        height: 130.0,
        ..placed().outline
    };
    let placed = Placed {
        outline: notch,
        capsule,
        ..placed()
    };
    let row = |behind: Image, y: u32| {
        let lens = gpu.render(&gpu.source(&behind).unwrap(), placed).unwrap();
        pixel(&lens, 200, y)
    };
    // A white line behind the capsule, 16 px below its top; the window is 20 px down the reading.
    let line = || {
        filled(600, 300, |_, y| {
            if (136..140).contains(&y) {
                [255; 3]
            } else {
                [0; 3]
            }
        })
    };
    let (mirrored, between, whole) = (row(line(), 100), row(line(), 108), row(line(), 118));
    assert!(whole[1] > between[1] + 40, "{whole:?}, {between:?}");
    assert!(mirrored[1] > between[1] + 40, "{mirrored:?}, {between:?}");
    // White icons read over a white window.
    let white = row(solid(600, 300, [255; 3]), 120);
    assert!((100..145).contains(&white[1]), "{white:?}");
    // Nothing between it and the notch.
    assert_eq!(row(solid(600, 300, [255; 3]), 90), [0; 4]);
}

#[test]
fn a_panel_is_the_capsules_clear_glass_in_its_own_outline() {
    let Some(gpu) = gpu() else { return };
    let placed = Placed {
        outline: Outline {
            x: 20.0,
            y: 10.0,
            width: 360.0,
            height: 140.0,
            radius: 26.0,
        },
        blur: Look::CLEAR.blur.panel,
        panel: true,
        ..placed()
    };
    let white = gpu.source(&solid(600, 300, [255; 3])).unwrap();
    let lens = gpu.render(&white, placed).unwrap();
    // White titles read over a white window, and nothing is drawn round it.
    assert!((100..145).contains(&pixel(&lens, 200, 80)[1]));
    assert_eq!(pixel(&lens, 10, 80), [0; 4]);
    assert_eq!(pixel(&lens, 21, 11), [0; 4]);
}

#[test]
fn a_drop_held_over_the_capsule_shows_its_edge_and_what_is_past_it() {
    let Some(gpu) = gpu() else { return };
    let source = gpu.source(&solid(600, 300, [255; 3])).unwrap();
    let outline = |x: f32, y: f32, width: f32, height: f32| Outline {
        x,
        y,
        width,
        height,
        radius: height / 2.0,
    };
    let resting = Placed {
        outline: Outline {
            height: 130.0,
            ..placed().outline
        },
        capsule: outline(100.0, 100.0, 200.0, 32.0),
        ..placed()
    };
    let held = Placed {
        drop: outline(170.0, 97.0, 60.0, 38.0),
        melted: 1.0,
        cut: None,
        finish: Finish::MADE,
        ..resting
    };
    let at = |placed: Placed, x: u32, y: u32| pixel(&gpu.render(&source, placed).unwrap(), x, y);
    // It reaches past the capsule, whose edge it shows further in: white where the capsule was.
    assert_eq!(at(resting, 200, 98), [0; 4]);
    assert_eq!(at(held, 200, 98)[3], 255);
    let (before, through) = (at(resting, 200, 101)[1], at(held, 200, 101)[1]);
    assert!(before + 60 < through, "{before}, {through}");
    // The capsule is as it was in the drop's middle, and beside it.
    assert_eq!(at(held, 200, 116), at(resting, 200, 116));
    assert_eq!(at(held, 260, 116), at(resting, 260, 116));
}

#[test]
fn petals_stand_apart_and_a_passing_drop_runs_into_them() {
    let Some(gpu) = gpu() else { return };
    let source = gpu.source(&solid(400, 400, [255; 3])).unwrap();
    // A drop on its way between the first petal, straight up, and the next.
    let drop = polar(99.0, std::f32::consts::FRAC_PI_4);
    let petals = |runs: f32, held: bool| Petals {
        count: 4,
        turn: 0.0,
        band: (60.0, 138.0),
        half_gap: 2.5,
        corner: 18.0,
        middle: 52.0,
        joins: 0.0,
        held: (0..if held { 64 } else { 0 })
            .map(|at| polar(16.0, at as f32 / 64.0 * std::f32::consts::TAU))
            .map(|(x, y)| (drop.0 + x, drop.1 + y))
            .collect(),
        runs,
    };
    let alpha = |petals: Petals, (x, y): (f32, f32)| {
        let placed = Placed {
            origin: (50, 50),
            size: (300, 300),
            outline: Outline {
                x: 0.0,
                y: 0.0,
                width: 300.0,
                height: 300.0,
                radius: 150.0,
            },
            blur: Look::CLEAR.blur.panel,
            panel: true,
            cut: Some(petals.packed(1.0)),
            ..placed()
        };
        let lens = gpu.render(&source, placed).unwrap();
        pixel(&lens, (150.0 + x) as u32, (150.0 + y) as u32)[3]
    };
    let between = |out: f32| polar(out, std::f32::consts::FRAC_PI_4);
    // The file's in the middle, a petal, and nothing between two petals or round them.
    assert_eq!(alpha(petals(0.0, false), (0.0, 0.0)), 255);
    assert_eq!(alpha(petals(0.0, false), polar(99.0, 0.0)), 255);
    assert_eq!(alpha(petals(0.0, false), between(99.0)), 0);
    assert_eq!(alpha(petals(0.0, false), polar(145.0, 0.0)), 0);
    // The drop fills the gap it is over, and more of it while it runs into them.
    assert_eq!(alpha(petals(0.0, true), between(99.0)), 255);
    assert_eq!(alpha(petals(0.0, true), between(119.0)), 0);
    assert_eq!(alpha(petals(17.0, true), between(119.0)), 255);
    // Still there with the petals drawn into the middle, as a new ring comes in.
    let drawn_in = Petals {
        band: (12.0, 48.0),
        ..petals(17.0, true)
    };
    assert_eq!(alpha(drawn_in, between(99.0)), 255);
}

#[test]
fn a_panel_can_be_cut_to_any_form() {
    let Some(gpu) = gpu() else { return };
    let source = gpu.source(&solid(400, 400, [90, 90, 90])).unwrap();
    let cut = |form: Form| {
        let placed = Placed {
            origin: (50, 50),
            size: (300, 300),
            outline: Outline {
                x: 0.0,
                y: 0.0,
                width: 300.0,
                height: 300.0,
                radius: 0.0,
            },
            panel: true,
            cut: Some(Cut::from(form).packed(1.0)),
            ..placed()
        };
        gpu.render(&source, placed).unwrap()
    };
    let alpha = |lens: &Image, x: u32, y: u32| pixel(lens, x, y)[3];
    let heart = cut(Form::heart(240.0));
    // The middle, the notch at the top, and beside the tip.
    assert_eq!(alpha(&heart, 150, 150), 255);
    assert_eq!(alpha(&heart, 150, 50), 0);
    assert_eq!(alpha(&heart, 90, 240), 0);
    let ring = cut(Form::circle(200.0));
    assert_eq!(alpha(&ring, 150, 52), 255);
    assert_eq!(alpha(&ring, 150, 48), 0);
}

#[test]
fn a_finish_changes_how_much_it_bends_lights_and_colours() {
    let Some(gpu) = gpu() else { return };
    let draw = |image: &Image, finish: Finish| {
        let placed = Placed { finish, ..placed() };
        gpu.render(&gpu.source(image).unwrap(), placed).unwrap()
    };
    // White left of the window, black under it.
    let beside = filled(600, 300, |x, _| if x < 100 { [255; 3] } else { [0; 3] });
    let dark = Finish {
        light: 0.0,
        ..Finish::MADE
    };
    let straight = Finish { bend: 0.0, ..dark };
    let (bent, flat) = (draw(&beside, dark), draw(&beside, straight));
    let near = |image: &Image| pixel(image, 9, 60)[1];
    assert!(near(&bent) > 60, "{}", near(&bent));
    assert!(near(&flat) < 20, "{}", near(&flat));

    let grey = Finish {
        color: 0.0,
        ..Finish::MADE
    };
    let blue = solid(600, 300, [200, 80, 40]);
    let [b, g, r, _] = pixel(&draw(&blue, grey), 200, 80);
    assert!(b.abs_diff(g) <= 1 && g.abs_diff(r) <= 1, "{b} {g} {r}");
}
