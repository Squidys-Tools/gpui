use std::{
    sync::{
        Arc, LazyLock,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use anyhow::{Context, Result};
use gpui::FrameRequestSource;
use gpui_util::ResultExt;
use windows::Win32::{
    Foundation::{CloseHandle, HANDLE, HWND},
    Graphics::Dwm::{DWM_TIMING_INFO, DwmFlush, DwmGetCompositionTimingInfo},
    System::{
        Performance::QueryPerformanceFrequency,
        Threading::{CreateEventW, INFINITE, SetEvent, WaitForMultipleObjects},
    },
};

static QPC_TICKS_PER_SECOND: LazyLock<u64> = LazyLock::new(|| {
    let mut frequency = 0;
    // On systems that run Windows XP or later, the function will always succeed and
    // will thus never return zero.
    unsafe { QueryPerformanceFrequency(&mut frequency).unwrap() };
    frequency as u64
});

const VSYNC_INTERVAL_THRESHOLD: Duration = Duration::from_millis(1);
const DEFAULT_VSYNC_INTERVAL: Duration = Duration::from_micros(16_666); // ~60Hz

// breve: how often a parked frame thread looks for a lost device, on a system that can't tell it.
const DEVICE_CHECK_INTERVAL_MS: u32 = 1_000;

/// breve: wakes the frame thread, which otherwise waits without a timer.
pub(crate) struct FrameWake {
    event: HANDLE,
    stopped: AtomicBool,
}

// SAFETY: an event handle may be used from any thread, and it is closed only once, on drop.
unsafe impl Send for FrameWake {}
unsafe impl Sync for FrameWake {}

impl FrameWake {
    pub(crate) fn new() -> Result<Arc<Self>> {
        let event = unsafe { CreateEventW(None, false, false, None) }
            .context("creating the frame thread's event")?;
        Ok(Arc::new(Self {
            event,
            stopped: AtomicBool::new(false),
        }))
    }

    fn wake(&self) {
        unsafe { SetEvent(self.event) }.log_err();
    }

    pub(crate) fn stop(&self) {
        self.stopped.store(true, Ordering::Release);
        self.wake();
    }

    pub(crate) fn is_stopped(&self) -> bool {
        self.stopped.load(Ordering::Acquire)
    }

    /// Returns once a window wants a frame, the thread should stop, or the device may be gone.
    pub(crate) fn wait(&self, device_removed: Option<HANDLE>) {
        match device_removed {
            Some(device_removed) => unsafe {
                WaitForMultipleObjects(&[self.event, device_removed], false, INFINITE)
            },
            None => unsafe {
                WaitForMultipleObjects(&[self.event], false, DEVICE_CHECK_INTERVAL_MS)
            },
        };
    }
}

impl Drop for FrameWake {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.event) }.log_err();
    }
}

/// breve: whether one window wants a frame. Shared by the window and the frame thread.
pub(crate) struct FrameDemand {
    wanted: AtomicBool,
    wake: Arc<FrameWake>,
}

impl FrameDemand {
    pub(crate) fn new(wake: Arc<FrameWake>) -> Self {
        Self {
            wanted: AtomicBool::new(false),
            wake,
        }
    }

    pub(crate) fn request(&self) {
        if !self.wanted.swap(true, Ordering::AcqRel) {
            self.wake.wake();
        }
    }

    /// Has the thread look for frames wanted since before it knew of this window.
    pub(crate) fn wake(&self) {
        self.wake.wake();
    }

    pub(crate) fn take(&self) -> bool {
        self.wanted.swap(false, Ordering::AcqRel)
    }
}

pub(crate) struct VSyncProvider {
    interval: Duration,
    f: Box<dyn Fn() -> bool>,
}

impl VSyncProvider {
    pub(crate) fn new() -> Self {
        let interval = get_dwm_interval()
            .context("Failed to get DWM interval")
            .log_err()
            .unwrap_or(DEFAULT_VSYNC_INTERVAL);
        let f = Box::new(|| unsafe { DwmFlush().is_ok() });
        Self { interval, f }
    }

