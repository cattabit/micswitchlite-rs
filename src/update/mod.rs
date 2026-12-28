//! Self-updater: WinHTTP client for the GitHub Releases assets
//! (`version.txt`, `micswitchlite.exe.sha256`, `micswitchlite.exe`),
//! version comparison, SHA-256 verification and in-place exe swap.

pub mod sha256;

use std::ffi::c_void;
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use windows::Win32::Foundation::GetLastError;
use windows::Win32::Networking::WinHttp::{
    WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_ACCESS_TYPE_DEFAULT_PROXY, WINHTTP_FLAG_SECURE,
    WINHTTP_OPEN_REQUEST_FLAGS, WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE,
    WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryDataAvailable,
    WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest,
    WinHttpSetTimeouts,
};
use windows::Win32::Storage::FileSystem::{MOVEFILE_REPLACE_EXISTING, MoveFileExW};
use windows::core::{PCWSTR, w};

use sha256::Sha256;

/// Update feed base URL (GitHub Releases "latest download" redirects).
pub const UPDATE_BASE_DEFAULT: &str =
    "https://github.com/cattabit/micswitchlite-rs/releases/latest/download";
pub const EXE_ASSET: &str = "micswitchlite.exe";
pub const VERSION_ASSET: &str = "version.txt";
pub const HASH_ASSET: &str = "micswitchlite.exe.sha256";

const MAX_ASSET_BYTES: usize = 64 * 1024 * 1024;
const DEFAULT_TIMEOUT_MS: i32 = 30_000;

/// Update base URL: explicit override, then `MICSWITCHLITE_UPDATE_BASE`, then
/// the compiled-in GitHub Releases URL.
pub fn base_url(override_base: Option<&str>) -> String {
    if let Some(base) = override_base {
        let trimmed = base.trim().trim_end_matches('/');
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    if let Ok(env_base) = std::env::var("MICSWITCHLITE_UPDATE_BASE") {
        let trimmed = env_base.trim().trim_end_matches('/');
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    UPDATE_BASE_DEFAULT.to_string()
}

pub fn current_version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}

// ---------------------------------------------------------------- versions

/// Parses `x`, `x.y`, `x.y.z` (optional `v` prefix, ignores `-pre`/`+meta`).
pub fn parse_version(text: &str) -> Option<(u32, u32, u32)> {
    let trimmed = text.trim();
    let body = trimmed
        .strip_prefix('v')
        .or_else(|| trimmed.strip_prefix('V'))
        .unwrap_or(trimmed);
    let core = body.split(['-', '+']).next().unwrap_or(body);
    if core.is_empty() {
        return None;
    }
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u32>().ok()?;
    let minor = match parts.next() {
        Some(part) => part.parse::<u32>().ok()?,
        None => 0,
    };
    let patch = match parts.next() {
        Some(part) => part.parse::<u32>().ok()?,
        None => 0,
    };
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch))
}

/// True when `latest` is a strictly newer version than `current`.
pub fn is_newer(latest: &str, current: &str) -> Option<bool> {
    Some(parse_version(latest)? > parse_version(current)?)
}

// ---------------------------------------------------------------- SHA parsing

/// Parses the leading hex token of a `sha256sum`-style file (32 bytes).
pub fn parse_hash_file(text: &str) -> Option<[u8; 32]> {
    let token = text.split_whitespace().next()?;
    if token.len() != 64 {
        return None;
    }
    let mut out = [0u8; 32];
    let bytes = token.as_bytes();
    for (i, byte) in out.iter_mut().enumerate() {
        let hi = hex_nibble(bytes[i * 2])?;
        let lo = hex_nibble(bytes[i * 2 + 1])?;
        *byte = (hi << 4) | lo;
    }
    Some(out)
}

fn hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

// ---------------------------------------------------------------- URL parsing

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedUrl {
    pub https: bool,
    pub host: String,
    pub port: u16,
    pub path: String,
}

/// Minimal parser: `http(s)://host[:port][/path[?query]]`.
pub fn parse_url(url: &str) -> Result<ParsedUrl, String> {
    let (scheme, rest) = url
        .split_once("://")
        .ok_or_else(|| format!("URL has no scheme: {url}"))?;
    let https = match scheme.to_ascii_lowercase().as_str() {
        "https" => true,
        "http" => false,
        other => return Err(format!("unsupported URL scheme: {other}")),
    };
    let (authority, path) = match rest.find('/') {
        Some(index) => (&rest[..index], &rest[index..]),
        None => (rest, "/"),
    };
    if authority.is_empty() {
        return Err(format!("URL has no host: {url}"));
    }
    if authority.contains('@') || authority.contains('?') || authority.contains('#') {
        return Err(format!("unsupported URL form: {url}"));
    }
    let (host, port) = match authority.rsplit_once(':') {
        Some((host, port_text)) => {
            let port = port_text
                .parse::<u16>()
                .map_err(|_| format!("bad port in URL: {url}"))?;
            (host, port)
        }
        None => (authority, if https { 443 } else { 80 }),
    };
    if host.is_empty() {
        return Err(format!("URL has no host: {url}"));
    }
    Ok(ParsedUrl {
        https,
        host: host.to_string(),
        port,
        path: path.to_string(),
    })
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

// ---------------------------------------------------------------- WinHTTP

struct Handle(*mut c_void);

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            let _ = WinHttpCloseHandle(self.0);
        }
    }
}

