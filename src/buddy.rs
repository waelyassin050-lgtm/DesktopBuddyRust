//! buddy.rs — Full Stage 2 Desktop Buddy state machine, animations, Carry & Drop
//! physics, multi-monitor wandering, and compact right-click control menu.

use std::time::{SystemTime, UNIX_EPOCH};

use windows::core::w;
use windows::Win32::Foundation::{BOOL, COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleDC, CreateDIBSection, CreateFontW, DeleteDC, DeleteObject, DrawTextW,
    EnumDisplayMonitors, GetMonitorInfoW, MonitorFromPoint, SelectObject, SetBkMode, SetTextColor,
    AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION,
    CLEARTYPE_QUALITY, DIB_RGB_COLORS, DT_CENTER, DT_NOCLIP, DT_SINGLELINE, FW_BOLD, HBITMAP,
    HDC, HMONITOR, MONITORINFO, MONITOR_DEFAULTTONEAREST, SRCCOPY, TRANSPARENT,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DefWindowProcW, DestroyMenu, GetCursorPos, GetWindowRect,
    MessageBoxW, PostQuitMessage, SetTimer, TrackPopupMenuEx, UpdateLayeredWindow, IDYES,
    MB_ICONINFORMATION, MB_ICONQUESTION, MB_OK, MB_YESNO, MF_CHECKED, MF_GRAYED, MF_POPUP,
    MF_SEPARATOR, MF_STRING, MF_UNCHECKED, TPM_LEFTALIGN, TPM_RETURNCMD, TPM_TOPALIGN, ULW_ALPHA,
    WM_DESTROY, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_RBUTTONUP, WM_TIMER,
};

use crate::app_detector::{
    classify_content_tag, get_foreground_window_info, ActivityMonitor, DetectedActivity,
};
use crate::desktop_env::{
    classify_inactivity, compute_edge_anchor, find_attachable_window, idle_seconds, log_edge,
    refresh_attached_window, InactivityLevel, WindowEdge,
};
use crate::dialogue::{DialogueManager, SpeechBubble};
use crate::gemini::{extract_host_only, DialogueContext, GeminiClient, GeminiResponse};
use crate::memory::LocalMemory;
use crate::sprites::SpriteBank;
use crate::updater::{ReleaseChannel, UpdateCheckState, UpdateEvent, UpdaterClient};

const TIMER_ANIM: usize = 1;
const TIMER_BLINK: usize = 2;
const TIMER_WALK_DECISION: usize = 3;
const TIMER_POSE: usize = 4;
const TIMER_SESSION_END: usize = 5;
const TIMER_SLEEP_DECISION: usize = 6;
const TIMER_READ_DECISION: usize = 7;
const TIMER_CROCHET_DECISION: usize = 8;
const TIMER_APP_DETECT: usize = 9;
const TIMER_DIALOGUE: usize = 10;
const TIMER_SPONTANEOUS: usize = 11;
const TIMER_SPONTANEOUS_END: usize = 12;
const TIMER_CURIOSITY: usize = 13;
const TIMER_UPDATE_CHECK: usize = 14;

const MENU_PAUSE: usize = 1001;
const MENU_EXIT: usize = 1002;
const MENU_AUTO_MODE: usize = 1003;
const MENU_RETURN_AUTO: usize = 1004;
const MENU_DIALOGUE_TOGGLE: usize = 1005;
const MENU_SPONTANEOUS_TOGGLE: usize = 1006;
const MENU_DUR_SHORT: usize = 1020;
const MENU_DUR_NORMAL: usize = 1021;
const MENU_DUR_LONG: usize = 1022;
const MENU_AI_TOGGLE: usize = 1030;
const MENU_AI_DIALOGUE: usize = 1031;
const MENU_AI_ACTIVITY: usize = 1032;
const MENU_AI_MEMORY: usize = 1033;
const MENU_AI_VIEW_MEM: usize = 1034;
const MENU_AI_CLEAR_MEM: usize = 1035;
const MENU_AI_TEST: usize = 1036;
const MENU_AI_TASTE: usize = 1037;
const MENU_AI_DEL_LAST_PREF: usize = 1038;
const MENU_INT_PHYS: usize = 1040;
const MENU_INT_REVENGE: usize = 1041;
const MENU_INT_REL: usize = 1042;
const MENU_INT_INACT: usize = 1043;
const MENU_EDGE_ATTACH: usize = 1044;
const MENU_PET_POSITIVE: usize = 1045;
const MENU_EDGE_FALL_TEST: usize = 1046;
const MENU_ANGRY_TEST: usize = 1047;
const MENU_CURIOSITY_TOGGLE: usize = 1048;
const MENU_AI_RETRY: usize = 1049;
const MENU_PRIV_CONTENT: usize = 1050;
const MENU_REL_VIEW: usize = 1060;
const MENU_REL_RESET: usize = 1061;
const MENU_UPD_CHECK: usize = 1070;
const MENU_UPD_CHANNEL: usize = 1071;
const MENU_UPD_AUTO: usize = 1072;
const MENU_UPD_NOTES: usize = 1073;
const MENU_UPD_INSTALL: usize = 1074;
const MENU_UPD_LATER: usize = 1075;
const MENU_RTL_AR: usize = 1010;
const MENU_RTL_EN: usize = 1011;
const MENU_RTL_MIX: usize = 1012;
const MENU_MODE_BASE: usize = 2000;

