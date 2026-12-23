//! One clock for everything that moves in Relay's windows: a helper thread that
//! sleeps while nothing is asked for and otherwise waits for the screen's next
//! frame, then posts `WM_FRAME` to each window that asked. A window asks again
//! after it has drawn, so a frame is never queued behind another.
// Win32 calls only, each with its reason.
#![allow(unsafe_code)]
use std::sync::{Condvar, Mutex};
use windows::{
    core::{s, w},
    Win32::{
        Foundation::{HANDLE, HWND, LPARAM, WPARAM},
        Graphics::Dwm::DwmFlush,
        System::LibraryLoader::{GetProcAddress, LoadLibraryW},
        UI::WindowsAndMessaging::PostMessageW,
    },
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
            let wait = vblank();
            loop {
                CLOCK.tick(&wait, |w| {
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

/// How to wait for the next screen frame: the compositor's clock where Windows has it (11 on), which follows a
/// screen that changes its rate; else `DwmFlush`. A wait that fails sleeps a frame, so nothing spins.
fn vblank() -> impl Fn() {
    type Wait = unsafe extern "system" fn(u32, *const HANDLE, u32) -> u32;
    // SAFETY: a system library that stays loaded; the signature is the documented one of
    // DCompositionWaitForCompositorClock.
    let compositor: Option<Wait> = unsafe {
        LoadLibraryW(w!("dcomp.dll")).ok().and_then(|lib| {
            GetProcAddress(lib, s!("DCompositionWaitForCompositorClock"))
                .map(|f| std::mem::transmute::<unsafe extern "system" fn() -> isize, Wait>(f))
        })
    };
    move || {
        let waited = match compositor {
            // SAFETY: no extra handles; returns at the next frame or after 100 ms.
            Some(wait) => unsafe { wait(0, std::ptr::null(), 100) == 0 },
            // SAFETY: plain call.
            None => unsafe { DwmFlush() }.is_ok(),
        };
        if !waited {
            std::thread::sleep(std::time::Duration::from_millis(16));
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
}