fn last_os_error_text(what: &str) -> String {
    let code = unsafe { GetLastError().0 };
    format!("{what} failed (win32 error {code})")
}

fn open_request(url: &str, timeout_ms: i32) -> Result<(Handle, Handle, Handle), String> {
    let parsed = parse_url(url)?;
    unsafe {
        let agent = w!("MicSwitchLite");
        let mut session_ptr = WinHttpOpen(
            agent,
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        );
        if session_ptr.is_null() {
            // Older systems have no automatic proxy mode.
            session_ptr = WinHttpOpen(
                agent,
                WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
                PCWSTR::null(),
                PCWSTR::null(),
                0,
            );
        }
        if session_ptr.is_null() {
            return Err(last_os_error_text("WinHttpOpen"));
        }
        let session = Handle(session_ptr);
        let timeout = if timeout_ms > 0 {
            timeout_ms
        } else {
            DEFAULT_TIMEOUT_MS
        };
        let _ = WinHttpSetTimeouts(session.0, timeout, timeout, timeout, timeout);
        let host_w = wide(&parsed.host);
        let connect_ptr = WinHttpConnect(session.0, PCWSTR(host_w.as_ptr()), parsed.port, 0);
        if connect_ptr.is_null() {
            return Err(last_os_error_text("WinHttpConnect"));
        }
        let connect = Handle(connect_ptr);
        let path_w = wide(&parsed.path);
        let flags = if parsed.https {
            WINHTTP_FLAG_SECURE
        } else {
            WINHTTP_OPEN_REQUEST_FLAGS(0)
        };
        let request_ptr = WinHttpOpenRequest(
            connect.0,
            w!("GET"),
            PCWSTR(path_w.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            flags,
        );
        if request_ptr.is_null() {
            return Err(last_os_error_text("WinHttpOpenRequest"));
        }
        let request = Handle(request_ptr);
        WinHttpSendRequest(request.0, None, None, 0, 0, 0)
            .map_err(|e| format!("WinHttpSendRequest failed: {e}"))?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut())
            .map_err(|e| format!("WinHttpReceiveResponse failed: {e}"))?;
        let mut status: u32 = 0;
        let mut status_len = std::mem::size_of::<u32>() as u32;
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some(&mut status as *mut u32 as *mut c_void),
            &mut status_len,
            std::ptr::null_mut(),
        )
        .map_err(|e| format!("WinHttpQueryHeaders failed: {e}"))?;
        if status != 200 {
            return Err(format!("HTTP {status} for {url}"));
        }
        Ok((session, connect, request))
    }
}

/// Reads `request` to the end, feeding each chunk to `sink`. Returns total
/// bytes read.
fn read_body<F: FnMut(&[u8])>(request: &Handle, mut sink: F) -> Result<u64, String> {
    let mut total: u64 = 0;
    loop {
        let mut available: u32 = 0;
        unsafe {
            WinHttpQueryDataAvailable(request.0, &mut available)
                .map_err(|e| format!("WinHttpQueryDataAvailable failed: {e}"))?;
        }
        if available == 0 {
            break;
        }
        let chunk_size = (available as usize).min(64 * 1024);
        let mut buf = vec![0u8; chunk_size];
        let mut read: u32 = 0;
        unsafe {
            WinHttpReadData(
                request.0,
                buf.as_mut_ptr() as *mut c_void,
                chunk_size as u32,
                &mut read,
            )
            .map_err(|e| format!("WinHttpReadData failed: {e}"))?;
        }
        if read == 0 {
            break;
        }
        total += read as u64;
        if total as usize > MAX_ASSET_BYTES {
            return Err("response is too large".into());
        }
        sink(&buf[..read as usize]);
    }
    Ok(total)
}

/// GET returning the whole body.
pub fn http_get(url: &str, timeout_ms: i32) -> Result<Vec<u8>, String> {
    let (_session, _connect, request) = open_request(url, timeout_ms)?;
    let mut body = Vec::new();
    read_body(&request, |chunk| body.extend_from_slice(chunk))?;
    Ok(body)
}

