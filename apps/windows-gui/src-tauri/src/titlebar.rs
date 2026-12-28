//! Native Windows title bar tinted to the active app theme and design style.
//!
//! The window keeps its native frame and controls. On Windows 11 the caption,
//! border, and caption text colours are requested through
//! `DwmSetWindowAttribute` (DWMWA_CAPTION_COLOR / BORDER_COLOR / TEXT_COLOR),
//! and the immersive dark/light caption mode follows Dark/Light. Older Windows
//! versions ignore the colour attributes; that is acceptable.

/// Colours for one theme + style combination, as 0x00RRGGBB.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TitleBarColors {
    pub caption: u32,
    pub text: u32,
    pub border: u32,
    pub dark: bool,
}

/// Match the sidebar / text / border tokens in `ui/styles.css`.
pub fn colors_for(theme: &str, style: &str) -> TitleBarColors {
    let light = theme.eq_ignore_ascii_case("light");
    let teal = style.eq_ignore_ascii_case("teal");
    match (teal, light) {
        (false, false) => TitleBarColors { caption: 0x140f0b, text: 0xf2e9dc, border: 0x3a2c21, dark: true },
        (false, true) => TitleBarColors { caption: 0xeae0cf, text: 0x231a13, border: 0xd8cab4, dark: false },
        (true, false) => TitleBarColors { caption: 0x0b0e0f, text: 0xeef3f4, border: 0x243034, dark: true },
        (true, true) => TitleBarColors { caption: 0xebe7df, text: 0x1a2426, border: 0xd4cdc2, dark: false },
    }
}

/// 0x00RRGGBB -> Windows COLORREF 0x00BBGGRR.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn colorref(rgb: u32) -> u32 {
    let r = (rgb >> 16) & 0xff;
    let g = (rgb >> 8) & 0xff;
    let b = rgb & 0xff;
    (b << 16) | (g << 8) | r
}

#[cfg(windows)]
mod win {
    use super::{colorref, TitleBarColors};
    use std::ffi::c_void;

    const DWMWA_USE_IMMERSIVE_DARK_MODE: u32 = 20;
    const DWMWA_BORDER_COLOR: u32 = 34;
    const DWMWA_CAPTION_COLOR: u32 = 35;
    const DWMWA_TEXT_COLOR: u32 = 36;

    #[link(name = "dwmapi")]
    extern "system" {
        fn DwmSetWindowAttribute(
            hwnd: *mut c_void,
            dw_attribute: u32,
            pv_attribute: *const c_void,
            cb_attribute: u32,
        ) -> i32;
    }

    fn set(hwnd: *mut c_void, attr: u32, value: u32) {
        // Failures (unsupported attribute on older Windows) are ignored.
        unsafe {
            DwmSetWindowAttribute(
                hwnd,
                attr,
                &value as *const u32 as *const c_void,
                std::mem::size_of::<u32>() as u32,
            );
        }
    }

    pub fn apply(hwnd: *mut c_void, c: TitleBarColors) {
        set(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, if c.dark { 1 } else { 0 });
        set(hwnd, DWMWA_CAPTION_COLOR, colorref(c.caption));
        set(hwnd, DWMWA_TEXT_COLOR, colorref(c.text));
        set(hwnd, DWMWA_BORDER_COLOR, colorref(c.border));
    }
}

/// Apply the colours to a Tauri window. No-op outside Windows.
pub fn apply_to_window<R: tauri::Runtime>(window: &tauri::WebviewWindow<R>, theme: &str, style: &str) {
    #[cfg(windows)]
    {
        let colors = colors_for(theme, style);
        let win = window.clone();
        let _ = window.run_on_main_thread(move || {
            if let Ok(hwnd) = win.hwnd() {
                // HWND is a transparent wrapper around the native pointer.
                let raw: *mut std::ffi::c_void = unsafe { std::mem::transmute_copy(&hwnd) };
                win::apply(raw, colors);
            }
        });
    }
    #[cfg(not(windows))]
    {
        let _ = (window, theme, style, colors_for(theme, style));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors_follow_theme_and_style() {
        assert_eq!(colors_for("dark", "copper").caption, 0x140f0b);
        assert_eq!(colors_for("light", "copper").caption, 0xeae0cf);
        assert_eq!(colors_for("dark", "teal").caption, 0x0b0e0f);
        assert_eq!(colors_for("light", "teal").caption, 0xebe7df);
        assert!(colors_for("dark", "copper").dark);
        assert!(!colors_for("light", "teal").dark);
        // Unknown values fall back to the defaults (Copper dark).
        assert_eq!(colors_for("", ""), colors_for("dark", "copper"));
    }

    #[test]
    fn colorref_swaps_red_and_blue() {
        assert_eq!(colorref(0x140f0b), 0x0b0f14);
        assert_eq!(colorref(0xeae0cf), 0xcfe0ea);
    }
}
