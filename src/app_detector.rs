//! app_detector.rs — Native Windows foreground-window, active-browser-tab URL
//! (UI Automation), and Spotify WASAPI audio-playback activity detector.
//!
//! Direct port of Python's behaviors/app_detector.py with strict priority:
//!   1. Studying    (40)
//!   2. Watching    (30)
//!   3. Programming (20)
//!   4. Gaming      (15)
//!   5. Dancing     (10)

use std::path::Path;

use windows::core::{Interface, VARIANT};
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::Media::Audio::Endpoints::IAudioMeterInformation;
use windows::Win32::Media::Audio::{
    eMultimedia, eRender, AudioSessionStateActive, IAudioSessionControl2, IAudioSessionManager2,
    IMMDeviceEnumerator, MMDeviceEnumerator,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CLSCTX_ALL, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomationValuePattern, TreeScope_Descendants,
    UIA_ControlTypePropertyId, UIA_EditControlTypeId, UIA_ValuePatternId,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId, IsWindow,
};

pub const PRIORITY_STUDYING: i32 = 40;
pub const PRIORITY_WATCHING: i32 = 30;
pub const PRIORITY_PROGRAMMING: i32 = 20;
pub const PRIORITY_GAMING: i32 = 15;
pub const PRIORITY_DANCING: i32 = 10;

const UIA_BROWSERS: &[&str] = &["chrome.exe", "msedge.exe", "brave.exe"];
const ALL_BROWSERS: &[&str] = &[
    "chrome.exe",
    "msedge.exe",
    "brave.exe",
    "firefox.exe",
    "opera.exe",
    "vivaldi.exe",
    "arc.exe",
];

const STUDY_DOMAINS: &[&str] = &["bassthalk.com", "mosalah-team.com", "codingwithghonaim.com"];
const STUDY_BROWSER_TITLES: &[&str] = &["بسطتهالك", "coding with ghoneim", "ghoneim hub"];

const WATCH_PROCS: &[&str] = &["mody anime.exe", "modyanime.exe", "mody-anime.exe"];
const WATCH_TITLES: &[&str] = &["mody anime"];

const PROG_PROCS: &[&str] = &[
    "antigravity ide.exe",
    "antigravity.exe",
    "agy.exe",
    "code.exe",
    "code - insiders.exe",
    "chatgpt.exe",
    "chatgpt classic.exe",
    "claude.exe",
    "opencode.exe",
];
const PROG_DOMAINS: &[&str] = &[
    "chatgpt.com",
    "chat.openai.com",
    "claude.ai",
    "qureo.com",
    "qureo.education",
];
const PROG_TITLES: &[&str] = &[
    "antigravity",
    "visual studio code",
    "claude code",
    "claude-code",
    "opencode",
];
const PROG_BROWSER_TITLES: &[&str] = &[
    "chatgpt",
    "claude",
    "claude code",
    "opencode",
    "qureo",
    "كيريو",
];

const GAMING_PROCS: &[&str] = &["steam.exe", "steamwebhelper.exe"];
const CHESS_PLAY_PATHS: &[&str] = &["/play", "/game", "/live", "/daily"];

const YOUTUBE_DOMAINS: &[&str] = &["youtube.com", "youtu.be", "m.youtube.com"];
const YOUTUBE_MUSIC_DOMAINS: &[&str] = &["music.youtube.com"];
const YOUTUBE_SONG_KEYWORDS: &[&str] = &[
    "official music video",
    "official video",
    "official audio",
    "lyric video",
    "lyrics",
    "music video",
    "(audio)",
    "[audio]",
    "ft.",
    "feat.",
    "remix",
    "full song",
    "مهرجان",
    "اغنية",
    "أغنية",
    "كليب",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DetectedActivity {
    Studying,
    Watching,
    Programming,
    Gaming,
    Dancing,
}

impl DetectedActivity {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Studying => "studying",
            Self::Watching => "watching",
            Self::Programming => "programming",
            Self::Gaming => "gaming",
            Self::Dancing => "dancing",
        }
    }
}

