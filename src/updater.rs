//! updater.rs — GitHub Releases automatic update engine for Desktop Buddy.
//!
//! Security guarantees (preserved verbatim from Cloudflare R2 design):
//! - Real RFC 8032 Ed25519 cryptographic signature verification (`ed25519-dalek`).
//! - Pure-Rust FIPS 180-4 SHA-256 checksum & exact byte-size verification.
//! - Canonical signing payload verified identically by Rust & GitHub Actions Node.js.
//! - Strict HTTPS-only, exact GitHub repository download URL validation,
//!   path traversal blocking, Stable/Beta channel isolation, and downgrade blocking.
//! - Fails closed whenever repo config, public key, or signature is missing/invalid.
//! - Never executes unsigned updates or overwrites the running EXE directly.
//! - Never touches `%APPDATA%\DesktopBuddy\memory.json` or requires GitHub auth for friends.

use std::cmp::Ordering;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;

use ed25519_dalek::{Signature, Verifier, VerifyingKey};
use windows::core::{w, PCWSTR};
use windows::Win32::Networking::WinHttp::{
    WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryDataAvailable,
    WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest,
    WinHttpSetTimeouts, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE,
    WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE,
};

use crate::memory::json_unescape_at;

pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Configure with your PUBLIC GitHub repository owner and name once created
/// (e.g. "your-username" and "DesktopBuddy").
/// While empty, update checks report `NotConfigured` cleanly with zero network traffic.
pub const GITHUB_REPO_OWNER: &str = "waelyassin050-lgtm";
pub const GITHUB_REPO_NAME: &str = "DesktopBuddyRust";

/// Set this to your 64-char hex Ed25519 release PUBLIC key once generated.
/// Private keys MUST NEVER be placed inside the app or repository.
pub const RELEASE_ED25519_PUBLIC_KEY_HEX: &str =
    "3782426191a2fe9c3be46e2c173f78defdce90b20aadef6334875ea34ed8990a";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReleaseChannel {
    Stable,
    Beta,
}

