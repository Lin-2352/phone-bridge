//! One clock for everything that moves in Relay's windows: a helper thread that
//! sleeps while nothing is asked for and otherwise waits for the screen's next
//! frame, then posts `WM_FRAME` to each window that asked. A window asks again
//! after it has drawn, so a frame is never queued behind another.
// Win32 calls only, each with its reason.
#![allow(unsafe_code)]
use std::sync::{Condvar, Mutex};
use windows::{
    core::{s, w, BOOL},
    Win32::{
        Foundation::{HWND, LPARAM, WPARAM},
        Graphics::Dwm::DwmFlush,
        System::LibraryLoader::{GetProcAddress, LoadLibraryW},
        UI::WindowsAndMessaging::PostMessageW,
    },
};

/// The next screen frame has started (posted to a window that asked).
pub const WM_FRAME: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 0x50;

/// Longer than any gap between two frames of one movement, shorter than a person's next action.
const REST: std::time::Duration = std::time::Duration::from_millis(100);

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
    /// `moving(false)` once nobody has asked for `REST`, `moving(true)` when someone does again.
    fn tick(&self, wait: impl Fn(), post: impl Fn(isize), moving: impl Fn(bool)) {
        let waiting = self.waiting.lock().unwrap_or_else(|p| p.into_inner());
        let (mut waiting, rest) = self
            .asked
            .wait_timeout_while(waiting, REST, |w| w.is_empty())
            .unwrap_or_else(|p| p.into_inner());
        if rest.timed_out() && waiting.is_empty() {
            moving(false);
            waiting = self
                .asked
                .wait_while(waiting, |w| w.is_empty())
                .unwrap_or_else(|p| p.into_inner());
        }
        drop(waiting);
        moving(true);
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
            let boost = boost();
            let on = std::cell::Cell::new(false);
            loop {
                CLOCK.tick(
                    vblank,
                    |w| {
                        // SAFETY: posting to a window that may be gone only fails.
                        let _ = unsafe {
                            PostMessageW(Some(HWND(w as *mut _)), WM_FRAME, WPARAM(0), LPARAM(0))
                        };
                    },
                    |moving| {
                        // Asked for once per movement, not once per frame.
                        if on.replace(moving) != moving {
                            boost(moving);
                        }
                    },
                );
            }
        });
    });
    CLOCK.request(hwnd.0 as isize);
}

/// Waits for the screen's next frame. `DwmFlush`, not the compositor clock of Windows 11
/// (`DCompositionWaitForCompositorClock`): on the owner's 240 Hz screen that one ticked every 16.6 ms and this
/// one every 4.2 ms (`how_far_apart_the_frames_are`). A wait that fails sleeps, so nothing spins.
fn vblank() {
    // SAFETY: plain call.
    if unsafe { DwmFlush() }.is_err() {
        std::thread::sleep(std::time::Duration::from_millis(16));
    }
}

/// Asks Windows to compose at the screen's full rate while something moves: left alone, it showed this
/// app's frames at 60 Hz on a 240 Hz screen. Windows 11 has the call; before it there is nothing to ask.
fn boost() -> impl Fn(bool) {
    type Boost = unsafe extern "system" fn(BOOL) -> i32;
    // SAFETY: a system library that stays loaded; the signature is the documented one of
    // DCompositionBoostCompositorClock.
    let call: Option<Boost> = unsafe {
        LoadLibraryW(w!("dcomp.dll")).ok().and_then(|lib| {
            GetProcAddress(lib, s!("DCompositionBoostCompositorClock"))
                .map(|f| std::mem::transmute::<unsafe extern "system" fn() -> isize, Boost>(f))
        })
    };
    move |on| {
        if let Some(call) = call {
            // SAFETY: a plain call; each on is matched by the off at rest.
            unsafe { call(BOOL::from(on)) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[test]
    fn each_window_that_asked_hears_once_per_frame() {
        let clock = Clock::new();
        let told = RefCell::new(Vec::new());
        clock.request(1);
        clock.request(1);
        // One that asks while the frame is being waited for is told in that frame.
        clock.tick(|| clock.request(2), |w| told.borrow_mut().push(w), |_| {});
        assert_eq!(*told.borrow(), [1, 2]);
        clock.request(1);
        told.borrow_mut().clear();
        clock.tick(|| {}, |w| told.borrow_mut().push(w), |_| {});
        assert_eq!(
            *told.borrow(),
            [1],
            "a frame is told only to those who asked for it"
        );
    }

    #[test]
    fn the_screen_is_asked_to_speed_up_only_while_something_moves() {
        let clock = Clock::new();
        let said = RefCell::new(Vec::new());
        let frame = || clock.tick(|| {}, |_| {}, |m| said.borrow_mut().push(m));
        clock.request(1);
        frame();
        std::thread::scope(|scope| {
            scope.spawn(|| {
                std::thread::sleep(REST * 2);
                clock.request(1);
            });
            frame();
        });
        assert_eq!(*said.borrow(), [true, false, true]);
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