// ---------------------------------------------------------------- operations

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateStatus {
    pub current: String,
    pub latest: String,
    pub newer: bool,
}

/// Fetches `<base>/version.txt` and compares with this build.
pub fn check(base: &str, timeout_ms: i32) -> Result<UpdateStatus, String> {
    let url = format!("{base}/{VERSION_ASSET}");
    let raw = http_get(&url, timeout_ms)?;
    let text = String::from_utf8(raw).map_err(|_| "version.txt is not valid UTF-8".to_string())?;
    let latest = text.trim().lines().next().unwrap_or("").trim().to_string();
    parse_version(&latest).ok_or_else(|| format!("unexpected version format: {latest:?}"))?;
    let current = current_version();
    let newer = is_newer(&latest, &current).ok_or_else(|| "bad current version".to_string())?;
    Ok(UpdateStatus {
        current,
        latest,
        newer,
    })
}

/// Fetches `<base>/micswitchlite.exe.sha256` (sha256sum format).
pub fn fetch_expected_hash(base: &str, timeout_ms: i32) -> Result<[u8; 32], String> {
    let url = format!("{base}/{HASH_ASSET}");
    let raw = http_get(&url, timeout_ms)?;
    let text = String::from_utf8_lossy(&raw);
    parse_hash_file(&text).ok_or_else(|| format!("malformed checksum file at {url}"))
}

/// Downloads `url` to `dest`, hashing on the fly; fails on size/hash mismatch.
pub fn download_verified(
    url: &str,
    dest: &Path,
    expected: &[u8; 32],
    timeout_ms: i32,
) -> Result<u64, String> {
    let (_session, _connect, request) = open_request(url, timeout_ms)?;
    let mut file =
        File::create(dest).map_err(|e| format!("cannot create {}: {e}", dest.display()))?;
    let mut hasher = Sha256::new();
    let total = read_body(&request, |chunk| {
        hasher.update(chunk);
        let _ = file.write_all(chunk);
    })?;
    file.flush()
        .map_err(|e| format!("cannot flush {}: {e}", dest.display()))?;
    let actual = hasher.finalize();
    if &actual != expected {
        let _ = std::fs::remove_file(dest);
        return Err(format!(
            "checksum mismatch: expected {}, got {}",
            sha256::hex(expected),
            sha256::hex(&actual)
        ));
    }
    Ok(total)
}

fn path_wide(path: &Path) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    path.as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

fn move_file(from: &Path, to: &Path) -> Result<(), String> {
    let from_w = path_wide(from);
    let to_w = path_wide(to);
    unsafe {
        MoveFileExW(
            PCWSTR(from_w.as_ptr()),
            PCWSTR(to_w.as_ptr()),
            MOVEFILE_REPLACE_EXISTING,
        )
    }
    .map_err(|e| format!("cannot move {} to {}: {e}", from.display(), to.display()))
}

/// `<exe dir>/.micswitchlite.update.exe` (same volume as the exe → rename swap).
pub fn staged_path(exe: &Path) -> PathBuf {
    exe.with_file_name(".micswitchlite.update.exe")
}

/// `<exe dir>/micswitchlite.old.exe` — previous build kept until next start.
pub fn old_path(exe: &Path) -> PathBuf {
    exe.with_extension("old.exe")
}

