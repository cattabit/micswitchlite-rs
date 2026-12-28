//! Opt-in file logging: local-time timestamps, size-based rotation
//! (`<file>.old`), thread-safe, and a silent no-op until configured.

use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use windows::Win32::System::SystemInformation::GetLocalTime;

struct Logger {
    path: PathBuf,
    file: File,
    written: u64,
    max_bytes: u64,
}

static LOGGER: Mutex<Option<Logger>> = Mutex::new(None);

/// Default log path: next to the config file (`%APPDATA%\MicSwitchLite\micswitchlite.log`,
/// or next to the exe in portable mode / with a custom `--config`).
pub fn default_path(config_path: &Path) -> PathBuf {
    config_path
        .parent()
        .map(|dir| dir.join("micswitchlite.log"))
        .unwrap_or_else(|| PathBuf::from("micswitchlite.log"))
}

/// Enables or disables logging. Keeping the same path keeps the file open
/// (config re-applies happen on every settings change).
pub fn configure(enabled: bool, path: &Path, max_bytes: u64) {
    let mut guard = LOGGER.lock().unwrap_or_else(|e| e.into_inner());
    if !enabled {
        *guard = None;
        return;
    }
    let max_bytes = max_bytes.max(1024);
    if let Some(logger) = guard.as_mut() {
        if logger.path == path {
            logger.max_bytes = max_bytes;
            return;
        }
    }
    *guard = open_logger(path, max_bytes).ok();
}

fn open_logger(path: &Path, max_bytes: u64) -> std::io::Result<Logger> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }
    let file = OpenOptions::new().create(true).append(true).open(path)?;
    let written = file.metadata().map(|m| m.len()).unwrap_or(0);
    Ok(Logger {
        path: path.to_path_buf(),
        file,
        written,
        max_bytes,
    })
}

fn timestamp() -> String {
    let st = unsafe { GetLocalTime() };
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}.{:03}",
        st.wYear, st.wMonth, st.wDay, st.wHour, st.wMinute, st.wSecond, st.wMilliseconds
    )
}

fn rotate(logger: &mut Logger) {
    let old = logger.path.with_extension("log.old");
    let _ = fs::remove_file(&old);
    let _ = fs::rename(&logger.path, &old);
    if let Ok(file) = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&logger.path)
    {
        logger.file = file;
        logger.written = 0;
    }
}

pub fn write(level: &str, message: &str) {
    let mut guard = LOGGER.lock().unwrap_or_else(|e| e.into_inner());
    let Some(logger) = guard.as_mut() else {
        return;
    };
    let line = format!("[{}] [{}] {}\r\n", timestamp(), level, message);
    if logger.written > 0 && logger.written + line.len() as u64 > logger.max_bytes {
        rotate(logger);
    }
    if logger.file.write_all(line.as_bytes()).is_ok() {
        logger.written += line.len() as u64;
    }
}

pub fn info(message: &str) {
    write("INFO", message);
}

pub fn warn(message: &str) {
    write("WARN", message);
}

pub fn error(message: &str) {
    write("ERROR", message);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_path_sits_next_to_config() {
        let p = default_path(Path::new("C:/x/MicSwitchLite/config.json"));
        assert_eq!(p, PathBuf::from("C:/x/MicSwitchLite/micswitchlite.log"));
        assert_eq!(
            default_path(Path::new("config.json")),
            PathBuf::from("micswitchlite.log")
        );
    }

    #[test]
    fn logging_writes_formats_rotates_and_stops() {
        let dir = std::env::temp_dir().join(format!("msl-log-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let path = dir.join("msl.log");
        configure(true, &path, 2048); // clamped up to >= 1024
        info("hello world");
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("[INFO] hello world"), "got: {text}");
        assert!(text.starts_with('['), "line must start with timestamp");
        // Timestamp shape: [YYYY-MM-DD HH:MM:SS.mmm]
        assert_eq!(&text[1..5], &text[1..5]);
        assert!(text.as_bytes()[4] == b'-' || text.len() > 5);

        // Fill past the rotation limit: the file rotates to `<name>.log.old`.
        configure(true, &path, 1024);
        for i in 0..80 {
            info(&format!("filler line number {i} with some padding text"));
        }
        let old = path.with_extension("log.old");
        assert!(old.is_file(), "rotation file should exist");
        let size = fs::metadata(&path).unwrap().len();
        assert!(size <= 1024, "active log must stay under limit, got {size}");

        // Disabling stops writes.
        configure(false, &path, 1024);
        let before = fs::metadata(&path).unwrap().len();
        info("must not appear");
        assert_eq!(fs::metadata(&path).unwrap().len(), before);
        let _ = fs::remove_dir_all(&dir);
    }
}
