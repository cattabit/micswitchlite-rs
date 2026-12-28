param(
    [string]$Exe = "target/release/micswitchlite.exe",
    [int]$StartupRuns = 5,
    [int]$AppSeconds = 5
)
# Smoke metrics for the release binary: size, cold/warm CLI start time and
# idle tray-app memory. Run scripts/package.ps1 first.
$ErrorActionPreference = "Stop"
Set-Location (Split-Path -Parent $PSScriptRoot)
if (-not (Test-Path $Exe)) { throw "missing $Exe - run scripts/package.ps1 first" }
$exe = (Resolve-Path $Exe).Path
$size = (Get-Item $exe).Length

$times = @()
for ($i = 0; $i -lt $StartupRuns; $i++) {
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    & $exe list input | Out-Null
    $sw.Stop()
    $times += $sw.Elapsed.TotalMilliseconds
}
$sorted = $times | Sort-Object
$median = $sorted[[int]($sorted.Count / 2)]

$cfgPath = Join-Path $env:TEMP "micswitchlite-metrics.json"
$cfg = @{
    version                  = 1
    start_minimized          = $true
    advanced_hotkeys_enabled = $false
    overlay                  = @{ enabled = $false }
} | ConvertTo-Json -Depth 5
[System.IO.File]::WriteAllText($cfgPath, $cfg)

$proc = Start-Process -FilePath $exe -ArgumentList @("app", "--config", $cfgPath, "--max-seconds", "$AppSeconds") -PassThru
$peakRss = 0
$peakPriv = 0
for ($i = 0; $i -lt ($AppSeconds * 5); $i++) {
    Start-Sleep -Milliseconds 200
    try {
        $p = Get-Process -Id $proc.Id -ErrorAction Stop
        if ($p.WorkingSet64 -gt $peakRss) { $peakRss = $p.WorkingSet64 }
        if ($p.PrivateMemorySize64 -gt $peakPriv) { $peakPriv = $p.PrivateMemorySize64 }
    } catch { break }
}
$proc.WaitForExit(($AppSeconds + 5) * 1000) | Out-Null

Write-Output ("exe size                          : {0} bytes ({1:N1} KiB)" -f $size, ($size / 1KB))
Write-Output ("startup `"list input`" median      : {0:N1} ms   (runs: {1})" -f $median, (($times | ForEach-Object { [math]::Round($_, 1) }) -join ", "))
Write-Output ("tray app idle RSS (peak {0}s)     : {1:N1} MiB working set, {2:N1} MiB private" -f $AppSeconds, ($peakRss / 1MB), ($peakPriv / 1MB))