const SCREEN_MARGIN: i32 = 20;
const WALK_SPEED: f64 = 2.0;
const SPEECH_COOLDOWN_TICKS: u64 = 500; // 25s at 50ms/tick

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CuriosityPhase {
    None,
    LookScreen,
    LeanForward,
    LookUser,
    GlanceBack,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AngryPhase {
    None,
    Mild,
    Irritated,
    Angry,
    VeryAngry,
    Furious,
    Sulking,
    Calming,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FallPhase {
    None,
    Slipping,
    Falling,
    Descending,
    Landing,
    Recovering,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BuddyState {
    Idle,
    Walking,
    Reading,
    Sleeping,
    Crochet,
    Programming,
    Studying,
    Watching,
    Dancing,
    Gaming,
}

impl BuddyState {
    pub fn from_menu_id(id: usize) -> Option<Self> {
        match id {
            0 => Some(Self::Idle),
            1 => Some(Self::Walking),
            2 => Some(Self::Studying),
            3 => Some(Self::Programming),
            4 => Some(Self::Watching),
            5 => Some(Self::Gaming),
            6 => Some(Self::Dancing),
            7 => Some(Self::Reading),
            8 => Some(Self::Crochet),
            9 => Some(Self::Sleeping),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Idle => "Idle",
            Self::Walking => "Walk Now",
            Self::Studying => "Studying",
            Self::Programming => "Programming",
            Self::Watching => "Watching",
            Self::Gaming => "Gaming",
            Self::Dancing => "Dancing",
            Self::Reading => "Reading",
            Self::Crochet => "Crochet",
            Self::Sleeping => "Sleeping",
        }
    }
}

pub struct BuddyApp {
    pub sprites: SpriteBank,
    pub state: BuddyState,
    pub paused: bool,
    pub facing_right: bool,
    pub is_blinking: bool,
    blink_ticks_left: u32,
    double_blink_pending: bool,

    // Position & movement
    pub pos_x: f64,
    pub pos_y: f64,
    pub base_y: i32,
    target_x: f64,
    target_y: f64,
    walk_frame: usize,
    walk_tick: u32,
    recent_spots: Vec<(i32, i32)>,

    // Carry & Drop physics + playful hit detection
    pub is_carried: bool,
    pub is_falling: bool,
    fall_vy: f64,
    fall_target_y: i32,
    pre_carry_state: BuddyState,
    drag_offset_x: i32,
    drag_offset_y: i32,
    drag_start_x: i32,
    drag_start_y: i32,
    last_move_x: i32,
    last_move_y: i32,
    last_drag_dx: i32,
    last_drag_dy: i32,

    // Window edge hanging & 6-phase falling sequence
    attach_hwnd: Option<HWND>,
    attach_edge: Option<WindowEdge>,
    fall_phase: FallPhase,
    fall_phase_ticks: u32,

    // Angry / frustrated progression animation
    angry_phase: AngryPhase,
    angry_phase_ticks: u32,
    angry_auto_chain: bool,

    // Curiosity Mode progression animation (opt-in; disabled by default)
    curiosity_phase: CuriosityPhase,
    curiosity_phase_ticks: u32,

    // Inactivity tracking
    last_inactivity_level: InactivityLevel,
    second_tick_accum: u32,
    last_content_tag: Option<&'static str>,

    // Animation counters
    tick: u64,
    read_pose: &'static str,
    read_turn_step: u8,
    read_hug_ending: bool,

    sleep_pose: &'static str,
    sleep_settling: bool,
    zzz_index: usize,
    zzz_tick: u32,

    crochet_pose: &'static str,
    crochet_show_ending: bool,

    prog_pose: &'static str,
    prog_typing_ticks: i32,

    study_pose: &'static str,
    study_writing_ticks: i32,

    watch_pose: &'static str,
    dance_index: usize,
    game_pose: &'static str,

    // Behavior & Parity Controls
    pub auto_mode: bool,
    pub manual_activity: Option<BuddyState>,
    pub dialogue_enabled: bool,
    pub spontaneous_enabled: bool,
    pub duration_scale: f64,

    // Activity detection, Dialogue, Gemini AI, Memory & Spontaneous actions
    activity_monitor: ActivityMonitor,
    dialogue_manager: DialogueManager,
    speech_bubble: SpeechBubble,
    memory: LocalMemory,
    gemini: GeminiClient,
    updater: UpdaterClient,
    last_speech_tick: u64,
    spontaneous_override: Option<&'static str>,

    // Scratch DIB for drawing floating "Zzz" above sleep sprite
    zzz_scratch_bmp: HBITMAP,
    zzz_scratch_bits: *mut u8,
    zzz_font: windows::Win32::Graphics::Gdi::HFONT,

    // Dirty-render cache to skip redundant UpdateLayeredWindow/DWM composites
    last_render_key: std::cell::RefCell<String>,
    last_render_pos: std::cell::Cell<(i32, i32, usize)>,

    rng: u64,
}

impl Drop for BuddyApp {
    fn drop(&mut self) {
        unsafe {
            if !self.zzz_scratch_bmp.0.is_null() {
                let _ = DeleteObject(self.zzz_scratch_bmp);
            }
            if !self.zzz_font.0.is_null() {
                let _ = DeleteObject(self.zzz_font);
            }
        }
    }
}

unsafe extern "system" fn enum_monitors_cb(
    hmon: HMONITOR,
    _hdc: HDC,
    _lprect: *mut RECT,
    lparam: LPARAM,
) -> BOOL {
    let list = &mut *(lparam.0 as *mut Vec<RECT>);
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if GetMonitorInfoW(hmon, &mut info).as_bool() {
        list.push(info.rcWork);
    }
    BOOL(1)
}

fn get_all_monitor_work_rects() -> Vec<RECT> {
    let mut list: Vec<RECT> = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(
            HDC::default(),
            None,
            Some(enum_monitors_cb),
            LPARAM(&mut list as *mut Vec<RECT> as isize),
        );
    }
    if list.is_empty() {
        list.push(RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1040,
        });
    }
    list
}

fn get_monitor_work_rect_at(pt: POINT) -> RECT {
    unsafe {
        let hmon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(hmon, &mut info).as_bool() {
            return info.rcWork;
        }
    }
    get_all_monitor_work_rects()[0]
}

impl BuddyApp {
    pub fn new(sprites: SpriteBank) -> Self {
        let monitors = get_all_monitor_work_rects();
        let primary = monitors[0];
        let start_x = primary.left + (primary.right - primary.left - sprites.canvas_w) / 2;
        let start_y = primary.bottom - sprites.canvas_h - 20;

        let seed = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0xCAFEBABEu64);

        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: sprites.canvas_w,
                biHeight: -sprites.canvas_h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits_ptr: *mut std::ffi::c_void = std::ptr::null_mut();
        let zzz_scratch_bmp = unsafe {
            CreateDIBSection(HDC::default(), &bmi, DIB_RGB_COLORS, &mut bits_ptr, None, 0)
                .unwrap_or_default()
        };
        let zzz_font = unsafe {
            CreateFontW(
                -15,
                0,
                0,
                0,
                FW_BOLD.0 as i32,
                0,
                0,
                0,
                1,
                0,
                0,
                CLEARTYPE_QUALITY.0 as u32,
                0,
                w!("Segoe UI"),
            )
        };

        let memory = LocalMemory::load_default();
        let gemini = GeminiClient::new(memory.settings.gemini_enabled);
        let updater = UpdaterClient::new();

        Self {
            sprites,
            state: BuddyState::Idle,
            paused: false,
            facing_right: true,
            is_blinking: false,
            blink_ticks_left: 0,
            double_blink_pending: false,
            pos_x: start_x as f64,
            pos_y: start_y as f64,
            base_y: start_y,
            target_x: start_x as f64,
            target_y: start_y as f64,
            walk_frame: 0,
            walk_tick: 0,
            recent_spots: vec![(start_x, start_y)],
            is_carried: false,
            is_falling: false,
            fall_vy: 0.0,
            fall_target_y: start_y,
            pre_carry_state: BuddyState::Idle,
            drag_offset_x: 0,
            drag_offset_y: 0,
            drag_start_x: 0,
            drag_start_y: 0,
            last_move_x: 0,
            last_move_y: 0,
            last_drag_dx: 0,
            last_drag_dy: 0,
            attach_hwnd: None,
            attach_edge: None,
            fall_phase: FallPhase::None,
            fall_phase_ticks: 0,
            angry_phase: AngryPhase::None,
            angry_phase_ticks: 0,
            angry_auto_chain: false,
            curiosity_phase: CuriosityPhase::None,
            curiosity_phase_ticks: 0,
            last_inactivity_level: InactivityLevel::Active,
            second_tick_accum: 0,
            last_content_tag: None,
            tick: 0,
            read_pose: "main",
            read_turn_step: 0,
            read_hug_ending: false,
            sleep_pose: "lie_side",
            sleep_settling: false,
            zzz_index: 0,
            zzz_tick: 0,
            crochet_pose: "work_0",
            crochet_show_ending: false,
            prog_pose: "type_0",
            prog_typing_ticks: 20,
            study_pose: "write_0",
            study_writing_ticks: 20,
            watch_pose: "idle",
            dance_index: 0,
            game_pose: "focus",
            auto_mode: true,
            manual_activity: None,
            dialogue_enabled: true,
            spontaneous_enabled: true,
            duration_scale: 1.0,
            activity_monitor: ActivityMonitor::new(2, 3),
            dialogue_manager: DialogueManager::new(20),
            speech_bubble: SpeechBubble::new(),
            memory,
            gemini,
            updater,
            last_speech_tick: 0,
            spontaneous_override: None,
            zzz_scratch_bmp,
            zzz_scratch_bits: bits_ptr as *mut u8,
            zzz_font,
            last_render_key: std::cell::RefCell::new(String::new()),
            last_render_pos: std::cell::Cell::new((i32::MIN, i32::MIN, usize::MAX)),
            rng: seed | 1,
        }
    }

    fn rand_u32(&mut self) -> u32 {
        let mut x = self.rng;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.rng = x;
        x as u32
    }

    fn rand_range(&mut self, min: u32, max: u32) -> u32 {
        if max <= min {
            return min;
        }
        min + (self.rand_u32() % (max - min + 1))
    }

    fn rand_f64(&mut self) -> f64 {
        (self.rand_u32() as f64) / (u32::MAX as f64)
    }

    pub fn current_sprite_key(&self) -> String {
        if self.is_carried {
            return "dance_2".into();
        }
        match self.fall_phase {
            FallPhase::Slipping => return "fall_1_slip".into(),
            FallPhase::Falling => return "fall_2_fall".into(),
            FallPhase::Descending => return "fall_3_descend".into(),
            FallPhase::Landing => return "fall_4_land".into(),
            FallPhase::Recovering => return "fall_5_recover".into(),
            FallPhase::None => {}
        }
        if self.is_falling {
            return "fall_2_fall".into();
        }
        if self.attach_hwnd.is_some() {
            return "fall_0_hang".into();
        }
        match self.angry_phase {
            AngryPhase::Mild => return "angry_0_mild".into(),
            AngryPhase::Irritated => return "angry_1_irritated".into(),
            AngryPhase::Angry => return "angry_2_angry".into(),
            AngryPhase::VeryAngry => return "angry_3_very_angry".into(),
            AngryPhase::Furious => return "angry_4_furious".into(),
            AngryPhase::Sulking => return "angry_5_sulking".into(),
            AngryPhase::Calming => return "angry_6_calming".into(),
            AngryPhase::None => {}
        }
        match self.curiosity_phase {
            CuriosityPhase::LookScreen => return "curiosity_0_screen".into(),
            CuriosityPhase::LeanForward => return "curiosity_1_lean".into(),
            CuriosityPhase::LookUser => return "curiosity_2_user".into(),
            CuriosityPhase::GlanceBack => return "curiosity_3_glance".into(),
            CuriosityPhase::None => {}
        }
        if let Some(sp) = self.spontaneous_override {
            return sp.into();
        }
        match self.state {
            BuddyState::Idle => {
                if self.is_blinking {
                    "idle_blink".into()
                } else {
                    "idle".into()
                }
            }
            BuddyState::Walking => {
                let dir = if self.facing_right { "right" } else { "left" };
                format!("walk_{dir}_{}", self.walk_frame % 4)
            }
            BuddyState::Reading => format!("read_{}", self.read_pose),
            BuddyState::Sleeping => format!("sleep_{}", self.sleep_pose),
            BuddyState::Crochet => format!("crochet_{}", self.crochet_pose),
            BuddyState::Programming => format!("prog_{}", self.prog_pose),
            BuddyState::Studying => format!("study_{}", self.study_pose),
            BuddyState::Watching => format!("watch_{}", self.watch_pose),
            BuddyState::Dancing => format!("dance_{}", self.dance_index % 6),
            BuddyState::Gaming => format!("game_{}", self.game_pose),
        }
    }

    fn anchor_and_screen(&self) -> (RECT, RECT) {
        let left = self.pos_x.round() as i32;
        let top = if self.is_carried || self.is_falling || self.state == BuddyState::Walking {
            self.pos_y.round() as i32
        } else {
            self.base_y
        };
        let anchor = RECT {
            left,
            top,
            right: left + self.sprites.canvas_w,
            bottom: top + self.sprites.canvas_h,
        };
        let center = POINT {
            x: left + self.sprites.canvas_w / 2,
            y: top + self.sprites.canvas_h / 2,
        };
        (anchor, get_monitor_work_rect_at(center))
    }

    fn say(&mut self, context: &'static str, force: bool, duration_ms: u64) {
        if !self.dialogue_enabled || self.paused {
            return;
        }
        if !force && self.tick.saturating_sub(self.last_speech_tick) < SPEECH_COOLDOWN_TICKS && self.last_speech_tick > 0 {
            return;
        }
        let r = self.rand_u32();
        let line = self.dialogue_manager.pick_line(context, r);
        let (anchor, screen) = self.anchor_and_screen();
        self.speech_bubble.show_message(line, anchor, screen, self.tick, duration_ms);
        self.last_speech_tick = self.tick;
    }

    fn say_literal(&mut self, text: &str) {
        let (anchor, screen) = self.anchor_and_screen();
        self.speech_bubble.show_message(text, anchor, screen, self.tick, 0);
        self.last_speech_tick = self.tick;
    }

    fn context_for_state(state: BuddyState) -> &'static str {
        match state {
            BuddyState::Programming => "programming",
            BuddyState::Studying => "studying",
            BuddyState::Gaming => "gaming",
            BuddyState::Watching => "watching",
            BuddyState::Dancing => "dancing",
            BuddyState::Crochet => "crochet",
            BuddyState::Reading => "reading",
            BuddyState::Sleeping => "sleeping",
            BuddyState::Walking | BuddyState::Idle => "idle",
        }
    }

    fn state_from_detected(d: DetectedActivity) -> BuddyState {
        match d {
            DetectedActivity::Studying => BuddyState::Studying,
            DetectedActivity::Watching => BuddyState::Watching,
            DetectedActivity::Programming => BuddyState::Programming,
            DetectedActivity::Gaming => BuddyState::Gaming,
            DetectedActivity::Dancing => BuddyState::Dancing,
        }
    }

    pub unsafe fn init_timers(&mut self, hwnd: HWND) {
        SetTimer(hwnd, TIMER_ANIM, 50, None);
        SetTimer(hwnd, TIMER_APP_DETECT, 1500, None);
        self.schedule_blink(hwnd);
        self.schedule_walk_decision(hwnd);
        self.schedule_sleep_decision(hwnd);
        self.schedule_read_decision(hwnd);
        self.schedule_crochet_decision(hwnd);
        self.schedule_dialogue(hwnd);
        self.schedule_spontaneous(hwnd);
        self.schedule_curiosity(hwnd);
        // Deferred startup check (15s after launch so startup stays instantaneous)
        if self.memory.settings.auto_update_checks {
            SetTimer(hwnd, TIMER_UPDATE_CHECK, 15_000, None);
        }
    }

    unsafe fn schedule_curiosity(&mut self, hwnd: HWND) {
        let ms = self.rand_range(45_000, 95_000);
        SetTimer(hwnd, TIMER_CURIOSITY, ms, None);
    }

    pub unsafe fn on_curiosity_timer(&mut self, hwnd: HWND) {
        if self.paused
            || !self.memory.settings.curiosity_mode_enabled
            || self.state == BuddyState::Sleeping
            || self.manual_activity.is_some()
            || self.is_carried
            || self.is_falling
            || self.fall_phase != FallPhase::None
            || self.angry_phase != AngryPhase::None
            || self.attach_hwnd.is_some()
            || self.state == BuddyState::Walking
            || self.curiosity_phase != CuriosityPhase::None
        {
            self.schedule_curiosity(hwnd);
            return;
        }
        self.curiosity_phase = CuriosityPhase::LookScreen;
        self.curiosity_phase_ticks = self.rand_range(26, 40);
        self.render(hwnd);
        self.schedule_curiosity(hwnd);
    }

    unsafe fn schedule_dialogue(&mut self, hwnd: HWND) {
        let ms = self.rand_range(35_000, 75_000);
        SetTimer(hwnd, TIMER_DIALOGUE, ms, None);
    }

    unsafe fn schedule_spontaneous(&mut self, hwnd: HWND) {
        let ms = self.rand_range(38_000, 80_000);
        SetTimer(hwnd, TIMER_SPONTANEOUS, ms, None);
    }

    fn gemini_context_hint(&self) -> String {
        let mut parts = Vec::new();
        let mem = self.memory.prompt_context();
        if !mem.is_empty() {
            parts.push(mem);
        }
        if self.memory.settings.relationship_enabled {
            parts.push(self.memory.relationship.prompt_summary());
        }
        if self.memory.settings.content_understanding_enabled {
            if let Some(tag) = self.last_content_tag {
                parts.push(format!("content_type={tag}"));
            }
        }
        parts.join(" | ")
    }

    fn current_behavior_label(&self) -> &'static str {
        if self.attach_hwnd.is_some() {
            return "hanging_from_window";
        }
        match self.fall_phase {
            FallPhase::Slipping => return "losing_balance",
            FallPhase::Falling | FallPhase::Descending => return "falling",
            FallPhase::Landing => return "landing",
            FallPhase::Recovering => return "recovering_from_fall",
            FallPhase::None => {}
        }
        match self.angry_phase {
            AngryPhase::Mild => return "angry_mild",
            AngryPhase::Irritated => return "angry_irritated",
            AngryPhase::Angry => return "angry",
            AngryPhase::VeryAngry => return "very_angry",
            AngryPhase::Furious => return "furious",
            AngryPhase::Sulking => return "sulking",
            AngryPhase::Calming => return "calming_down",
            AngryPhase::None => {}
        }
        Self::context_for_state(self.state)
    }

    fn build_dialogue_context(
        &self,
        activity: &'static str,
        recent_event: &'static str,
    ) -> DialogueContext {
        let (proc_name, _title, url) = get_foreground_window_info();
        let host = extract_host_only(&url);
        let app_hint = if !host.is_empty() {
            format!("{proc_name} ({host})")
        } else {
            proc_name
        };
        DialogueContext {
            activity,
            behavior: self.current_behavior_label(),
            app_hint,
            recent_event,
            frustration: self.memory.relationship.frustration.round() as u32,
            relationship_stage: self.memory.relationship.stage().label(),
            memory_hint: self.gemini_context_hint(),
            recent_lines: self.memory.recent_ai_lines.iter().cloned().collect(),
        }
    }

    pub unsafe fn on_dialogue_timer(&mut self, hwnd: HWND) {
        if self.paused || !self.dialogue_enabled || self.is_carried || self.is_falling {
            self.schedule_dialogue(hwnd);
            return;
        }
        if self.memory.settings.relationship_enabled && self.memory.relationship.is_ignoring() {
            self.schedule_dialogue(hwnd);
            return;
        }
        if self.state == BuddyState::Sleeping {
            if self.rand_f64() < 0.12 {
                self.say("sleeping", false, 0);
            }
            self.schedule_dialogue(hwnd);
            return;
        }
        let ctx = if self.attach_hwnd.is_some() {
            "edge_sit"
        } else if self.state == BuddyState::Idle && self.rand_f64() < 0.25 {
            let moods = ["happy", "bored", "curious"];
            moods[self.rand_u32() as usize % moods.len()]
        } else {
            Self::context_for_state(self.state)
        };
        // Try Gemini AI first with full structured context for genuinely original Egyptian Arabic dialogue
        if self.memory.settings.gemini_enabled && self.memory.settings.ai_dialogue_enabled {
            let dctx = self.build_dialogue_context(ctx, "spontaneous_observation");
            if self.gemini.request_dialogue(dctx) {
                self.schedule_dialogue(hwnd);
                return;
            }
        }
        self.say(ctx, false, 0);
        self.schedule_dialogue(hwnd);
    }

    pub unsafe fn on_spontaneous_timer(&mut self, hwnd: HWND) {
        if self.paused
            || !self.spontaneous_enabled
            || self.state != BuddyState::Idle
            || self.is_carried
            || self.is_falling
            || self.fall_phase != FallPhase::None
            || self.angry_phase != AngryPhase::None
            || self.attach_hwnd.is_some()
            || self.manual_activity.is_some()
        {
            self.schedule_spontaneous(hwnd);
            return;
        }
        let roll = self.rand_f64();
        if roll < 0.30 {
            self.spontaneous_override = Some("study_think");
            self.say("spontaneous", false, 3500);
            SetTimer(hwnd, TIMER_SPONTANEOUS_END, self.rand_range(2200, 3400), None);
            self.render(hwnd);
        } else if roll < 0.55 {
            self.enter_state(hwnd, BuddyState::Walking, true);
        } else if roll < 0.80 {
            self.spontaneous_override = Some("angry_6_calming");
            self.say("bored", false, 3500);
            SetTimer(hwnd, TIMER_SPONTANEOUS_END, self.rand_range(2800, 4200), None);
            self.render(hwnd);
        } else {
            self.spontaneous_override = Some("watch_react");
            self.say("curious", false, 3500);
            SetTimer(hwnd, TIMER_SPONTANEOUS_END, self.rand_range(2000, 3000), None);
            self.render(hwnd);
        }
        self.schedule_spontaneous(hwnd);
    }

    fn start_window_fall(&mut self, hwnd: HWND) {
        if self.fall_phase != FallPhase::None {
            return;
        }
        self.attach_hwnd = None;
        self.attach_edge = None;
        self.spontaneous_override = None;
        self.is_falling = false;
        self.fall_vy = 0.0;
        let center = POINT {
            x: self.pos_x.round() as i32 + self.sprites.canvas_w / 2,
            y: self.pos_y.round() as i32 + self.sprites.canvas_h / 2,
        };
        let rect = get_monitor_work_rect_at(center);
        self.fall_target_y = rect.bottom - self.sprites.canvas_h - 20;
        self.fall_phase = FallPhase::Slipping;
        self.fall_phase_ticks = 9; // ~450ms losing balance
        log_edge(&format!(
            "FALL START: from=({:.0},{:.0}) target_ground_y={}",
            self.pos_x, self.pos_y, self.fall_target_y
        ));
        unsafe {
            self.render(hwnd);
        }
    }

    fn trigger_angry_from_frustration(&mut self, revenge: bool) {
        if self.state == BuddyState::Sleeping
            || self.manual_activity.is_some()
            || self.fall_phase != FallPhase::None
            || self.attach_hwnd.is_some()
            || self.state == BuddyState::Walking
        {
            return;
        }
        let f = self.memory.relationship.frustration;
        let (phase, ticks, chain) = if revenge || f >= 86.0 {
            (AngryPhase::Furious, 42, true)
        } else if f >= 72.0 {
            (AngryPhase::VeryAngry, 52, true)
        } else if f >= 55.0 {
            (AngryPhase::Angry, 50, true)
        } else if f >= 35.0 {
            (AngryPhase::Irritated, 46, false)
        } else if f >= 15.0 {
            (AngryPhase::Mild, 42, false)
        } else {
            return;
        };
        self.angry_phase = phase;
        self.angry_phase_ticks = ticks;
        self.angry_auto_chain = chain;
        self.spontaneous_override = None;
    }

    pub unsafe fn on_app_detect_timer(&mut self, hwnd: HWND) {
        if self.paused
            || self.is_carried
            || self.is_falling
            || self.fall_phase != FallPhase::None
            || self.angry_phase != AngryPhase::None
            || self.attach_hwnd.is_some()
            || !self.auto_mode
            || self.manual_activity.is_some()
            || self.state == BuddyState::Sleeping
        {
            return;
        }
        let detected = self.activity_monitor.poll_live();
        if self.memory.settings.content_understanding_enabled {
            let (proc_name, title, url) = get_foreground_window_info();
            let tag = classify_content_tag(&proc_name, &title, &url);
            self.last_content_tag = tag;
            if let Some(t) = tag {
                self.memory.observe_taste("content", t, "taste");
            }
        } else {
            self.last_content_tag = None;
        }
        if let Some(d) = detected {
            let target = Self::state_from_detected(d);
            if self.state != target {
                self.enter_state(hwnd, target, false);
                let ctx = Self::context_for_state(target);
                self.memory.record_activity(ctx);
                if self.memory.settings.relationship_enabled {
                    self.memory.relationship.on_routine_activity();
                }
                if self.rand_f64() < 0.45 {
                    let used_ai = self.memory.settings.gemini_enabled
                        && self.memory.settings.ai_dialogue_enabled
                        && self.gemini.request_dialogue(self.build_dialogue_context(ctx, "activity_switched"));
                    if !used_ai {
                        self.say(ctx, false, 0);
                    }
                }
            }
        } else {
            // Optional AI Activity Understanding only when local rules returned None
            if self.memory.settings.gemini_enabled && self.memory.settings.ai_activity_enabled {
                let (proc_name, title, url) = get_foreground_window_info();
                if !proc_name.is_empty() {
                    if let Some(Some(act_name)) =
                        self.gemini.check_or_request_activity(&proc_name, &title, &url)
                    {
                        let target = match act_name {
                            "studying" => Some(BuddyState::Studying),
                            "watching" => Some(BuddyState::Watching),
                            "programming" => Some(BuddyState::Programming),
                            "gaming" => Some(BuddyState::Gaming),
                            "dancing" => Some(BuddyState::Dancing),
                            _ => None,
                        };
                        if let Some(st) = target {
                            if self.state != st {
                                self.enter_state(hwnd, st, false);
                                self.memory.record_activity(act_name);
                            }
                            return;
                        }
                    }
                }
            }
            if matches!(
                self.state,
                BuddyState::Studying
                    | BuddyState::Watching
                    | BuddyState::Programming
                    | BuddyState::Gaming
                    | BuddyState::Dancing
            ) {
                self.enter_state(hwnd, BuddyState::Idle, true);
            }
        }
    }

    fn scaled_ms(&self, ms: u32) -> u32 {
        ((ms as f64) * self.duration_scale).round().max(1000.0) as u32
    }

    unsafe fn schedule_blink(&mut self, hwnd: HWND) {
        let ms = self.rand_range(2000, 6000);
        SetTimer(hwnd, TIMER_BLINK, ms, None);
    }

    unsafe fn schedule_walk_decision(&mut self, hwnd: HWND) {
        let roll = self.rand_f64();
        let ms = if roll < 0.15 {
            self.rand_range(30_000, 60_000)
        } else if roll < 0.65 {
            self.rand_range(90_000, 180_000)
        } else {
            self.rand_range(180_000, 330_000)
        };
        SetTimer(hwnd, TIMER_WALK_DECISION, ms, None);
    }

    unsafe fn schedule_sleep_decision(&mut self, hwnd: HWND) {
        let ms = self.rand_range(55_000, 110_000);
        SetTimer(hwnd, TIMER_SLEEP_DECISION, ms, None);
    }

    unsafe fn schedule_read_decision(&mut self, hwnd: HWND) {
        let ms = self.rand_range(35_000, 70_000);
        SetTimer(hwnd, TIMER_READ_DECISION, ms, None);
    }

    unsafe fn schedule_crochet_decision(&mut self, hwnd: HWND) {
        let ms = self.rand_range(45_000, 85_000);
        SetTimer(hwnd, TIMER_CROCHET_DECISION, ms, None);
    }

    pub unsafe fn enter_state(&mut self, hwnd: HWND, next: BuddyState, autonomous: bool) {
        self.state = next;
        self.read_turn_step = 0;
        self.read_hug_ending = false;
        self.crochet_show_ending = false;
        self.sleep_settling = false;
        self.is_blinking = false;
        self.double_blink_pending = false;
        self.spontaneous_override = None;

        let _ = windows::Win32::UI::WindowsAndMessaging::KillTimer(hwnd, TIMER_POSE);
        let _ = windows::Win32::UI::WindowsAndMessaging::KillTimer(hwnd, TIMER_SESSION_END);
        let _ = windows::Win32::UI::WindowsAndMessaging::KillTimer(hwnd, TIMER_SPONTANEOUS_END);

        match next {
            BuddyState::Idle => {
                self.schedule_blink(hwnd);
                self.schedule_walk_decision(hwnd);
                self.schedule_sleep_decision(hwnd);
                self.schedule_read_decision(hwnd);
                self.schedule_crochet_decision(hwnd);
            }
            BuddyState::Walking => {
                self.start_random_walk();
            }
            BuddyState::Reading => {
                self.read_pose = "main";
                SetTimer(hwnd, TIMER_POSE, self.rand_range(6000, 12000), None);
                if autonomous {
                    let base = self.rand_range(18_000, 38_000);
                    let ms = self.scaled_ms(base);
                    SetTimer(hwnd, TIMER_SESSION_END, ms, None);
                }
            }
            BuddyState::Sleeping => {
                self.sleep_pose = "sit_hand";
                self.sleep_settling = true;
                self.zzz_index = 0;
                self.zzz_tick = 0;
                SetTimer(hwnd, TIMER_POSE, 1100, None);
                if autonomous {
                    let base = self.rand_range(22_000, 45_000);
                    let ms = self.scaled_ms(base);
                    SetTimer(hwnd, TIMER_SESSION_END, ms, None);
                }
            }
            BuddyState::Crochet => {
                self.crochet_pose = "work_0";
                SetTimer(hwnd, TIMER_POSE, self.rand_range(450, 750), None);
                if autonomous {
                    let base = self.rand_range(22_000, 42_000);
                    let ms = self.scaled_ms(base);
                    SetTimer(hwnd, TIMER_SESSION_END, ms, None);
                }
            }
            BuddyState::Programming => {
                self.prog_pose = "type_0";
                self.prog_typing_ticks = self.rand_range(15, 30) as i32;
                SetTimer(hwnd, TIMER_POSE, self.rand_range(280, 460), None);
            }
            BuddyState::Studying => {
                self.study_pose = "write_0";
                self.study_writing_ticks = self.rand_range(14, 28) as i32;
                SetTimer(hwnd, TIMER_POSE, self.rand_range(350, 550), None);
            }
            BuddyState::Watching => {
                self.watch_pose = "idle";
                SetTimer(hwnd, TIMER_POSE, self.rand_range(3500, 7000), None);
            }
            BuddyState::Dancing => {
                self.dance_index = 0;
                SetTimer(hwnd, TIMER_POSE, self.rand_range(260, 400), None);
            }
            BuddyState::Gaming => {
                self.game_pose = "focus";
                SetTimer(hwnd, TIMER_POSE, self.rand_range(3500, 6500), None);
            }
        }
        self.render(hwnd);
    }

    fn start_random_walk(&mut self) {
        let monitors = get_all_monitor_work_rects();
        let rect = monitors[self.rand_u32() as usize % monitors.len()];
        let min_x = rect.left + SCREEN_MARGIN;
        let max_x = (rect.right - self.sprites.canvas_w - SCREEN_MARGIN).max(min_x + 1);
        let min_y = rect.top + SCREEN_MARGIN;
        let max_y = (rect.bottom - self.sprites.canvas_h - SCREEN_MARGIN).max(min_y + 1);

        let cx = self.pos_x;
        let cy = self.base_y as f64;
        self.pos_y = cy;

        let mut best_x = self.rand_range(min_x as u32, max_x as u32) as i32;
        let mut best_y = self.rand_range(min_y as u32, max_y as u32) as i32;

        for _ in 0..20 {
            let tx = min_x + (self.rand_u32() % (max_x - min_x + 1) as u32) as i32;
            let ty = min_y + (self.rand_u32() % (max_y - min_y + 1) as u32) as i32;
            let dist_now = ((tx as f64 - cx).powi(2) + (ty as f64 - cy).powi(2)).sqrt();
            let far_recent = self
                .recent_spots
                .iter()
                .all(|&(rx, ry)| ((tx - rx) as f64).hypot((ty - ry) as f64) >= 150.0);
            if dist_now >= 180.0 && far_recent {
                best_x = tx;
                best_y = ty;
                break;
            }
        }

        self.recent_spots.push((best_x, best_y));
        if self.recent_spots.len() > 4 {
            self.recent_spots.remove(0);
        }

        self.target_x = best_x as f64;
        self.target_y = best_y as f64;
        let dx = self.target_x - self.pos_x;
        if dx.abs() >= 15.0 {
            self.facing_right = dx > 0.0;
        }
        self.walk_frame = 0;
        self.walk_tick = 0;
        self.state = BuddyState::Walking;
    }

    pub unsafe fn on_pose_timer(&mut self, hwnd: HWND) {
        if self.paused || self.is_carried || self.is_falling {
            return;
        }
        match self.state {
            BuddyState::Reading => {
                if self.read_hug_ending {
                    self.enter_state(hwnd, BuddyState::Idle, true);
                    return;
                }
                if self.read_turn_step == 1 {
                    self.read_pose = "turn_1";
                    self.read_turn_step = 2;
                    SetTimer(hwnd, TIMER_POSE, 260, None);
                } else if self.read_turn_step == 2 {
                    self.read_pose = "main";
                    self.read_turn_step = 0;
                    SetTimer(hwnd, TIMER_POSE, self.rand_range(6000, 14000), None);
                } else if self.read_pose != "main" {
                    self.read_pose = "main";
                    SetTimer(hwnd, TIMER_POSE, self.rand_range(6000, 14000), None);
                } else {
                    let r = self.rand_f64();
                    if r < 0.20 {
                        self.read_pose = "turn_0";
                        self.read_turn_step = 1;
                        SetTimer(hwnd, TIMER_POSE, 260, None);
                    } else if r < 0.45 {
                        self.read_pose = "focus";
                        SetTimer(hwnd, TIMER_POSE, self.rand_range(4000, 7000), None);
                    } else if r < 0.70 {
                        self.read_pose = "think";
                        SetTimer(hwnd, TIMER_POSE, self.rand_range(2500, 4000), None);
                    } else {
                        self.read_pose = "blink";
                        SetTimer(hwnd, TIMER_POSE, self.rand_range(1200, 2000), None);
                    }
                }
            }
            BuddyState::Sleeping => {
                let choices: &[&str] = if self.sleep_settling || self.rand_f64() < 0.75 {
                    self.sleep_settling = false;
                    &["lie_side", "lie_stomach", "lie_cat"]
                } else {
                    &["beanbag", "sit_pillow", "sit_knees"]
                };
                let mut next = choices[self.rand_u32() as usize % choices.len()];
                if next == self.sleep_pose && choices.len() > 1 {
                    next = choices[(self.rand_u32() as usize + 1) % choices.len()];
                }
                self.sleep_pose = next;
                SetTimer(hwnd, TIMER_POSE, self.rand_range(15_000, 30_000), None);
            }
            BuddyState::Crochet => {
                if self.crochet_show_ending {
                    self.enter_state(hwnd, BuddyState::Idle, true);
                    return;
                }
                if matches!(self.crochet_pose, "inspect" | "oops" | "rest") {
                    self.crochet_pose = "work_0";
                    SetTimer(hwnd, TIMER_POSE, self.rand_range(450, 750), None);
                    return;
                }
                let r = self.rand_f64();
                if r < 0.05 {
                    self.crochet_pose = "inspect";
                    SetTimer(hwnd, TIMER_POSE, self.rand_range(2500, 3500), None);
                } else if r < 0.08 {
                    self.crochet_pose = "oops";
                    SetTimer(hwnd, TIMER_POSE, 1800, None);
                } else if r < 0.12 {
                    self.crochet_pose = "rest";
                    SetTimer(hwnd, TIMER_POSE, self.rand_range(2800, 4000), None);
                } else if self.crochet_pose == "work_0" {
                    self.crochet_pose = "work_2";
                    SetTimer(hwnd, TIMER_POSE, self.rand_range(450, 750), None);
                } else if self.crochet_pose == "work_2" {
                    let wr = self.rand_f64();
                    self.crochet_pose = if wr < 0.65 {
                        "work_0"
                    } else if wr < 0.85 {
                        "work_1"
                    } else {
                        "work_3"
                    };
                    SetTimer(hwnd, TIMER_POSE, self.rand_range(450, 750), None);
                } else {
                    self.crochet_pose = "work_0";
                    SetTimer(hwnd, TIMER_POSE, self.rand_range(450, 750), None);
                }
            }
            BuddyState::Programming => {
                if matches!(self.prog_pose, "think" | "focus") {
                    self.prog_pose = "type_0";
                    self.prog_typing_ticks = self.rand_range(16, 34) as i32;
                    SetTimer(hwnd, TIMER_POSE, self.rand_range(280, 460), None);
                } else {
                    self.prog_typing_ticks -= 1;
                    if self.prog_typing_ticks <= 0 {
                        if self.rand_f64() < 0.5 {
                            self.prog_pose = "think";
                            SetTimer(hwnd, TIMER_POSE, self.rand_range(2500, 4500), None);
                        } else {
                            self.prog_pose = "focus";
                            SetTimer(hwnd, TIMER_POSE, self.rand_range(3000, 5500), None);
                        }
                    } else {
                        self.prog_pose = if self.prog_pose == "type_0" {
                            "type_1"
                        } else {
                            "type_0"
                        };
                        SetTimer(hwnd, TIMER_POSE, self.rand_range(280, 460), None);
                    }
                }
            }
            BuddyState::Studying => {
                if matches!(self.study_pose, "watch" | "think" | "turn" | "stretch") {
                    self.study_pose = "write_0";
                    self.study_writing_ticks = self.rand_range(14, 28) as i32;
                    SetTimer(hwnd, TIMER_POSE, self.rand_range(350, 550), None);
                } else {
                    self.study_writing_ticks -= 1;
                    if self.study_writing_ticks <= 0 {
                        let r = self.rand_f64();
                        if r < 0.45 {
                            self.study_pose = "watch";
                            SetTimer(hwnd, TIMER_POSE, self.rand_range(4000, 7000), None);
                        } else if r < 0.75 {
                            self.study_pose = "think";
                            SetTimer(hwnd, TIMER_POSE, self.rand_range(2500, 4500), None);
                        } else if r < 0.90 {
                            self.study_pose = "turn";
                            SetTimer(hwnd, TIMER_POSE, self.rand_range(1200, 1600), None);
                        } else {
                            self.study_pose = "stretch";
                            SetTimer(hwnd, TIMER_POSE, self.rand_range(2200, 3000), None);
                        }
                    } else {
                        self.study_pose = if self.study_pose == "write_0" {
                            "write_1"
                        } else {
                            "write_0"
                        };
                        SetTimer(hwnd, TIMER_POSE, self.rand_range(350, 550), None);
                    }
                }
            }
            BuddyState::Watching => {
                match self.watch_pose {
                    "idle" => {
                        if self.rand_f64() < 0.72 {
                            self.watch_pose = "reach";
                            SetTimer(hwnd, TIMER_POSE, 420, None);
                        } else {
                            self.watch_pose = "react";
                            SetTimer(hwnd, TIMER_POSE, self.rand_range(1500, 2400), None);
                        }
                    }
                    "reach" => {
                        self.watch_pose = "hold";
                        SetTimer(hwnd, TIMER_POSE, 380, None);
                    }
                    "hold" => {
                        self.watch_pose = "eat";
                        SetTimer(hwnd, TIMER_POSE, 420, None);
                    }
                    "eat" => {
                        self.watch_pose = "chew";
                        SetTimer(hwnd, TIMER_POSE, self.rand_range(1100, 1800), None);
                    }
                    _ => {
                        self.watch_pose = "idle";
                        SetTimer(hwnd, TIMER_POSE, self.rand_range(4500, 9000), None);
                    }
                }
            }
            BuddyState::Dancing => {
                let mut next = self.rand_u32() as usize % 6;
                if next == self.dance_index {
                    next = (next + 1) % 6;
                }
                self.dance_index = next;
                SetTimer(hwnd, TIMER_POSE, self.rand_range(260, 420), None);
            }
            BuddyState::Gaming => {
                if matches!(self.game_pose, "win_0" | "win_1" | "lose" | "relax") {
                    self.game_pose = "focus";
                    SetTimer(hwnd, TIMER_POSE, self.rand_range(3500, 7000), None);
                } else {
                    let r = self.rand_f64();
                    if r < 0.45 {
                        self.game_pose = if self.game_pose == "focus" {
                            "lean"
                        } else {
                            "focus"
                        };
                        SetTimer(hwnd, TIMER_POSE, self.rand_range(2500, 5000), None);
                    } else if r < 0.68 {
                        self.game_pose = if self.rand_f64() < 0.5 {
                            "win_0"
                        } else {
                            "win_1"
                        };
                        SetTimer(hwnd, TIMER_POSE, self.rand_range(1800, 2800), None);
                    } else if r < 0.84 {
                        self.game_pose = "lose";
                        SetTimer(hwnd, TIMER_POSE, self.rand_range(1600, 2400), None);
                    } else {
                        self.game_pose = "relax";
                        SetTimer(hwnd, TIMER_POSE, self.rand_range(2400, 4000), None);
                    }
                }
            }
            _ => {}
        }
        self.render(hwnd);
    }

    pub unsafe fn on_session_end(&mut self, hwnd: HWND) {
        let _ = windows::Win32::UI::WindowsAndMessaging::KillTimer(hwnd, TIMER_SESSION_END);
        match self.state {
            BuddyState::Reading => {
                if !self.read_hug_ending && self.rand_f64() < 0.30 {
                    self.read_pose = "hug";
                    self.read_hug_ending = true;
                    SetTimer(hwnd, TIMER_POSE, 2200, None);
                    self.render(hwnd);
                } else {
                    self.enter_state(hwnd, BuddyState::Idle, true);
                }
            }
            BuddyState::Crochet => {
                if !self.crochet_show_ending && self.rand_f64() < 0.35 {
                    self.crochet_pose = "show";
                    self.crochet_show_ending = true;
                    SetTimer(hwnd, TIMER_POSE, 2600, None);
                    self.render(hwnd);
                } else {
                    self.enter_state(hwnd, BuddyState::Idle, true);
                }
            }
            BuddyState::Sleeping => {
                self.enter_state(hwnd, BuddyState::Idle, true);
            }
            _ => {}
        }
    }

    pub unsafe fn on_anim_tick(&mut self, hwnd: HWND) {
        // Always drain background Gemini responses without blocking the UI
        let responses = self.gemini.poll_responses();
        // Drain background cloud update events without blocking the UI
        for evt in self.updater.poll() {
            match evt {
                UpdateEvent::CheckResult(UpdateCheckState::UpdateAvailable(ref m)) => {
                    if self.updater.dismissed_version.as_deref() != Some(m.version.as_str()) {
                        self.say_literal(&format!("في تحديث جديد v{} متاح — شوف قائمة Updates.", m.version));
                    }
                }
                UpdateEvent::StagedReady { version, script_path } => {
                    let prompt: Vec<u16> = format!(
                        "Update v{version} has been downloaded and verified.\n\nInstall now and restart Desktop Buddy?\n(A backup will be created and your memory/settings are preserved.)\0"
                    )
                    .encode_utf16()
                    .collect();
                    let title: Vec<u16> = "Install Desktop Buddy Update\0".encode_utf16().collect();
                    if MessageBoxW(
                        hwnd,
                        windows::core::PCWSTR(prompt.as_ptr()),
                        windows::core::PCWSTR(title.as_ptr()),
                        MB_YESNO | MB_ICONQUESTION,
                    ) == IDYES
                    {
                        let _ = std::process::Command::new("powershell")
                            .args([
                                "-NoProfile",
                                "-WindowStyle",
                                "Hidden",
                                "-ExecutionPolicy",
                                "Bypass",
                                "-File",
                                &script_path.display().to_string(),
                            ])
                            .spawn();
                        self.speech_bubble.hide();
                        PostQuitMessage(0);
                        return;
                    }
                }
                UpdateEvent::Failed(err) => {
                    self.say_literal(&format!("فشل تنزيل التحديث: {err}"));
                }
                _ => {}
            }
        }
        for resp in responses {
            match resp {
                GeminiResponse::ConnectionResult { ok, detail, .. } => {
                    let msg = if ok {
                        format!("Gemini متصل! ({})", detail)
                    } else {
                        format!("Gemini غير متاح حاليًا: {} (شغالين محليًا)", self.gemini.status.label())
                    };
                    self.say_literal(&msg);
                }
                GeminiResponse::ApiFailure { .. } => {
                    if !self.gemini.notified_current_outage && self.dialogue_enabled {
                        self.gemini.notified_current_outage = true;
                        let msg = match self.gemini.status {
                            crate::gemini::ApiStatus::QuotaExhausted => {
                                "Gemini وصل للحد الأقصى مؤقتًا — مكمل محليًا لحد ما يرجع."
                            }
                            crate::gemini::ApiStatus::RateLimited { .. } => {
                                "Gemini بطيء شوية دلوقتي — هاخد بريك قصير وأرجع."
                            }
                            crate::gemini::ApiStatus::Offline(_) => {
                                "مفيش اتصال بـ Gemini — شغال بالوضع المحلي."
                            }
                            _ => "Gemini مش متاح دلوقتي — مكملين محليًا عادي.",
                        };
                        self.say_literal(msg);
                    }
                }
                GeminiResponse::PetDecision { activity, decision } => {
                    let current_ctx = if self.attach_hwnd.is_some() {
                        "edge_sit"
                    } else if self.fall_phase == FallPhase::Recovering {
                        "fall_recover"
                    } else {
                        Self::context_for_state(self.state)
                    };
                    if !self.paused
                        && !self.is_carried
                        && !self.is_falling
                        && self.state != BuddyState::Sleeping
                        && (current_ctx == activity || activity == "hit" || activity == "annoyed" || activity == "revenge")
                    {
                        // 1. Apply visible spontaneous action ONLY while Idle & NOT hanging/angry/falling
                        let mut acted = false;
                        if self.spontaneous_enabled
                            && self.state == BuddyState::Idle
                            && self.attach_hwnd.is_none()
                            && self.angry_phase == AngryPhase::None
                            && self.fall_phase == FallPhase::None
                            && self.manual_activity.is_none()
                        {
                            match decision.action {
                                Some("look_around") => {
                                    self.spontaneous_override = Some("study_think");
                                    SetTimer(hwnd, TIMER_SPONTANEOUS_END, self.rand_range(2200, 3400), None);
                                    self.render(hwnd);
                                    acted = true;
                                }
                                Some("relax") => {
                                    self.spontaneous_override = Some("angry_6_calming");
                                    SetTimer(hwnd, TIMER_SPONTANEOUS_END, self.rand_range(2600, 4000), None);
                                    self.render(hwnd);
                                    acted = true;
                                }
                                Some("glance") => {
                                    self.spontaneous_override = Some("watch_react");
                                    SetTimer(hwnd, TIMER_SPONTANEOUS_END, self.rand_range(1800, 2800), None);
                                    self.render(hwnd);
                                    acted = true;
                                }
                                Some("walk") => {
                                    self.enter_state(hwnd, BuddyState::Walking, true);
                                    acted = true;
                                }
                                _ => {}
                            }
                        }

                        // 2. Wire parsed emotion to a real visible pose reaction when no action took precedence
                        //    (NEVER overrides Window Hanging, AngryPhase, or Falling!)
                        if !acted
                            && self.spontaneous_enabled
                            && self.attach_hwnd.is_none()
                            && self.angry_phase == AngryPhase::None
                            && self.fall_phase == FallPhase::None
                        {
                            let emotion_pose: Option<&'static str> = match (self.state, decision.emotion) {
                                (BuddyState::Idle, Some("happy")) => Some("dance_4"),
                                (BuddyState::Idle, Some("frustrated")) => Some("angry_1_irritated"),
                                (BuddyState::Idle, Some("surprised")) => Some("watch_react"),
                                (BuddyState::Idle, Some("curious")) => Some("study_think"),
                                (BuddyState::Idle, Some("bored")) => Some("angry_0_mild"),
                                (BuddyState::Programming, Some("curious")) => Some("prog_think"),
                                (BuddyState::Programming, Some("frustrated")) => Some("prog_focus"),
                                (BuddyState::Studying, Some("curious")) => Some("study_think"),
                                (BuddyState::Studying, Some("bored")) => Some("study_stretch"),
                                (BuddyState::Watching, Some("surprised")) => Some("watch_react"),
                                (BuddyState::Gaming, Some("happy")) => Some("game_win_0"),
                                (BuddyState::Gaming, Some("frustrated")) => Some("game_lose"),
                                (BuddyState::Gaming, Some("bored")) => Some("game_relax"),
                                _ => None,
                            };
                            if let Some(pose_key) = emotion_pose {
                                self.spontaneous_override = Some(pose_key);
                                SetTimer(hwnd, TIMER_SPONTANEOUS_END, self.rand_range(2000, 3200), None);
                                self.render(hwnd);
                            }
                        }

                        // 3. Only speak if Gemini decided it is appropriate AND dialogue is enabled
                        if self.dialogue_enabled && decision.speak {
                            if let Some(line) = decision.dialogue {
                                self.memory.push_ai_line(&line);
                                self.say_literal(&line);
                            }
                        }
                    }
                }
                GeminiResponse::ActivitySuggestion { activity, .. } => {
                    if !self.paused
                        && self.auto_mode
                        && self.manual_activity.is_none()
                        && self.state != BuddyState::Sleeping
                        && !self.is_carried
                        && self.memory.settings.gemini_enabled
                        && self.memory.settings.ai_activity_enabled
                    {
                        if let Some(act_name) = activity {
                            let target = match act_name {
                                "studying" => Some(BuddyState::Studying),
                                "watching" => Some(BuddyState::Watching),
                                "programming" => Some(BuddyState::Programming),
                                "gaming" => Some(BuddyState::Gaming),
                                "dancing" => Some(BuddyState::Dancing),
                                _ => None,
                            };
                            if let Some(st) = target {
                                if self.state != st {
                                    self.enter_state(hwnd, st, false);
                                    self.memory.record_activity(act_name);
                                }
                            }
                        }
                    }
                }
            }
        }

        if self.paused || self.is_carried {
            return;
        }
        self.tick += 1;

        // 1-second housekeeping: relationship recovery, inactivity awareness, window edge tracking
        self.second_tick_accum += 1;
        if self.second_tick_accum >= 20 {
            self.second_tick_accum = 0;
            if self.memory.settings.relationship_enabled {
                self.memory.relationship.tick_second();
            }
            if self.memory.settings.inactivity_awareness_enabled
                && self.manual_activity.is_none()
                && !self.is_falling
            {
                let idle = idle_seconds();
                let level = classify_inactivity(
                    idle,
                    self.memory.settings.inactivity_short_secs,
                    self.memory.settings.inactivity_sleep_secs,
                    self.memory.settings.inactivity_extended_secs,
                );
                if level != self.last_inactivity_level {
                    self.last_inactivity_level = level;
                    match level {
                        InactivityLevel::Short if self.state == BuddyState::Idle => {
                            self.spontaneous_override = Some("study_stretch");
                            SetTimer(hwnd, TIMER_SPONTANEOUS_END, 2600, None);
                            self.say("inactivity_short", false, 0);
                            self.render(hwnd);
                        }
                        InactivityLevel::Sleepy if self.state == BuddyState::Idle => {
                            self.enter_state(hwnd, BuddyState::Sleeping, true);
                        }
                        InactivityLevel::Extended => {
                            if self.memory.settings.relationship_enabled {
                                self.memory.relationship.on_ignored();
                            }
                            self.say("inactivity_extended", true, 0);
                        }
                        _ => {}
                    }
                }
            }
        }

        // Window edge attachment follow (read-only geometry; never intercepts clicks)
        if let (Some(target_hwnd), Some(edge)) = (self.attach_hwnd, self.attach_edge) {
            if let Some((rc, work_rc, _is_max)) = refresh_attached_window(target_hwnd) {
                let (ax, ay) = compute_edge_anchor(edge, rc, work_rc, self.sprites.canvas_w, self.sprites.canvas_h);
                if (self.pos_x.round() as i32) != ax || (self.pos_y.round() as i32) != ay {
                    self.pos_x = ax as f64;
                    self.pos_y = ay as f64;
                    self.base_y = ay;
                }
            } else {
                log_edge(&format!(
                    "DETACH -> FALL: hwnd=0x{:X} became invalid/minimized/closed",
                    target_hwnd.0 as usize
                ));
                self.start_window_fall(hwnd);
            }
        }

        if self.speech_bubble.is_visible() {
            if self.tick >= self.speech_bubble.hide_at_tick {
                self.speech_bubble.hide();
            } else {
                let (anchor, screen) = self.anchor_and_screen();
                self.speech_bubble.reposition(anchor, screen);
            }
        }

        // 6-phase falling animation sequence (Slip -> Fall -> Descend -> Land -> Recover -> Idle)
        match self.fall_phase {
            FallPhase::Slipping => {
                if self.fall_phase_ticks > 0 {
                    self.fall_phase_ticks -= 1;
                    self.render(hwnd);
                } else {
                    self.fall_phase = FallPhase::Falling;
                    self.fall_vy = 3.0;
                    self.render(hwnd);
                }
                return;
            }
            FallPhase::Falling | FallPhase::Descending => {
                self.fall_vy = (self.fall_vy + 1.6).min(24.0);
                if self.fall_phase == FallPhase::Falling && self.fall_vy >= 9.0 {
                    self.fall_phase = FallPhase::Descending;
                }
                let next_y = (self.pos_y + self.fall_vy).round() as i32;
                if next_y >= self.fall_target_y {
                    self.pos_y = self.fall_target_y as f64;
                    self.base_y = self.fall_target_y;
                    self.fall_vy = 0.0;
                    self.fall_phase = FallPhase::Landing;
                    self.fall_phase_ticks = 14; // ~700ms cartoon 3-point landing
                    log_edge(&format!("FALL LAND: y={}", self.base_y));
                } else {
                    self.pos_y = next_y as f64;
                }
                self.render(hwnd);
                return;
            }
            FallPhase::Landing => {
                if self.fall_phase_ticks > 0 {
                    self.fall_phase_ticks -= 1;
                    self.render(hwnd);
                } else {
                    self.fall_phase = FallPhase::Recovering;
                    self.fall_phase_ticks = 32; // ~1.6s rubbing head recovery
                    // Occasional contextual reaction (~55% chance, Gemini or local Egyptian Arabic)
                    if self.dialogue_enabled && self.rand_f64() < 0.55 {
                        let used_ai = self.memory.settings.gemini_enabled
                            && self.memory.settings.ai_dialogue_enabled
                            && self.gemini.request_dialogue(
                                self.build_dialogue_context("fall_recover", "recovered_from_fall"),
                            );
                        if !used_ai {
                            self.say("fall_recover", true, 0);
                        }
                    }
                    self.render(hwnd);
                }
                return;
            }
            FallPhase::Recovering => {
                if self.fall_phase_ticks > 0 {
                    self.fall_phase_ticks -= 1;
                    self.render(hwnd);
                } else {
                    self.fall_phase = FallPhase::None;
                    self.enter_state(hwnd, BuddyState::Idle, self.manual_activity.is_none());
                }
                return;
            }
            FallPhase::None => {}
        }

        // Angry / frustrated progression ticks (never interrupts sleeping/falling/walking/hanging)
        if self.angry_phase != AngryPhase::None
            && self.fall_phase == FallPhase::None
            && self.attach_hwnd.is_none()
            && !self.is_falling
        {
            if self.angry_phase_ticks > 0 {
                self.angry_phase_ticks -= 1;
            } else {
                match self.angry_phase {
                    AngryPhase::Mild if self.angry_auto_chain => {
                        self.angry_phase = AngryPhase::Irritated;
                        self.angry_phase_ticks = 30;
                    }
                    AngryPhase::Irritated if self.angry_auto_chain => {
                        self.angry_phase = AngryPhase::Angry;
                        self.angry_phase_ticks = 32;
                    }
                    AngryPhase::Angry if self.angry_auto_chain => {
                        self.angry_phase = AngryPhase::VeryAngry;
                        self.angry_phase_ticks = 38;
                    }
                    AngryPhase::VeryAngry if self.angry_auto_chain => {
                        self.angry_phase = AngryPhase::Furious;
                        self.angry_phase_ticks = 38;
                    }
                    AngryPhase::Furious if self.angry_auto_chain => {
                        self.angry_phase = AngryPhase::Sulking;
                        self.angry_phase_ticks = 76;
                    }
                    AngryPhase::Sulking if self.angry_auto_chain => {
                        self.angry_phase = AngryPhase::Calming;
                        self.angry_phase_ticks = 40;
                    }
                    _ => {
                        self.angry_phase = AngryPhase::None;
                        self.angry_auto_chain = false;
                    }
                }
            }
            self.render(hwnd);
            return;
        }

        // Curiosity Mode sequence ticks (LookScreen -> LeanForward -> LookUser -> GlanceBack -> None)
        if self.curiosity_phase != CuriosityPhase::None
            && self.state != BuddyState::Sleeping
            && self.attach_hwnd.is_none()
            && self.angry_phase == AngryPhase::None
            && self.fall_phase == FallPhase::None
            && !self.is_falling
        {
            if self.curiosity_phase_ticks > 0 {
                self.curiosity_phase_ticks -= 1;
            } else {
                match self.curiosity_phase {
                    CuriosityPhase::LookScreen => {
                        self.curiosity_phase = CuriosityPhase::LeanForward;
                        self.curiosity_phase_ticks = self.rand_range(28, 44);
                    }
                    CuriosityPhase::LeanForward => {
                        self.curiosity_phase = CuriosityPhase::LookUser;
                        self.curiosity_phase_ticks = self.rand_range(26, 40);
                        // Occasional silent vs spoken curiosity (only ~40% speak!)
                        if self.dialogue_enabled && self.rand_f64() < 0.40 {
                            let ctx = Self::context_for_state(self.state);
                            let used_ai = self.memory.settings.gemini_enabled
                                && self.memory.settings.ai_dialogue_enabled
                                && self.gemini.request_dialogue(
                                    self.build_dialogue_context(ctx, "curiosity_glance"),
                                );
                            if !used_ai {
                                self.say("curious", false, 0);
                            }
                        }
                    }
                    CuriosityPhase::LookUser => {
                        self.curiosity_phase = CuriosityPhase::GlanceBack;
                        self.curiosity_phase_ticks = self.rand_range(22, 34);
                    }
                    CuriosityPhase::GlanceBack | CuriosityPhase::None => {
                        self.curiosity_phase = CuriosityPhase::None;
                    }
                }
            }
            self.render(hwnd);
            return;
        }

        if self.is_falling {
            self.fall_vy = (self.fall_vy + 1.8).min(22.0);
            let next_y = (self.pos_y + self.fall_vy).round() as i32;
            if next_y >= self.fall_target_y {
                self.is_falling = false;
                self.fall_vy = 0.0;
                self.pos_y = self.fall_target_y as f64;
                self.base_y = self.fall_target_y;
                let restore = self.pre_carry_state;
                self.enter_state(hwnd, restore, self.manual_activity.is_none());
                self.say("dropped", true, 3500);
            } else {
                self.pos_y = next_y as f64;
                self.render(hwnd);
            }
            return;
        }

        if self.state == BuddyState::Idle && self.is_blinking {
            if self.blink_ticks_left > 0 {
                self.blink_ticks_left -= 1;
            } else {
                self.is_blinking = false;
                if self.double_blink_pending {
                    self.double_blink_pending = false;
                    SetTimer(hwnd, TIMER_BLINK, self.rand_range(80, 120), None);
                }
            }
        }

        if self.state == BuddyState::Walking {
            self.walk_tick += 1;
            if self.walk_tick >= 3 {
                self.walk_tick = 0;
                self.walk_frame = (self.walk_frame + 1) % 4;
            }
            let dx = self.target_x - self.pos_x;
            let dy = self.target_y - self.pos_y;
            let dist = dx.hypot(dy);
            if dist <= WALK_SPEED {
                self.pos_x = self.target_x;
                self.pos_y = self.target_y;
                self.base_y = self.target_y.round() as i32;
                self.enter_state(hwnd, BuddyState::Idle, true);
                return;
            } else {
                self.pos_x += (dx / dist) * WALK_SPEED;
                self.pos_y += (dy / dist) * WALK_SPEED;
            }
        } else if self.state == BuddyState::Sleeping {
            self.zzz_tick += 1;
            if self.zzz_tick >= 12 {
                self.zzz_tick = 0;
                self.zzz_index = (self.zzz_index + 1) % 4;
            }
        }

        self.render(hwnd);
    }

    pub unsafe fn render(&self, hwnd: HWND) {
        let key = self.current_sprite_key();
        let sprite = self.sprites.get(&key);

        let bob = if self.attach_hwnd.is_some() {
            (self.tick as f64 * 0.11).sin().abs() * 1.4
        } else {
            match self.state {
                BuddyState::Walking | BuddyState::Reading => 0.0,
                BuddyState::Sleeping => (self.tick as f64 * 0.0225).sin() * 1.2,
                BuddyState::Crochet => (self.tick as f64 * 0.03).sin() * 1.0,
                BuddyState::Programming if matches!(self.prog_pose, "type_0" | "type_1") => {
                    (self.tick as f64 * 0.04).sin() * 1.0
                }
                BuddyState::Studying if matches!(self.study_pose, "write_0" | "write_1") => {
                    (self.tick as f64 * 0.035).sin() * 1.0
                }
                BuddyState::Watching => (self.tick as f64 * 0.03).sin() * 1.0,
                BuddyState::Dancing => (self.tick as f64 * 0.15).sin() * 2.5,
                BuddyState::Gaming if matches!(self.game_pose, "focus" | "lean") => {
                    (self.tick as f64 * 0.04).sin() * 1.0
                }
                BuddyState::Idle => (self.tick as f64 * 0.05).sin() * 2.0,
                _ => 0.0,
            }
        };

        let swing_x = if self.attach_hwnd.is_some() && !self.is_carried {
            ((self.tick as f64 * 0.055).sin() * 2.5).round() as i32
        } else if self.angry_phase == AngryPhase::Furious {
            if self.tick % 2 == 0 { 3 } else { -3 }
        } else if self.angry_phase == AngryPhase::VeryAngry {
            if self.tick % 2 == 0 { 2 } else { -2 }
        } else {
            0
        };

        let draw_x = self.pos_x.round() as i32 + swing_x;
        let draw_y = if self.is_carried || self.is_falling || self.state == BuddyState::Walking {
            self.pos_y.round() as i32
        } else {
            self.base_y + bob.round() as i32
        };

        // Skip redundant DWM/GDI UpdateLayeredWindow calls when the visual frame
        // (sprite key, screen position, and Zzz animation frame) is unchanged.
        let zzz_sig = if self.state == BuddyState::Sleeping && !self.is_carried && !self.is_falling {
            self.zzz_index
        } else {
            usize::MAX
        };
        if self.last_render_pos.get() == (draw_x, draw_y, zzz_sig)
            && *self.last_render_key.borrow() == key
        {
            return;
        }
        self.last_render_pos.set((draw_x, draw_y, zzz_sig));
        {
            let mut lk = self.last_render_key.borrow_mut();
            lk.clear();
            lk.push_str(&key);
        }

        let mem_dc = CreateCompatibleDC(HDC::default());

        let bmp_to_draw = if self.state == BuddyState::Sleeping
            && !self.is_carried
            && !self.is_falling
            && !self.zzz_scratch_bmp.0.is_null()
            && !self.zzz_scratch_bits.is_null()
        {
            // Copy base sleep sprite into scratch DIB and overlay floating "Zzz"
            let src_dc = CreateCompatibleDC(HDC::default());
            let old_src = SelectObject(src_dc, sprite.hbitmap);
            let old_dst = SelectObject(mem_dc, self.zzz_scratch_bmp);
            let _ = BitBlt(
                mem_dc,
                0,
                0,
                sprite.width,
                sprite.height,
                src_dc,
                0,
                0,
                SRCCOPY,
            );
            SelectObject(src_dc, old_src);
            let _ = DeleteDC(src_dc);

            let frames = ["z", "zZ", "zZz", "zZz "];
            let mut zzz_w: Vec<u16> = frames[self.zzz_index % 4].encode_utf16().collect();
            let base_zzz_y = if matches!(self.sleep_pose, "lie_side" | "lie_stomach" | "lie_cat") {
                48
            } else {
                14
            };
            let zzz_y = base_zzz_y + ((self.tick as f64 * 0.08).sin() * 2.0).round() as i32;

            let old_font = SelectObject(mem_dc, self.zzz_font);
            let _ = SetBkMode(mem_dc, TRANSPARENT);
            SetTextColor(mem_dc, COLORREF(0x00E2904A)); // #4A90E2 in BGR
            let mut rc = RECT {
                left: 0,
                top: zzz_y,
                right: sprite.width,
                bottom: zzz_y + 22,
            };
            DrawTextW(mem_dc, &mut zzz_w, &mut rc, DT_CENTER | DT_SINGLELINE | DT_NOCLIP);
            SelectObject(mem_dc, old_font);

            // Make drawn Zzz text pixels fully opaque
            let total = (sprite.width * sprite.height * 4) as usize;
            let px = std::slice::from_raw_parts_mut(self.zzz_scratch_bits, total);
            for i in (0..total).step_by(4) {
                if px[i + 3] == 0 && (px[i] != 0 || px[i + 1] != 0 || px[i + 2] != 0) {
                    px[i + 3] = 255;
                }
            }

            let dst_pt = POINT {
                x: draw_x,
                y: draw_y,
            };
            let src_pt = POINT { x: 0, y: 0 };
            let size = SIZE {
                cx: sprite.width,
                cy: sprite.height,
            };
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
            SelectObject(mem_dc, old_dst);
            let _ = DeleteDC(mem_dc);
            return;
        } else {
            sprite.hbitmap
        };

        let old_bmp = SelectObject(mem_dc, bmp_to_draw);
        let dst_pt = POINT {
            x: draw_x,
            y: draw_y,
        };
        let src_pt = POINT { x: 0, y: 0 };
        let size = SIZE {
            cx: sprite.width,
            cy: sprite.height,
        };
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
        SelectObject(mem_dc, old_bmp);
        let _ = DeleteDC(mem_dc);
    }

    pub unsafe fn show_context_menu(&mut self, hwnd: HWND) {
        let menu = CreatePopupMenu().unwrap();

        // 1. Disabled status header showing current activity & mode clearly
        let mode_str = if self.paused {
            "Paused"
        } else if self.manual_activity.is_some() {
            "Manual"
        } else if self.auto_mode {
            "Auto"
        } else {
            "Idle Only"
        };
        let status_label: Vec<u16> = format!("Desktop Buddy  •  {}  ({})\0", self.state.label(), mode_str)
            .encode_utf16()
            .collect();
        let _ = AppendMenuW(
            menu,
            MF_STRING | MF_GRAYED,
            0,
            windows::core::PCWSTR(status_label.as_ptr()),
        );
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);

        // 2. Playback & mode control
        let pause_label: Vec<u16> = if self.paused {
            "Resume Buddy\0"
        } else {
            "Pause Buddy\0"
        }
        .encode_utf16()
        .collect();
        let _ = AppendMenuW(
            menu,
            MF_STRING,
            MENU_PAUSE,
            windows::core::PCWSTR(pause_label.as_ptr()),
        );
        let auto_flags = if self.auto_mode {
            MF_STRING | MF_CHECKED
        } else {
            MF_STRING | MF_UNCHECKED
        };
        let _ = AppendMenuW(menu, auto_flags, MENU_AUTO_MODE, w!("Automatic Mode"));
        if !self.auto_mode || self.manual_activity.is_some() {
            let _ = AppendMenuW(menu, MF_STRING, MENU_RETURN_AUTO, w!("Return to Automatic Mode"));
        }
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);

        // 3. Organized Activity Mode submenu
        let modes_menu = CreatePopupMenu().unwrap();
        let append_mode = |m, id: usize| {
            if let Some(st) = BuddyState::from_menu_id(id) {
                let text: Vec<u16> = format!("{}\0", st.label()).encode_utf16().collect();
                let is_active = self.manual_activity == Some(st)
                    || (self.manual_activity.is_none() && self.state == st);
                let flags = if is_active {
                    MF_STRING | MF_CHECKED
                } else {
                    MF_STRING | MF_UNCHECKED
                };
                let _ = AppendMenuW(
                    m,
                    flags,
                    MENU_MODE_BASE + id,
                    windows::core::PCWSTR(text.as_ptr()),
                );
            }
        };
        append_mode(modes_menu, 0); // Idle
        append_mode(modes_menu, 1); // Walk Now
        let _ = AppendMenuW(modes_menu, MF_SEPARATOR, 0, None);
        append_mode(modes_menu, 2); // Studying
        append_mode(modes_menu, 3); // Programming
        append_mode(modes_menu, 4); // Watching
        append_mode(modes_menu, 5); // Gaming
        append_mode(modes_menu, 6); // Dancing
        let _ = AppendMenuW(modes_menu, MF_SEPARATOR, 0, None);
        append_mode(modes_menu, 7); // Reading
        append_mode(modes_menu, 8); // Crochet
        append_mode(modes_menu, 9); // Sleeping
        let _ = AppendMenuW(menu, MF_POPUP, modes_menu.0 as usize, w!("Activity Mode"));

        // Activity Duration submenu
        let dur_menu = CreatePopupMenu().unwrap();
        let short_f = if (self.duration_scale - 0.5).abs() < 0.01 { MF_STRING | MF_CHECKED } else { MF_STRING | MF_UNCHECKED };
        let norm_f = if (self.duration_scale - 1.0).abs() < 0.01 { MF_STRING | MF_CHECKED } else { MF_STRING | MF_UNCHECKED };
        let long_f = if (self.duration_scale - 1.8).abs() < 0.01 { MF_STRING | MF_CHECKED } else { MF_STRING | MF_UNCHECKED };
        let _ = AppendMenuW(dur_menu, short_f, MENU_DUR_SHORT, w!("Short  (0.5×)"));
        let _ = AppendMenuW(dur_menu, norm_f, MENU_DUR_NORMAL, w!("Normal (1.0×)"));
        let _ = AppendMenuW(dur_menu, long_f, MENU_DUR_LONG, w!("Long   (1.8×)"));
        let _ = AppendMenuW(menu, MF_POPUP, dur_menu.0 as usize, w!("Activity Duration"));

        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);

        // 4. Behavior Settings
        let dlg_flags = if self.dialogue_enabled { MF_STRING | MF_CHECKED } else { MF_STRING | MF_UNCHECKED };
        let sp_flags = if self.spontaneous_enabled { MF_STRING | MF_CHECKED } else { MF_STRING | MF_UNCHECKED };
        let _ = AppendMenuW(menu, dlg_flags, MENU_DIALOGUE_TOGGLE, w!("Dialogue Bubbles"));
        let _ = AppendMenuW(menu, sp_flags, MENU_SPONTANEOUS_TOGGLE, w!("Spontaneous Actions"));

        // 5. AI & Memory Settings submenu (hidden pet personality brain)
        let ai_menu = CreatePopupMenu().unwrap();
        let flag = |on: bool| if on { MF_STRING | MF_CHECKED } else { MF_STRING | MF_UNCHECKED };

        // Gemini Settings
        let gem_sub = CreatePopupMenu().unwrap();
        let _ = AppendMenuW(gem_sub, flag(self.memory.settings.gemini_enabled), MENU_AI_TOGGLE, w!("Gemini Personality Engine"));
        let _ = AppendMenuW(gem_sub, flag(self.memory.settings.ai_activity_enabled), MENU_AI_ACTIVITY, w!("AI Activity Understanding"));
        let _ = AppendMenuW(gem_sub, flag(self.memory.settings.ai_dialogue_enabled), MENU_AI_DIALOGUE, w!("Spontaneous AI Dialogue"));
        let _ = AppendMenuW(gem_sub, MF_SEPARATOR, 0, None);
        let _ = AppendMenuW(gem_sub, MF_STRING, MENU_AI_TEST, w!("Test Gemini Connection"));
        let _ = AppendMenuW(gem_sub, MF_STRING, MENU_AI_RETRY, w!("Retry Gemini Now"));
        self.gemini.refresh_status(self.memory.settings.gemini_enabled);
        let status_line: Vec<u16> = format!("Status: {}\0", self.gemini.status.label())
            .encode_utf16()
            .collect();
        let _ = AppendMenuW(gem_sub, MF_STRING | MF_GRAYED, 0, windows::core::PCWSTR(status_line.as_ptr()));
        let _ = AppendMenuW(ai_menu, MF_POPUP, gem_sub.0 as usize, w!("Gemini Settings"));

        // Memory Settings
        let mem_sub = CreatePopupMenu().unwrap();
        let _ = AppendMenuW(mem_sub, flag(self.memory.settings.memory_enabled), MENU_AI_MEMORY, w!("Persistent Memory"));
        let _ = AppendMenuW(mem_sub, flag(self.memory.settings.taste_learning_enabled), MENU_AI_TASTE, w!("Taste & Preference Learning"));
        let _ = AppendMenuW(mem_sub, MF_SEPARATOR, 0, None);
        let _ = AppendMenuW(mem_sub, MF_STRING, MENU_AI_VIEW_MEM, w!("View Saved Preferences"));
        let _ = AppendMenuW(mem_sub, MF_STRING, MENU_AI_DEL_LAST_PREF, w!("Delete Last Preference"));
        let _ = AppendMenuW(mem_sub, MF_STRING, MENU_AI_CLEAR_MEM, w!("Clear Saved Preferences"));
        let _ = AppendMenuW(ai_menu, MF_POPUP, mem_sub.0 as usize, w!("Memory Settings"));

        // Interaction Settings
        let int_sub = CreatePopupMenu().unwrap();
        let _ = AppendMenuW(int_sub, flag(self.memory.settings.physical_reactions_enabled), MENU_INT_PHYS, w!("Physical Reactions"));
        let _ = AppendMenuW(int_sub, flag(self.memory.settings.playful_revenge_enabled), MENU_INT_REVENGE, w!("Playful Revenge (Safe Joke)"));
        let _ = AppendMenuW(int_sub, flag(self.memory.settings.relationship_enabled), MENU_INT_REL, w!("Relationship Development"));
        let _ = AppendMenuW(int_sub, flag(self.memory.settings.inactivity_awareness_enabled), MENU_INT_INACT, w!("Inactivity Awareness"));
        let _ = AppendMenuW(int_sub, flag(self.memory.settings.curiosity_mode_enabled), MENU_CURIOSITY_TOGGLE, w!("Curiosity Mode"));
        let _ = AppendMenuW(int_sub, MF_SEPARATOR, 0, None);
        let _ = AppendMenuW(int_sub, MF_STRING, MENU_PET_POSITIVE, w!("Pet / Cheer Up Buddy"));
        let attach_label = if self.attach_hwnd.is_some() {
            w!("Detach From Window Edge")
        } else {
            w!("Hang From Active Window Edge")
        };
        let _ = AppendMenuW(int_sub, MF_STRING, MENU_EDGE_ATTACH, attach_label);
        if self.attach_hwnd.is_some() {
            let _ = AppendMenuW(int_sub, MF_STRING, MENU_EDGE_FALL_TEST, w!("Let Go & Fall"));
        }
        let _ = AppendMenuW(int_sub, MF_STRING, MENU_ANGRY_TEST, w!("Preview Angry Sequence"));
        let _ = AppendMenuW(ai_menu, MF_POPUP, int_sub.0 as usize, w!("Interaction Settings"));

        // Privacy Settings
        let priv_sub = CreatePopupMenu().unwrap();
        let content_label = if self.memory.settings.content_understanding_enabled {
            w!("Content Understanding  [ACTIVE]")
        } else {
            w!("Content Understanding  [OFF]")
        };
        let _ = AppendMenuW(priv_sub, flag(self.memory.settings.content_understanding_enabled), MENU_PRIV_CONTENT, content_label);
        let priv_note = if self.memory.settings.content_understanding_enabled {
            w!("Status: Active (local metadata only; no private messages)")
        } else {
            w!("Status: Off (no content inspection)")
        };
        let _ = AppendMenuW(priv_sub, MF_STRING | MF_GRAYED, 0, priv_note);
        let _ = AppendMenuW(ai_menu, MF_POPUP, priv_sub.0 as usize, w!("Privacy Settings"));

        // Personality Settings
        let per_sub = CreatePopupMenu().unwrap();
        let _ = AppendMenuW(per_sub, MF_STRING, MENU_REL_VIEW, w!("View Relationship Status"));
        let _ = AppendMenuW(per_sub, MF_STRING, MENU_REL_RESET, w!("Reset Relationship History"));
        let _ = AppendMenuW(ai_menu, MF_POPUP, per_sub.0 as usize, w!("Personality Settings"));

        let ai_header = if self.memory.settings.content_understanding_enabled {
            w!("AI && Memory Settings  [Content ON]")
        } else {
            w!("AI && Memory Settings")
        };
        let _ = AppendMenuW(menu, MF_POPUP, ai_menu.0 as usize, ai_header);

        // Cloud Updates submenu (versioned signed manifests via Cloudflare R2 + Worker)
        let upd_menu = CreatePopupMenu().unwrap();
        let ch = ReleaseChannel::from_str(&self.memory.settings.update_channel);
        let ver_line: Vec<u16> = format!("Current Version: v{}\0", crate::updater::CURRENT_VERSION)
            .encode_utf16()
            .collect();
        let st_line: Vec<u16> = format!("Status: {}\0", self.updater.state.label())
            .encode_utf16()
            .collect();
        let ch_line: Vec<u16> = format!("Channel: {} (Click to switch)\0", ch.label())
            .encode_utf16()
            .collect();
        let _ = AppendMenuW(upd_menu, MF_STRING | MF_GRAYED, 0, windows::core::PCWSTR(ver_line.as_ptr()));
        let _ = AppendMenuW(upd_menu, MF_STRING | MF_GRAYED, 0, windows::core::PCWSTR(st_line.as_ptr()));
        let _ = AppendMenuW(upd_menu, MF_SEPARATOR, 0, None);
        let _ = AppendMenuW(upd_menu, flag(self.memory.settings.auto_update_checks), MENU_UPD_AUTO, w!("Automatic Update Checks"));
        let _ = AppendMenuW(upd_menu, MF_STRING, MENU_UPD_CHANNEL, windows::core::PCWSTR(ch_line.as_ptr()));
        let _ = AppendMenuW(upd_menu, MF_STRING, MENU_UPD_CHECK, w!("Check for Updates Now"));
        if let UpdateCheckState::UpdateAvailable(ref m) = self.updater.state {
            let _ = AppendMenuW(upd_menu, MF_SEPARATOR, 0, None);
            let _ = AppendMenuW(upd_menu, MF_STRING, MENU_UPD_NOTES, w!("View Release Notes"));
            let inst_label: Vec<u16> = format!("Install Now (v{})\0", m.version).encode_utf16().collect();
            let _ = AppendMenuW(upd_menu, MF_STRING, MENU_UPD_INSTALL, windows::core::PCWSTR(inst_label.as_ptr()));
            let _ = AppendMenuW(upd_menu, MF_STRING, MENU_UPD_LATER, w!("Remind Me Later"));
        }
        let _ = AppendMenuW(menu, MF_POPUP, upd_menu.0 as usize, w!("Updates"));

        // 6. Dev Test Dialogue submenu (uses actual SpeechBubble renderer)
        let rtl_menu = CreatePopupMenu().unwrap();
        let _ = AppendMenuW(rtl_menu, MF_STRING, MENU_RTL_AR, w!("Arabic (RTL)"));
        let _ = AppendMenuW(rtl_menu, MF_STRING, MENU_RTL_EN, w!("English (LTR)"));
        let _ = AppendMenuW(rtl_menu, MF_STRING, MENU_RTL_MIX, w!("Mixed Arabic + English"));
        let _ = AppendMenuW(menu, MF_POPUP, rtl_menu.0 as usize, w!("Test Dialogue"));

        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);

        // 6. Exit
        let _ = AppendMenuW(menu, MF_STRING, MENU_EXIT, w!("Exit Desktop Buddy"));

        // Capture the user's real active window BEFORE SetForegroundWindow(hwnd) takes focus!
        let pre_menu_target = find_attachable_window(hwnd);

        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let _ = windows::Win32::UI::WindowsAndMessaging::SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenuEx(
            menu,
            (TPM_LEFTALIGN | TPM_TOPALIGN | TPM_RETURNCMD).0,
            pt.x,
            pt.y,
            hwnd,
            None,
        )
        .0 as usize;
        let _ = DestroyMenu(menu);

        match cmd {
            MENU_PAUSE => {
                self.paused = !self.paused;
                if self.paused {
                    self.speech_bubble.hide();
                } else {
                    self.init_timers(hwnd);
                }
            }
            MENU_AUTO_MODE => {
                self.auto_mode = !self.auto_mode;
                if self.auto_mode {
                    self.manual_activity = None;
                    self.activity_monitor.reset();
                }
            }
            MENU_RETURN_AUTO => {
                self.auto_mode = true;
                self.manual_activity = None;
                self.activity_monitor.reset();
                self.paused = false;
                self.enter_state(hwnd, BuddyState::Idle, true);
            }
            MENU_DIALOGUE_TOGGLE => {
                self.dialogue_enabled = !self.dialogue_enabled;
                self.memory.upsert_preference(
                    "dialogue_bubbles",
                    if self.dialogue_enabled { "on" } else { "off" },
                    "interaction",
                );
                if !self.dialogue_enabled {
                    self.speech_bubble.hide();
                }
            }
            MENU_SPONTANEOUS_TOGGLE => {
                self.spontaneous_enabled = !self.spontaneous_enabled;
                self.memory.upsert_preference(
                    "spontaneous_actions",
                    if self.spontaneous_enabled { "on" } else { "off" },
                    "interaction",
                );
                if !self.spontaneous_enabled {
                    self.spontaneous_override = None;
                    self.render(hwnd);
                }
            }
            MENU_DUR_SHORT => {
                self.duration_scale = 0.5;
                self.memory.upsert_preference("activity_duration", "short", "behavior");
            }
            MENU_DUR_NORMAL => {
                self.duration_scale = 1.0;
                self.memory.upsert_preference("activity_duration", "normal", "behavior");
            }
            MENU_DUR_LONG => {
                self.duration_scale = 1.8;
                self.memory.upsert_preference("activity_duration", "long", "behavior");
            }
            MENU_AI_TOGGLE => {
                self.memory.settings.gemini_enabled = !self.memory.settings.gemini_enabled;
                self.gemini.refresh_status(self.memory.settings.gemini_enabled);
                let _ = self.memory.save();
            }
            MENU_AI_DIALOGUE => {
                self.memory.settings.ai_dialogue_enabled = !self.memory.settings.ai_dialogue_enabled;
                let _ = self.memory.save();
            }
            MENU_AI_ACTIVITY => {
                self.memory.settings.ai_activity_enabled = !self.memory.settings.ai_activity_enabled;
                let _ = self.memory.save();
            }
            MENU_AI_MEMORY => {
                self.memory.settings.memory_enabled = !self.memory.settings.memory_enabled;
                let _ = self.memory.save();
            }
            MENU_AI_TASTE => {
                self.memory.settings.taste_learning_enabled = !self.memory.settings.taste_learning_enabled;
                let _ = self.memory.save();
            }
            MENU_AI_DEL_LAST_PREF => {
                if let Some(last_key) = self.memory.preferences.last().map(|p| p.key.clone()) {
                    if self.memory.delete_preference(&last_key) {
                        self.memory.relationship.on_preference_correction();
                        let _ = self.memory.save();
                        self.say_literal(&format!("مسحت تفضيل: {last_key}"));
                    }
                } else {
                    self.say_literal("مفيش تفضيلات محفوظة تتمسح.");
                }
            }
            MENU_INT_PHYS => {
                self.memory.settings.physical_reactions_enabled = !self.memory.settings.physical_reactions_enabled;
                let _ = self.memory.save();
            }
            MENU_INT_REVENGE => {
                self.memory.settings.playful_revenge_enabled = !self.memory.settings.playful_revenge_enabled;
                let _ = self.memory.save();
            }
            MENU_INT_REL => {
                self.memory.settings.relationship_enabled = !self.memory.settings.relationship_enabled;
                let _ = self.memory.save();
            }
            MENU_INT_INACT => {
                self.memory.settings.inactivity_awareness_enabled = !self.memory.settings.inactivity_awareness_enabled;
                let _ = self.memory.save();
            }
            MENU_CURIOSITY_TOGGLE => {
                self.memory.settings.curiosity_mode_enabled = !self.memory.settings.curiosity_mode_enabled;
                if !self.memory.settings.curiosity_mode_enabled {
                    self.curiosity_phase = CuriosityPhase::None;
                    self.render(hwnd);
                }
                let _ = self.memory.save();
            }
            MENU_AI_RETRY => {
                if !self.gemini.test_connection() {
                    self.say_literal("مفيش API key متسجل — شغّل Credential Manager أو GEMINI_API_KEY.");
                } else {
                    self.say_literal("بجرب أرجع الاتصال بـ Gemini...");
                }
            }
            MENU_PRIV_CONTENT => {
                self.memory.settings.content_understanding_enabled = !self.memory.settings.content_understanding_enabled;
                if !self.memory.settings.content_understanding_enabled {
                    self.last_content_tag = None;
                }
                let _ = self.memory.save();
            }
            MENU_PET_POSITIVE => {
                self.memory.relationship.on_positive_interaction();
                let _ = self.memory.save();
                if self.angry_phase != AngryPhase::None {
                    self.angry_phase = AngryPhase::Calming;
                    self.angry_phase_ticks = 36;
                    self.angry_auto_chain = false;
                } else {
                    // Use non-gaming celebration pose (NEVER game_win_0 outside Gaming mode!)
                    self.spontaneous_override = Some("dance_4");
                    SetTimer(hwnd, TIMER_SPONTANEOUS_END, 2200, None);
                }
                self.say("positive_pet", true, 0);
                self.render(hwnd);
            }
            MENU_ANGRY_TEST => {
                self.attach_hwnd = None;
                self.attach_edge = None;
                self.angry_phase = AngryPhase::Mild;
                self.angry_phase_ticks = 30;
                self.angry_auto_chain = true;
                self.say("annoyed", true, 0);
                self.render(hwnd);
            }
            MENU_EDGE_ATTACH => {
                if self.attach_hwnd.is_some() {
                    log_edge(&format!(
                        "DETACH (manual menu): hwnd=0x{:X}",
                        self.attach_hwnd.unwrap().0 as usize
                    ));
                    self.attach_hwnd = None;
                    self.attach_edge = None;
                } else if let Some(target) = pre_menu_target.or_else(|| find_attachable_window(hwnd)) {
                    let (ax, ay) = compute_edge_anchor(
                        WindowEdge::Top,
                        target.rect,
                        target.work_rect,
                        self.sprites.canvas_w,
                        self.sprites.canvas_h,
                    );
                    log_edge(&format!(
                        "ATTACH: hwnd=0x{:X} title={:?} max={} win=({},{},{},{}) buddy=({},{})",
                        target.hwnd.0 as usize,
                        target.title,
                        target.is_maximized,
                        target.rect.left,
                        target.rect.top,
                        target.rect.right,
                        target.rect.bottom,
                        ax,
                        ay
                    ));
                    self.attach_hwnd = Some(target.hwnd);
                    self.attach_edge = Some(WindowEdge::Top);
                    self.angry_phase = AngryPhase::None;
                    self.angry_auto_chain = false;
                    self.fall_phase = FallPhase::None;
                    self.spontaneous_override = None;
                    self.is_falling = false;
                    self.fall_vy = 0.0;
                    self.pos_x = ax as f64;
                    self.pos_y = ay as f64;
                    self.base_y = ay;
                    if self.state == BuddyState::Walking {
                        self.enter_state(hwnd, BuddyState::Idle, true);
                    }
                    self.say("edge_sit", true, 0);
                    self.render(hwnd);
                } else {
                    log_edge("ATTACH FAILED: no attachable window found");
                    self.say_literal("افتح نافذة عادية الأول عشان أقعد عليها.");
                }
            }
            MENU_EDGE_FALL_TEST => {
                self.start_window_fall(hwnd);
            }
            MENU_UPD_CHECK => {
                let ch = ReleaseChannel::from_str(&self.memory.settings.update_channel);
                self.updater.check_now(ch);
                self.say_literal(&self.updater.state.label());
            }
            MENU_UPD_CHANNEL => {
                let next = ReleaseChannel::from_str(&self.memory.settings.update_channel).toggle();
                self.memory.settings.update_channel = next.as_str().to_string();
                let _ = self.memory.save();
                self.say_literal(&format!("تم تغيير قناة التحديثات إلى: {}", next.label()));
            }
            MENU_UPD_AUTO => {
                self.memory.settings.auto_update_checks = !self.memory.settings.auto_update_checks;
                let _ = self.memory.save();
                if self.memory.settings.auto_update_checks {
                    SetTimer(hwnd, TIMER_UPDATE_CHECK, 6 * 3600 * 1000, None);
                } else {
                    let _ = windows::Win32::UI::WindowsAndMessaging::KillTimer(hwnd, TIMER_UPDATE_CHECK);
                }
            }
            MENU_UPD_NOTES => {
                if let UpdateCheckState::UpdateAvailable(ref m) = self.updater.state {
                    let body: Vec<u16> = format!(
                        "Version: v{} ({})\nSize: {} bytes\n\n{}\0",
                        m.version,
                        m.channel.label(),
                        m.file_size,
                        m.release_notes
                    )
                    .encode_utf16()
                    .collect();
                    let title: Vec<u16> = "Desktop Buddy — Release Notes\0".encode_utf16().collect();
                    let _ = MessageBoxW(
                        hwnd,
                        windows::core::PCWSTR(body.as_ptr()),
                        windows::core::PCWSTR(title.as_ptr()),
                        MB_OK | MB_ICONINFORMATION,
                    );
                }
            }
            MENU_UPD_INSTALL => {
                if let UpdateCheckState::UpdateAvailable(m) = self.updater.state.clone() {
                    self.updater.start_download(m);
                    self.say_literal("جاري تنزيل التحديث والتحقق منه...");
                }
            }
            MENU_UPD_LATER => {
                if let UpdateCheckState::UpdateAvailable(ref m) = self.updater.state {
                    self.updater.dismissed_version = Some(m.version.clone());
                }
            }
            MENU_REL_VIEW => {
                let summary: Vec<u16> = self.memory.relationship.format_status().encode_utf16().chain(std::iter::once(0)).collect();
                let title: Vec<u16> = "Desktop Buddy — Relationship Status\0".encode_utf16().collect();
                let _ = MessageBoxW(
                    hwnd,
                    windows::core::PCWSTR(summary.as_ptr()),
                    windows::core::PCWSTR(title.as_ptr()),
                    MB_OK | MB_ICONINFORMATION,
                );
            }
            MENU_REL_RESET => {
                let prompt: Vec<u16> = "Reset relationship history back to New Acquaintance?\0".encode_utf16().collect();
                let title: Vec<u16> = "Reset Relationship History\0".encode_utf16().collect();
                if MessageBoxW(
                    hwnd,
                    windows::core::PCWSTR(prompt.as_ptr()),
                    windows::core::PCWSTR(title.as_ptr()),
                    MB_YESNO | MB_ICONQUESTION,
                ) == IDYES
                {
                    self.memory.reset_relationship();
                    self.say_literal("رجعنا من الأول، كأننا لسه بنتعرف.");
                }
            }
            MENU_AI_VIEW_MEM => {
                let summary: Vec<u16> = self.memory.format_summary().encode_utf16().chain(std::iter::once(0)).collect();
                let title: Vec<u16> = "Desktop Buddy — Saved Preferences\0".encode_utf16().collect();
                let _ = MessageBoxW(
                    hwnd,
                    windows::core::PCWSTR(summary.as_ptr()),
                    windows::core::PCWSTR(title.as_ptr()),
                    MB_OK | MB_ICONINFORMATION,
                );
            }
            MENU_AI_CLEAR_MEM => {
                let prompt: Vec<u16> = "Clear all learned preferences and activity counts?\0".encode_utf16().collect();
                let title: Vec<u16> = "Clear Saved Preferences\0".encode_utf16().collect();
                if MessageBoxW(
                    hwnd,
                    windows::core::PCWSTR(prompt.as_ptr()),
                    windows::core::PCWSTR(title.as_ptr()),
                    MB_YESNO | MB_ICONQUESTION,
                ) == IDYES
                {
                    self.memory.clear_learned();
                    self.say_literal("تمام، مسحت الذكريات المحفوظة.");
                }
            }
            MENU_AI_TEST => {
                if !self.gemini.test_connection() {
                    self.say_literal("مفيش API key متسجل — شغّل Credential Manager أو GEMINI_API_KEY.");
                } else {
                    self.say_literal("بجرب الاتصال بـ Gemini...");
                }
            }
            MENU_EXIT => {
                self.speech_bubble.hide();
                PostQuitMessage(0);
            }
            MENU_RTL_AR => {
                self.say_literal("هو أنا بكتب كود ولا بفك شفرة؟");
            }
            MENU_RTL_EN => {
                self.say_literal("It was working five minutes ago!");
            }
            MENU_RTL_MIX => {
                self.say_literal("Wait... أنا قريت الصفحة دي مرتين ومفهمتش برضه.");
            }
            id if (MENU_MODE_BASE..MENU_MODE_BASE + 10).contains(&id) => {
                if let Some(st) = BuddyState::from_menu_id(id - MENU_MODE_BASE) {
                    self.paused = false;
                    if st == BuddyState::Walking {
                        self.manual_activity = None;
                        self.enter_state(hwnd, BuddyState::Walking, true);
                    } else {
                        self.manual_activity = Some(st);
                        self.enter_state(hwnd, st, false);
                    }
                }
            }
            _ => {}
        }
    }
}