pub fn extract_domain_and_path(raw_url: &str) -> (String, String) {
    let raw = raw_url.trim().to_ascii_lowercase();
    if raw.is_empty() || raw.contains(' ') {
        return (String::new(), String::new());
    }
    let without_scheme = if let Some(idx) = raw.find("://") {
        &raw[idx + 3..]
    } else {
        raw.as_str()
    };
    let (host_part, path_part) = match without_scheme.find('/') {
        Some(idx) => (&without_scheme[..idx], &without_scheme[idx..]),
        None => (without_scheme, ""),
    };
    // Strip port or query from host
    let host_no_query = host_part.split(['?', '#']).next().unwrap_or("");
    let host_no_port = host_no_query.split(':').next().unwrap_or("");
    let host = host_no_port.strip_prefix("www.").unwrap_or(host_no_port);
    let path = path_part.split(['?', '#']).next().unwrap_or("");
    (host.to_string(), path.to_string())
}

fn domain_matches(domain: &str, allowed: &[&str]) -> bool {
    if domain.is_empty() {
        return false;
    }
    allowed
        .iter()
        .any(|&target| domain == target || domain.ends_with(&format!(".{target}")))
}

fn is_youtube_song(title_lower: &str, domain: &str) -> bool {
    if domain_matches(domain, YOUTUBE_MUSIC_DOMAINS) {
        return true;
    }
    YOUTUBE_SONG_KEYWORDS.iter().any(|&kw| title_lower.contains(kw))
}

pub fn match_activity(
    process_name: &str,
    window_title: &str,
    browser_url: &str,
    spotify_playing: bool,
) -> Option<DetectedActivity> {
    let proc = process_name.trim().to_lowercase();
    let title = window_title.trim().to_lowercase();
    let (domain, path) = extract_domain_and_path(browser_url);

    // Ignore Desktop Buddy's own window
    if (proc == "desktop_buddy.exe" || proc == "python.exe" || proc == "pythonw.exe")
        && title.contains("desktop buddy")
    {
        return None;
    }

    let is_browser = ALL_BROWSERS.iter().any(|&b| b == proc);
    let mut best: Option<(i32, DetectedActivity)> = None;
    let mut push = |prio: i32, act: DetectedActivity| {
        if best.map_or(true, |(bp, _)| prio > bp) {
            best = Some((prio, act));
        }
    };

    if is_browser {
        if domain_matches(&domain, STUDY_DOMAINS)
            || (domain.is_empty() && STUDY_BROWSER_TITLES.iter().any(|&kw| title.contains(kw)))
        {
            push(PRIORITY_STUDYING, DetectedActivity::Studying);
        }

        if domain_matches(&domain, PROG_DOMAINS)
            || (domain.is_empty() && PROG_BROWSER_TITLES.iter().any(|&kw| title.contains(kw)))
        {
            push(PRIORITY_PROGRAMMING, DetectedActivity::Programming);
        }

        if domain_matches(&domain, YOUTUBE_MUSIC_DOMAINS) {
            push(PRIORITY_DANCING, DetectedActivity::Dancing);
        } else if domain_matches(&domain, YOUTUBE_DOMAINS)
            || (domain.is_empty() && title.contains(" - youtube"))
        {
            if is_youtube_song(&title, &domain) {
                push(PRIORITY_DANCING, DetectedActivity::Dancing);
            } else {
                push(PRIORITY_WATCHING, DetectedActivity::Watching);
            }
        }

        if domain_matches(&domain, &["chess.com"]) {
            if CHESS_PLAY_PATHS.iter().any(|&p| path.starts_with(p)) {
                push(PRIORITY_GAMING, DetectedActivity::Gaming);
            }
        } else if domain.is_empty() && title.contains("play chess") && title.contains("chess.com") {
            push(PRIORITY_GAMING, DetectedActivity::Gaming);
        }
    } else {
        if WATCH_PROCS.iter().any(|&p| p == proc)
            || WATCH_TITLES.iter().any(|&kw| title.contains(kw))
        {
            push(PRIORITY_WATCHING, DetectedActivity::Watching);
        }
        if PROG_PROCS.iter().any(|&p| p == proc)
            || PROG_TITLES.iter().any(|&kw| title.contains(kw))
        {
            push(PRIORITY_PROGRAMMING, DetectedActivity::Programming);
        }
        if GAMING_PROCS.iter().any(|&p| p == proc) {
            push(PRIORITY_GAMING, DetectedActivity::Gaming);
        }
    }

    if spotify_playing {
        push(PRIORITY_DANCING, DetectedActivity::Dancing);
    }

    best.map(|(_, act)| act)
}

