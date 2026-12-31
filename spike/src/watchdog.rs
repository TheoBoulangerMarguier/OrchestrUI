use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Gdi::{RedrawWindow, RDW_INVALIDATE, RDW_UPDATENOW};
use windows::Win32::UI::WindowsAndMessaging::IsWindow;

/// GPUI requests frames with `WM_PAINT`, which Windows delivers only when the
/// message queue is otherwise empty, so sustained input plus posted wakeups can
/// stop presentation (gpui issue 126). `RDW_UPDATENOW` sends the paint instead,
/// which bypasses the queue. It runs only while updates are pending so an idle
/// window still presents nothing.
pub fn start(window: &gpui_kit::Window, pending: Arc<AtomicBool>) {
    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return;
    };
    let RawWindowHandle::Win32(handle) = handle.as_raw() else {
        return;
    };
    let hwnd = handle.hwnd.get();
    std::thread::spawn(move || {
        let hwnd = HWND(hwnd as *mut _);
        loop {
            std::thread::sleep(Duration::from_millis(8));
            if unsafe { !IsWindow(Some(hwnd)).as_bool() } {
                break;
            }
            if pending.load(Ordering::Acquire) {
                let _ =
                    unsafe { RedrawWindow(Some(hwnd), None, None, RDW_INVALIDATE | RDW_UPDATENOW) };
            }
        }
    });
}