pub unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ptr = windows::Win32::UI::WindowsAndMessaging::GetWindowLongPtrW(
        hwnd,
        windows::Win32::UI::WindowsAndMessaging::GWLP_USERDATA,
    ) as *mut BuddyApp;

    match msg {
        WM_TIMER if !ptr.is_null() => {
            let app = &mut *ptr;
            match wparam.0 {
                TIMER_ANIM => app.on_anim_tick(hwnd),
                TIMER_BLINK => {
                    if !app.paused && app.state == BuddyState::Idle && !app.is_carried {
                        app.is_blinking = true;
                        app.blink_ticks_left = app.rand_range(2, 3);
                        if !app.double_blink_pending && app.rand_f64() < 0.20 {
                            app.double_blink_pending = true;
                        }
                    }
                    app.schedule_blink(hwnd);
                }
                TIMER_WALK_DECISION => {
                    if !app.paused && app.state == BuddyState::Idle && !app.is_carried && !app.is_falling && app.fall_phase == FallPhase::None && app.manual_activity.is_none() && app.attach_hwnd.is_none() {
                        app.enter_state(hwnd, BuddyState::Walking, true);
                    } else {
                        app.schedule_walk_decision(hwnd);
                    }
                }
                TIMER_SLEEP_DECISION => {
                    if !app.paused && app.state == BuddyState::Idle && !app.is_carried && !app.is_falling && app.fall_phase == FallPhase::None && app.manual_activity.is_none() && app.attach_hwnd.is_none() && app.rand_f64() < 0.30 {
                        app.enter_state(hwnd, BuddyState::Sleeping, true);
                    } else {
                        app.schedule_sleep_decision(hwnd);
                    }
                }
                TIMER_READ_DECISION => {
                    if !app.paused && app.state == BuddyState::Idle && !app.is_carried && !app.is_falling && app.fall_phase == FallPhase::None && app.manual_activity.is_none() && app.attach_hwnd.is_none() && app.rand_f64() < 0.40 {
                        app.enter_state(hwnd, BuddyState::Reading, true);
                    } else {
                        app.schedule_read_decision(hwnd);
                    }
                }
                TIMER_CROCHET_DECISION => {
                    if !app.paused && app.state == BuddyState::Idle && !app.is_carried && !app.is_falling && app.fall_phase == FallPhase::None && app.manual_activity.is_none() && app.attach_hwnd.is_none() && app.rand_f64() < 0.35 {
                        app.enter_state(hwnd, BuddyState::Crochet, true);
                    } else {
                        app.schedule_crochet_decision(hwnd);
                    }
                }
                TIMER_POSE => app.on_pose_timer(hwnd),
                TIMER_SESSION_END => app.on_session_end(hwnd),
                TIMER_APP_DETECT => app.on_app_detect_timer(hwnd),
                TIMER_DIALOGUE => app.on_dialogue_timer(hwnd),
                TIMER_SPONTANEOUS => app.on_spontaneous_timer(hwnd),
                TIMER_CURIOSITY => app.on_curiosity_timer(hwnd),
                TIMER_UPDATE_CHECK => {
                    if app.memory.settings.auto_update_checks {
                        let ch = ReleaseChannel::from_str(&app.memory.settings.update_channel);
                        app.updater.check_now(ch);
                        // Subsequent periodic checks every 6 hours
                        SetTimer(hwnd, TIMER_UPDATE_CHECK, 6 * 3600 * 1000, None);
                    }
                }
                TIMER_SPONTANEOUS_END => {
                    let _ = windows::Win32::UI::WindowsAndMessaging::KillTimer(hwnd, TIMER_SPONTANEOUS_END);
                    app.spontaneous_override = None;
                    app.render(hwnd);
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN if !ptr.is_null() => {
            let app = &mut *ptr;
            let mut pt = POINT::default();
            let mut rc = RECT::default();
            let _ = GetCursorPos(&mut pt);
            let _ = GetWindowRect(hwnd, &mut rc);
            app.is_carried = true;
            app.is_falling = false;
            app.fall_vy = 0.0;
            app.spontaneous_override = None;
            app.pre_carry_state = if app.state == BuddyState::Walking {
                BuddyState::Idle
            } else {
                app.state
            };
            app.drag_offset_x = pt.x - rc.left;
            app.drag_offset_y = pt.y - rc.top;
            app.drag_start_x = pt.x;
            app.drag_start_y = pt.y;
            app.last_move_x = pt.x;
            app.last_move_y = pt.y;
            app.last_drag_dx = 0;
            app.last_drag_dy = 0;
            app.attach_hwnd = None;
            app.attach_edge = None;
            SetCapture(hwnd);
            app.render(hwnd);
            LRESULT(0)
        }
        WM_MOUSEMOVE if !ptr.is_null() => {
            let app = &mut *ptr;
            if app.is_carried {
                let mut pt = POINT::default();
                let _ = GetCursorPos(&mut pt);
                app.last_drag_dx = pt.x - app.last_move_x;
                app.last_drag_dy = pt.y - app.last_move_y;
                app.last_move_x = pt.x;
                app.last_move_y = pt.y;
                app.pos_x = (pt.x - app.drag_offset_x) as f64;
                app.pos_y = (pt.y - app.drag_offset_y) as f64;
                app.render(hwnd);
                if app.speech_bubble.is_visible() {
                    let (anchor, screen) = app.anchor_and_screen();
                    app.speech_bubble.reposition(anchor, screen);
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONUP if !ptr.is_null() => {
            let app = &mut *ptr;
            if app.is_carried {
                app.is_carried = false;
                let _ = ReleaseCapture();
                let mut pt = POINT::default();
                let _ = GetCursorPos(&mut pt);
                let total_move = ((pt.x - app.drag_start_x).abs() + (pt.y - app.drag_start_y).abs()) as i32;

                // Quick tap / click (< 8px movement) = playful hit!
                if total_move < 8 && app.memory.settings.physical_reactions_enabled {
                    let (ctx, revenge) = app.memory.relationship.on_hit(app.memory.settings.playful_revenge_enabled);
                    let _ = app.memory.save();
                    app.trigger_angry_from_frustration(revenge);
                    if app.angry_phase == AngryPhase::None {
                        app.spontaneous_override = Some("watch_react");
                        SetTimer(hwnd, TIMER_SPONTANEOUS_END, 1500, None);
                    }
                    app.say(ctx, true, 0);
                    app.render(hwnd);
                    return LRESULT(0);
                }

                let speed = (app.last_drag_dx as f64).hypot(app.last_drag_dy as f64);
                let hard_throw = speed >= 22.0;

                let center = POINT {
                    x: app.pos_x.round() as i32 + app.sprites.canvas_w / 2,
                    y: app.pos_y.round() as i32 + app.sprites.canvas_h / 2,
                };
                let rect = get_monitor_work_rect_at(center);
                let clamped_x = (app.pos_x.round() as i32)
                    .clamp(rect.left + SCREEN_MARGIN, rect.right - app.sprites.canvas_w - SCREEN_MARGIN);
                let ground_y = rect.bottom - app.sprites.canvas_h - 20;
                let drop_y = (app.pos_y.round() as i32).clamp(rect.top + SCREEN_MARGIN, ground_y);

                app.pos_x = clamped_x as f64;
                app.pos_y = drop_y as f64;

                let (drop_ctx, _revenge) = if app.memory.settings.physical_reactions_enabled {
                    let res = app.memory.relationship.on_carry_drop(hard_throw, app.memory.settings.playful_revenge_enabled);
                    let _ = app.memory.save();
                    res
                } else {
                    ("dropped", false)
                };

                if drop_y < ground_y - 30 {
                    app.is_falling = true;
                    app.fall_vy = if hard_throw { 8.0 } else { 2.0 };
                    app.fall_target_y = ground_y;
                    app.say(drop_ctx, true, 0);
                    app.render(hwnd);
                } else {
                    app.base_y = drop_y;
                    let restore = app.pre_carry_state;
                    app.enter_state(hwnd, restore, app.manual_activity.is_none());
                    app.say(drop_ctx, true, 0);
                }
            }
            LRESULT(0)
        }
        WM_RBUTTONUP if !ptr.is_null() => {
            let app = &mut *ptr;
            app.show_context_menu(hwnd);
            LRESULT(0)
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}
