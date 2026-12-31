//! rtl_test.rs — Lightweight Win32 Arabic RTL / English LTR text rendering test
//! window (used to verify bidirectional shaping before building the full speech
//! bubble system in Stage 3).

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, CreateFontW, CreatePen, CreateSolidBrush, DeleteDC,
    DeleteObject, DrawTextW, RoundRect, SelectObject, SetBkMode, SetTextColor, AC_SRC_ALPHA,
    AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, CLEARTYPE_QUALITY,
    DIB_RGB_COLORS, DT_CALCRECT, DT_LEFT, DT_NOPREFIX, DT_RIGHT, DT_RTLREADING, DT_WORDBREAK,
    FW_NORMAL, HDC, PS_SOLID, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, RegisterClassW, SetTimer, ShowWindow,
    UpdateLayeredWindow, CS_HREDRAW, CS_VREDRAW, SW_SHOWNOACTIVATE, ULW_ALPHA, WM_TIMER,
    WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_EX_TRANSPARENT, WS_POPUP,
};

const TIMER_HIDE_TEST: usize = 99;

pub fn contains_arabic(text: &str) -> bool {
    text.chars()
        .any(|ch| ('\u{0600}'..='\u{06FF}').contains(&ch) || ('\u{0750}'..='\u{077F}').contains(&ch))
}

unsafe extern "system" fn bubble_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_TIMER && wparam.0 == TIMER_HIDE_TEST {
        let _ = DestroyWindow(hwnd);
        return LRESULT(0);
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

fn ensure_class_registered() {
    static REGISTERED: std::sync::Once = std::sync::Once::new();
    REGISTERED.call_once(|| unsafe {
        let hinstance = GetModuleHandleW(None).unwrap();
        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(bubble_wnd_proc),
            hInstance: hinstance.into(),
            lpszClassName: w!("DesktopBuddyRtlTest"),
            ..Default::default()
        };
        RegisterClassW(&wc);
    });
}

/// Show a quick layered bubble above `anchor` to visually verify Arabic RTL /
/// English LTR shaping via native Win32 GDI (`DT_RTLREADING`).
pub fn show_rtl_test_bubble(text: &str, anchor_center_x: i32, anchor_top_y: i32, duration_ms: u32) {
    ensure_class_registered();

    let is_rtl = contains_arabic(text);
    let mut wide: Vec<u16> = text.encode_utf16().collect();
    let max_text_w = 240;
    let pad_x = 14;
    let pad_y = 10;

    unsafe {
        let hfont = CreateFontW(
            -15,
            0,
            0,
            0,
            FW_NORMAL.0 as i32,
            0,
            0,
            0,
            1, // DEFAULT_CHARSET
            0,
            0,
            CLEARTYPE_QUALITY.0 as u32,
            0,
            w!("Segoe UI"),
        );

        let measure_dc = CreateCompatibleDC(HDC::default());
        let old_f = SelectObject(measure_dc, hfont);
        let mut calc_rc = RECT {
            left: 0,
            top: 0,
            right: max_text_w,
            bottom: 0,
        };
        let mut flags = DT_WORDBREAK | DT_NOPREFIX | DT_CALCRECT;
        if is_rtl {
            flags |= DT_RTLREADING | DT_RIGHT;
        } else {
            flags |= DT_LEFT;
        }
        DrawTextW(measure_dc, &mut wide, &mut calc_rc, flags);
        SelectObject(measure_dc, old_f);
        let _ = DeleteDC(measure_dc);

        let bw = (calc_rc.right - calc_rc.left + pad_x * 2).max(80);
        let bh = (calc_rc.bottom - calc_rc.top + pad_y * 2).max(36);

        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: bw,
                biHeight: -bh,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };

        let mut bits_ptr: *mut std::ffi::c_void = std::ptr::null_mut();
        let Ok(hbitmap) = CreateDIBSection(HDC::default(), &bmi, DIB_RGB_COLORS, &mut bits_ptr, None, 0)
        else {
            let _ = DeleteObject(hfont);
            return;
        };

        let total = (bw * bh * 4) as usize;
        let pixels = std::slice::from_raw_parts_mut(bits_ptr as *mut u8, total);
        pixels.fill(0);

        let mem_dc = CreateCompatibleDC(HDC::default());
        let old_bmp = SelectObject(mem_dc, hbitmap);
        let old_font = SelectObject(mem_dc, hfont);

        // Draw warm cream bubble with dark outline
        let brush = CreateSolidBrush(COLORREF(0x00F5FDFF)); // RGB(255, 253, 245) in BGR
        let pen = CreatePen(PS_SOLID, 2, COLORREF(0x002D2323)); // dark slate
        let old_brush = SelectObject(mem_dc, brush);
        let old_pen = SelectObject(mem_dc, pen);
        let _ = RoundRect(mem_dc, 1, 1, bw - 1, bh - 1, 14, 14);
        SelectObject(mem_dc, old_brush);
        SelectObject(mem_dc, old_pen);
        let _ = DeleteObject(brush);
        let _ = DeleteObject(pen);

        // Render text
        let _ = SetBkMode(mem_dc, TRANSPARENT);
        SetTextColor(mem_dc, COLORREF(0x00241E1E));
        let mut draw_rc = RECT {
            left: pad_x,
            top: pad_y,
            right: bw - pad_x,
            bottom: bh - pad_y,
        };
        let mut draw_flags = DT_WORDBREAK | DT_NOPREFIX;
        if is_rtl {
            draw_flags |= DT_RTLREADING | DT_RIGHT;
        } else {
            draw_flags |= DT_LEFT;
        }
        DrawTextW(mem_dc, &mut wide, &mut draw_rc, draw_flags);

        // Force opaque alpha on all drawn bubble/text pixels so GDI text isn't transparent
        for i in (0..total).step_by(4) {
            if pixels[i] != 0 || pixels[i + 1] != 0 || pixels[i + 2] != 0 {
                pixels[i + 3] = 248;
            }
        }

        let x = anchor_center_x - bw / 2;
        let y = anchor_top_y - bh - 4;
        let hinstance = GetModuleHandleW(None).unwrap();
        if let Ok(hwnd) = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT,
            w!("DesktopBuddyRtlTest"),
            PCWSTR::null(),
            WS_POPUP,
            x,
            y,
            bw,
            bh,
            None,
            None,
            hinstance,
            None,
        ) {
            let dst_pt = POINT { x, y };
            let src_pt = POINT { x: 0, y: 0 };
            let size = SIZE { cx: bw, cy: bh };
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            let _ = UpdateLayeredWindow(
                hwnd,
                HDC::default(),
                Some(&dst_pt),
                Some(&size),
                mem_dc,
                Some(&src_pt),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            );
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            SetTimer(hwnd, TIMER_HIDE_TEST, duration_ms, None);
        }

        SelectObject(mem_dc, old_font);
        SelectObject(mem_dc, old_bmp);
        let _ = DeleteDC(mem_dc);
        let _ = DeleteObject(hbitmap);
        let _ = DeleteObject(hfont);
    }
}
