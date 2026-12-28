//! Screen-capture protection, privacy-flagged clipboard copy, and conditional
//! clearing of copied recovery phrases.

use std::sync::Mutex;

use wallet_core::runtime_paths::Sha256;

/// SHA-256 of the UTF-16LE bytes of a pending copied recovery phrase, kept
/// only while a sensitive copy is active so quitting or locking can clear the
/// Windows clipboard without storing plaintext seed words in static memory.
static PENDING_CLIPBOARD_HASH: Mutex<Option<String>> = Mutex::new(None);

pub(crate) fn wipe(value: &mut String) {
    // SAFETY: zero bytes are valid UTF-8.
    unsafe {
        for b in value.as_bytes_mut() {
            std::ptr::write_volatile(b, 0);
        }
    }
    value.clear();
}

/// Wrapper that wipes a sensitive String (password, mnemonic) on drop.
pub(crate) struct SecretString(String);

impl SecretString {
    pub(crate) fn new(value: String) -> Self {
        Self(value)
    }
}

impl std::ops::Deref for SecretString {
    type Target = str;
    fn deref(&self) -> &str {
        &self.0
    }
}

impl Drop for SecretString {
    fn drop(&mut self) {
        wipe(&mut self.0);
    }
}

fn utf16le_sha256(text: &str) -> String {
    let mut hasher = Sha256::new();
    for unit in text.encode_utf16() {
        hasher.update(&unit.to_le_bytes());
    }
    hasher.finish_hex()
}

fn replace_pending(next: Option<String>) {
    let mut guard = PENDING_CLIPBOARD_HASH
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    *guard = next;
}

#[cfg(target_os = "windows")]
mod win {
    use std::ffi::c_void;
    use wallet_core::runtime_paths::Sha256;

    #[link(name = "user32")]
    extern "system" {
        fn SetWindowDisplayAffinity(hwnd: *mut c_void, affinity: u32) -> i32;
        fn OpenClipboard(hwnd: *mut c_void) -> i32;
        fn CloseClipboard() -> i32;
        fn EmptyClipboard() -> i32;
        fn GetClipboardData(format: u32) -> *mut c_void;
        fn SetClipboardData(format: u32, mem: *mut c_void) -> *mut c_void;
        fn RegisterClipboardFormatW(name: *const u16) -> u32;
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn GlobalAlloc(flags: u32, bytes: usize) -> *mut c_void;
        fn GlobalFree(mem: *mut c_void) -> *mut c_void;
        fn GlobalLock(mem: *mut c_void) -> *mut c_void;
        fn GlobalUnlock(mem: *mut c_void) -> i32;
        fn GlobalSize(mem: *mut c_void) -> usize;
    }

    const WDA_NONE: u32 = 0x0000_0000;
    const WDA_EXCLUDEFROMCAPTURE: u32 = 0x0000_0011;
    const CF_UNICODETEXT: u32 = 13;
    const GMEM_MOVEABLE: u32 = 0x0002;

    pub fn raw_hwnd(window: &tauri::Window) -> *mut c_void {
        match window.hwnd() {
            Ok(hwnd) => hwnd.0 as *mut c_void,
            Err(_) => std::ptr::null_mut(),
        }
    }

    pub fn set_capture(hwnd: *mut c_void, enabled: bool) -> bool {
        if hwnd.is_null() {
            return false;
        }
        let affinity = if enabled {
            WDA_EXCLUDEFROMCAPTURE
        } else {
            WDA_NONE
        };
        unsafe { SetWindowDisplayAffinity(hwnd, affinity) != 0 }
    }

