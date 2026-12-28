//! The lens glass: what is behind a window, bent by a soft round bevel at its edges
//! . The compositor's effects can't displace pixels, so this glass is
//! our own shader, drawn with Direct3D 11 into a window of its own that never takes a click. The
//! window's compositor glass steps aside while it shows.
//!
//! A hanging window's lens reads the screen once as it opens, and if live then follows a live copy
//! of what is behind. A floating one's follows it unless it never moves,
//! since a window that moves can't keep a reading. The copy leaves the app out, so both show in
//! screenshots and recordings.

mod capture;
mod draw;
mod follow;
mod window;

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use windows::Win32::Foundation::HWND;

pub(super) use self::capture::park as park_mirror;
pub use self::capture::snapshot;
use self::capture::{Capture, Mirror, failed};
pub use self::draw::ready_cuts;
use self::draw::{Painter, Source};
use super::live::Shared;
use crate::area::{around, hanging, holds};
use crate::pace::Pace;
use crate::petals::Packed;
use crate::{Bar, Cut, Outline};
use crate::{Finish, Rect};
use gpui_util::ResultExt as _;

/// Room around a floating window in what its lens reads, logical pixels: moves within it only
/// shift the reading, and the bevel bends in from up to its strength beyond the edge.
const SLACK: f32 = 160.0;
const MARGIN: f32 = 48.0;

/// The window a lens is behind.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Holder {
    /// A window that hangs from the top edge and grows to at most `reach` (logical pixels), whose
    /// lens sits under it in a window of its own.
    Hanging { reach: (f32, f32) },
    /// A floating window of at most `reach` (logical pixels), whose lens is a child window: it
    /// moves with it in the same step, and the window's content draws over it.
    Floating { reach: (f32, f32) },
}

/// The lens of one window; a cheap handle to share with the tasks that reshape it.
#[derive(Clone)]
pub(super) struct Lens(Rc<Inner>);

struct Inner {
    owner: HWND,
    window: HWND,
    holder: Holder,
    /// What the window last asked for. Starting and stopping the capture pumps messages, so
    /// GPUI can run a frame in the middle and ask again; that waits here for the running call.
    wanted: Cell<Wanted>,
    panel: Cell<bool>,
    /// What a panel is cut to, from the next [`Lens::show`].
    cut: RefCell<Option<Cut>>,
    /// The last show failed, so the compositor glass should show instead.
    failed: Cell<bool>,
    shown: Cell<bool>,
    /// A floating lens whose capture was refused: its reading would sit there going stale.
    frozen: Cell<bool>,
    /// Puts the compositor glass back under a floating lens that turns out to be frozen.
    stand_in: RefCell<Option<Box<dyn Fn()>>>,
    state: RefCell<State>,
}

impl Drop for Inner {
    fn drop(&mut self) {
        window::destroy(self.window);
    }
}

#[derive(Clone, Copy, PartialEq)]
struct Wanted {
    placed: Option<Placed>,
    live: bool,
}

/// Where the window is, in physical pixels.
#[derive(Clone, Copy, PartialEq)]
struct Placed {
    origin: (i32, i32),
    size: (i32, i32),
    scale: f32,
    outline: Outline,
    capsule: Bar,
    /// Clear glass as the page capsule's, not the soft bevel.
    panel: bool,
    cut: Option<Packed>,
    /// The look's blur, logical pixels, and its bar's.
    blur: f32,
    capsule_blur: f32,
    finish: Finish,
}

struct State {
    owner: HWND,
    window: HWND,
    holder: Holder,
    painter: Painter,
    /// The screen read, and the part of the screen it holds.
    source: Option<Source>,
    /// What the live glass made; without it the lens can't follow the screen.
    shared: Option<Shared>,
    mirror: Option<Mirror>,
    capture: Option<Capture>,
    /// Whether what the capture sees has been changing: still frames aren't drawn, and come slower.
    pace: Pace,
    /// The part of the screen the live copy is pointed at; the source takes it with the next frame.
    aimed: Option<Rect>,
    /// A floating lens's capture is to start from the lens's own task.
    start_pending: bool,
    applied: Wanted,
    placed: Option<Placed>,
    frames: async_channel::Sender<()>,
}