fn process_name_for_pid(pid: u32) -> String {
    if pid == 0 {
        return String::new();
    }
    unsafe {
        let Ok(handle) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return String::new();
        };
        let mut buf = [0u16; 512];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            windows::core::PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
        .is_ok();
        let _ = CloseHandle(handle);
        if ok && len > 0 {
            let full = String::from_utf16_lossy(&buf[..len as usize]);
            return Path::new(&full)
                .file_name()
                .map(|s| s.to_string_lossy().to_lowercase())
                .unwrap_or_default();
        }
    }
    String::new()
}

pub fn get_browser_url_via_uia(hwnd: windows::Win32::Foundation::HWND) -> String {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let Ok(uia): Result<IUIAutomation, _> =
            CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)
        else {
            return String::new();
        };
        let Ok(el) = uia.ElementFromHandle(hwnd) else {
            return String::new();
        };
        let cond_val = VARIANT::from(UIA_EditControlTypeId.0);
        let Ok(cond) = uia.CreatePropertyCondition(UIA_ControlTypePropertyId, &cond_val) else {
            return String::new();
        };
        let Ok(edits) = el.FindAll(TreeScope_Descendants, &cond) else {
            return String::new();
        };
        let count = edits.Length().unwrap_or(0);
        let mut fallback = String::new();

        for i in 0..count {
            let Ok(ed) = edits.GetElement(i) else {
                continue;
            };
            let name = ed
                .CurrentName()
                .map(|b| b.to_string().to_lowercase())
                .unwrap_or_default();
            let Ok(pat) = ed.GetCurrentPattern(UIA_ValuePatternId) else {
                continue;
            };
            let Ok(vp) = pat.cast::<IUIAutomationValuePattern>() else {
                continue;
            };
            let Ok(val_bstr) = vp.CurrentValue() else {
                continue;
            };
            let val = val_bstr.to_string().trim().to_string();
            if val.is_empty() {
                continue;
            }
            if name.contains("address")
                || name.contains("omnibox")
                || name.contains("بحث")
                || name.contains("عنوان")
            {
                return val;
            }
            if fallback.is_empty() && val.contains('.') && !val.contains(' ') {
                fallback = val;
            }
        }
        fallback
    }
}

pub fn is_spotify_playing_audio() -> bool {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let Ok(enumerator): Result<IMMDeviceEnumerator, _> =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
        else {
            return false;
        };
        let Ok(device) = enumerator.GetDefaultAudioEndpoint(eRender, eMultimedia) else {
            return false;
        };
        let Ok(mgr) = device.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) else {
            return false;
        };
        let Ok(sessions) = mgr.GetSessionEnumerator() else {
            return false;
        };
        let count = sessions.GetCount().unwrap_or(0);
        for i in 0..count {
            let Ok(ctrl) = sessions.GetSession(i) else {
                continue;
            };
            let Ok(state) = ctrl.GetState() else {
                continue;
            };
            if state != AudioSessionStateActive {
                continue;
            }
            let Ok(ctrl2) = ctrl.cast::<IAudioSessionControl2>() else {
                continue;
            };
            let pid = ctrl2.GetProcessId().unwrap_or(0);
            if process_name_for_pid(pid) != "spotify.exe" {
                continue;
            }
            if let Ok(meter) = ctrl.cast::<IAudioMeterInformation>() {
                if meter.GetPeakValue().unwrap_or(0.0) > 0.001 {
                    return true;
                }
            }
        }
        false
    }
}

