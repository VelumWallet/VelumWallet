//! Windows tray balloon notifications.
//!
//! Shows a balloon on the app's existing tray icon via
//! `Shell_NotifyIconW(NIM_MODIFY)` with only `NIF_INFO` set, so the
//! icon, tooltip, and menu are never touched and no second icon is
//! created. The tray window is found by enumerating top-level
//! windows for the tray library's window class owned by this
//! process. If the tray is not ready or the window cannot be found,
//! the notification is silently skipped — never a crash, never a
//! fallback icon. Outside Windows this is a no-op.
//!
//! Notification text is built in wallet-core and never contains
//! addresses, transaction ids, wallet names, pocket numbers, or
//! paths; amounts are omitted when the user hides amounts.

/// UTF-16 buffer of `size` code units including the terminator,
/// truncated on a char boundary (never splitting a surrogate pair).
pub fn utf16_buffer<const N: usize>(text: &str) -> [u16; N] {
    let mut buffer = [0u16; N];
    if N == 0 {
        return buffer;
    }
    let mut written = 0usize;
    for ch in text.chars() {
        let units = ch.len_utf16();
        if written + units > N - 1 {
            break;
        }
        let mut tmp = [0u16; 2];
        ch.encode_utf16(&mut tmp);
        buffer[written..written + units].copy_from_slice(&tmp[..units]);
        written += units;
    }
    buffer
}

#[cfg(windows)]
mod imp {
    use super::utf16_buffer;
    use std::ffi::c_void;
    use windows_sys::core::BOOL;
    use windows_sys::Win32::Foundation::{HWND, LPARAM};
    use windows_sys::Win32::UI::Shell::{
        Shell_NotifyIconW, NIF_INFO, NIIF_INFO, NIIF_NOSOUND, NIIF_RESPECT_QUIET_TIME,
        NIM_MODIFY, NOTIFYICONDATAW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetClassNameW, GetWindowThreadProcessId,
    };

    /// Window class the tray library registers for its hidden
    /// message window.
    const TRAY_WINDOW_CLASS: &str = "tray_icon_app";

    struct Search {
        pid: u32,
        found: HWND,
    }

    unsafe extern "system" fn enum_callback(hwnd: HWND, lparam: LPARAM) -> BOOL {
        // SAFETY: lparam points at the Search on the caller's stack,
        // which outlives the synchronous EnumWindows call.
        let search = unsafe { &mut *(lparam as *mut Search) };
        let mut pid = 0u32;
        // SAFETY: hwnd is a live top-level window handle from the OS.
        unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
        if pid != search.pid {
            return 1;
        }
        let mut class = [0u16; 64];
        // SAFETY: class buffer is valid for the given length.
        let len = unsafe { GetClassNameW(hwnd, class.as_mut_ptr(), class.len() as i32) };
        if len > 0 {
            let name = String::from_utf16_lossy(&class[..len as usize]);
            if name == TRAY_WINDOW_CLASS {
                search.found = hwnd;
                return 0;
            }
        }
        1
    }

    fn find_tray_window() -> Option<HWND> {
        let mut search = Search {
            pid: std::process::id(),
            found: std::ptr::null_mut::<c_void>(),
        };
        // SAFETY: callback and search pointer are valid for the call.
        unsafe {
            EnumWindows(
                Some(enum_callback),
                &mut search as *mut Search as LPARAM,
            )
        };
        if search.found.is_null() {
            None
        } else {
            Some(search.found)
        }
    }

    pub fn show(title: &str, body: &str) {
        let Some(hwnd) = find_tray_window() else {
            return;
        };
        // The app creates exactly one tray icon. The tray library
        // numbers it 1; 0 is tried as a harmless fallback (a wrong
        // id simply fails, scoped to our own tray window).
        for uid in [1u32, 0] {
            let mut data = NOTIFYICONDATAW {
                cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
                hWnd: hwnd,
                uID: uid,
                uFlags: NIF_INFO,
                szInfo: utf16_buffer::<256>(body),
                szInfoTitle: utf16_buffer::<64>(title),
                dwInfoFlags: NIIF_INFO | NIIF_NOSOUND | NIIF_RESPECT_QUIET_TIME,
                ..Default::default()
            };
            // SAFETY: data is fully initialised and valid for the call.
            let ok = unsafe { Shell_NotifyIconW(NIM_MODIFY, &mut data) };
            if ok != 0 {
                return;
            }
        }
    }
}

#[cfg(not(windows))]
mod imp {
    pub fn show(_title: &str, _body: &str) {}
}

/// Show one tray balloon. Best-effort and silent on any failure.
pub fn show(title: &str, body: &str) {
    imp::show(title, body);
}

#[cfg(test)]
mod tests {
    use super::utf16_buffer;

    #[test]
    fn utf16_buffer_truncates_with_terminator() {
        let buffer = utf16_buffer::<8>("hello world");
        assert_eq!(String::from_utf16_lossy(&buffer[..7]), "hello w");
        assert_eq!(buffer[7], 0);
        let empty = utf16_buffer::<4>("");
        assert_eq!(empty, [0, 0, 0, 0]);
    }

    #[test]
    fn utf16_buffer_never_splits_surrogate_pair() {
        // U+1F600 needs two code units; only one slot before the
        // terminator, so it is dropped whole.
        let buffer = utf16_buffer::<3>("a\u{1F600}b");
        assert_eq!(buffer, [b'a' as u16, 0, 0]);
        let buffer = utf16_buffer::<4>("a\u{1F600}b");
        assert_eq!(String::from_utf16_lossy(&buffer[..3]), "a\u{1F600}");
        assert_eq!(buffer[3], 0);
    }
}