impl Lens {
    pub(super) fn new(
        owner: HWND,
        holder: Holder,
        live: bool,
        shared: Option<Shared>,
        cx: &mut gpui::App,
    ) -> windows::core::Result<Self> {
        let parent = match holder {
            Holder::Hanging { .. } => None,
            Holder::Floating { .. } => Some(owner),
        };
        let window = window::create(parent)?;
        let painter = draw::gpu(cx).and_then(|gpu| Painter::new(gpu, window));
        let painter = match painter {
            Ok(painter) => painter,
            Err(e) => {
                window::destroy(window);
                return Err(e);
            }
        };
        let (frames, woken) = async_channel::bounded(1);
        let applied = Wanted { placed: None, live };
        let lens = Lens(Rc::new(Inner {
            owner,
            window,
            holder,
            wanted: Cell::new(applied),
            panel: Cell::new(false),
            cut: RefCell::new(None),
            failed: Cell::new(false),
            shown: Cell::new(false),
            frozen: Cell::new(false),
            stand_in: RefCell::new(None),
            state: RefCell::new(State {
                owner,
                window,
                holder,
                painter,
                source: None,
                shared,
                mirror: None,
                capture: None,
                pace: Pace::default(),
                aimed: None,
                start_pending: false,
                applied,
                placed: None,
                frames,
            }),
        }));
        // Weakly, so that the lens goes with its window; its end of the channel ends the task.
        let handle = Rc::downgrade(&lens.0);
        cx.spawn(async move |_| {
            while woken.recv().await.is_ok() {
                let Some(lens) = handle.upgrade().map(Lens) else {
                    return;
                };
                // Busy: a frame is skipped, and the next one comes soon. A start waits for the
                // call that is busy, which wakes this again.
                let mut refused = false;
                if let Ok(mut state) = lens.0.state.try_borrow_mut() {
                    refused = !state.start_pending();
                    state.follow_screen();
                }
                if refused {
                    lens.give_way();
                }
                lens.settle();
            }
        })
        .detach();
        Ok(lens)
    }

    /// Show the lens for a window at `origin` of `size` (physical screen pixels), shaped to
    /// `outline`. False if it can't draw, where the compositor glass should show instead.
    pub(super) fn show(
        &self,
        origin: (i32, i32),
        size: (i32, i32),
        scale: f32,
        outline: Outline,
        capsule: Bar,
    ) -> bool {
        if self.0.frozen.get() {
            return false;
        }
        let look = crate::look();
        let placed = Placed {
            origin,
            size,
            scale,
            outline,
            capsule,
            panel: self.0.panel.get(),
            cut: self.packed(scale),
            blur: look.blur.lens(self.0.panel.get()),
            capsule_blur: look.blur.capsule,
            finish: look.finish,
        };
        self.ask(|wanted| wanted.placed = Some(placed));
        !self.0.failed.get()
    }

    /// Draw clear glass from the next [`Self::show`].
    pub(super) fn be_panel(&self) {
        self.0.panel.set(true);
    }

    /// Whether a panel's glass can be cut: not where the compositor glass stands in.
    pub(super) fn can_cut(&self) -> bool {
        self.0.panel.get() && !self.0.failed.get() && !self.0.frozen.get()
    }

    pub(super) fn set_cut(&self, cut: Option<Cut>) {
        self.0.cut.replace(cut);
    }

    /// Draw it as last cut, if the lens is up.
    pub(super) fn draw_cut(&self) {
        self.ask(|wanted| {
            if let Some(placed) = &mut wanted.placed {
                placed.cut = self.packed(placed.scale);
            }
        });
    }

    fn packed(&self, scale: f32) -> Option<Packed> {
        (self.0.cut.borrow().as_ref()).map(|cut| cut.packed(scale))
    }

    /// Whether it is asked for and can draw.
    pub(super) fn is_up(&self) -> bool {
        self.0.wanted.get().placed.is_some() && !self.0.failed.get()
    }

    /// How to show the compositor glass instead, should the lens be unable to follow the screen
    /// after it is already up.
    pub(super) fn stand_in(&self, show: impl Fn() + 'static) {
        self.0.stand_in.replace(Some(Box::new(show)));
    }

    /// Hand a floating window back to the compositor glass for good.
    fn give_way(&self) {
        self.0.frozen.set(true);
        self.hide();
        if let Some(show) = &*self.0.stand_in.borrow() {
            show();
        }
    }

    pub(super) fn hide(&self) {
        self.ask(|wanted| wanted.placed = None);
    }

    /// Follow the screen, or stop; takes effect at once if it shows.
    pub(super) fn set_live(&self, live: bool) {
        self.ask(|wanted| wanted.live = live);
    }

    /// Back under its window, after that has been raised. A child lens stays put.
    pub(super) fn restack(&self) {
        let inner = &*self.0;
        if inner.shown.get() && matches!(inner.holder, Holder::Hanging { .. }) {
            window::restack(inner.window, inner.owner);
        }
    }

    /// Record the change, then apply what is wanted unless a call is already doing so.
    fn ask(&self, change: impl FnOnce(&mut Wanted)) {
        let inner = &*self.0;
        let mut wanted = inner.wanted.get();
        change(&mut wanted);
        inner.wanted.set(wanted);
        self.settle();
    }