pub fn get_foreground_window_info() -> (String, String, String) {
    use std::cell::RefCell;
    use std::time::{Duration, Instant};

    thread_local! {
        static CACHE: RefCell<Option<(usize, String, String, String, Instant)>> = const { RefCell::new(None) };
    }

    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.0.is_null() || !IsWindow(hwnd).as_bool() {
            return (String::new(), String::new(), String::new());
        }
        let hwnd_key = hwnd.0 as usize;
        let len = GetWindowTextLengthW(hwnd);
        let title = if len > 0 {
            let mut buf = vec![0u16; (len + 1) as usize];
            let read = GetWindowTextW(hwnd, &mut buf);
            String::from_utf16_lossy(&buf[..read as usize])
        } else {
            String::new()
        };

        // Fast-path cache: skip expensive UI Automation tree scan when HWND + title
        // are unchanged within the 6s refresh window.
        let cached = CACHE.with(|c| {
            let borrow = c.borrow();
            if let Some((c_hwnd, ref c_title, ref c_proc, ref c_url, ts)) = *borrow {
                if c_hwnd == hwnd_key && *c_title == title && ts.elapsed() < Duration::from_secs(6) {
                    return Some((c_proc.clone(), c_title.clone(), c_url.clone()));
                }
            }
            None
        });
        if let Some(hit) = cached {
            return hit;
        }

        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        let proc = process_name_for_pid(pid);
        let url = if UIA_BROWSERS.iter().any(|&b| b == proc) {
            get_browser_url_via_uia(hwnd)
        } else {
            String::new()
        };

        CACHE.with(|c| {
            *c.borrow_mut() = Some((hwnd_key, title.clone(), proc.clone(), url.clone(), Instant::now()));
        });
        (proc, title, url)
    }
}

pub struct ActivityMonitor {
    enter_threshold: u32,
    exit_threshold: u32,
    pub current: Option<DetectedActivity>,
    candidate: Option<DetectedActivity>,
    candidate_count: u32,
    exit_count: u32,
}

impl ActivityMonitor {
    pub fn new(enter_threshold: u32, exit_threshold: u32) -> Self {
        Self {
            enter_threshold,
            exit_threshold,
            current: None,
            candidate: None,
            candidate_count: 0,
            exit_count: 0,
        }
    }

    pub fn reset(&mut self) {
        self.current = None;
        self.candidate = None;
        self.candidate_count = 0;
        self.exit_count = 0;
    }

    pub fn poll_live(&mut self) -> Option<DetectedActivity> {
        let (proc, title, url) = get_foreground_window_info();
        let spotify = is_spotify_playing_audio();
        let detected = match_activity(&proc, &title, &url, spotify);
        self.update_with(detected)
    }

    pub fn update_with(&mut self, detected: Option<DetectedActivity>) -> Option<DetectedActivity> {
        match self.current {
            None => {
                if let Some(d) = detected {
                    if self.candidate == Some(d) {
                        self.candidate_count += 1;
                    } else {
                        self.candidate = Some(d);
                        self.candidate_count = 1;
                    }
                    if self.candidate_count >= self.enter_threshold {
                        self.current = Some(d);
                        self.candidate = None;
                        self.candidate_count = 0;
                        self.exit_count = 0;
                    }
                } else {
                    self.candidate = None;
                    self.candidate_count = 0;
                }
            }
            Some(cur) => {
                if detected == Some(cur) {
                    self.exit_count = 0;
                    self.candidate = None;
                    self.candidate_count = 0;
                } else if let Some(d) = detected {
                    if self.candidate == Some(d) {
                        self.candidate_count += 1;
                    } else {
                        self.candidate = Some(d);
                        self.candidate_count = 1;
                    }
                    if self.candidate_count >= self.enter_threshold {
                        self.current = Some(d);
                        self.candidate = None;
                        self.candidate_count = 0;
                        self.exit_count = 0;
                    }
                } else {
                    self.exit_count += 1;
                    if self.exit_count >= self.exit_threshold {
                        self.current = None;
                        self.exit_count = 0;
                    }
                }
            }
        }
        self.current
    }
}

