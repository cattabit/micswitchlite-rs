//! Embeds the application icon and version info into the executable.
//!
//! The .rc file is generated into OUT_DIR so the version stays in sync with
//! Cargo.toml; the icon is copied next to it because both rc.exe and windres
//! resolve relative paths against the .rc file's directory.
//!
//! GNU toolchains: `windres --no-preprocess` is called directly (windres'
//! default preprocessing tries to spawn `gcc`, which is not on PATH when the
//! build script runs under cargo). MSVC toolchains: `embed-resource` locates
//! rc.exe in the Windows SDK.

use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::Command;

const MANIFEST: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <assemblyIdentity type="win32" name="MicSwitchLite" version="@VERSION@" processorArchitecture="*"/>
  <description>MicSwitchLite</description>
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3">
    <security>
      <requestedPrivileges>
        <requestedExecutionLevel level="asInvoker" uiAccess="false"/>
      </requestedPrivileges>
    </security>
  </trustInfo>
  <dependency>
    <dependentAssembly>
      <assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls" version="6.0.0.0" processorArchitecture="*" publicKeyToken="6595b64144ccf1df" language="*"/>
    </dependentAssembly>
  </dependency>
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1">
    <application>
      <supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/>
      <supportedOS Id="{1f676c76-80e1-4239-95bb-83d0f6d0da78}"/>
      <supportedOS Id="{4a2f28e3-53b9-4441-ba9c-d69d4a4a6e38}"/>
      <supportedOS Id="{35138b9a-5d96-4fbd-8e2d-a2440225f93a}"/>
      <supportedOS Id="{e2011457-1546-43c5-a5fe-008deee3d3f0}"/>
    </application>
  </compatibility>
</assembly>
"#;

const RC_TEMPLATE: &str = r#"1 ICON "micswitchlite.ico"
1 24 "micswitchlite.manifest"

1 VERSIONINFO
FILEVERSION @VERSION_COMMA@
PRODUCTVERSION @VERSION_COMMA@
FILEFLAGSMASK 0x3fL
FILEFLAGS 0x0L
FILEOS 0x40004L
FILETYPE 0x1L
FILESUBTYPE 0x0L
BEGIN
    BLOCK "StringFileInfo"
    BEGIN
        BLOCK "040904b0"
        BEGIN
            VALUE "CompanyName", "MicSwitchLite contributors"
            VALUE "FileDescription", "MicSwitchLite - lightweight microphone switch"
            VALUE "FileVersion", "@VERSION@"
            VALUE "InternalName", "micswitchlite"
            VALUE "LegalCopyright", "MIT License"
            VALUE "OriginalFilename", "micswitchlite.exe"
            VALUE "ProductName", "MicSwitchLite"
            VALUE "ProductVersion", "@VERSION@"
        END
    END
    BLOCK "VarFileInfo"
    BEGIN
        VALUE "Translation", 0x409, 1200
    END
END
"#;

/// Cleans up PATH for windres' cmd.exe-based preprocessor lookup:
/// converts MSYS-style entries (`/c/...`) to `C:\...` and drops duplicates
/// (long repeated PATHs can overflow cmd's command-line/environment limits).
fn windows_style_path() -> std::ffi::OsString {
    let Some(path) = env::var_os("PATH") else {
        return std::ffi::OsString::new();
    };
    let mut parts: Vec<std::ffi::OsString> = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    for dir in env::split_paths(&path) {
        let text = dir.to_string_lossy();
        let bytes = text.as_bytes();
        let converted = if bytes.len() > 3
            && bytes[0] == b'/'
            && bytes[1].is_ascii_alphabetic()
            && bytes[2] == b'/'
        {
            let drive = (bytes[1] as char).to_ascii_uppercase();
            let rest = text[3..].replace('/', "\\");
            format!("{drive}:\\{rest}")
        } else {
            text.to_string()
        };
        let key = converted.trim_end_matches(['\\', '/']).to_ascii_lowercase();
        if seen.contains(&key) {
            continue;
        }
        seen.push(key);
        parts.push(converted.into());
    }
    env::join_paths(parts).unwrap_or(path)
}

fn main() {
    println!("cargo:rerun-if-changed=assets/micswitchlite.ico");
    println!("cargo:rerun-if-changed=build.rs");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let version = env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "0.0.0".to_string());
    let mut nums = [0u32; 4];
    for (i, part) in version.split('.').enumerate().take(4) {
        nums[i] = part
            .split('-')
            .next()
            .and_then(|p| p.parse().ok())
            .unwrap_or(0);
    }
    let comma = format!("{},{},{},{}", nums[0], nums[1], nums[2], nums[3]);
    let rc = RC_TEMPLATE
        .replace("@VERSION_COMMA@", &comma)
        .replace("@VERSION@", &version);
    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    fs::copy(
        "assets/micswitchlite.ico",
        out_dir.join("micswitchlite.ico"),
    )
    .expect("copy icon");
    let manifest_path = out_dir.join("micswitchlite.manifest");
    fs::write(
        &manifest_path,
        MANIFEST.replace(
            "@VERSION@",
            &format!("{}.{}.{}.0", nums[0], nums[1], nums[2]),
        ),
    )
    .expect("write manifest");
    let rc_path = out_dir.join("micswitchlite.rc");
    fs::write(&rc_path, rc).expect("write rc");

    let target_env = env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    if target_env == "gnu" {
        let out_obj = out_dir.join("micswitchlite_res.o");
        // GNU windres runs its own preprocessor (`gcc`) through cmd.exe; under
        // MSYS/git-bash the inherited PATH contains POSIX-style entries
        // (`/c/...`) which cmd.exe cannot resolve. Hand windres a normalized
        // Windows PATH so its preprocessor lookup works.
        let status = Command::new("windres")
            .current_dir(&out_dir)
            .env("PATH", windows_style_path())
            .arg("--output-format=coff")
            .arg("--input")
            .arg(&rc_path)
            .arg("--output")
            .arg(&out_obj)
            .arg("--include-dir")
            .arg(&out_dir)
            .status();
        match status {
            Ok(status) if status.success() => {
                println!("cargo:rustc-link-arg-bins={}", out_obj.display());
            }
            Ok(status) => panic!("windres failed with {status}"),
            Err(error) => panic!("cannot run windres: {error}"),
        }
    } else {
        embed_resource::compile(&rc_path, embed_resource::NONE)
            .manifest_required()
            .unwrap();
    }
}
