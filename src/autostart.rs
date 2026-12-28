//! Autostart via `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`.

use windows::Win32::Foundation::WIN32_ERROR;
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_OPTION_NON_VOLATILE, REG_SZ,
    RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
};
use windows::core::HSTRING;

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const VALUE_NAME: &str = "MicSwitchLite";

fn is_ok(error: WIN32_ERROR) -> bool {
    error.0 == 0
}

/// True when the Run value exists.
pub fn is_enabled() -> bool {
    unsafe {
        let mut key = HKEY::default();
        if !is_ok(RegOpenKeyExW(
            HKEY_CURRENT_USER,
            &HSTRING::from(RUN_KEY),
            None,
            KEY_QUERY_VALUE,
            &mut key,
        )) {
            return false;
        }
        let name = HSTRING::from(VALUE_NAME);
        let mut size: u32 = 0;
        let ok = is_ok(RegQueryValueExW(
            key,
            &name,
            None,
            None,
            None,
            Some(&mut size),
        ));
        let _ = RegCloseKey(key);
        ok && size > 0
    }
}

/// Enables or disables autostart (writes/removes the Run value pointing at the
/// current executable).
pub fn set_enabled(enabled: bool) -> Result<(), String> {
    unsafe {
        let mut key = HKEY::default();
        let err = RegCreateKeyExW(
            HKEY_CURRENT_USER,
            &HSTRING::from(RUN_KEY),
            None,
            None,
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE | KEY_QUERY_VALUE,
            None,
            &mut key,
            None,
        );
        if !is_ok(err) {
            return Err(format!("RegCreateKeyExW failed: code {}", err.0));
        }
        let name = HSTRING::from(VALUE_NAME);
        let result = if enabled {
            let exe = std::env::current_exe()
                .map_err(|e| format!("cannot resolve executable path: {e}"))?;
            let command = format!("\"{}\"", exe.display());
            let mut wide: Vec<u16> = command.encode_utf16().collect();
            wide.push(0);
            let bytes: Vec<u8> = wide.iter().flat_map(|w| w.to_le_bytes()).collect();
            let err = RegSetValueExW(key, &name, None, REG_SZ, Some(&bytes));
            if is_ok(err) {
                Ok(())
            } else {
                Err(format!("RegSetValueExW failed: code {}", err.0))
            }
        } else {
            let err = RegDeleteValueW(key, &name);
            // deleting a missing value (ERROR_FILE_NOT_FOUND = 2) is fine
            if is_ok(err) || err.0 == 2 {
                Ok(())
            } else {
                Err(format!("RegDeleteValueW failed: code {}", err.0))
            }
        };
        let _ = RegCloseKey(key);
        result
    }
}
