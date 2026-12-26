//! The lens on Linux: the screen behind a window read once ([`capture`]), then bent and
//! blurred by the shader onto a subsurface under the window, on each frame of its spring
//! that moves it. It doesn't follow the screen after that.

use std::cell::OnceCell;
use std::rc::Rc;

use gpui::{Bounds, Pixels};
use gpui_platform_linux::layer_move;

use super::capture::{self, Backend};
use super::gpu::{Gpu, Painter, Placed, Source};
use super::link::{Link, Parent};
use super::subsurface::Subsurface;
use crate::area::{behind, hanging};
use crate::{Bar, Cut, Outline, Place, Rect};

thread_local! {
    /// The device and shaders, made once: compiling them is most of a lens's cost.
    static GPU: OnceCell<Option<Gpu>> = const { OnceCell::new() };
}

pub(super) struct Lens {
    gpu: Gpu,
    /// Before the subsurface, which it draws on: dropped first.
    painter: Painter,
    subsurface: Subsurface,
    backend: Backend,
    parent: Parent,
    place: Option<Place>,
    /// The screen as last read, while the lens is up, and where that is on the screen in physical
    /// pixels.
    source: Option<(Source, Rect)>,
    /// What was last drawn from that reading: a frame that changes nothing draws nothing.
    drawn: Option<Placed>,
}

impl Lens {
    pub(super) fn new(
        link: Rc<Link>,
        parent: Parent,
        place: Option<Place>,
    ) -> Result<Self, String> {
        let backend = capture::detect().map_err(|why| why.to_string())?;
        let gpu = GPU.with(|gpu| {
            gpu.get_or_init(|| Gpu::new().inspect_err(|why| log::info!("{why}")).ok())
                .clone()
        });
        let gpu = gpu.ok_or("no Vulkan")?;
        let subsurface = Subsurface::new(link, parent).ok_or("no subsurface under the window")?;
        let target = subsurface.target().ok_or("no subsurface handle")?;
        let painter = Painter::new(&gpu, target).map_err(|why| why.to_string())?;
        Ok(Self {
            gpu,
            painter,
            subsurface,
            backend,
            parent,
            place,
            source: None,
            drawn: None,
        })
    }

    /// Read the screen where the window is about to open to stay, before it covers it.
    pub(super) fn read_ahead(&mut self) -> Result<(), String> {
        let place = self.place.ok_or("no place")?;
        let still = place.still.ok_or("no place")?;
        self.read(behind(still, place.scale, place.display))
    }

    /// Read the screen where a window hanging from the top edge is about to open, unless it has
    /// been: before it grows over it.
    pub(super) fn read_behind(&mut self, reach: (f32, f32), scale: f32, outline: Outline) {
        if self.source.is_some() || !hangs(outline) {
            return;
        }
        let read = (self.display().ok_or_else(|| "no output".into())).and_then(|display| {
            let center = (display.left + display.right) / 2;
            self.read(hanging(center, display.top, reach, scale, display))
        });
        if let Err(why) = read {
            log::info!("no lens glass ({why})");
        }
    }

    /// The display the window is on, which the compositor says once the window shows.
    fn display(&self) -> Option<Rect> {
        let physical = |(bounds, scale): (Bounds<Pixels>, f32)| {
            let px = |v: Pixels| (f32::from(v) * scale).round() as i32;
            Rect {
                left: px(bounds.left()),
                top: px(bounds.top()),
                right: px(bounds.right()),
                bottom: px(bounds.bottom()),
            }
        };
        (layer_move::output(self.parent.surface.as_ptr()).map(physical))
            .or(self.place.map(|place| place.display))
    }

    fn read(&mut self, rect: Rect) -> Result<(), String> {
        let image = capture::read(self.backend, rect).map_err(|why| why.to_string())?;
        let read = self.gpu.source(&image).map_err(|why| why.to_string())?;
        self.source = Some((read, rect));
        Ok(())
    }

    /// Draw for a window of `size` at `origin` on a monitor of `scale`, shaped to `outline`. False
    /// where it can't.
    pub(super) fn show(
        &mut self,
        origin: (i32, i32),
        size: (i32, i32),
        scale: f32,
        outline: Outline,
        capsule: Bar,
        panel: bool,
        cut: Option<&Cut>,
    ) -> bool {
        let drawn = self.draw(origin, size, scale, outline, capsule, panel, cut);
        if let Err(why) = &drawn {
            log::info!("lens glass failed ({why})");
            self.hide();
            self.source = None;
        }
        drawn.is_ok()
    }

    fn draw(
        &mut self,
        origin: (i32, i32),
        size: (i32, i32),
        scale: f32,
        outline: Outline,
        capsule: Bar,
        panel: bool,
        cut: Option<&Cut>,
    ) -> Result<(), String> {
        let origin = if hangs(outline) {
            // Hanging from the top edge, where the compositor centres it itself.
            let display = self.display().ok_or("no output")?;
            ((display.left + display.right) / 2 - size.0 / 2, display.top)
        } else {
            origin
        };
        let (read, reading) = self.source.as_ref().ok_or("no reading")?;
        let look = crate::look();
        let placed = Placed {
            origin: (origin.0 - reading.left, origin.1 - reading.top),
            size: (size.0.max(1) as u32, size.1.max(1) as u32),
            scale,
            outline: outline,
            blur: look.blur.lens(panel),
            panel,
            capsule: capsule.outline,
            capsule_blur: look.blur.capsule,
            drop: capsule.drop,
            melted: capsule.melted,
            cut: cut.map(|cut| cut.packed(scale)),
            finish: look.finish,
        };
        if self.drawn == Some(placed) {
            return Ok(());
        }
        self.subsurface.show(placed.size, scale);
        let drawn = (self.painter.draw(read, placed)).map_err(|why| why.to_string())?;
        self.drawn = drawn.then_some(placed);
        Ok(())
    }

    /// Clear the subsurface and forget the reading, so the next opening reads the screen again.
    pub(super) fn hide(&mut self) {
        // Not drawn yet, a reading is for the opening to come.
        if self.drawn.take().is_none() {
            return;
        }
        let Some((read, _)) = self.source.take() else {
            return;
        };
        let clear = Placed {
            origin: (0, 0),
            size: (1, 1),
            scale: 1.0,
            outline: Outline::default(),
            blur: 0.0,
            panel: false,
            capsule: Outline::default(),
            capsule_blur: 0.0,
            drop: Outline::default(),
            melted: 0.0,
            cut: None,
            finish: crate::Finish::MADE,
        };
        self.subsurface.show(clear.size, clear.scale);
        if let Err(why) = self.painter.draw(&read, clear) {
            log::info!("lens glass not cleared ({why})");
        }
    }
}

/// Whether `outline` hangs from the top edge: its top corners are above its window.
fn hangs(outline: Outline) -> bool {
    outline.y < 0.0
}
