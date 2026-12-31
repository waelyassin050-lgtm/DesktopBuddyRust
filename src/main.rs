//! Desktop Buddy — Native Windows Rust Edition (Stage 4 Parity)
//!
//! Full sprite bank (64 sprites), all 10 character states, Carry & Drop gravity
//! physics, multi-monitor wandering, floating Zzz overlay, Egyptian Arabic +
//! English RTL/LTR speech bubbles, spontaneous actions, WASAPI/UIA activity
//! detection with strict priority, and full right-click control menu.

#![windows_subsystem = "windows"]

mod app_detector;
mod buddy;
mod desktop_env;
mod dialogue;
mod gemini;
mod memory;
mod personality;
mod rtl_test;
mod sprites;
mod updater;

use windows::core::w;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DispatchMessageW, GetMessageW, LoadCursorW, RegisterClassW, SetWindowLongPtrW,
    ShowWindow, TranslateMessage, CS_HREDRAW, CS_VREDRAW, GWLP_USERDATA, IDC_ARROW, MSG, SW_SHOW,
    WNDCLASSW, WS_EX_LAYERED, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

use buddy::{wnd_proc, BuddyApp};
use sprites::SpriteBank;

fn main() {
    let bank = SpriteBank::load_all().expect("Failed to load Desktop Buddy sprites");
    let mut app = Box::new(BuddyApp::new(bank));

    unsafe {
        let hinstance = GetModuleHandleW(None).unwrap();
        let class_name = w!("DesktopBuddyRustMain");

        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wnd_proc),
            hInstance: hinstance.into(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap(),
            lpszClassName: class_name,
            ..Default::default()
        };
        RegisterClassW(&wc);

        let hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            class_name,
            w!("Desktop Buddy"),
            WS_POPUP,
            app.pos_x.round() as i32,
            app.pos_y.round() as i32,
            app.sprites.canvas_w,
            app.sprites.canvas_h,
            None,
            None,
            hinstance,
            None,
        )
        .expect("CreateWindowExW failed");

        let app_ptr: *mut BuddyApp = &mut *app;
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, app_ptr as isize);

        app.render(hwnd);
        let _ = ShowWindow(hwnd, SW_SHOW);
        app.init_timers(hwnd);

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}
