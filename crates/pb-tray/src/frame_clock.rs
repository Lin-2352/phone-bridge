//! One clock for everything that moves in Relay's windows: a helper thread that
//! sleeps while nothing is asked for and otherwise waits for the screen's next
//! frame, then posts `WM_FRAME` to each window that asked. A window asks again
//! after it has drawn, so a frame is never queued behind another.
// Win32 calls only, each with its reason.
#![allow(unsafe_code)]
use std::{
    sync::{Condvar, Mutex},
    time::Instant,
};
use windows::Win32::{
    Foundation::{HWND, LPARAM, WPARAM},
    Graphics::Dwm::DwmFlush,
    UI::WindowsAndMessaging::PostMessageW,
};

/// The next screen frame has started (posted to a window that asked).
pub const WM_FRAME: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 0x50;

/// The windows waiting for the next frame.
struct Clock {
    waiting: Mutex<Vec<isize>>,
    asked: Condvar,
}

impl Clock {
    const fn new() -> Self {
        Self {
            waiting: Mutex::new(Vec::new()),
            asked: Condvar::new(),
        }
    }

    /// Asks for one frame for `window`; asking twice is asking once.
    fn request(&self, window: isize) {
        let mut waiting = self.waiting.lock().unwrap_or_else(|p| p.into_inner());
        if !waiting.contains(&window) {
            waiting.push(window);
            self.asked.notify_one();
        }
    }

    /// Sleeps until a window asks, waits for the frame, and tells each window that asked by then.
    fn tick(&self, wait: impl Fn(), post: impl Fn(isize)) {
        let waiting = self.waiting.lock().unwrap_or_else(|p| p.into_inner());
        drop(
            self.asked
                .wait_while(waiting, |w| w.is_empty())
                .unwrap_or_else(|p| p.into_inner()),
        );
        wait();
        let told = std::mem::take(&mut *self.waiting.lock().unwrap_or_else(|p| p.into_inner()));
        told.into_iter().for_each(post);
    }
}

/// Asks for one `WM_FRAME` to `hwnd` when the next screen frame starts.
pub fn request(hwnd: HWND) {
    static CLOCK: Clock = Clock::new();
    static STARTED: std::sync::Once = std::sync::Once::new();
    STARTED.call_once(|| {
        std::thread::spawn(|| {
            loop {
                CLOCK.tick(vblank, |w| {
                    // SAFETY: posting to a window that may be gone only fails.
                    let _ = unsafe {
                        PostMessageW(Some(HWND(w as *mut _)), WM_FRAME, WPARAM(0), LPARAM(0))
                    };
                });
            }
        });
    });
    CLOCK.request(hwnd.0 as isize);
}

/// How evenly a page scrolled, for the log: real use on a real screen, which no test window shows.
#[derive(Default)]
pub struct Pace {
    gaps: Vec<f32>,
    last: Option<Instant>,
}

impl Pace {
    /// Notes a frame that moved the page. The first of a new scroll returns the line about the one before it.
    pub fn frame(&mut self, now: Instant) -> Option<String> {
        let gap = self
            .last
            .replace(now)
            .map(|last| now.saturating_duration_since(last).as_secs_f32() * 1000.0);
        match gap {
            Some(ms) if ms < 200.0 => {
                if self.gaps.len() < 4096 {
                    self.gaps.push(ms);
                }
                None
            }
            _ => self.end(),
        }
    }

    /// The page stands still: the time until it moves again is no late frame.
    pub fn rest(&mut self) {
        self.last = None;
    }

    /// Ends the scroll in progress: its line, or none for one too short to tell anything.
    pub fn end(&mut self) -> Option<String> {
        self.end_as("UI scroll", 50)
    }

