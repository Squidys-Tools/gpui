//! Draw the lens over a screen reading and write the result as a PNG: the Linux counterpart of
//! scripts/shot.ps1 for the glass.
//!
//! Usage: `cargo run -p gpui_glass --example lens -- <out.png> [screen]` draws over a test
//! pattern, or over the real screen behind the notch's reach (a 1000x400 pixel area at the top
//! centre of the primary screen) with `screen`.

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("this example runs on Linux only");
}

#[cfg(target_os = "linux")]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    linux::main()
}

#[cfg(target_os = "linux")]
mod linux {
    use gpui_glass::Rect;
    use gpui_glass::capture::{Image, detect, read};
    use gpui_glass::{Finish, Gpu, Outline, Placed};

    const REACH: (u32, u32) = (1000, 400);

    fn pattern() -> Image {
        let mut bgra = Vec::new();
        for y in 0..REACH.1 {
            for x in 0..REACH.0 {
                let stripes = if (x / 6 + y / 6) % 2 == 0 { 255 } else { 40 };
                let ring = ((x as f32 - 500.0).hypot(y as f32 - 200.0) / 12.0).sin() > 0.0;
                let colour = if ring {
                    [x as f32 / 4.0, 120.0, 255.0 - y as f32 / 2.0]
                } else {
                    [stripes as f32; 3]
                };
                bgra.extend_from_slice(&[colour[2] as u8, colour[1] as u8, colour[0] as u8, 255]);
            }
        }
        Image {
            width: REACH.0,
            height: REACH.1,
            bgra,
        }
    }

    pub(crate) fn main() -> Result<(), Box<dyn std::error::Error>> {
        let args: Vec<String> = std::env::args().skip(1).collect();
        let out = args.first().ok_or("usage: lens <out.png> [screen]")?;
        let backdrop = if args.get(1).is_some_and(|arg| arg == "screen") {
            let rect = Rect {
                left: 0,
                top: 0,
                right: REACH.0 as i32,
                bottom: REACH.1 as i32,
            };
            read(detect()?, rect)?
        } else {
            pattern()
        };
        let gpu = Gpu::new()?;
        let source = gpu.source(&backdrop)?;
        // An open notch: 640x220 hanging from the top edge, its top corners above the window.
        let placed = Placed {
            origin: (180, 0),
            size: (640, 260),
            scale: 1.0,
            outline: Outline {
                x: 0.0,
                y: -40.0,
                width: 640.0,
                height: 260.0,
                radius: 40.0,
            },
            blur: 4.0,
            panel: false,
            capsule: Outline {
                x: 232.0,
                y: 228.0,
                width: 176.0,
                height: 32.0,
                radius: 16.0,
            },
            capsule_blur: 1.0,
            drop: Outline::default(),
            melted: 0.0,
            cut: None,
            finish: Finish::MADE,
        };
        let lens = gpu.render(&source, placed)?;

        let mut canvas = backdrop.bgra.clone();
        for y in 0..lens.height {
            for x in 0..lens.width {
                let from = ((y * lens.width + x) * 4) as usize;
                let at = (((y as i32 + placed.origin.1) as u32 * backdrop.width
                    + (x as i32 + placed.origin.0) as u32)
                    * 4) as usize;
                let alpha = u32::from(lens.bgra[from + 3]);
                for channel in 0..3 {
                    canvas[at + channel] = (u32::from(lens.bgra[from + channel])
                        + u32::from(canvas[at + channel]) * (255 - alpha) / 255)
                        .min(255) as u8;
                }
            }
        }
        let rgba: Vec<u8> = canvas
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|p| [p[2], p[1], p[0], 255])
            .collect();
        image::save_buffer(
            out,
            &rgba,
            backdrop.width,
            backdrop.height,
            image::ColorType::Rgba8,
        )?;
        println!("wrote {out}");
        Ok(())
    }
}