    /// breve: how long after a frame the next one needn't wait for a refresh. At least a 60 Hz one,
    /// since the display can slow down after its rate was read.
    pub(crate) fn rested_after(&self) -> Duration {
        self.interval.max(DEFAULT_VSYNC_INTERVAL)
    }

    pub(crate) fn wait_for_vsync(&self) -> FrameRequestSource {
        let vsync_start = Instant::now();
        let wait_succeeded = (self.f)();
        let elapsed = vsync_start.elapsed();
        // DwmFlush and DCompositionWaitForCompositorClock returns very early
        // instead of waiting until vblank when the monitor goes to sleep or is
        // unplugged (nothing to present due to desktop occlusion). We use 1ms as
        // a threshold for the duration of the wait functions and fallback to
        // Sleep() if it returns before that. This could happen during normal
        // operation for the first call after the vsync thread becomes non-idle,
        // but it shouldn't happen often.
        if !wait_succeeded || elapsed < VSYNC_INTERVAL_THRESHOLD {
            log::trace!("VSyncProvider::wait_for_vsync() took less time than expected");
            std::thread::sleep(self.interval);
            FrameRequestSource::LocalSchedule
        } else {
            FrameRequestSource::NativeCallback
        }
    }
}

fn get_dwm_interval() -> Result<Duration> {
    let mut timing_info = DWM_TIMING_INFO {
        cbSize: std::mem::size_of::<DWM_TIMING_INFO>() as u32,
        ..Default::default()
    };
    unsafe { DwmGetCompositionTimingInfo(HWND::default(), &mut timing_info) }?;
    let interval = retrieve_duration(timing_info.qpcRefreshPeriod, *QPC_TICKS_PER_SECOND);
    // Check for interval values that are impossibly low. A 29 microsecond
    // interval was seen (from a qpcRefreshPeriod of 60).
    if interval < VSYNC_INTERVAL_THRESHOLD {
        Ok(retrieve_duration(
            timing_info.rateRefresh.uiDenominator as u64,
            timing_info.rateRefresh.uiNumerator as u64,
        ))
    } else {
        Ok(interval)
    }
}

#[inline]
fn retrieve_duration(counts: u64, ticks_per_second: u64) -> Duration {
    let ticks_per_microsecond = ticks_per_second / 1_000_000;
    Duration::from_micros(counts / ticks_per_microsecond)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_asks_once_until_its_frame_is_taken() {
        let wake = FrameWake::new().unwrap();
        let demand = FrameDemand::new(wake.clone());
        assert!(!demand.take());

        demand.request();
        demand.request();
        wake.wait(None);
        assert!(demand.take());
        assert!(!demand.take());
    }

    #[test]
    fn stopping_wakes_a_parked_thread() {
        let wake = FrameWake::new().unwrap();
        let parked = std::thread::spawn({
            let wake = wake.clone();
            move || {
                while !wake.is_stopped() {
                    wake.wait(None);
                }
            }
        });
        wake.stop();
        parked.join().unwrap();
    }

    #[test]
    fn successful_compositor_wait_reports_native_callback() {
        let provider = VSyncProvider {
            interval: Duration::ZERO,
            f: Box::new(|| {
                std::thread::sleep(VSYNC_INTERVAL_THRESHOLD * 2);
                true
            }),
        };

        assert_eq!(
            provider.wait_for_vsync(),
            FrameRequestSource::NativeCallback
        );
    }

    #[test]
    fn failed_compositor_wait_reports_local_schedule_even_after_threshold() {
        let provider = VSyncProvider {
            interval: Duration::ZERO,
            f: Box::new(|| {
                std::thread::sleep(VSYNC_INTERVAL_THRESHOLD * 2);
                false
            }),
        };

        assert_eq!(provider.wait_for_vsync(), FrameRequestSource::LocalSchedule);
    }
}
