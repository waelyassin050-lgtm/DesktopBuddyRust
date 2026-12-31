//! gemini.rs — Zero-dependency WinHTTP client for Google's Gemini API using
//! the exact requested model: `gemini-3.5-flash-lite`.
//!
//! Security guarantees:
//! - API key is NEVER hardcoded, logged, or shown in errors/UI.
//! - Reads from Windows Credential Manager (`DesktopBuddy/GeminiApiKey`), with
//!   fallback to the `GEMINI_API_KEY` environment variable.
//! - Sends the key strictly in the `x-goog-api-key` HTTP header (not the URL).
//! - Runs all network I/O on a background worker thread so the UI never freezes.
//! - Applies request timeouts, cooldowns, context caching, and strict output validation.

use std::collections::HashMap;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::{Duration, Instant};

use windows::core::{w, PCWSTR};
use windows::Win32::Networking::WinHttp::{
    WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryDataAvailable,
    WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest,
    WinHttpSetTimeouts, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE,
    WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE,
};
use windows::Win32::Security::Credentials::{
    CredFree, CredReadW, CREDENTIALW, CRED_TYPE_GENERIC,
};

use crate::memory::{is_sensitive_text, json_escape, json_unescape_at};

pub const GEMINI_MODEL: &str = "gemini-3.5-flash-lite";
pub const CRED_TARGET: &str = "DesktopBuddy/GeminiApiKey";

const DIALOGUE_COOLDOWN: Duration = Duration::from_secs(20);
const ACTIVITY_COOLDOWN: Duration = Duration::from_secs(15);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ApiStatus {
    NotConfigured,
    Disabled,
    Ready,
    Checking,
    Connected,
    RateLimited { retry_in_secs: u64 },
    QuotaExhausted,
    Offline(String),
    InvalidConfig(String),
    Error(String),
}

