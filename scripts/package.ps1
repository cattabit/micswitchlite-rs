param(
    [string]$Dist = "dist",
    [string]$Target = "",
    [string]$Arch = "x64",
    [switch]$SkipBuild,
    [switch]$KeepDist,
    [long]$MaxBytes = 3145728
)
# Packages the release build into dist/:
#   x64:   micswitchlite.exe, micswitchlite.exe.sha256, version.txt,
#          MicSwitchLite-<ver>-portable.zip (+ .sha256) and a stable-named
#          copy MicSwitchLite-portable.zip (+ .sha256) for /releases/latest/download
#   arm64: micswitchlite-arm64.exe (+ .sha256),
#          MicSwitchLite-<ver>-arm64-portable.zip (+ .sha256) and
#          MicSwitchLite-arm64-portable.zip (+ .sha256)
# Also enforces the size gate (default 3 MiB).
$ErrorActionPreference = "Stop"
Set-Location (Split-Path -Parent $PSScriptRoot)

if ($Arch -ne "x64" -and $Arch -ne "arm64") { throw "unsupported -Arch '$Arch' (use x64 or arm64)" }

if (-not $SkipBuild) {
    if ($Target) {
        cargo build --release --target $Target
    } else {
        cargo build --release
    }
    if ($LASTEXITCODE -ne 0) { throw "cargo build --release failed" }
}

$exePath = if ($Target) { "target/$Target/release/micswitchlite.exe" } else { "target/release/micswitchlite.exe" }
if (-not (Test-Path $exePath)) { throw "missing $exePath" }

$cargo = Get-Content Cargo.toml -Raw
$m = [regex]::Match($cargo, '(?m)^version\s*=\s*"([^"]+)"')
if (-not $m.Success) { throw "version not found in Cargo.toml" }
$version = $m.Groups[1].Value

if (Test-Path $Dist) {
    if ($KeepDist) { New-Item -ItemType Directory -Force -Path $Dist | Out-Null }
    else { Remove-Item $Dist -Recurse -Force; New-Item -ItemType Directory -Path $Dist | Out-Null }
} else {
    New-Item -ItemType Directory -Path $Dist | Out-Null
}

$isArm = ($Arch -eq "arm64")
$archTag = if ($isArm) { "-arm64" } else { "" }
$exeName = "micswitchlite$archTag.exe"
$exeOut = Join-Path $Dist $exeName
Copy-Item $exePath $exeOut -Force
[System.IO.File]::WriteAllText((Join-Path $Dist "version.txt"), "$version`n")
$hash = (Get-FileHash $exeOut -Algorithm SHA256).Hash.ToLower()
[System.IO.File]::WriteAllText((Join-Path $Dist "$exeName.sha256"), "$hash  $exeName`n")

$size = (Get-Item $exeOut).Length
if ($size -gt $MaxBytes) {
    throw "size gate failed: $size bytes > $MaxBytes bytes"
}

# Portable edition: zip with the marker file that switches the config to the
# exe folder (micswitchlite.exe + portable.txt + README.txt).
$portableBase = "MicSwitchLite-$version$archTag-portable"
$stableZip = "MicSwitchLite$archTag-portable.zip"
$stage = Join-Path $Dist $portableBase
New-Item -ItemType Directory -Path $stage | Out-Null
Copy-Item $exeOut (Join-Path $stage "micswitchlite.exe")
$portableTxt = @(
    "MicSwitchLite portable mode"
    "----------------------------"
    "While this file sits next to micswitchlite.exe the app keeps its settings"
    "in config.json in the same folder instead of %APPDATA%\MicSwitchLite\config.json."
    "Delete this file to use the standard per-user config again."
) -join "`r`n"
[System.IO.File]::WriteAllText((Join-Path $stage "portable.txt"), "$portableTxt`r`n")
$readmeTxt = @(
    "MicSwitchLite $version ($Arch) - portable edition"
    ""
    "1. Unzip anywhere (a folder you can write to)."
    "2. Run micswitchlite.exe: a tray icon appears and the settings window opens."
    "   config.json is created next to the exe on first launch."
    "3. Configure hotkeys, overlay and notification sounds in the settings window."
    ""
    "Updating: tray menu -> Check for updates... (installs a new micswitchlite.exe in place)."
    "Autostart: the Run at login checkbox writes HKCU\...\Run pointing at this exe."
) -join "`r`n"
[System.IO.File]::WriteAllText((Join-Path $stage "README.txt"), "$readmeTxt`r`n")
$zipName = "$portableBase.zip"
$zipPath = Join-Path $Dist $zipName
Compress-Archive -Path $stage -DestinationPath $zipPath -CompressionLevel Optimal
Remove-Item $stage -Recurse -Force
$zipHash = (Get-FileHash $zipPath -Algorithm SHA256).Hash.ToLower()
[System.IO.File]::WriteAllText("$zipPath.sha256", "$zipHash  $zipName`n")
$zipSize = (Get-Item $zipPath).Length
$stablePath = Join-Path $Dist $stableZip
Copy-Item $zipPath $stablePath -Force
[System.IO.File]::WriteAllText("$stablePath.sha256", "$zipHash  $stableZip`n")

$assets = (Get-ChildItem $Dist | ForEach-Object { $_.Name }) -join ", "
Write-Output "arch      : $Arch"
Write-Output "version   : $version"
Write-Output "exe       : $exeOut ($size bytes, $([math]::Round($size/1KB,1)) KiB)"
Write-Output "sha256    : $hash"
Write-Output "portable  : $zipPath ($zipSize bytes)"
Write-Output "portable sha256: $zipHash"
Write-Output "assets    : $assets"
Write-Output "size gate : OK (<= $MaxBytes bytes)"