/// Confidence score (0.0..=1.0) for the detected activity signal so weak
/// heuristics never override genuine evidence.
pub fn activity_confidence(
    activity: DetectedActivity,
    proc_name: &str,
    url: &str,
    spotify_active_audio: bool,
) -> f32 {
    let p = proc_name.trim().to_lowercase();
    let u = url.trim().to_lowercase();
    match activity {
        DetectedActivity::Studying if STUDY_DOMAINS.iter().any(|&d| u.contains(d)) => 0.95,
        DetectedActivity::Studying => 0.72,
        DetectedActivity::Watching if WATCH_PROCS.iter().any(|&w| w == p) => 0.95,
        DetectedActivity::Watching if YOUTUBE_DOMAINS.iter().any(|&d| u.contains(d)) => 0.88,
        DetectedActivity::Watching => 0.68,
        DetectedActivity::Programming if PROG_PROCS.iter().any(|&pr| pr == p) => 0.96,
        DetectedActivity::Programming if PROG_DOMAINS.iter().any(|&d| u.contains(d)) => 0.92,
        DetectedActivity::Programming => 0.70,
        DetectedActivity::Gaming if GAMING_PROCS.iter().any(|&g| g == p) => 0.94,
        DetectedActivity::Gaming
            if u.contains("chess.com") && CHESS_PLAY_PATHS.iter().any(|&cp| u.contains(cp)) =>
        {
            0.90
        }
        DetectedActivity::Gaming => 0.60,
        DetectedActivity::Dancing if spotify_active_audio => 0.95,
        DetectedActivity::Dancing if YOUTUBE_MUSIC_DOMAINS.iter().any(|&d| u.contains(d)) => 0.92,
        DetectedActivity::Dancing => 0.75,
    }
}