    /// Ends the movement in progress as `what`, if it had at least `least` gaps. A slide of the side bar is over in
    /// 200 ms, so it has fewer than a scroll needs.
    pub fn end_as(&mut self, what: &str, least: usize) -> Option<String> {
        let mut gaps = std::mem::take(&mut self.gaps);
        if gaps.len() < least.max(1) {
            return None;
        }
        let all: f32 = gaps.iter().sum();
        gaps.sort_by(f32::total_cmp);
        let at = |q: f32| gaps[((gaps.len() - 1) as f32 * q) as usize];
        Some(format!(
            "{what}: {} frames in {:.1} s, gap p50 {:.1} p95 {:.1} worst {:.1} ms",
            gaps.len(),
            all / 1000.0,
            at(0.5),
            at(0.95),
            at(1.0)
        ))
    }
}

/// Waits for the screen's next frame: `DwmFlush` came every 4.2 ms on the owner's 240 Hz screen. Windows 11's
/// `DCompositionWaitForCompositorClock` returned `0xC01E0006` on every call there, so it is not used. A wait
/// that fails sleeps, so nothing spins.
fn vblank() {
    // SAFETY: plain call.
    if unsafe { DwmFlush() }.is_err() {
        std::thread::sleep(std::time::Duration::from_millis(16));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[test]
    fn a_short_slide_still_gets_its_line() {
        let (mut pace, start) = (Pace::default(), Instant::now());
        for k in 0..20 {
            assert_eq!(
                pace.frame(start + std::time::Duration::from_millis(k * 4)),
                None
            );
        }
        let line = pace.end_as("UI slide", 10).expect("a line");
        assert!(line.starts_with("UI slide: 19 frames"), "{line}");
    }

    #[test]
    fn each_window_that_asked_hears_once_per_frame() {
        let clock = Clock::new();
        let told = RefCell::new(Vec::new());
        clock.request(1);
        clock.request(1);
        // One that asks while the frame is being waited for is told in that frame.
        clock.tick(|| clock.request(2), |w| told.borrow_mut().push(w));
        assert_eq!(*told.borrow(), [1, 2]);
        clock.request(1);
        told.borrow_mut().clear();
        clock.tick(|| {}, |w| told.borrow_mut().push(w));
        assert_eq!(
            *told.borrow(),
            [1],
            "a frame is told only to those who asked for it"
        );
    }

    #[test]
    fn a_scroll_is_reported_once_when_the_next_one_starts() {
        let ms = std::time::Duration::from_millis;
        let (t0, mut pace) = (Instant::now(), Pace::default());
        // 100 frames, 4 ms apart but for one of 12.
        let late = |k: u64| if k > 60 { 8 } else { 0 };
        for k in 0..=100 {
            assert_eq!(pace.frame(t0 + ms(k * 4 + late(k))), None);
        }
        assert_eq!(
            pace.frame(t0 + ms(5000)).as_deref(),
            Some("UI scroll: 100 frames in 0.4 s, gap p50 4.0 p95 4.0 worst 12.0 ms")
        );
        assert_eq!(pace.end(), None, "one frame says nothing");
    }

    #[test]
    fn a_pause_between_two_flicks_is_no_late_frame() {
        let ms = std::time::Duration::from_millis;
        let (t0, mut pace) = (Instant::now(), Pace::default());
        for k in 0..=60 {
            assert_eq!(pace.frame(t0 + ms(k * 4)), None);
        }
        pace.rest();
        assert_eq!(
            pace.frame(t0 + ms(60 * 4 + 90)).as_deref(),
            Some("UI scroll: 60 frames in 0.2 s, gap p50 4.0 p95 4.0 worst 4.0 ms")
        );
    }

    /// What the frame wait really does on this machine now:
    /// `cargo test -p pb-tray -- --ignored how_far_apart --nocapture`. No window is opened.
    #[test]
    #[ignore]
    fn how_far_apart_the_frames_are() {
        let mut last = std::time::Instant::now();
        let gaps: Vec<String> = (0..24)
            .map(|_| {
                vblank();
                let gap = last.elapsed().as_secs_f64() * 1000.0;
                last = std::time::Instant::now();
                format!("{gap:.1}")
            })
            .collect();
        println!("FRAMES {} ms", gaps.join(" "));
    }
}