    fn open_clipboard_with_retry(hwnd: *mut c_void) -> bool {
        for attempt in 0..5 {
            if unsafe { OpenClipboard(hwnd) } != 0 {
                return true;
            }
            if attempt < 4 {
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
        }
        false
    }

    unsafe fn set_global_bytes(format: u32, data: &[u8]) -> bool {
        if format == 0 || data.is_empty() {
            return false;
        }
        let hmem = GlobalAlloc(GMEM_MOVEABLE, data.len());
        if hmem.is_null() {
            return false;
        }
        let ptr = GlobalLock(hmem) as *mut u8;
        if ptr.is_null() {
            GlobalFree(hmem);
            return false;
        }
        std::ptr::copy_nonoverlapping(data.as_ptr(), ptr, data.len());
        GlobalUnlock(hmem);
        if SetClipboardData(format, hmem).is_null() {
            GlobalFree(hmem);
            return false;
        }
        true
    }

    unsafe fn register_format(name: &str) -> u32 {
        let mut wide: Vec<u16> = name.encode_utf16().collect();
        wide.push(0);
        RegisterClipboardFormatW(wide.as_ptr())
    }

    /// Copy sensitive text (recovery phrase) to the Windows clipboard while
    /// opting out of Windows Clipboard History (Win+V), Cloud Clipboard sync,
    /// and clipboard monitor processing.
    pub fn copy_sensitive(hwnd: *mut c_void, text: &str) -> Result<bool, String> {
        if !open_clipboard_with_retry(hwnd) {
            return Err("clipboard unavailable".into());
        }
        let result = unsafe {
            if EmptyClipboard() == 0 {
                Err("clipboard unavailable".into())
            } else {
                let mut utf16_bytes: Vec<u8> = Vec::with_capacity((text.len() + 1) * 2);
                for unit in text.encode_utf16() {
                    utf16_bytes.extend_from_slice(&unit.to_le_bytes());
                }
                utf16_bytes.extend_from_slice(&0u16.to_le_bytes());

                let ok = set_global_bytes(CF_UNICODETEXT, &utf16_bytes);
                for b in &mut utf16_bytes {
                    std::ptr::write_volatile(b, 0);
                }
                if !ok {
                    Err("clipboard write failed".into())
                } else {
                    let zero_dword = 0u32.to_le_bytes();
                    let fmt_exclude =
                        register_format("ExcludeClipboardContentFromMonitorProcessing");
                    let _ = set_global_bytes(fmt_exclude, &zero_dword);
                    let fmt_history = register_format("CanIncludeInClipboardHistory");
                    let _ = set_global_bytes(fmt_history, &zero_dword);
                    let fmt_cloud = register_format("CanUploadToCloudClipboard");
                    let _ = set_global_bytes(fmt_cloud, &zero_dword);
                    Ok(true)
                }
            }
        };
        unsafe {
            CloseClipboard();
        }
        result
    }

    /// Compare the SHA-256 of clipboard UTF-16LE bytes and clear while holding
    /// the clipboard open, so another app cannot change its contents between
    /// comparison and clear.
    pub fn clear_if_matches_hash(
        hwnd: *mut c_void,
        expected_hash: &str,
    ) -> Result<bool, String> {
        if !open_clipboard_with_retry(hwnd) {
            return Err("clipboard unavailable".into());
        }
        let result = unsafe {
            let handle = GetClipboardData(CF_UNICODETEXT);
            let mut matches = false;
            if !handle.is_null() {
                let ptr = GlobalLock(handle) as *const u16;
                if !ptr.is_null() {
                    let units = GlobalSize(handle) / 2;
                    let mut hasher = Sha256::new();
                    let mut terminated = false;
                    let mut i = 0usize;
                    while i < units {
                        let unit = std::ptr::read(ptr.add(i));
                        if unit == 0 {
                            terminated = true;
                            break;
                        }
                        hasher.update(&unit.to_le_bytes());
                        i += 1;
                    }
                    GlobalUnlock(handle);
                    if terminated {
                        matches = hasher.finish_hex() == expected_hash;
                    }
                }
            }
            if matches {
                if EmptyClipboard() != 0 {
                    Ok(true)
                } else {
                    Err("clipboard unavailable".into())
                }
            } else {
                Ok(false)
            }
        };
        unsafe {
            CloseClipboard();
        }
        result
    }
}

/// Exclude the window from screen capture while a recovery phrase is visible.
/// Unsupported systems return false; this never blocks the wallet UI.
#[tauri::command]
pub fn set_screen_capture_protection(window: tauri::Window, enabled: bool) -> Result<bool, String> {
    #[cfg(target_os = "windows")]
    {
        Ok(win::set_capture(win::raw_hwnd(&window), enabled))
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (window, enabled);
        Ok(false)
    }
}

/// Copy a recovery phrase using native Windows privacy clipboard flags
/// (excluding Win+V Clipboard History and Cloud Clipboard sync).
/// Returns None on non-Windows platforms so the caller can fall back.
#[tauri::command]
pub fn copy_sensitive_clipboard(
    window: tauri::Window,
    mut text: String,
) -> Result<Option<bool>, String> {
    if text.is_empty() {
        return Ok(Some(false));
    }
    let digest = utf16le_sha256(&text);
    #[cfg(target_os = "windows")]
    let result = {
        let r = win::copy_sensitive(win::raw_hwnd(&window), &text);
        if r.is_ok() {
            replace_pending(Some(digest));
        }
        r.map(Some)
    };
    #[cfg(not(target_os = "windows"))]
    let result = {
        let _ = (window, digest);
        Ok(None)
    };
    wipe(&mut text);
    result
}

/// Remember the SHA-256 hash of a copied recovery phrase until it is cleared,
/// for cleanup on lock/exit without retaining plaintext in static memory.
#[tauri::command]
pub fn track_sensitive_clipboard(mut text: Option<String>) -> Result<(), String> {
    let digest = text.as_deref().filter(|t| !t.is_empty()).map(utf16le_sha256);
    if let Some(t) = text.as_mut() {
        wipe(t);
    }
    #[cfg(target_os = "windows")]
    replace_pending(digest);
    #[cfg(not(target_os = "windows"))]
    {
        let _ = digest;
        replace_pending(None);
    }
    Ok(())
}

/// Clear the Windows clipboard only if it still contains the expected text.
/// None means the platform has no native helper; use the web clipboard.
#[tauri::command]
pub fn clear_sensitive_clipboard(
    window: tauri::Window,
    mut expected: String,
) -> Result<Option<bool>, String> {
    let expected_hash = utf16le_sha256(&expected);
    wipe(&mut expected);
    #[cfg(target_os = "windows")]
    let result = {
        let r = win::clear_if_matches_hash(win::raw_hwnd(&window), &expected_hash);
        if r.is_ok() {
            let mut guard = PENDING_CLIPBOARD_HASH
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if guard.as_deref() == Some(expected_hash.as_str()) {
                *guard = None;
            }
        }
        r.map(Some)
    };
    #[cfg(not(target_os = "windows"))]
    let result = {
        let _ = (window, expected_hash);
        Ok(None)
    };
    result
}

/// Best-effort synchronous cleanup when the window closes to the tray or the
/// app exits (including Settings -> Quit Velum and OS shutdown).
pub fn clear_pending_on_close() {
    #[cfg(target_os = "windows")]
    {
        let pending = {
            let guard = PENDING_CLIPBOARD_HASH
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            guard.clone()
        };
        if let Some(hash) = pending {
            if win::clear_if_matches_hash(std::ptr::null_mut(), &hash).is_ok() {
                replace_pending(None);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf16le_hash_matches_same_text_and_differs_for_other() {
        let h1 = utf16le_sha256("abandon abandon about");
        let h2 = utf16le_sha256("abandon abandon about");
        let h3 = utf16le_sha256("abandon abandon zoo");
        assert_eq!(h1, h2);
        assert_ne!(h1, h3);
    }

    #[test]
    fn secret_string_wipes_on_drop() {
        let s = SecretString::new("top-secret-password".into());
        assert_eq!(&*s, "top-secret-password");
        drop(s);
    }
}
