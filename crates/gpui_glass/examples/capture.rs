//! Read the screen behind a rectangle and write it as a PNG, to see what the lens would be fed.
//!
//! Usage: `cargo run -p gpui_glass --example capture -- <left> <top> <width> <height> <out.png>`
//! (physical desktop pixels), on whichever of X11 or Wayland this session is.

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
    use gpui_glass::capture::{detect, read};

    pub(crate) fn main() -> Result<(), Box<dyn std::error::Error>> {
        let args: Vec<String> = std::env::args().skip(1).collect();
        let [left, top, width, height, out] = args.as_slice() else {
            return Err("usage: capture <left> <top> <width> <height> <out.png>".into());
        };
        let (left, top): (i32, i32) = (left.parse()?, top.parse()?);
        let rect = Rect {
            left,
            top,
            right: left + width.parse::<i32>()?,
            bottom: top + height.parse::<i32>()?,
        };
        let backend = detect()?;
        let started = std::time::Instant::now();
        let image = read(backend, rect)?;
        println!(
            "{backend:?}: {}x{} in {:?}",
            image.width,
            image.height,
            started.elapsed()
        );
        let rgba: Vec<u8> = image
            .bgra
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|p| [p[2], p[1], p[0], p[3]])
            .collect();
        image::save_buffer(
            out,
            &rgba,
            image.width,
            image.height,
            image::ColorType::Rgba8,
        )?;
        Ok(())
    }
}