impl ReleaseChannel {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Stable => "stable",
            Self::Beta => "beta",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Stable => "Stable",
            Self::Beta => "Beta",
        }
    }

    pub fn from_str(s: &str) -> Self {
        if s.trim().eq_ignore_ascii_case("beta") {
            Self::Beta
        } else {
            Self::Stable
        }
    }

    pub fn toggle(self) -> Self {
        match self {
            Self::Stable => Self::Beta,
            Self::Beta => Self::Stable,
        }
    }

    pub fn manifest_asset_name(self) -> &'static str {
        match self {
            Self::Stable => "manifest-stable.json",
            Self::Beta => "manifest-beta.json",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdateManifest {
    pub version: String,
    pub channel: ReleaseChannel,
    pub download_url: String,
    pub sha256: String,
    pub file_size: u64,
    pub signature_ed25519: String,
    pub published_at: String,
    pub release_notes: String,
}

impl UpdateManifest {
    /// Strict metadata check before any download/install:
    /// requires valid SemVer (no path chars), HTTPS URL, 64-hex SHA-256,
    /// non-zero file size (<= 25 MB), and 128-hex (64-byte) detached Ed25519 signature.
    pub fn is_verifiable(&self) -> bool {
        let ver_clean = self.version.trim();
        !ver_clean.contains('/')
            && !ver_clean.contains('\\')
            && !ver_clean.contains("..")
            && SemVer::parse(ver_clean).is_some()
            && self.download_url.starts_with("https://")
            && !self.download_url.contains("..")
            && self.file_size > 0
            && self.file_size <= 25 * 1024 * 1024
            && self.sha256.len() == 64
            && self.sha256.chars().all(|c| c.is_ascii_hexdigit())
            && self.signature_ed25519.len() == 128
            && self.signature_ed25519.chars().all(|c| c.is_ascii_hexdigit())
    }

    /// Canonical message string signed by GitHub Actions Node.js and verified by Rust.
    pub fn canonical_signing_payload(&self) -> String {
        format!(
            "desktop-buddy-release|{}|{}|{}|{}|{}",
            self.version,
            self.channel.as_str(),
            self.download_url,
            self.sha256.to_lowercase(),
            self.file_size
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SemVer {
    pub major: u32,
    pub minor: u32,
    pub patch: u32,
}

impl SemVer {
    pub fn parse(s: &str) -> Option<Self> {
        let trimmed = s.trim().trim_start_matches('v').split('-').next()?;
        let mut parts = trimmed.split('.');
        let major = parts.next()?.parse().ok()?;
        let minor = parts.next()?.parse().ok()?;
        let patch = parts.next()?.parse().ok()?;
        Some(Self { major, minor, patch })
    }
}

impl PartialOrd for SemVer {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for SemVer {
    fn cmp(&self, other: &Self) -> Ordering {
        (self.major, self.minor, self.patch).cmp(&(other.major, other.minor, other.patch))
    }
}

pub fn is_newer_version(remote: &str, current: &str) -> bool {
    match (SemVer::parse(remote), SemVer::parse(current)) {
        (Some(r), Some(c)) => r > c,
        _ => false,
    }
}

fn find_json_val<'a>(json: &'a str, key: &str) -> Option<&'a str> {
    let needle = format!("\"{key}\"");
    let idx = json.find(&needle)?;
    let rest = json[idx + needle.len()..].trim_start();
    rest.strip_prefix(':').map(str::trim_start)
}

fn json_str(json: &str, key: &str) -> Option<String> {
    let v = find_json_val(json, key)?;
    json_unescape_at(v, 0).map(|(s, _)| s)
}

fn json_u64(json: &str, key: &str) -> Option<u64> {
    let v = find_json_val(json, key)?;
    let digits: String = v.chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse::<u64>().ok()
}

fn json_bool(json: &str, key: &str) -> Option<bool> {
    let v = find_json_val(json, key)?;
    if v.starts_with("true") {
        Some(true)
    } else if v.starts_with("false") {
        Some(false)
    } else {
        None
    }
}

pub fn parse_manifest_json(json: &str) -> Result<UpdateManifest, String> {
    let version = json_str(json, "version").ok_or("Missing version")?;
    let channel = ReleaseChannel::from_str(&json_str(json, "channel").unwrap_or_else(|| "stable".into()));
    let download_url = json_str(json, "download_url").ok_or("Missing download_url")?;
    let sha256 = json_str(json, "sha256").ok_or("Missing sha256")?;
    let file_size = json_u64(json, "file_size").ok_or("Missing file_size")?;
    let signature_ed25519 = json_str(json, "signature_ed25519").unwrap_or_default();
    let published_at = json_str(json, "published_at").unwrap_or_default();
    let release_notes = json_str(json, "release_notes").unwrap_or_default();

    Ok(UpdateManifest {
        version,
        channel,
        download_url,
        sha256,
        file_size,
        signature_ed25519,
        published_at,
        release_notes,
    })
}

/// Splits a top-level JSON array of release objects into individual object slices
/// without pulling in a full JSON dependency.
fn split_top_level_json_objects(json: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut depth = 0usize;
    let mut in_str = false;
    let mut escaped = false;
    let mut obj_start: Option<usize> = None;

    for (i, ch) in json.char_indices() {
        if in_str {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_str = false;
            }
            continue;
        }
        match ch {
            '"' => in_str = true,
            '{' => {
                if depth == 0 {
                    obj_start = Some(i);
                }
                depth += 1;
            }
            '}' => {
                if depth > 0 {
                    depth -= 1;
                    if depth == 0 {
                        if let Some(start) = obj_start.take() {
                            out.push(&json[start..=i]);
                        }
                    }
                }
            }
            _ => {}
        }
    }
    out
}

/// Discovers the latest non-draft GitHub Release matching the requested channel
/// (`prerelease == false` for Stable, `prerelease == true` for Beta) and returns
/// the HTTPS download URL of its signed `manifest-{channel}.json` asset.
pub fn find_github_release_manifest_url(
    releases_api_json: &str,
    channel: ReleaseChannel,
    owner: &str,
    repo: &str,
) -> Result<String, String> {
    let want_prerelease = channel == ReleaseChannel::Beta;
    let want_asset = channel.manifest_asset_name();
    let expected_prefix = format!(
        "https://github.com/{}/{}/releases/download/",
        owner.trim(),
        repo.trim()
    );

    for rel in split_top_level_json_objects(releases_api_json) {
        let is_draft = json_bool(rel, "draft").unwrap_or(false);
        if is_draft {
            continue;
        }
        let is_pre = json_bool(rel, "prerelease").unwrap_or(false);
        if is_pre != want_prerelease {
            continue;
        }
        // Look inside the release's `assets` array for the matching manifest asset
        let Some(assets_val) = find_json_val(rel, "assets") else {
            continue;
        };
        for asset in split_top_level_json_objects(assets_val) {
            let name = json_str(asset, "name").unwrap_or_default();
            if name == want_asset {
                if let Some(dl) = json_str(asset, "browser_download_url") {
                    if dl.starts_with(&expected_prefix) && !dl.contains("..") {
                        return Ok(dl);
                    }
                    return Err("Manifest asset URL failed GitHub repository check".into());
                }
            }
        }
        return Err(format!(
            "Latest {} release is missing signed asset {want_asset}",
            channel.label()
        ));
    }
    Err(format!("No {} release found on GitHub", channel.label()))
}

/// Strict GitHub Releases download URL validator:
/// enforces HTTPS, exact `github.com/{owner}/{repo}/releases/download/{tag}/desktop_buddy-{version}.exe`,
/// matching channel tag convention (`-beta` for Beta, no `-beta` for Stable),
/// and blocks path traversal / query / fragment injection.
pub fn validate_github_download_url(
    download_url: &str,
    owner: &str,
    repo: &str,
    expected_channel: ReleaseChannel,
    expected_version: &str,
) -> Result<(), String> {
    if !download_url.starts_with("https://") {
        return Err("Only HTTPS GitHub Release URLs are allowed".into());
    }
    if download_url.contains("..") || download_url.contains('?') || download_url.contains('#') {
        return Err("Malicious or malformed download URL".into());
    }
    let expected_prefix = format!(
        "https://github.com/{}/{}/releases/download/",
        owner.trim(),
        repo.trim()
    );
    let Some(rest) = download_url.strip_prefix(&expected_prefix) else {
        return Err("Download URL does not match configured GitHub repository".into());
    };
    let mut parts = rest.split('/');
    let tag = parts.next().unwrap_or("");
    let file = parts.next().unwrap_or("");
    if parts.next().is_some() || tag.is_empty() {
        return Err("Unexpected GitHub Release path structure".into());
    }
    let is_beta_tag = tag.ends_with("-beta");
    if (expected_channel == ReleaseChannel::Beta) != is_beta_tag {
        return Err("Release tag channel does not match requested channel".into());
    }
    let expected_file = format!("desktop_buddy-{}.exe", expected_version.trim());
    if file != expected_file {
        return Err(format!("Unexpected release asset filename: {file}"));
    }
    Ok(())
}

/// Pure-Rust FIPS 180-4 SHA-256 (zero extra dependencies).
pub fn sha256_hex(data: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
        0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
        0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
        0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
        0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
        0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
        0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a,
        0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
    ];
    let bit_len = (data.len() as u64) * 8;
    let mut msg = data.to_vec();
    msg.push(0x80);
    while (msg.len() % 64) != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in msg.chunks_exact(64) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                chunk[i * 4],
                chunk[i * 4 + 1],
                chunk[i * 4 + 2],
                chunk[i * 4 + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }

    let mut out = String::with_capacity(64);
    for word in h {
        out.push_str(&format!("{word:08x}"));
    }
    out
}

fn decode_hex(s: &str) -> Result<Vec<u8>, String> {
    let trimmed = s.trim();
    if trimmed.len() % 2 != 0 {
        return Err("Hex string has odd length".into());
    }
    let mut out = Vec::with_capacity(trimmed.len() / 2);
    for pair in trimmed.as_bytes().chunks_exact(2) {
        let hi = (pair[0] as char).to_digit(16).ok_or("Invalid hex character")? as u8;
        let lo = (pair[1] as char).to_digit(16).ok_or("Invalid hex character")? as u8;
        out.push((hi << 4) | lo);
    }
    Ok(out)
}

/// Real RFC 8032 cryptographic Ed25519 signature verification using `ed25519-dalek`.
pub fn verify_manifest_signature_ed25519(
    manifest: &UpdateManifest,
    public_key_hex: &str,
) -> Result<(), String> {
    let pk_bytes = decode_hex(public_key_hex)
        .map_err(|_| "Ed25519 public key missing or malformed (expected 64 hex chars)".to_string())?;
    let pk_arr: [u8; 32] = pk_bytes
        .try_into()
        .map_err(|_| "Ed25519 public key must be exactly 32 bytes (64 hex chars)".to_string())?;
    let verifying_key = VerifyingKey::from_bytes(&pk_arr)
        .map_err(|_| "Invalid Ed25519 public key bytes".to_string())?;

    let sig_bytes = decode_hex(&manifest.signature_ed25519)
        .map_err(|_| "Malformed Ed25519 signature hex".to_string())?;
    let sig_arr: [u8; 64] = sig_bytes
        .try_into()
        .map_err(|_| "Ed25519 signature must be exactly 64 bytes (128 hex chars)".to_string())?;
    let signature = Signature::from_bytes(&sig_arr);

    let payload = manifest.canonical_signing_payload();
    verifying_key
        .verify(payload.as_bytes(), &signature)
        .map_err(|_| "Ed25519 signature verification FAILED (tampered or wrong key)".to_string())
}

/// Validates downloaded bytes strictly against manifest size & SHA-256 hash.
pub fn verify_downloaded_artifact(bytes: &[u8], manifest: &UpdateManifest) -> Result<(), String> {
    if !manifest.is_verifiable() {
        return Err("Manifest missing valid HTTPS URL, SHA-256, file_size, or Ed25519 signature".into());
    }
    if bytes.len() as u64 != manifest.file_size {
        return Err(format!(
            "Size mismatch: expected {} bytes, got {} bytes",
            manifest.file_size,
            bytes.len()
        ));
    }
    let actual_hash = sha256_hex(bytes);
    if !actual_hash.eq_ignore_ascii_case(&manifest.sha256) {
        return Err("SHA-256 checksum mismatch".into());
    }
    Ok(())
}

/// Safe PowerShell swap helper (PID exit wait, TOCTOU SHA-256 re-check, backup, rollback, self-delete).
pub fn build_installer_script(
    current_exe: &Path,
    staged_exe: &Path,
    backup_exe: &Path,
    expected_sha256: &str,
    pid: u32,
) -> String {
    let cur = current_exe.display().to_string().replace('\'', "''");
    let stg = staged_exe.display().to_string().replace('\'', "''");
    let bak = backup_exe.display().to_string().replace('\'', "''");
    let sha = expected_sha256.to_lowercase();
    format!(
        "$ErrorActionPreference = 'Stop'\n\
         $exited = $false\n\
         for ($i = 0; $i -lt 60; $i++) {{\n\
           if (-not (Get-Process -Id {pid} -ErrorAction SilentlyContinue)) {{ $exited = $true; break }}\n\
           Start-Sleep -Milliseconds 250\n\
         }}\n\
         if (-not $exited) {{ exit 2 }}\n\
         $actual = (Get-FileHash -Path '{stg}' -Algorithm SHA256).Hash.ToLower()\n\
         if ($actual -ne '{sha}') {{\n\
           Remove-Item -Path '{stg}' -Force -ErrorAction SilentlyContinue\n\
           exit 3\n\
         }}\n\
         try {{\n\
           if (Test-Path '{cur}') {{ Copy-Item -Path '{cur}' -Destination '{bak}' -Force }}\n\
           Copy-Item -Path '{stg}' -Destination '{cur}' -Force\n\
           Remove-Item -Path '{stg}' -Force -ErrorAction SilentlyContinue\n\
           Start-Process -FilePath '{cur}'\n\
         }} catch {{\n\
           if (Test-Path '{bak}') {{ Copy-Item -Path '{bak}' -Destination '{cur}' -Force }}\n\
           exit 1\n\
         }} finally {{\n\
           Remove-Item -Path $MyInvocation.MyCommand.Path -Force -ErrorAction SilentlyContinue\n\
         }}\n"
    )
}

pub fn stage_verified_update(bytes: &[u8], manifest: &UpdateManifest) -> Result<(PathBuf, PathBuf), String> {
    verify_downloaded_artifact(bytes, manifest)?;
    let parsed_ver = SemVer::parse(&manifest.version).ok_or("Invalid SemVer in manifest")?;
    let safe_ver = format!("{}.{}.{}", parsed_ver.major, parsed_ver.minor, parsed_ver.patch);
    let temp_dir = std::env::temp_dir().join("DesktopBuddyUpdate");
    fs::create_dir_all(&temp_dir).map_err(|e| format!("Temp dir error: {e}"))?;
    let staged_exe = temp_dir.join(format!("desktop_buddy-{safe_ver}.exe"));
    let mut f = fs::File::create(&staged_exe).map_err(|e| format!("Stage write error: {e}"))?;
    f.write_all(bytes).map_err(|e| format!("Stage write error: {e}"))?;
    let current_exe = std::env::current_exe().map_err(|e| format!("Current exe error: {e}"))?;
    let backup_exe = current_exe.with_extension("exe.bak");
    let script_path = temp_dir.join("apply_update.ps1");
    let script = build_installer_script(
        &current_exe,
        &staged_exe,
        &backup_exe,
        &manifest.sha256,
        std::process::id(),
    );
    fs::write(&script_path, script).map_err(|e| format!("Script write error: {e}"))?;
    Ok((staged_exe, script_path))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdateCheckState {
    NotConfigured,
    Checking,
    UpToDate,
    UpdateAvailable(UpdateManifest),
    Downloading { version: String, percent: u8 },
    ReadyToInstall { version: String, script_path: PathBuf },
    Rejected(String),
    Error(String),
}

impl UpdateCheckState {
    pub fn label(&self) -> String {
        match self {
            Self::NotConfigured => format!("v{CURRENT_VERSION} (GitHub repo not configured)"),
            Self::Checking => "Checking GitHub Releases...".into(),
            Self::UpToDate => format!("v{CURRENT_VERSION} (Up to date)"),
            Self::UpdateAvailable(m) => format!("Update available: v{}", m.version),
            Self::Downloading { version, percent } => format!("Downloading v{version}... {percent}%"),
            Self::ReadyToInstall { version, .. } => format!("v{version} verified & ready to install"),
            Self::Rejected(msg) => format!("Update rejected: {msg}"),
            Self::Error(msg) => format!("Update check failed: {msg}"),
        }
    }
}

enum UpdateCommand {
    Check { owner: String, repo: String, channel: ReleaseChannel },
    Download { manifest: UpdateManifest },
}

pub enum UpdateEvent {
    CheckResult(UpdateCheckState),
    Progress { version: String, percent: u8 },
    StagedReady { version: String, script_path: PathBuf },
    Failed(String),
}

fn split_https_url(url: &str) -> Result<(String, String), String> {
    let rest = url
        .strip_prefix("https://")
        .ok_or("Only HTTPS URLs are allowed")?;
    let (host, path) = match rest.find('/') {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, "/"),
    };
    if host.is_empty() {
        return Err("Empty host".into());
    }
    Ok((host.to_string(), path.to_string()))
}

fn format_github_http_error(status: u32) -> String {
    match status {
        403 | 429 => "GitHub API rate limit reached (try again later)".into(),
        404 => "GitHub repository or release not found".into(),
        500..=599 => format!("GitHub service unavailable (HTTP {status})"),
        _ => format!("HTTP {status}"),
    }
}

fn http_get_bytes(url: &str, accept: &str, on_progress: impl Fn(u8)) -> Result<Vec<u8>, String> {
    let (host, path) = split_https_url(url)?;
    let host_w: Vec<u16> = host.encode_utf16().chain(std::iter::once(0)).collect();
    let path_w: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
    let headers = format!("User-Agent: DesktopBuddyUpdater/{CURRENT_VERSION}\r\nAccept: {accept}\r\n");
    let headers_w: Vec<u16> = headers.encode_utf16().collect();

    unsafe {
        let session = WinHttpOpen(
            w!("DesktopBuddyUpdater/0.4"),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        );
        if session.is_null() {
            return Err("WinHTTP init failed".into());
        }
        let _ = WinHttpSetTimeouts(session, 5000, 5000, 10_000, 20_000);
        let connect = WinHttpConnect(session, PCWSTR(host_w.as_ptr()), 443, 0);
        if connect.is_null() {
            let _ = WinHttpCloseHandle(session);
            return Err("Connection failed".into());
        }
        let req = WinHttpOpenRequest(
            connect,
            w!("GET"),
            PCWSTR(path_w.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        );
        if req.is_null() {
            let _ = WinHttpCloseHandle(connect);
            let _ = WinHttpCloseHandle(session);
            return Err("Request open failed".into());
        }
        if WinHttpSendRequest(req, Some(&headers_w), None, 0, 0, 0).is_err()
            || WinHttpReceiveResponse(req, std::ptr::null_mut()).is_err()
        {
            let _ = WinHttpCloseHandle(req);
            let _ = WinHttpCloseHandle(connect);
            let _ = WinHttpCloseHandle(session);
            return Err("Offline or unreachable".into());
        }

        let mut status: u32 = 0;
        let mut sz: u32 = std::mem::size_of::<u32>() as u32;
        let _ = WinHttpQueryHeaders(
            req,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some(&mut status as *mut u32 as *mut core::ffi::c_void),
            &mut sz,
            std::ptr::null_mut(),
        );
        if status != 200 {
            let _ = WinHttpCloseHandle(req);
            let _ = WinHttpCloseHandle(connect);
            let _ = WinHttpCloseHandle(session);
            return Err(format_github_http_error(status));
        }

        let mut out = Vec::new();
        let mut last_pct = 0u8;
        loop {
            let mut avail: u32 = 0;
            if WinHttpQueryDataAvailable(req, &mut avail).is_err() || avail == 0 {
                break;
            }
            let chunk = avail.min(16_384) as usize;
            let mut buf = vec![0u8; chunk];
            let mut read: u32 = 0;
            if WinHttpReadData(
                req,
                buf.as_mut_ptr() as *mut core::ffi::c_void,
                chunk as u32,
                &mut read,
            )
            .is_err()
                || read == 0
            {
                break;
            }
            out.extend_from_slice(&buf[..read as usize]);
            let pct = ((out.len() as f32 / (3.0 * 1024.0 * 1024.0)) * 90.0).min(95.0) as u8;
            if pct != last_pct {
                last_pct = pct;
                on_progress(pct);
            }
            if out.len() > 25 * 1024 * 1024 {
                let _ = WinHttpCloseHandle(req);
                let _ = WinHttpCloseHandle(connect);
                let _ = WinHttpCloseHandle(session);
                return Err("Update binary exceeds 25MB limit".into());
            }
        }
        on_progress(100);

        let _ = WinHttpCloseHandle(req);
        let _ = WinHttpCloseHandle(connect);
        let _ = WinHttpCloseHandle(session);
        Ok(out)
    }
}

pub struct UpdaterClient {
    tx: Sender<UpdateCommand>,
    rx: Receiver<UpdateEvent>,
    pub state: UpdateCheckState,
    pub dismissed_version: Option<String>,
}

impl UpdaterClient {
    pub fn new() -> Self {
        let (cmd_tx, cmd_rx) = mpsc::channel::<UpdateCommand>();
        let (evt_tx, evt_rx) = mpsc::channel::<UpdateEvent>();

        thread::spawn(move || {
            for cmd in cmd_rx {
                match cmd {
                    UpdateCommand::Check { owner, repo, channel } => {
                        let api_url = format!(
                            "https://api.github.com/repos/{owner}/{repo}/releases?per_page=20"
                        );
                        let rel_bytes = match http_get_bytes(&api_url, "application/vnd.github+json", |_| {}) {
                            Ok(b) => b,
                            Err(err) => {
                                let _ = evt_tx.send(UpdateEvent::CheckResult(UpdateCheckState::Error(err)));
                                continue;
                            }
                        };
                        let rel_json = String::from_utf8_lossy(&rel_bytes);
                        let manifest_url = match find_github_release_manifest_url(
                            &rel_json,
                            channel,
                            &owner,
                            &repo,
                        ) {
                            Ok(u) => u,
                            Err(err) => {
                                let _ = evt_tx.send(UpdateEvent::CheckResult(UpdateCheckState::Error(err)));
                                continue;
                            }
                        };
                        let manifest_bytes = match http_get_bytes(&manifest_url, "application/octet-stream", |_| {}) {
                            Ok(b) => b,
                            Err(err) => {
                                let _ = evt_tx.send(UpdateEvent::CheckResult(UpdateCheckState::Error(err)));
                                continue;
                            }
                        };
                        let manifest_json = String::from_utf8_lossy(&manifest_bytes);
                        match parse_manifest_json(&manifest_json) {
                            Ok(manifest) => {
                                if manifest.channel != channel {
                                    let _ = evt_tx.send(UpdateEvent::CheckResult(
                                        UpdateCheckState::Rejected("Manifest channel mismatch".into()),
                                    ));
                                } else if !is_newer_version(&manifest.version, CURRENT_VERSION) {
                                    let _ = evt_tx.send(UpdateEvent::CheckResult(
                                        UpdateCheckState::UpToDate,
                                    ));
                                } else if !manifest.is_verifiable() {
                                    let _ = evt_tx.send(UpdateEvent::CheckResult(
                                        UpdateCheckState::Rejected("Unsigned or incomplete manifest".into()),
                                    ));
                                } else if let Err(err) = validate_github_download_url(
                                    &manifest.download_url,
                                    &owner,
                                    &repo,
                                    channel,
                                    &manifest.version,
                                ) {
                                    let _ = evt_tx.send(UpdateEvent::CheckResult(
                                        UpdateCheckState::Rejected(err),
                                    ));
                                } else if let Err(err) = verify_manifest_signature_ed25519(
                                    &manifest,
                                    RELEASE_ED25519_PUBLIC_KEY_HEX,
                                ) {
                                    let _ = evt_tx.send(UpdateEvent::CheckResult(
                                        UpdateCheckState::Rejected(err),
                                    ));
                                } else {
                                    let _ = evt_tx.send(UpdateEvent::CheckResult(
                                        UpdateCheckState::UpdateAvailable(manifest),
                                    ));
                                }
                            }
                            Err(err) => {
                                let _ = evt_tx.send(UpdateEvent::CheckResult(
                                    UpdateCheckState::Error(err),
                                ));
                            }
                        }
                    }
                    UpdateCommand::Download { manifest } => {
                        let ver = manifest.version.clone();
                        if let Err(err) = verify_manifest_signature_ed25519(
                            &manifest,
                            RELEASE_ED25519_PUBLIC_KEY_HEX,
                        ) {
                            let _ = evt_tx.send(UpdateEvent::Failed(err));
                            continue;
                        }
                        if let Err(err) = validate_github_download_url(
                            &manifest.download_url,
                            GITHUB_REPO_OWNER,
                            GITHUB_REPO_NAME,
                            manifest.channel,
                            &manifest.version,
                        ) {
                            let _ = evt_tx.send(UpdateEvent::Failed(err));
                            continue;
                        }
                        match http_get_bytes(&manifest.download_url, "application/octet-stream", |pct| {
                            let _ = evt_tx.send(UpdateEvent::Progress {
                                version: ver.clone(),
                                percent: pct,
                            });
                        }) {
                            Ok(bytes) => match stage_verified_update(&bytes, &manifest) {
                                Ok((_exe, script_path)) => {
                                    let _ = evt_tx.send(UpdateEvent::StagedReady {
                                        version: ver,
                                        script_path,
                                    });
                                }
                                Err(err) => {
                                    let _ = evt_tx.send(UpdateEvent::Failed(err));
                                }
                            },
                            Err(err) => {
                                let _ = evt_tx.send(UpdateEvent::Failed(err));
                            }
                        }
                    }
                }
            }
        });

        let state = if GITHUB_REPO_OWNER.is_empty() || GITHUB_REPO_NAME.is_empty() {
            UpdateCheckState::NotConfigured
        } else {
            UpdateCheckState::UpToDate
        };

        Self {
            tx: cmd_tx,
            rx: evt_rx,
            state,
            dismissed_version: None,
        }
    }

    pub fn check_now(&mut self, channel: ReleaseChannel) {
        if GITHUB_REPO_OWNER.is_empty() || GITHUB_REPO_NAME.is_empty() {
            self.state = UpdateCheckState::NotConfigured;
            return;
        }
        self.state = UpdateCheckState::Checking;
        let _ = self.tx.send(UpdateCommand::Check {
            owner: GITHUB_REPO_OWNER.to_string(),
            repo: GITHUB_REPO_NAME.to_string(),
            channel,
        });
    }

    pub fn start_download(&mut self, manifest: UpdateManifest) {
        self.state = UpdateCheckState::Downloading {
            version: manifest.version.clone(),
            percent: 0,
        };
        let _ = self.tx.send(UpdateCommand::Download { manifest });
    }

    pub fn poll(&mut self) -> Vec<UpdateEvent> {
        let mut out = Vec::new();
        while let Ok(evt) = self.rx.try_recv() {
            match &evt {
                UpdateEvent::CheckResult(st) => self.state = st.clone(),
                UpdateEvent::Progress { version, percent } => {
                    self.state = UpdateCheckState::Downloading {
                        version: version.clone(),
                        percent: *percent,
                    };
                }
                UpdateEvent::StagedReady { version, script_path } => {
                    self.state = UpdateCheckState::ReadyToInstall {
                        version: version.clone(),
                        script_path: script_path.clone(),
                    };
                }
                UpdateEvent::Failed(msg) => self.state = UpdateCheckState::Error(msg.clone()),
            }
            out.push(evt);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_semver_comparison() {
        assert!(is_newer_version("0.5.0", "0.4.0"));
        assert!(is_newer_version("v1.0.0", "0.9.9"));
        assert!(!is_newer_version("0.4.0", "0.4.0"));
        assert!(!is_newer_version("0.3.9", "0.4.0"));
    }

    #[test]
    fn test_github_release_discovery_and_channel_isolation() {
        let api_json = r#"[
            {
                "draft": true,
                "prerelease": false,
                "assets": [
                    {"name": "manifest-stable.json", "browser_download_url": "https://github.com/alice/DesktopBuddy/releases/download/v9.9.9/manifest-stable.json"}
                ]
            },
            {
                "draft": false,
                "prerelease": true,
                "assets": [
                    {"name": "manifest-beta.json", "browser_download_url": "https://github.com/alice/DesktopBuddy/releases/download/v0.5.0-beta/manifest-beta.json"}
                ]
            },
            {
                "draft": false,
                "prerelease": false,
                "assets": [
                    {"name": "manifest-stable.json", "browser_download_url": "https://github.com/alice/DesktopBuddy/releases/download/v0.4.1/manifest-stable.json"}
                ]
            }
        ]"#;
        // Stable skips draft AND skips beta prerelease
        assert_eq!(
            find_github_release_manifest_url(api_json, ReleaseChannel::Stable, "alice", "DesktopBuddy").unwrap(),
            "https://github.com/alice/DesktopBuddy/releases/download/v0.4.1/manifest-stable.json"
        );
        // Beta finds prerelease and never returns stable
        assert_eq!(
            find_github_release_manifest_url(api_json, ReleaseChannel::Beta, "alice", "DesktopBuddy").unwrap(),
            "https://github.com/alice/DesktopBuddy/releases/download/v0.5.0-beta/manifest-beta.json"
        );
        // Missing manifest asset fails cleanly
        let no_assets = r#"[{"draft": false, "prerelease": false, "assets": []}]"#;
        assert!(find_github_release_manifest_url(no_assets, ReleaseChannel::Stable, "alice", "DesktopBuddy").is_err());
    }

    #[test]
    fn test_github_download_url_validation() {
        assert!(validate_github_download_url(
            "https://github.com/alice/DesktopBuddy/releases/download/v0.5.0/desktop_buddy-0.5.0.exe",
            "alice", "DesktopBuddy", ReleaseChannel::Stable, "0.5.0"
        ).is_ok());
        assert!(validate_github_download_url(
            "https://github.com/alice/DesktopBuddy/releases/download/v0.5.0-beta/desktop_buddy-0.5.0.exe",
            "alice", "DesktopBuddy", ReleaseChannel::Beta, "0.5.0"
        ).is_ok());
        // Cross-repo rejected
        assert!(validate_github_download_url(
            "https://github.com/evil/DesktopBuddy/releases/download/v0.5.0/desktop_buddy-0.5.0.exe",
            "alice", "DesktopBuddy", ReleaseChannel::Stable, "0.5.0"
        ).is_err());
        // Cross-channel tag rejected
        assert!(validate_github_download_url(
            "https://github.com/alice/DesktopBuddy/releases/download/v0.5.0-beta/desktop_buddy-0.5.0.exe",
            "alice", "DesktopBuddy", ReleaseChannel::Stable, "0.5.0"
        ).is_err());
        // Traversal rejected
        assert!(validate_github_download_url(
            "https://github.com/alice/DesktopBuddy/releases/download/../v0.5.0/desktop_buddy-0.5.0.exe",
            "alice", "DesktopBuddy", ReleaseChannel::Stable, "0.5.0"
        ).is_err());
    }

    #[test]
    fn test_github_rate_limit_error_message() {
        assert!(format_github_http_error(403).contains("rate limit"));
        assert!(format_github_http_error(429).contains("rate limit"));
        assert!(format_github_http_error(404).contains("not found"));
    }

    #[test]
    fn test_unsigned_and_http_manifests_rejected() {
        let valid_sha = sha256_hex(b"hello-buddy");
        let unsigned = UpdateManifest {
            version: "0.5.0".into(),
            channel: ReleaseChannel::Stable,
            download_url: "https://github.com/alice/DesktopBuddy/releases/download/v0.5.0/desktop_buddy-0.5.0.exe".into(),
            sha256: valid_sha,
            file_size: 11,
            signature_ed25519: String::new(),
            published_at: "2026-12-31T00:00:00Z".into(),
            release_notes: "test".into(),
        };
        assert!(!unsigned.is_verifiable());
    }

    #[test]
    fn test_sha256_and_size_verification() {
        let payload = b"desktop-buddy-binary-bytes";
        let hash = sha256_hex(payload);
        let manifest = UpdateManifest {
            version: "0.5.0".into(),
            channel: ReleaseChannel::Beta,
            download_url: "https://github.com/alice/DesktopBuddy/releases/download/v0.5.0-beta/desktop_buddy-0.5.0.exe".into(),
            sha256: hash,
            file_size: payload.len() as u64,
            signature_ed25519: "a".repeat(128),
            published_at: "2026-12-31T00:00:00Z".into(),
            release_notes: "Beta build".into(),
        };
        assert!(verify_downloaded_artifact(payload, &manifest).is_ok());
        let mut tampered = payload.to_vec();
        tampered[0] ^= 0xFF;
        assert!(verify_downloaded_artifact(&tampered, &manifest).is_err());
        assert!(verify_downloaded_artifact(&payload[..5], &manifest).is_err());
    }

    #[test]
    fn test_ed25519_real_cryptographic_verification_and_node_vector() {
        use ed25519_dalek::{Signer, SigningKey};

        let sk_bytes: [u8; 32] = [7u8; 32];
        let signing_key = SigningKey::from_bytes(&sk_bytes);
        let pub_hex: String = signing_key
            .verifying_key()
            .to_bytes()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();

        let mut m = UpdateManifest {
            version: "0.5.0".into(),
            channel: ReleaseChannel::Stable,
            download_url: "https://updates.buddy.example/releases/stable/desktop_buddy-0.5.0.exe".into(),
            sha256: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad".into(),
            file_size: 750_000,
            signature_ed25519: String::new(),
            published_at: "2026-12-31T00:00:00Z".into(),
            release_notes: "Signed release".into(),
        };

        let payload = m.canonical_signing_payload();
        let sig = signing_key.sign(payload.as_bytes());
        m.signature_ed25519 = sig.to_bytes().iter().map(|b| format!("{b:02x}")).collect();

        // Valid signature passes
        assert!(verify_manifest_signature_ed25519(&m, &pub_hex).is_ok());
        // Modified manifest fails
        let mut tampered = m.clone();
        tampered.file_size = 750_001;
        assert!(verify_manifest_signature_ed25519(&tampered, &pub_hex).is_err());
        // Wrong public key fails
        let wrong_pub_hex: String = SigningKey::from_bytes(&[9u8; 32])
            .verifying_key()
            .to_bytes()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        assert!(verify_manifest_signature_ed25519(&m, &wrong_pub_hex).is_err());
        // Malformed signature fails
        let mut bad_sig = m.clone();
        bad_sig.signature_ed25519 = "zz".repeat(64);
        assert!(verify_manifest_signature_ed25519(&bad_sig, &pub_hex).is_err());
        // Missing public key fails closed
        assert!(verify_manifest_signature_ed25519(&m, "").is_err());
        // Cross-language Node.js v24 crypto.sign(null, ...) vector matches byte-for-byte
        let node_pub = "ea4a6c63e29c520abef5507b132ec5f9954776aebebe7b92421eea691446d22c";
        let node_sig = "10c07aec77d660a5d8ea313e77444e6b16b7a5b4788d525c1bcc07518da06444c97d2097dfc56b43f81109e15132bc83cc600d6dec9f43cc35265f582082cd08";
        assert_eq!(pub_hex, node_pub);
        assert_eq!(m.signature_ed25519, node_sig);
    }

    #[test]
    fn test_installer_script_includes_backup_and_rollback() {
        let script = build_installer_script(
            Path::new(r"C:\App\desktop_buddy.exe"),
            Path::new(r"C:\Temp\desktop_buddy-0.5.0.exe"),
            Path::new(r"C:\App\desktop_buddy.exe.bak"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
            4321,
        );
        assert!(script.contains("Get-FileHash"));
        assert!(script.contains("Copy-Item"));
        assert!(script.contains("catch"));
        assert!(script.contains("finally"));
        assert!(script.contains("desktop_buddy.exe.bak"));
        assert!(script.contains("4321"));
    }
}
