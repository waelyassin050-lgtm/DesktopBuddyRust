//! desktop_env.rs — Safe Win32 foreground-window edge geometry (for natural
//! window-edge sitting) and user-inactivity detection (`GetLastInputInfo`).
//!
//! Safety guarantees:
//! - Never clicks window close buttons, menus, or Windows power controls.
//! - Never intercepts mouse clicks aimed at other applications.
//! - Only reads public window coordinates and last-input idle milliseconds.

use std::fs::OpenOptions;
use std::io::Write;
use std::path::PathBuf;

use windows::Win32::Foundation::{BOOL, HWND, LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::SystemInformation::GetTickCount;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetClassNameW, GetForegroundWindow, GetWindowLongW, GetWindowRect,
    GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindow,
    IsWindowVisible, IsZoomed, GWL_EXSTYLE, WS_EX_TOOLWINDOW,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InactivityLevel {
    Active,
    Short,
    Sleepy,
    Extended,
}

/// Returns seconds since the user last moved the mouse or pressed a key.
pub fn idle_seconds() -> u32 {
    unsafe {
        let mut lii = LASTINPUTINFO {
            cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32,
            dwTime: 0,
        };
        if GetLastInputInfo(&mut lii).as_bool() {
            let now = GetTickCount();
            let elapsed_ms = now.wrapping_sub(lii.dwTime);
            elapsed_ms / 1000
        } else {
            0
        }
    }
}

pub fn classify_inactivity(
    secs: u32,
    short_secs: u32,
    sleep_secs: u32,
    extended_secs: u32,
) -> InactivityLevel {
    if secs >= extended_secs {
        InactivityLevel::Extended
    } else if secs >= sleep_secs {
        InactivityLevel::Sleepy
    } else if secs >= short_secs {
        InactivityLevel::Short
    } else {
        InactivityLevel::Active
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowEdge {
    Top,
    Left,
    Right,
}

#[derive(Clone, Debug)]
pub struct AttachTarget {
    pub hwnd: HWND,
    pub rect: RECT,
    pub work_rect: RECT,
    pub title: String,
    pub is_maximized: bool,
}

fn log_path() -> PathBuf {
    if let Ok(appdata) = std::env::var("APPDATA") {
        PathBuf::from(appdata).join("DesktopBuddy").join("edge_attach.log")
    } else {
        PathBuf::from("edge_attach.log")
    }
}

pub fn log_edge(msg: &str) {
    let path = log_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&path) {
        let _ = writeln!(f, "[tick={}] {msg}", unsafe { GetTickCount() });
    }
}

fn get_window_title(hwnd: HWND) -> String {
    unsafe {
        let len = GetWindowTextLengthW(hwnd);
        if len <= 0 {
            return String::new();
        }
        let mut buf = vec![0u16; (len + 1) as usize];
        let n = GetWindowTextW(hwnd, &mut buf);
        String::from_utf16_lossy(&buf[..n as usize]).trim().to_string()
    }
}

fn get_window_class(hwnd: HWND) -> String {
    unsafe {
        let mut buf = [0u16; 128];
        let n = GetClassNameW(hwnd, &mut buf);
        if n <= 0 {
            return String::new();
        }
        String::from_utf16_lossy(&buf[..n as usize])
    }
}

fn is_shell_or_ignored_class(cls: &str) -> bool {
    matches!(
        cls,
        "Progman"
            | "WorkerW"
            | "Shell_TrayWnd"
            | "Shell_SecondaryTrayWnd"
            | "Windows.UI.Core.CoreWindow"
            | "DesktopBuddyRustMain"
            | "DesktopBuddySpeechBubble"
            | "DesktopBuddyRtlTest"
            | "#32768"
    )
}

fn is_ignored_title(title: &str) -> bool {
    let t = title.trim();
    t.is_empty()
        || t.eq_ignore_ascii_case("Microsoft Text Input Application")
        || t.eq_ignore_ascii_case("Program Manager")
        || t.eq_ignore_ascii_case("Windows Input Experience")
        || t.eq_ignore_ascii_case("Default IME")
        || t.eq_ignore_ascii_case("MSCTFIME UI")
}

fn monitor_work_rect_for_window(hwnd: HWND) -> RECT {
    unsafe {
        let hmon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(hmon, &mut info).as_bool() {
            return info.rcWork;
        }
    }
    RECT {
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1040,
    }
}

fn inspect_candidate(hwnd: HWND, self_hwnd: HWND, self_pid: u32) -> Option<AttachTarget> {
    unsafe {
        if hwnd.0.is_null() || hwnd == self_hwnd || !IsWindow(hwnd).as_bool() {
            return None;
        }
        if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
            return None;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == self_pid {
            return None;
        }
        let ex_style = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        if (ex_style & WS_EX_TOOLWINDOW.0) != 0 {
            return None;
        }
        let cls = get_window_class(hwnd);
        if is_shell_or_ignored_class(&cls) {
            return None;
        }
        let title = get_window_title(hwnd);
        if is_ignored_title(&title) {
            return None;
        }
        let mut rc = RECT::default();
        if GetWindowRect(hwnd, &mut rc).is_err() {
            return None;
        }
        let w = rc.right - rc.left;
        let h = rc.bottom - rc.top;
        if w < 260 || h < 160 {
            return None;
        }
        let is_maximized = IsZoomed(hwnd).as_bool();
        let work_rect = monitor_work_rect_for_window(hwnd);
        Some(AttachTarget {
            hwnd,
            rect: rc,
            work_rect,
            title,
            is_maximized,
        })
    }
}

struct EnumSearch {
    self_hwnd: HWND,
    self_pid: u32,
    found: Option<AttachTarget>,
}

unsafe extern "system" fn enum_top_window_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let search = &mut *(lparam.0 as *mut EnumSearch);
    if let Some(target) = inspect_candidate(hwnd, search.self_hwnd, search.self_pid) {
        search.found = Some(target);
        return BOOL(0); // stop at topmost valid app window
    }
    BOOL(1)
}

/// Captures the best attachable application window BEFORE opening a popup menu
/// (so `SetForegroundWindow(self_hwnd)` never hides the user's real window).
/// Falls back to Z-order `EnumWindows` if `GetForegroundWindow()` was Desktop
/// Buddy itself, a shell window, or minimized.
pub fn find_attachable_window(self_hwnd: HWND) -> Option<AttachTarget> {
    unsafe {
        let mut self_pid = 0u32;
        GetWindowThreadProcessId(self_hwnd, Some(&mut self_pid));

        let fg = GetForegroundWindow();
        if let Some(target) = inspect_candidate(fg, self_hwnd, self_pid) {
            log_edge(&format!(
                "find_attachable_window: foreground hwnd=0x{:X} max={} rect=({},{},{},{}) work=({},{},{},{}) title={:?}",
                target.hwnd.0 as usize,
                target.is_maximized,
                target.rect.left,
                target.rect.top,
                target.rect.right,
                target.rect.bottom,
                target.work_rect.left,
                target.work_rect.top,
                target.work_rect.right,
                target.work_rect.bottom,
                target.title
            ));
            return Some(target);
        }

        let mut search = EnumSearch {
            self_hwnd,
            self_pid,
            found: None,
        };
        let _ = EnumWindows(
            Some(enum_top_window_cb),
            LPARAM(&mut search as *mut EnumSearch as isize),
        );
        if let Some(ref target) = search.found {
            log_edge(&format!(
                "find_attachable_window: z-order fallback hwnd=0x{:X} max={} rect=({},{},{},{}) work=({},{},{},{}) title={:?}",
                target.hwnd.0 as usize,
                target.is_maximized,
                target.rect.left,
                target.rect.top,
                target.rect.right,
                target.rect.bottom,
                target.work_rect.left,
                target.work_rect.top,
                target.work_rect.right,
                target.work_rect.bottom,
                target.title
            ));
        } else {
            log_edge(&format!(
                "find_attachable_window: NONE (fg=0x{:X})",
                fg.0 as usize
            ));
        }
        search.found
    }
}

/// Validates and reads the current screen rect of an already-attached window.
pub fn refresh_attached_window(target_hwnd: HWND) -> Option<(RECT, RECT, bool)> {
    unsafe {
        if target_hwnd.0.is_null()
            || !IsWindow(target_hwnd).as_bool()
            || !IsWindowVisible(target_hwnd).as_bool()
            || IsIconic(target_hwnd).as_bool()
        {
            return None;
        }
        let mut rc = RECT::default();
        if GetWindowRect(target_hwnd, &mut rc).is_err() {
            return None;
        }
        let is_max = IsZoomed(target_hwnd).as_bool();
        let work = monitor_work_rect_for_window(target_hwnd);
        Some((rc, work, is_max))
    }
}

/// Computes a safe anchor position so the character's raised hands (`fall_0_hang`,
/// top gripping fists ~32px below top of the 186px canvas) align directly with
/// the window's top border while his body and legs hang playfully below it.
/// Always keeps 145px clear of the right-hand close/minimize/maximize buttons.
pub fn compute_edge_anchor(
    edge: WindowEdge,
    win_rc: RECT,
    work_rc: RECT,
    buddy_w: i32,
    buddy_h: i32,
) -> (i32, i32) {
    match edge {
        WindowEdge::Top => {
            let hand_offset_y = 32; // TOP_PAD (26) + fists y (6) in fall_0_hang.png
            let safe_left = win_rc.left.max(work_rc.left) + 32;
            let safe_right = (win_rc.right.min(work_rc.right) - 145 - buddy_w).max(safe_left);
            let x = (safe_left + safe_right) / 2;
            // Align hands with the visible top edge (work_rc.top for maximized windows)
            let edge_y = win_rc.top.max(work_rc.top);
            let raw_y = edge_y - hand_offset_y;
            let min_y = work_rc.top - hand_offset_y;
            let max_y = (work_rc.bottom - buddy_h).max(min_y);
            let y = raw_y.clamp(min_y, max_y);
            (x, y)
        }
        WindowEdge::Left => {
            let x = (win_rc.left - buddy_w / 2).clamp(work_rc.left, (work_rc.right - buddy_w).max(work_rc.left));
            let y = ((win_rc.top + win_rc.bottom - buddy_h) / 2)
                .clamp(work_rc.top, (work_rc.bottom - buddy_h).max(work_rc.top));
            (x, y)
        }
        WindowEdge::Right => {
            let x = (win_rc.right - buddy_w / 2).clamp(work_rc.left, (work_rc.right - buddy_w).max(work_rc.left));
            let y = ((win_rc.top + win_rc.bottom - buddy_h) / 2)
                .clamp(work_rc.top, (work_rc.bottom - buddy_h).max(work_rc.top));
            (x, y)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_inactivity_thresholds() {
        assert_eq!(classify_inactivity(10, 120, 300, 600), InactivityLevel::Active);
        assert_eq!(classify_inactivity(150, 120, 300, 600), InactivityLevel::Short);
        assert_eq!(classify_inactivity(350, 120, 300, 600), InactivityLevel::Sleepy);
        assert_eq!(classify_inactivity(700, 120, 300, 600), InactivityLevel::Extended);
    }

    #[test]
    fn test_edge_anchor_avoids_close_button_and_clamps_maximized() {
        let work = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1040,
        };
        let normal = RECT {
            left: 100,
            top: 300,
            right: 1100,
            bottom: 800,
        };
        let (x, y) = compute_edge_anchor(WindowEdge::Top, normal, work, 128, 186);
        assert!(x >= normal.left + 32);
        assert!(x + 128 <= normal.right - 145);
        // Hands (y + 32) must align right on normal.top (300)
        assert_eq!(y + 32, normal.top);

        // Maximized window hands align at work.top (0) so body hangs visibly below top edge
        let max_rc = RECT {
            left: -8,
            top: -8,
            right: 1928,
            bottom: 1048,
        };
        let (mx, my) = compute_edge_anchor(WindowEdge::Top, max_rc, work, 128, 186);
        assert!(mx >= work.left + 32);
        assert!(mx + 128 <= work.right - 145);
        assert_eq!(my + 32, work.top);
    }
}