    /// Apply what is wanted, unless a call is already doing so.
    fn settle(&self) {
        let inner = &*self.0;
        let Ok(mut state) = inner.state.try_borrow_mut() else {
            return;
        };
        while state.applied != inner.wanted.get() {
            let wanted = inner.wanted.get();
            let was = std::mem::replace(&mut state.applied, wanted);
            let result = state.apply(was, wanted);
            if let Err(e) = &result {
                log::info!("lens glass failed ({e}); compositor glass");
                state.hide();
            }
            inner.failed.set(result.is_err());
            inner.shown.set(state.placed.is_some());
        }
        // The task may have woken while this was busy, and found nothing it could do.
        if state.start_pending {
            state.wake();
        }
    }
}

impl State {
    fn apply(&mut self, was: Wanted, wanted: Wanted) -> windows::core::Result<()> {
        let Some(placed) = wanted.placed else {
            self.hide();
            return Ok(());
        };
        let opening = self.placed.is_none();
        if self.placed != Some(placed) {
            self.place(placed)?;
        }
        // Tried as it opens or as the setting turns on, not again on every frame of the spring.
        if !wanted.live {
            self.stop_live();
        } else if self.capture.is_none() && (opening || !was.live) {
            match self.holder {
                Holder::Hanging { .. } => {
                    self.start_live().log_err();
                }
                // Starting takes tens of milliseconds and pumps messages: a window pulled out
                // shows at once and goes to the move loop, and the reading is followed after.
                Holder::Floating { .. } => {
                    self.start_pending = true;
                    self.wake();
                }
            }
        }
        Ok(())
    }

    fn place(&mut self, placed: Placed) -> windows::core::Result<()> {
        let opening = self.placed.is_none();
        self.placed = Some(placed);
        if opening {
            // Read before the lens shows, and while the window is still small or hidden: what
            // is behind it, with nothing of ours over it but what the window drew folded.
            self.read_screen(placed)?;
        } else if let Holder::Floating { .. } = self.holder
            && self.applied.live
            && self.capture.is_none()
            && !self.start_pending
        {
            // It couldn't follow the screen, and the reading goes stale as the window moves.
            return Err(failed());
        } else {
            self.follow_window(placed)?;
        }
        let source = self.source.as_ref().ok_or_else(failed)?;
        self.painter.draw(source, placed)?;
        match self.holder {
            Holder::Hanging { .. } => window::place_under(self.window, self.owner, placed, opening),
            Holder::Floating { .. } => window::fill(self.window, placed.size, opening),
        }
    }

    fn hide(&mut self) {
        if self.placed.take().is_none() {
            return;
        }
        self.stop_live();
        window::hide(self.window);
        // Megabytes of screen, stale by the next opening.
        self.source = None;
        self.painter.gpu.rest();
    }

    /// The part of the screen the lens reads for a window at `placed`.
    fn reading(&self, placed: Placed) -> windows::core::Result<Rect> {
        let center = (
            placed.origin.0 + placed.size.0 / 2,
            placed.origin.1 + placed.size.1 / 2,
        );
        let rect = match self.holder {
            Holder::Hanging { reach } => {
                let monitor = window::monitor_of(self.owner)?;
                hanging(center.0, placed.origin.1, reach, placed.scale, monitor)
            }
            Holder::Floating { reach } => {
                let monitor = window::monitor_at(center)?;
                let px = |v: f32| ((v + 2.0 * SLACK) * placed.scale).round() as i32;
                around(center, (px(reach.0), px(reach.1)), monitor)
            }
        };
        if rect.right <= rect.left || rect.bottom <= rect.top {
            return Err(failed());
        }
        Ok(rect)
    }

    /// Read the screen behind the opening window into the source texture.
    fn read_screen(&mut self, placed: Placed) -> windows::core::Result<()> {
        let rect = self.reading(placed)?;
        let pixels = snapshot(rect)?;
        let gpu = &self.painter.gpu;
        let source = gpu.source(rect)?;
        gpu.upload(&source, &pixels);
        self.source = Some(source);
        Ok(())
    }

    /// A floating window moved or changed size: point the live copy at where it is now, once it
    /// has moved too far for the reading to hold it. Until the next frame the old reading is
    /// drawn shifted, which keeps whatever behind it is still.
    fn follow_window(&mut self, placed: Placed) -> windows::core::Result<()> {
        let (Holder::Floating { .. }, Some(aimed), Some(mirror)) =
            (self.holder, self.aimed, &self.mirror)
        else {
            return Ok(());
        };
        let margin = (MARGIN * placed.scale).round() as i32;
        if holds(aimed, placed.origin, placed.size, margin) {
            return Ok(());
        }
        let rect = self.reading(placed)?;
        if rect != aimed {
            mirror.aim(rect, [self.owner, self.window])?;
            self.aimed = Some(rect);
        }
        Ok(())
    }
}
