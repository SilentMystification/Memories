//! Messages of Windows that `winit` does not pass on.
//!
//! Above all about fingers that are taken away: for a swipe from the edge of the screen, or
//! because it was the palm of a hand. Without this, they would stay on the photo. And after Alt
//! alone, the keyboard would belong to the menu of the window, although Alt turns photos here.

use winit::window::Window;

#[cfg(windows)]
mod system {
    use super::Window;
    use std::cell::RefCell;
    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
    use windows::Win32::UI::WindowsAndMessaging::{
        POINTER_MESSAGE_FLAG_CANCELED, SC_KEYMENU, WM_NCDESTROY, WM_POINTERCAPTURECHANGED,
        WM_POINTERUP, WM_SYSCOMMAND,
    };
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};

    type Lost = Box<dyn Fn(u64)>;

    /// Any number that no other part of the program uses.
    const NAME: usize = 0x4D65_6D6F;

    thread_local! {
        /// Those that are about to be reported as lifted, but were taken away.
        static TAKEN: RefCell<Vec<u64>> = const { RefCell::new(Vec::new()) };
    }

    pub fn watch(window: &Window, lost: impl Fn(u64) + 'static) {
        let Ok(handle) = window.window_handle() else {
            return;
        };
        let RawWindowHandle::Win32(handle) = handle.as_raw() else {
            return;
        };
        let lost: *mut Lost = Box::into_raw(Box::new(Box::new(lost)));
        let window = HWND(handle.hwnd.get() as *mut _);
        // SAFETY: the window is one of this thread, and `lost` lives until it is gone.
        let watched = unsafe { SetWindowSubclass(window, Some(message), NAME, lost as usize) };
        if !watched.as_bool() {
            memories_log::warn!("fingers that the system takes away are not noticed");
            // SAFETY: nobody else has got it.
            drop(unsafe { Box::from_raw(lost) });
        }
    }

    pub fn was_taken(id: u64) -> bool {
        TAKEN.with_borrow_mut(|taken| {
            let before = taken.len();
            taken.retain(|other| *other != id);
            taken.len() < before
        })
    }

    /// The finger that a message is about, and whether it was taken away.
    pub(super) fn finger(wparam: usize) -> (u64, bool) {
        let flags = (wparam >> 16 & 0xFFFF) as u32;
        let canceled = flags & POINTER_MESSAGE_FLAG_CANCELED != 0;
        ((wparam & 0xFFFF) as u64, canceled)
    }

    unsafe extern "system" fn message(
        window: HWND,
        message_id: u32,
        wparam: WPARAM,
        lparam: LPARAM,
        _: usize,
        lost: usize,
    ) -> LRESULT {
        let (id, canceled) = finger(wparam.0);
        match message_id {
            // With a key, such as the space bar, the menu opens as usual.
            WM_SYSCOMMAND if wparam.0 & 0xFFF0 == SC_KEYMENU as usize && lparam.0 == 0 => {
                return LRESULT(0);
            }
            WM_POINTERUP if canceled => TAKEN.with_borrow_mut(|taken| {
                taken.retain(|other| *other != id);
                taken.push(id);
            }),
            WM_POINTERCAPTURECHANGED => {
                // SAFETY: it lives as long as the window.
                let lost = unsafe { &*(lost as *const Lost) };
                lost(id);
            }
            WM_NCDESTROY => {
                // SAFETY: this is the last message, so nobody uses `lost` after it.
                unsafe {
                    let _ = RemoveWindowSubclass(window, Some(message), NAME);
                    drop(Box::from_raw(lost as *mut Lost));
                }
            }
            _ => {}
        }
        // SAFETY: passed on as it came.
        unsafe { DefSubclassProc(window, message_id, wparam, lparam) }
    }
}

#[cfg(not(windows))]
mod system {
    /// Other systems tell it as the end of the touch.
    pub fn watch(_: &super::Window, _: impl Fn(u64) + 'static) {}

    pub fn was_taken(_: u64) -> bool {
        false
    }
}

/// `lost` is called with each finger that the window gets nothing more of. It can have been
/// lifted before.
pub fn watch(window: &Window, lost: impl Fn(u64) + 'static) {
    system::watch(window, lost);
}

/// Whether a finger that was reported as lifted was taken away. Asked once for each.
pub fn was_taken(id: u64) -> bool {
    system::was_taken(id)
}

#[cfg(all(test, windows))]
mod tests {
    #[test]
    fn a_message_tells_which_finger_was_taken_away() {
        // In contact and the first one, then also cancelled.
        assert_eq!(super::system::finger(0x2004_0007), (7, false));
        assert_eq!(super::system::finger(0xA004_0007), (7, true));
        assert!(!super::was_taken(7));
    }
}