/// Best-effort removal of the previous exe left behind after an update.
pub fn cleanup_old_exe() {
    if let Ok(exe) = std::env::current_exe() {
        let old = old_path(&exe);
        if old.exists() {
            let _ = std::fs::remove_file(old);
        }
        let staged = staged_path(&exe);
        if staged.exists() {
            let _ = std::fs::remove_file(staged);
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallReport {
    pub installed: bool,
    pub version: String,
    pub size: u64,
    pub exe: PathBuf,
    pub old_exe: PathBuf,
}

/// Checks for a newer version, downloads + verifies it and swaps the running
/// exe in place (the running image can be renamed on Windows). Returns
/// `installed = false` when up to date and `force` is false.
pub fn install(base: &str, timeout_ms: i32, force: bool) -> Result<InstallReport, String> {
    let status = check(base, timeout_ms)?;
    let exe = std::env::current_exe().map_err(|e| format!("cannot resolve current exe: {e}"))?;
    let old_exe = old_path(&exe);
    if !status.newer && !force {
        return Ok(InstallReport {
            installed: false,
            version: status.current,
            size: 0,
            exe,
            old_exe,
        });
    }
    let expected = fetch_expected_hash(base, timeout_ms)?;
    let staged = staged_path(&exe);
    let url = format!("{base}/{EXE_ASSET}");
    let size = download_verified(&url, &staged, &expected, timeout_ms)?;
    // Sanity: the download must look like a PE image.
    let mut magic = [0u8; 2];
    let looks_like_pe = File::open(&staged)
        .and_then(|mut file| file.read_exact(&mut magic))
        .is_ok()
        && &magic == b"MZ";
    if !looks_like_pe {
        let _ = std::fs::remove_file(&staged);
        return Err("downloaded file is not a Windows executable".into());
    }
    move_file(&exe, &old_exe)?;
    if let Err(error) = move_file(&staged, &exe) {
        // Roll back so the app stays runnable.
        let _ = move_file(&old_exe, &exe);
        return Err(error);
    }
    // While running this fails (image is mapped); the next start deletes it.
    let _ = std::fs::remove_file(&old_exe);
    Ok(InstallReport {
        installed: true,
        version: status.latest,
        size,
        exe,
        old_exe,
    })
}

/// Starts a fresh copy of the current exe with the same arguments.
pub fn restart_self() -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| format!("cannot resolve current exe: {e}"))?;
    let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    std::process::Command::new(exe)
        .args(args)
        .env("MICSWITCHLITE_WAIT_PARENT", std::process::id().to_string())
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("cannot restart: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_parse_and_compare() {
        assert_eq!(parse_version("1.2.3"), Some((1, 2, 3)));
        assert_eq!(parse_version(" v0.2 "), Some((0, 2, 0)));
        assert_eq!(parse_version("2"), Some((2, 0, 0)));
        assert_eq!(parse_version("1.2.3-rc1+build"), Some((1, 2, 3)));
        assert_eq!(parse_version("1.2.3.4"), None);
        assert_eq!(parse_version(""), None);
        assert_eq!(parse_version("abc"), None);
        assert_eq!(is_newer("0.2.0", "0.1.0"), Some(true));
        assert_eq!(is_newer("0.1.0", "0.1.0"), Some(false));
        assert_eq!(is_newer("0.0.9", "0.1.0"), Some(false));
        assert_eq!(is_newer("1.0.0", "0.9.9"), Some(true));
        assert_eq!(is_newer("bad", "0.1.0"), None);
    }

    #[test]
    fn urls_parse() {
        let url = parse_url(
            "https://github.com/cattabit/micswitchlite-rs/releases/latest/download/version.txt",
        )
        .unwrap();
        assert!(url.https);
        assert_eq!(url.host, "github.com");
        assert_eq!(url.port, 443);
        assert_eq!(
            url.path,
            "/cattabit/micswitchlite-rs/releases/latest/download/version.txt"
        );
        let local = parse_url("http://127.0.0.1:8791").unwrap();
        assert!(!local.https);
        assert_eq!(local.host, "127.0.0.1");
        assert_eq!(local.port, 8791);
        assert_eq!(local.path, "/");
        let http = parse_url("http://example.test/a?b=1").unwrap();
        assert_eq!(http.port, 80);
        assert_eq!(http.path, "/a?b=1");
        assert!(parse_url("ftp://x/y").is_err());
        assert!(parse_url("nope").is_err());
        assert!(parse_url("http:///x").is_err());
        assert!(parse_url("http://host:99999/").is_err());
    }

    #[test]
    fn hash_file_parsing() {
        let text =
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad  micswitchlite.exe\n";
        let parsed = parse_hash_file(text).unwrap();
        assert_eq!(
            sha256::hex(&parsed),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        // bare hex without filename also works
        assert!(
            parse_hash_file("BA7816BF8F01CFEA414140DE5DAE2223B00361A396177A9CB410FF61F20015AD")
                .is_some()
        );
        assert!(parse_hash_file("zzzz").is_none());
        assert!(parse_hash_file("abc123  file").is_none());
    }

    #[test]
    fn base_url_prefers_override_then_env_then_default() {
        assert_eq!(
            base_url(Some("http://127.0.0.1:8791/")),
            "http://127.0.0.1:8791"
        );
        match std::env::var("MICSWITCHLITE_UPDATE_BASE") {
            Ok(env_base) if !env_base.trim().is_empty() => {
                assert_eq!(base_url(None), env_base.trim().trim_end_matches('/'));
            }
            _ => assert_eq!(base_url(None), UPDATE_BASE_DEFAULT),
        }
    }

    #[test]
    fn staged_and_old_paths_live_next_to_exe() {
        let exe = Path::new("D:/app/micswitchlite.exe");
        assert_eq!(
            staged_path(exe),
            Path::new("D:/app/.micswitchlite.update.exe")
        );
        assert_eq!(old_path(exe), Path::new("D:/app/micswitchlite.old.exe"));
    }
}