/// Optional granular content tag classifier using ONLY local metadata
/// (process name, window title, host/path). Called only when the user
/// explicitly enables Content Understanding in Privacy Settings.
pub fn classify_content_tag(proc_name: &str, title: &str, url: &str) -> Option<&'static str> {
    let p = proc_name.trim().to_lowercase();
    let t = title.trim().to_lowercase();
    let u = url.trim().to_lowercase();

    if WATCH_PROCS.iter().any(|&w| w == p)
        || t.contains("mody anime")
        || t.contains("anime")
        || t.contains("أنمي")
    {
        return Some("anime");
    }
    if u.contains("chess.com") {
        if t.contains("lesson")
            || t.contains("puzzle")
            || u.contains("/lessons")
            || u.contains("/learn")
        {
            return Some("chess_lesson");
        }
        if CHESS_PLAY_PATHS.iter().any(|&cp| u.contains(cp)) {
            return Some("chess_game");
        }
    }
    if YOUTUBE_MUSIC_DOMAINS.iter().any(|&d| u.contains(d))
        || (YOUTUBE_DOMAINS.iter().any(|&d| u.contains(d))
            && YOUTUBE_SONG_KEYWORDS.iter().any(|&k| t.contains(k)))
    {
        return Some("music_video");
    }
    if YOUTUBE_DOMAINS.iter().any(|&d| u.contains(d)) {
        const PROG_TUT: &[&str] = &[
            "tutorial",
            "course",
            "crash course",
            "rust",
            "python",
            "javascript",
            "coding",
            "programming",
            "برمجة",
            "كورس",
            "شرح",
        ];
        if PROG_TUT.iter().any(|&k| t.contains(k)) {
            return Some("programming_tutorial");
        }
        if t.contains("movie") || t.contains("film") || t.contains("فيلم") {
            return Some("movie");
        }
        return Some("entertainment");
    }
    if STUDY_DOMAINS.iter().any(|&d| u.contains(d))
        || STUDY_BROWSER_TITLES.iter().any(|&k| t.contains(k))
    {
        return Some("educational");
    }
    if ALL_BROWSERS.iter().any(|&b| b == p) && !u.is_empty() {
        return Some("casual_browsing");
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_priorities_and_rules() {
        // Studying (40)
        assert_eq!(
            match_activity("chrome.exe", "Lesson", "bassthalk.com/userprofile/courses/course/1731", true),
            Some(DetectedActivity::Studying)
        );
        assert_eq!(
            match_activity("msedge.exe", "Hub", "https://hub.codingwithghonaim.com/lesson/2", false),
            Some(DetectedActivity::Studying)
        );
        assert_eq!(
            match_activity("chrome.exe", "bassthalk - Google Search", "google.com/search?q=bassthalk", false),
            None
        );
        // Watching (30)
        assert_eq!(
            match_activity("chrome.exe", "Python Tutorial - YouTube", "youtube.com/watch?v=123", true),
            Some(DetectedActivity::Watching)
        );
        // Programming (20)
        assert_eq!(
            match_activity("Code.exe", "main.rs - Visual Studio Code", "", true),
            Some(DetectedActivity::Programming)
        );
        assert_eq!(
            match_activity("chrome.exe", "QUREO", "qureo.com/learn", false),
            Some(DetectedActivity::Programming)
        );
        // Gaming (15)
        assert_eq!(
            match_activity("chrome.exe", "Play Chess", "chess.com/play/online", true),
            Some(DetectedActivity::Gaming)
        );
        assert_eq!(
            match_activity("chrome.exe", "Chess News", "chess.com/news", false),
            None
        );
        // Dancing (10)
        assert_eq!(
            match_activity("notepad.exe", "notes.txt", "", true),
            Some(DetectedActivity::Dancing)
        );
        assert_eq!(
            match_activity("chrome.exe", "Artist - Song (Official Music Video)", "youtube.com/watch?v=456", false),
            Some(DetectedActivity::Dancing)
        );
    }

    #[test]
    fn test_debounce() {
        let mut m = ActivityMonitor::new(2, 3);
        assert_eq!(m.update_with(Some(DetectedActivity::Studying)), None);
        assert_eq!(m.update_with(Some(DetectedActivity::Studying)), Some(DetectedActivity::Studying));
        assert_eq!(m.update_with(None), Some(DetectedActivity::Studying));
        assert_eq!(m.update_with(None), Some(DetectedActivity::Studying));
        assert_eq!(m.update_with(None), None);
    }

    #[test]
    fn test_compliments_never_trigger_gaming() {
        // Compliments, ordinary desktop apps, and casual text must NEVER classify as Gaming
        assert_eq!(match_activity("notepad.exe", "Good job buddy!", "", false), None);
        assert_eq!(match_activity("explorer.exe", "Desktop", "", false), None);
        assert_eq!(match_activity("chrome.exe", "chess tips - Google Search", "google.com/search?q=chess", false), None);
        assert_eq!(match_activity("chrome.exe", "You are awesome!", "", false), None);
        assert_eq!(match_activity("Code.exe", "buddy.rs - Visual Studio Code", "", false), Some(DetectedActivity::Programming));
        // Real gaming evidence MUST still classify as Gaming
        assert_eq!(match_activity("steam.exe", "Steam", "", false), Some(DetectedActivity::Gaming));
        assert_eq!(match_activity("chrome.exe", "Play Live Chess", "chess.com/play/online", false), Some(DetectedActivity::Gaming));
    }

    #[test]
    fn test_content_tag_classification() {
        assert_eq!(
            classify_content_tag("chrome.exe", "Rust Crash Course - YouTube", "youtube.com/watch?v=1"),
            Some("programming_tutorial")
        );
        assert_eq!(
            classify_content_tag("chrome.exe", "Artist - Track (Official Music Video)", "youtube.com/watch?v=2"),
            Some("music_video")
        );
        assert_eq!(
            classify_content_tag("chrome.exe", "Chess Lesson: Forks", "chess.com/lessons/1"),
            Some("chess_lesson")
        );
        assert_eq!(
            classify_content_tag("chrome.exe", "Play Live Chess", "chess.com/play/online"),
            Some("chess_game")
        );
        assert_eq!(
            classify_content_tag("Mody Anime.exe", "Episode 5", ""),
            Some("anime")
        );
        assert_eq!(
            classify_content_tag("chrome.exe", "Funny Cat Video - YouTube", "youtube.com/watch?v=3"),
            Some("entertainment")
        );
    }
}
