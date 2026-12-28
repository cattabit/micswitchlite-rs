param(
    [string]$Dist = "dist",
    [string]$Target = "",
    [switch]$SkipBuild,
    [long]$MaxBytes = 3145728
)
# Packages the release build into dist/:
#   micswitchlite.exe         - release binary (icon + version info embedded)
#   version.txt               - plain version string, read by the updater
#   micswitchlite.exe.sha256  - sha256sum-format checksum, verified by the updater
# Also enforces the size gate (default 3 MiB).
$ErrorActionPreference = "Stop"
Set-Location (Split-Path -Parent $PSScriptRoot)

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

if (Test-Path $Dist) { Remove-Item $Dist -Recurse -Force }
New-Item -ItemType Directory -Path $Dist | Out-Null

$exeOut = Join-Path $Dist "micswitchlite.exe"
Copy-Item $exePath $exeOut
[System.IO.File]::WriteAllText((Join-Path $Dist "version.txt"), "$version`n")
$hash = (Get-FileHash $exeOut -Algorithm SHA256).Hash.ToLower()
[System.IO.File]::WriteAllText((Join-Path $Dist "micswitchlite.exe.sha256"), "$hash  micswitchlite.exe`n")

$size = (Get-Item $exeOut).Length
$assets = (Get-ChildItem $Dist | ForEach-Object { $_.Name }) -join ", "
Write-Output "version   : $version"
Write-Output "exe       : $exeOut ($size bytes, $([math]::Round($size/1KB,1)) KiB)"
Write-Output "sha256    : $hash"
Write-Output "assets    : $assets"
if ($size -gt $MaxBytes) {
    throw "size gate failed: $size bytes > $MaxBytes bytes"
}
Write-Output "size gate : OK (<= $MaxBytes bytes)"