impl ApiStatus {
    pub fn label(&self) -> String {
        match self {
            Self::NotConfigured => "Invalid configuration (No API key)".into(),
            Self::Disabled => "Disabled".into(),
            Self::Ready => "Ready (Key configured)".into(),
            Self::Checking => "Checking...".into(),
            Self::Connected => "Connected".into(),
            Self::RateLimited { retry_in_secs } => {
                format!("Temporarily rate-limited (retry in ~{retry_in_secs}s)")
            }
            Self::QuotaExhausted => "Quota exhausted (will retry later)".into(),
            Self::Offline(_) => "Offline".into(),
            Self::InvalidConfig(msg) => format!("Invalid configuration ({msg})"),
            Self::Error(msg) => format!("Unavailable ({msg})"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ApiErrorKind {
    RateLimited { retry_after_secs: Option<u64> },
    QuotaExhausted { retry_after_secs: Option<u64> },
    InvalidConfig(String),
    Offline(String),
    ServiceUnavailable(String),
    Other(String),
}

/// Parses optional retry delay in seconds from a Gemini JSON error body (`"retryDelay": "42s"`).
pub fn parse_retry_delay_secs(body: &str) -> Option<u64> {
    let idx = body.find("\"retryDelay\"")?;
    let after = &body[idx + "\"retryDelay\"".len()..];
    let q_start = after.find('"')? + 1;
    let rest = &after[q_start..];
    let q_end = rest.find('"')?;
    let val = rest[..q_end].trim().trim_end_matches('s');
    val.split('.').next()?.parse::<u64>().ok()
}

/// Classifies HTTP status code and response body into structured Gemini error kinds.
pub fn classify_api_error(status_code: u32, body: &str) -> ApiErrorKind {
    let upper = body.to_uppercase();
    let retry_after_secs = parse_retry_delay_secs(body);

    if status_code == 401 || status_code == 403 || (status_code == 400 && upper.contains("API_KEY")) {
        return ApiErrorKind::InvalidConfig(format!("HTTP {status_code}"));
    }
    if upper.contains("RESOURCE_EXHAUSTED")
        && (upper.contains("PER DAY") || upper.contains("DAILY") || upper.contains("QUOTA"))
    {
        return ApiErrorKind::QuotaExhausted { retry_after_secs };
    }
    if status_code == 429 {
        return ApiErrorKind::RateLimited { retry_after_secs };
    }
    if upper.contains("RESOURCE_EXHAUSTED") {
        return ApiErrorKind::QuotaExhausted { retry_after_secs };
    }
    if status_code == 503 || status_code == 502 || status_code == 504 {
        return ApiErrorKind::ServiceUnavailable(format!("HTTP {status_code}"));
    }
    if status_code == 0 {
        return ApiErrorKind::Offline("Network unreachable".into());
    }
    ApiErrorKind::Other(format!("HTTP {status_code}"))
}

/// Computes exponential backoff duration in seconds, respecting any API-provided delay.
pub fn compute_backoff_secs(kind: &ApiErrorKind, attempt: u32) -> u64 {
    match kind {
        ApiErrorKind::RateLimited { retry_after_secs } => {
            if let Some(d) = retry_after_secs {
                (*d).clamp(15, 600)
            } else {
                (30u64.saturating_mul(1u64 << attempt.min(4))).min(300)
            }
        }
        ApiErrorKind::QuotaExhausted { retry_after_secs } => {
            if let Some(d) = retry_after_secs {
                (*d).clamp(60, 1800)
            } else {
                (300u64.saturating_mul(1u64 << attempt.min(2))).min(900)
            }
        }
        ApiErrorKind::ServiceUnavailable(_) => {
            (45u64.saturating_mul(1u64 << attempt.min(3))).min(300)
        }
        ApiErrorKind::Offline(_) => 60,
        ApiErrorKind::InvalidConfig(_) => 600,
        ApiErrorKind::Other(_) => 90,
    }
}

#[derive(Clone, Debug)]
pub struct DialogueContext {
    pub activity: &'static str,
    pub behavior: &'static str,
    pub app_hint: String,
    pub recent_event: &'static str,
    pub frustration: u32,
    pub relationship_stage: &'static str,
    pub memory_hint: String,
    pub recent_lines: Vec<String>,
}

pub enum GeminiRequest {
    TestConnection,
    GenerateDialogue(DialogueContext),
    ClassifyActivity {
        cache_key: String,
        proc_name: String,
        title: String,
        url_host: String,
    },
}

pub struct PetDecision {
    pub speak: bool,
    pub dialogue: Option<String>,
    pub emotion: Option<&'static str>,
    pub action: Option<&'static str>,
}

pub enum GeminiResponse {
    ConnectionResult { ok: bool, detail: String, error_kind: Option<ApiErrorKind> },
    PetDecision { activity: &'static str, decision: PetDecision },
    ActivitySuggestion { cache_key: String, activity: Option<&'static str> },
    ApiFailure { kind: ApiErrorKind },
}

/// Reads the API key from Windows Credential Manager first, falling back to
/// the `GEMINI_API_KEY` environment variable. Never logs the returned value.
pub fn load_api_key() -> Option<String> {
    if let Some(key) = read_credential_manager(CRED_TARGET) {
        if !key.trim().is_empty() {
            return Some(key.trim().to_string());
        }
    }
    if let Ok(env_key) = std::env::var("GEMINI_API_KEY") {
        let trimmed = env_key.trim().to_string();
        if !trimmed.is_empty() {
            return Some(trimmed);
        }
    }
    None
}

pub fn has_api_key() -> bool {
    load_api_key().is_some()
}

fn read_credential_manager(target: &str) -> Option<String> {
    let wide_target: Vec<u16> = target.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        let mut cred_ptr: *mut CREDENTIALW = std::ptr::null_mut();
        if CredReadW(
            PCWSTR(wide_target.as_ptr()),
            CRED_TYPE_GENERIC,
            0,
            &mut cred_ptr,
        )
        .is_err()
            || cred_ptr.is_null()
        {
            return None;
        }
        let cred = &*cred_ptr;
        let result = if !cred.CredentialBlob.is_null() && cred.CredentialBlobSize > 0 {
            let bytes =
                std::slice::from_raw_parts(cred.CredentialBlob, cred.CredentialBlobSize as usize);
            // Windows cmdkey stores UTF-16LE blobs; also accept UTF-8 blobs.
            if bytes.len() >= 2 && bytes.len() % 2 == 0 && bytes.contains(&0) {
                let u16s: Vec<u16> = bytes
                    .chunks_exact(2)
                    .map(|c| u16::from_le_bytes([c[0], c[1]]))
                    .collect();
                Some(String::from_utf16_lossy(&u16s).trim_matches('\0').to_string())
            } else {
                Some(String::from_utf8_lossy(bytes).trim_matches('\0').to_string())
            }
        } else {
            None
        };
        CredFree(cred_ptr as *const core::ffi::c_void);
        result
    }
}

/// Strips query strings and paths from URLs so private page paths are never sent to Gemini.
pub fn extract_host_only(url: &str) -> String {
    let s = url.trim().to_lowercase();
    let without_scheme = s
        .strip_prefix("https://")
        .or_else(|| s.strip_prefix("http://"))
        .unwrap_or(&s);
    without_scheme
        .split(&['/', '?', '#'][..])
        .next()
        .unwrap_or("")
        .to_string()
}

/// Extracts the first `candidates[0].content.parts[0].text` string from a Gemini JSON response.
pub fn extract_gemini_text(json: &str) -> Option<String> {
    let c_idx = json.find("\"candidates\"")?;
    let t_idx = json[c_idx..].find("\"text\"")?;
    let after_key = &json[c_idx + t_idx + "\"text\"".len()..];
    let val = after_key.trim_start().strip_prefix(':')?.trim_start();
    json_unescape_at(val, 0).map(|(s, _)| s)
}

/// Validates and cleans an AI-generated speech bubble line.
pub fn sanitize_dialogue_line(raw: &str) -> Option<String> {
    let cleaned = raw
        .lines()
        .next()
        .unwrap_or("")
        .trim()
        .trim_matches('"')
        .trim_matches('\'')
        .trim_matches('«')
        .trim_matches('»')
        .trim();
    if cleaned.is_empty() || is_sensitive_text(cleaned) {
        return None;
    }
    // Reject anything that looks like shell/code output
    if cleaned.contains("```") || cleaned.contains("http://") || cleaned.contains("https://") {
        return None;
    }
    let truncated: String = cleaned.chars().take(120).collect();
    Some(truncated)
}

/// Parses a structured pipe-delimited pet decision returned by Gemini:
/// `SPEAK|EMOTION|ACTION|DIALOGUE`
/// Rust validates every single field before the pet acts on it.
pub fn parse_pet_decision(raw: &str) -> PetDecision {
    let first_line = raw.lines().next().unwrap_or("").trim();
    let mut parts = first_line.splitn(4, '|').map(str::trim);
    let speak_tok = parts.next().unwrap_or("NO").to_lowercase();
    let emo_tok = parts.next().unwrap_or("chill").to_lowercase();
    let act_tok = parts.next().unwrap_or("none").to_lowercase();
    let dlg_raw = parts.next().unwrap_or("");

    let speak = matches!(speak_tok.as_str(), "yes" | "true" | "speak" | "1");
    let emotion = match emo_tok.as_str() {
        "happy" | "frustrated" | "surprised" | "curious" | "bored" | "chill" | "focused" => {
            Some(match emo_tok.as_str() {
                "happy" => "happy",
                "frustrated" => "frustrated",
                "surprised" => "surprised",
                "curious" => "curious",
                "bored" => "bored",
                "focused" => "focused",
                _ => "chill",
            })
        }
        _ => None,
    };
    let action = match act_tok.as_str() {
        "look_around" => Some("look_around"),
        "relax" => Some("relax"),
        "glance" => Some("glance"),
        "walk" => Some("walk"),
        _ => None,
    };
    let dialogue = if speak {
        sanitize_dialogue_line(dlg_raw)
    } else {
        None
    };

    PetDecision {
        speak: speak && dialogue.is_some(),
        dialogue,
        emotion,
        action,
    }
}

/// Returns true if `candidate` is identical or too similar (word overlap >= 60%)
/// to any line in `recent`, preventing near-duplicate AI dialogue.
pub fn is_too_similar(candidate: &str, recent: &[String]) -> bool {
    let tokenize = |s: &str| -> Vec<String> {
        s.split(|c: char| !c.is_alphanumeric())
            .filter(|w| w.chars().count() >= 2)
            .map(|w| w.to_lowercase())
            .collect()
    };
    let cand_norm = candidate.trim().to_lowercase();
    let cand_words = tokenize(candidate);
    for prev in recent {
        if prev.trim().to_lowercase() == cand_norm {
            return true;
        }
        let prev_words = tokenize(prev);
        if cand_words.is_empty() || prev_words.is_empty() {
            continue;
        }
        let shared = cand_words.iter().filter(|w| prev_words.contains(w)).count();
        let union = cand_words.len().max(prev_words.len());
        if (shared as f32) / (union as f32) >= 0.60 {
            return true;
        }
    }
    false
}

/// Maps a Gemini classification token strictly onto supported activity labels.
pub fn parse_activity_token(raw: &str) -> Option<&'static str> {
    match raw.trim().to_lowercase().split_whitespace().next().unwrap_or("") {
        "studying" => Some("studying"),
        "watching" => Some("watching"),
        "programming" => Some("programming"),
        "gaming" => Some("gaming"),
        "dancing" => Some("dancing"),
        _ => None,
    }
}

/// Sends a POST request to Gemini `generateContent` using native WinHTTP.
/// Never passes temperature/top_p/top_k (deprecated on gemini-3.5-flash-lite).
fn call_gemini_http(api_key: &str, prompt: &str) -> Result<String, ApiErrorKind> {
    let body = format!(
        "{{\"contents\":[{{\"role\":\"user\",\"parts\":[{{\"text\":\"{}\"}}]}}]}}",
        json_escape(prompt)
    );
    let body_bytes = body.as_bytes();
    let path = format!("/v1beta/models/{GEMINI_MODEL}:generateContent");
    let path_w: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
    let headers = format!("Content-Type: application/json\r\nx-goog-api-key: {api_key}\r\n");
    let headers_w: Vec<u16> = headers.encode_utf16().collect();

    unsafe {
        let session = WinHttpOpen(
            w!("DesktopBuddyRust/0.4"),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        );
        if session.is_null() {
            return Err(ApiErrorKind::Offline("WinHTTP init failed".into()));
        }
        let _ = WinHttpSetTimeouts(session, 5000, 5000, 8000, 8000);

        let connect = WinHttpConnect(session, w!("generativelanguage.googleapis.com"), 443, 0);
        if connect.is_null() {
            let _ = WinHttpCloseHandle(session);
            return Err(ApiErrorKind::Offline("Connection failed".into()));
        }

        let req = WinHttpOpenRequest(
            connect,
            w!("POST"),
            PCWSTR(path_w.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        );
        if req.is_null() {
            let _ = WinHttpCloseHandle(connect);
            let _ = WinHttpCloseHandle(session);
            return Err(ApiErrorKind::Offline("Request open failed".into()));
        }

        let send_ok = WinHttpSendRequest(
            req,
            Some(&headers_w),
            Some(body_bytes.as_ptr() as *const core::ffi::c_void),
            body_bytes.len() as u32,
            body_bytes.len() as u32,
            0,
        );
        if send_ok.is_err() || WinHttpReceiveResponse(req, std::ptr::null_mut()).is_err() {
            let _ = WinHttpCloseHandle(req);
            let _ = WinHttpCloseHandle(connect);
            let _ = WinHttpCloseHandle(session);
            return Err(ApiErrorKind::Offline("Network error".into()));
        }

        let mut status_code: u32 = 0;
        let mut status_size: u32 = std::mem::size_of::<u32>() as u32;
        let _ = WinHttpQueryHeaders(
            req,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some(&mut status_code as *mut u32 as *mut core::ffi::c_void),
            &mut status_size,
            std::ptr::null_mut(),
        );

        let mut resp_bytes: Vec<u8> = Vec::new();
        loop {
            let mut avail: u32 = 0;
            if WinHttpQueryDataAvailable(req, &mut avail).is_err() || avail == 0 {
                break;
            }
            let chunk = avail.min(8192) as usize;
            let mut buf = vec![0u8; chunk];
            let mut read: u32 = 0;
            if WinHttpReadData(req, buf.as_mut_ptr() as *mut core::ffi::c_void, chunk as u32, &mut read).is_err()
                || read == 0
            {
                break;
            }
            resp_bytes.extend_from_slice(&buf[..read as usize]);
            if resp_bytes.len() > 65_536 {
                break;
            }
        }

        let _ = WinHttpCloseHandle(req);
        let _ = WinHttpCloseHandle(connect);
        let _ = WinHttpCloseHandle(session);

        let json = String::from_utf8_lossy(&resp_bytes);
        if status_code != 200 {
            return Err(classify_api_error(status_code, &json));
        }
        extract_gemini_text(&json).ok_or_else(|| ApiErrorKind::Other("Empty API response".into()))
    }
}

pub struct GeminiClient {
    tx: Sender<GeminiRequest>,
    rx: Receiver<GeminiResponse>,
    pub status: ApiStatus,
    pub last_dialogue_req: Option<Instant>,
    pub last_activity_req: Option<Instant>,
    pub cooldown_until: Option<Instant>,
    pub consecutive_failures: u32,
    pub notified_current_outage: bool,
    activity_cache: HashMap<String, Option<&'static str>>,
}

impl GeminiClient {
    pub fn new(enabled: bool) -> Self {
        let (req_tx, req_rx) = mpsc::channel::<GeminiRequest>();
        let (resp_tx, resp_rx) = mpsc::channel::<GeminiResponse>();

        thread::spawn(move || {
            for req in req_rx {
                let Some(api_key) = load_api_key() else {
                    if let GeminiRequest::TestConnection = req {
                        let _ = resp_tx.send(GeminiResponse::ConnectionResult {
                            ok: false,
                            detail: "No API key in Credential Manager or GEMINI_API_KEY".into(),
                            error_kind: Some(ApiErrorKind::InvalidConfig("No API key".into())),
                        });
                    }
                    continue;
                };

                match req {
                    GeminiRequest::TestConnection => {
                        let res = call_gemini_http(&api_key, "Reply with exactly: OK");
                        match res {
                            Ok(_) => {
                                let _ = resp_tx.send(GeminiResponse::ConnectionResult {
                                    ok: true,
                                    detail: format!("Connected to {GEMINI_MODEL}"),
                                    error_kind: None,
                                });
                            }
                            Err(kind) => {
                                let _ = resp_tx.send(GeminiResponse::ConnectionResult {
                                    ok: false,
                                    detail: format!("{kind:?}"),
                                    error_kind: Some(kind),
                                });
                            }
                        }
                    }
                    GeminiRequest::GenerateDialogue(ctx) => {
                        let recent_s = if ctx.recent_lines.is_empty() {
                            "none".to_string()
                        } else {
                            ctx.recent_lines.join(" | ")
                        };
                        let mem_s = if ctx.memory_hint.is_empty() {
                            "none".to_string()
                        } else {
                            ctx.memory_hint.clone()
                        };
                        let app_s = if ctx.app_hint.is_empty() {
                            "unknown".to_string()
                        } else {
                            ctx.app_hint.clone()
                        };
                        let prompt = format!(
                            "You are the hidden personality brain of Desktop Buddy, a tiny mischievous, funny, sarcastic, chill pixel-art DESKTOP PET (NOT a chatbot, NOT an assistant, NO advice or Q&A). \
                             Live situation:\n\
                             - Activity: {activity}\n\
                             - Active app/site: {app_s}\n\
                             - Current pet pose/behavior: {behavior}\n\
                             - Trigger event: {event}\n\
                             - Frustration (0-100): {frust}\n\
                             - Relationship stage: {stage}\n\
                             - Memory preferences: {mem_s}\n\
                             - Lines you ALREADY said recently (do NOT repeat or paraphrase): {recent_s}\n\
                             Write a COMPLETELY NEW, original spontaneous reaction in natural casual Egyptian Arabic (العامية المصرية), optionally slipping in 1-2 natural English words when it fits. \
                             Never reuse clichés or generic phrases, never pretend to see private screen contents, never invent personal facts. \
                             Respond with EXACTLY ONE line:\n\
                             SPEAK|EMOTION|ACTION|DIALOGUE\n\
                             - SPEAK: YES or NO (pick NO ~30% of the time when silence feels more natural)\n\
                             - EMOTION: happy, frustrated, surprised, curious, bored, chill, or focused\n\
                             - ACTION: none, look_around, relax, glance, or walk\n\
                             - DIALOGUE: empty if NO, else ONE short fresh sentence (max 13 words, plain text, no quotes).",
                            activity = ctx.activity,
                            behavior = ctx.behavior,
                            event = ctx.recent_event,
                            frust = ctx.frustration,
                            stage = ctx.relationship_stage,
                        );
                        match call_gemini_http(&api_key, &prompt) {
                            Ok(raw) => {
                                let mut decision = parse_pet_decision(&raw);
                                if let Some(ref line) = decision.dialogue {
                                    if is_too_similar(line, &ctx.recent_lines) {
                                        decision.speak = false;
                                        decision.dialogue = None;
                                    }
                                }
                                let _ = resp_tx.send(GeminiResponse::PetDecision {
                                    activity: ctx.activity,
                                    decision,
                                });
                            }
                            Err(kind) => {
                                let _ = resp_tx.send(GeminiResponse::ApiFailure { kind });
                            }
                        }
                    }
                    GeminiRequest::ClassifyActivity {
                        cache_key,
                        proc_name,
                        title,
                        url_host,
                    } => {
                        let safe_title: String = title.chars().take(80).collect();
                        let prompt = format!(
                            "Classify the user's current computer activity into EXACTLY ONE word from: \
                             studying, watching, programming, gaming, dancing, none. \
                             Process: {proc_name}. Website host: {url_host}. Window title: {safe_title}. \
                             Reply with only that single lowercase word."
                        );
                        if let Ok(raw) = call_gemini_http(&api_key, &prompt) {
                            let activity = parse_activity_token(&raw);
                            let _ = resp_tx.send(GeminiResponse::ActivitySuggestion {
                                cache_key,
                                activity,
                            });
                        }
                    }
                }
            }
        });

        let status = if !enabled {
            ApiStatus::Disabled
        } else if has_api_key() {
            ApiStatus::Ready
        } else {
            ApiStatus::NotConfigured
        };

        Self {
            tx: req_tx,
            rx: resp_rx,
            status,
            last_dialogue_req: None,
            last_activity_req: None,
            cooldown_until: None,
            consecutive_failures: 0,
            notified_current_outage: false,
            activity_cache: HashMap::new(),
        }
    }

    pub fn is_in_cooldown(&self) -> bool {
        self.cooldown_until
            .map(|until| Instant::now() < until)
            .unwrap_or(false)
    }

    pub fn clear_cooldown(&mut self) {
        self.cooldown_until = None;
        self.consecutive_failures = 0;
        self.notified_current_outage = false;
    }

    fn apply_failure(&mut self, kind: ApiErrorKind) {
        let secs = compute_backoff_secs(&kind, self.consecutive_failures);
        self.consecutive_failures = self.consecutive_failures.saturating_add(1);
        self.cooldown_until = Some(Instant::now() + Duration::from_secs(secs));
        self.status = match kind {
            ApiErrorKind::RateLimited { .. } => ApiStatus::RateLimited { retry_in_secs: secs },
            ApiErrorKind::QuotaExhausted { .. } => ApiStatus::QuotaExhausted,
            ApiErrorKind::Offline(msg) => ApiStatus::Offline(msg),
            ApiErrorKind::InvalidConfig(msg) => ApiStatus::InvalidConfig(msg),
            ApiErrorKind::ServiceUnavailable(msg) | ApiErrorKind::Other(msg) => ApiStatus::Error(msg),
        };
    }

    pub fn refresh_status(&mut self, enabled: bool) {
        if !enabled {
            self.status = ApiStatus::Disabled;
        } else if !has_api_key() {
            self.status = ApiStatus::NotConfigured;
        } else if matches!(self.status, ApiStatus::Disabled | ApiStatus::NotConfigured) {
            self.status = ApiStatus::Ready;
        }
    }

    pub fn test_connection(&mut self) -> bool {
        if !has_api_key() {
            self.status = ApiStatus::NotConfigured;
            return false;
        }
        self.clear_cooldown();
        self.status = ApiStatus::Checking;
        self.tx.send(GeminiRequest::TestConnection).is_ok()
    }

    pub fn request_dialogue(&mut self, ctx: DialogueContext) -> bool {
        if !has_api_key() {
            self.status = ApiStatus::NotConfigured;
            return false;
        }
        if self.is_in_cooldown() {
            return false;
        }
        if let Some(last) = self.last_dialogue_req {
            if last.elapsed() < DIALOGUE_COOLDOWN {
                return false;
            }
        }
        self.last_dialogue_req = Some(Instant::now());
        self.tx.send(GeminiRequest::GenerateDialogue(ctx)).is_ok()
    }

    pub fn check_or_request_activity(
        &mut self,
        proc_name: &str,
        title: &str,
        url: &str,
    ) -> Option<Option<&'static str>> {
        let host = extract_host_only(url);
        let cache_key = format!("{}|{}", proc_name.to_lowercase(), host);
        if let Some(cached) = self.activity_cache.get(&cache_key) {
            return Some(*cached);
        }
        if !has_api_key() {
            return None;
        }
        if let Some(last) = self.last_activity_req {
            if last.elapsed() < ACTIVITY_COOLDOWN {
                return None;
            }
        }
        self.last_activity_req = Some(Instant::now());
        let _ = self.tx.send(GeminiRequest::ClassifyActivity {
            cache_key,
            proc_name: proc_name.to_string(),
            title: title.to_string(),
            url_host: host,
        });
        None
    }

    pub fn poll_responses(&mut self) -> Vec<GeminiResponse> {
        let mut out = Vec::new();
        while let Ok(resp) = self.rx.try_recv() {
            match &resp {
                GeminiResponse::ConnectionResult { ok, error_kind, .. } => {
                    if *ok {
                        self.clear_cooldown();
                        self.status = ApiStatus::Connected;
                    } else if let Some(kind) = error_kind.clone() {
                        self.apply_failure(kind);
                    }
                }
                GeminiResponse::ApiFailure { kind } => {
                    self.apply_failure(kind.clone());
                }
                GeminiResponse::ActivitySuggestion { cache_key, activity } => {
                    if self.activity_cache.len() > 64 {
                        self.activity_cache.clear();
                    }
                    self.activity_cache.insert(cache_key.clone(), *activity);
                }
                GeminiResponse::PetDecision { .. } => {
                    self.clear_cooldown();
                    self.status = ApiStatus::Connected;
                }
            }
            out.push(resp);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_extract_gemini_text() {
        let sample = r#"{"candidates":[{"content":{"parts":[{"text":"هو أنا بكتب كود ولا بفك شفرة؟"}]}}]}"#;
        assert_eq!(
            extract_gemini_text(sample).as_deref(),
            Some("هو أنا بكتب كود ولا بفك شفرة؟")
        );
    }

    #[test]
    fn test_extract_host_only() {
        assert_eq!(
            extract_host_only("https://bassthalk.com/userprofile/courses/1731?tok=secret"),
            "bassthalk.com"
        );
        assert_eq!(extract_host_only("youtube.com/watch?v=abc"), "youtube.com");
    }

    #[test]
    fn test_sanitize_dialogue() {
        assert_eq!(
            sanitize_dialogue_line("\"طب ما نريح شوية!\"").as_deref(),
            Some("طب ما نريح شوية!")
        );
        assert_eq!(sanitize_dialogue_line("```rm -rf /```"), None);
        assert_eq!(sanitize_dialogue_line("my password is 123"), None);
    }

    #[test]
    fn test_activity_token_parse() {
        assert_eq!(parse_activity_token("studying\n"), Some("studying"));
        assert_eq!(parse_activity_token("Programming"), Some("programming"));
        assert_eq!(parse_activity_token("none"), None);
    }

    #[test]
    fn test_quota_and_rate_limit_classification() {
        let rl = classify_api_error(429, r#"{"error":{"retryDelay":"42s"}}"#);
        assert_eq!(rl, ApiErrorKind::RateLimited { retry_after_secs: Some(42) });
        assert_eq!(compute_backoff_secs(&rl, 0), 42);

        let qe = classify_api_error(
            429,
            r#"{"error":{"status":"RESOURCE_EXHAUSTED","message":"Quota exceeded per day"}}"#,
        );
        assert_eq!(qe, ApiErrorKind::QuotaExhausted { retry_after_secs: None });
        assert!(compute_backoff_secs(&qe, 0) >= 300);

        let inv = classify_api_error(400, r#"{"error":{"message":"API_KEY_INVALID"}}"#);
        assert!(matches!(inv, ApiErrorKind::InvalidConfig(_)));

        let off = classify_api_error(0, "");
        assert!(matches!(off, ApiErrorKind::Offline(_)));
    }

    #[test]
    fn test_similarity_filter() {
        let recent = vec!["هو أنا هعرف أعمل حاجة النهارده".to_string()];
        assert!(is_too_similar("هو أنا هعرف أعمل حاجة النهارده", &recent));
        assert!(is_too_similar("أنا هعرف أعمل حاجة النهارده؟", &recent));
        assert!(!is_too_similar("ماسك في طرف النافذة بالعافية", &recent));
    }

    #[test]
    fn test_parse_pet_decision() {
        let speak = parse_pet_decision("YES|bored|relax|أنا زهقت بصراحة.");
        assert!(speak.speak);
        assert_eq!(speak.emotion, Some("bored"));
        assert_eq!(speak.action, Some("relax"));
        assert_eq!(speak.dialogue.as_deref(), Some("أنا زهقت بصراحة."));

        let quiet = parse_pet_decision("NO|focused|none|");
        assert!(!quiet.speak);
        assert_eq!(quiet.emotion, Some("focused"));
        assert_eq!(quiet.action, None);
        assert_eq!(quiet.dialogue, None);

        let blocked = parse_pet_decision("YES|chill|none|```rm -rf /```");
        assert!(!blocked.speak);
        assert_eq!(blocked.dialogue, None);
    }

    #[test]
    #[ignore]
    fn test_live_credential_and_gemini_pet_decision() {
        let key = load_api_key().expect("Key must be readable from Windows Credential Manager");
        assert!(!key.is_empty());
        println!("Credential Manager read: OK (len={})", key.len());

        // 1. Connectivity check on exact model
        let conn = call_gemini_http(&key, "Reply with exactly: OK");
        match &conn {
            Ok(text) => println!("Live connectivity ({GEMINI_MODEL}): OK -> {:?}", text.trim()),
            Err(err) => println!("Live connectivity ({GEMINI_MODEL}): FAILED -> {err:?}"),
        }
        assert!(conn.is_ok(), "Gemini live connectivity failed: {:?}", conn.err());

        // 2. Real structured PetDecision test (programming context)
        let prompt = "You are the hidden personality brain of a tiny sarcastic, funny, chill pixel-art desktop PET (NOT a chatbot, NOT an assistant). \
Current activity: programming. Memory: none. Recent lines: none. \
Respond with EXACTLY ONE line in this format:\n\
SPEAK|EMOTION|ACTION|DIALOGUE\n\
where SPEAK is YES or NO, EMOTION is one of: happy, frustrated, surprised, curious, bored, chill, focused, \
ACTION is one of: none, look_around, relax, glance, walk, and DIALOGUE is ONE short casual Egyptian Arabic phrase (max 12 words, plain text, no quotes).";
        let raw = call_gemini_http(&key, prompt).expect("PetDecision request failed");
        println!("Raw PetDecision response: {:?}", raw.trim());
        let decision = parse_pet_decision(&raw);
        println!(
            "Parsed PetDecision -> speak={} emotion={:?} action={:?} dialogue={:?}",
            decision.speak, decision.emotion, decision.action, decision.dialogue
        );
        assert!(decision.emotion.is_some() || decision.speak || !raw.trim().is_empty());

        // 3. Multi-scenario live PetDecision & memory context check
        let scenarios = [
            ("studying", "Frequent activities: studying:5 | Saved preferences: activity_duration=long"),
            ("watching", "Frequent activities: watching:3"),
            ("gaming", "Frequent activities: gaming:4"),
            ("idle", "Frequent activities: programming:6, studying:5"),
        ];
        for (act, mem_ctx) in scenarios {
            let p = format!(
                "You are the hidden personality brain of a tiny sarcastic, funny, chill pixel-art desktop PET (NOT a chatbot, NOT an assistant). \
                 Current activity: {act}. Memory: {mem_ctx}. Recent lines: none. \
                 Respond with EXACTLY ONE line in this format:\n\
                 SPEAK|EMOTION|ACTION|DIALOGUE\n\
                 where SPEAK is YES or NO (choose NO ~35% of the time), \
                 EMOTION is one of: happy, frustrated, surprised, curious, bored, chill, focused, \
                 ACTION is one of: none, look_around, relax, glance, walk, \
                 and DIALOGUE is empty if NO, otherwise ONE short casual Egyptian Arabic phrase (max 12 words, plain text, no quotes)."
            );
            let r = call_gemini_http(&key, &p).expect("Scenario request failed");
            let d = parse_pet_decision(&r);
            println!(
                "Scenario [{act}] -> raw={:?} | speak={} emotion={:?} action={:?} dialogue={:?}",
                r.trim(), d.speak, d.emotion, d.action, d.dialogue
            );
            assert!(d.emotion.is_some());
        }

        // 4. Fallback test with invalid key (must return Err without panicking)
        let bad = call_gemini_http("invalid_test_key_never_real", "ping");
        assert!(bad.is_err());
        println!("Invalid-key fallback error handled safely: {:?}", bad.err());
    }
}
