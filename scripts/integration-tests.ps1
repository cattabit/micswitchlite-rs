param(
    [string]$Exe = "dist/micswitchlite.exe",
    [int]$Port = 8795,
    [switch]$SkipUi,
    [switch]$KeepTemp
)
# End-to-end integration tests against the packaged release binary.
# Covers real audio devices, low-level hooks (via `inject`), the overlay
# window, the tray application (settings window, hotkeys, external state
# sync, tray menu, exit), portable mode, the local updater feed and the
# single-instance mutex. Sections whose prerequisites are missing are skipped.
$ErrorActionPreference = "Stop"
Add-Type -AssemblyName System.Drawing
Add-Type @"
using System;
using System.Text;
using System.Runtime.InteropServices;
public static class It {
    public struct RECT { public int Left, Top, Right, Bottom; }
    [DllImport("user32.dll", CharSet=CharSet.Unicode, EntryPoint = "FindWindowW")] static extern IntPtr FindWindowNative(string cls, string title);
    // NOTE: PowerShell converts $null to "" for string P/Invoke parameters,
    // which turns "any title" into "empty title"; go through C# so the second
    // argument is a real NULL pointer.
    public static IntPtr FindClass(string cls) { return FindWindowNative(cls, null); }
    public static IntPtr FindClassTitle(string cls, string title) { return FindWindowNative(cls, title); }
    [DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr h, uint msg, IntPtr w, IntPtr l);
    [DllImport("user32.dll")] public static extern IntPtr SendMessageW(IntPtr h, uint msg, IntPtr w, IntPtr l);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
    [DllImport("user32.dll")] public static extern bool IsWindowEnabled(IntPtr h);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetWindowTextW(IntPtr h, StringBuilder sb, int max);
    [DllImport("user32.dll")] public static extern IntPtr GetDlgItem(IntPtr h, int id);
    [DllImport("user32.dll")] public static extern bool SetProcessDpiAwarenessContext(IntPtr ctx);
    public delegate bool EnumProc(IntPtr h, IntPtr l);
    [DllImport("user32.dll")] public static extern bool EnumChildWindows(IntPtr parent, EnumProc cb, IntPtr l);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetClassNameW(IntPtr h, StringBuilder sb, int max);
    public static bool ClickButton(IntPtr dlg, string label) {
        IntPtr target = IntPtr.Zero;
        EnumChildWindows(dlg, (h, l) => {
            var cls = new StringBuilder(64); GetClassNameW(h, cls, 64);
            if (cls.ToString() == "Button") {
                var sb = new StringBuilder(256); GetWindowTextW(h, sb, 256);
                if (sb.ToString().ToUpperInvariant().Contains(label.ToUpperInvariant())) { target = h; return false; }
            }
            return true;
        }, IntPtr.Zero);
        if (target == IntPtr.Zero) return false;
        SendMessageW(target, 0x00F5, IntPtr.Zero, IntPtr.Zero); // BM_CLICK
        return true;
    }
    public static int[] RectOf(IntPtr h) {
        RECT r; GetWindowRect(h, out r);
        return new int[] { r.Left, r.Top, r.Right, r.Bottom };
    }
    public static string TitleOf(IntPtr h) {
        if (h == IntPtr.Zero) return "";
        var sb = new StringBuilder(512); GetWindowTextW(h, sb, 512); return sb.ToString();
    }
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
    [DllImport("user32.dll")] public static extern void SwitchToThisWindow(IntPtr h, bool altTab);
    [DllImport("user32.dll")] public static extern void mouse_event(uint f, uint dx, uint dy, int data, UIntPtr extra);
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
    [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr h, IntPtr after, int x, int y, int cx, int cy, uint flags);
    [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int cmd);
    [DllImport("user32.dll")] public static extern int GetDlgCtrlID(IntPtr h);
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
    [StructLayout(LayoutKind.Sequential)] public struct GUITHREADINFO { public uint cbSize, flags; public IntPtr hwndActive, hwndFocus, hwndCapture, hwndMenuOwner, hwndMoveSize, hwndCaret; public int l, t, r, b; }
    [DllImport("user32.dll")] public static extern bool GetGUIThreadInfo(uint tid, ref GUITHREADINFO info);
    public static IntPtr FocusOf(IntPtr h) {
        uint pid; uint tid = GetWindowThreadProcessId(h, out pid);
        var gi = new GUITHREADINFO(); gi.cbSize = (uint)Marshal.SizeOf(typeof(GUITHREADINFO));
        if (!GetGUIThreadInfo(tid, ref gi)) return IntPtr.Zero;
        return gi.hwndFocus;
    }
    public static IntPtr GetIconBig(IntPtr h) {
        return SendMessageW(h, 0x007F, new IntPtr(1), IntPtr.Zero); // WM_GETICON ICON_BIG
    }
    public delegate bool EnumWinProc(IntPtr h, IntPtr l);
    [DllImport("user32.dll")] public static extern bool EnumWindows(EnumWinProc cb, IntPtr l);
    [DllImport("user32.dll")] public static extern IntPtr GetWindow(IntPtr h, uint cmd);
    public static IntPtr FindOwnedClass(IntPtr owner, string cls) {
        IntPtr found = IntPtr.Zero;
        EnumWindows((h, l) => {
            if (GetWindow(h, 4) != owner) return true; // GW_OWNER
            var sb = new StringBuilder(64); GetClassNameW(h, sb, 64);
            if (sb.ToString() == cls) { found = h; return false; }
            return true;
        }, IntPtr.Zero);
        return found;
    }
}
"@
[void][It]::SetProcessDpiAwarenessContext([IntPtr](-4))

Set-Location (Split-Path -Parent $PSScriptRoot)
$exe = (Resolve-Path $Exe).Path
$script:passed = 0
$script:failed = 0
$script:skipped = 0
function Pass([string]$name) { $script:passed++; Write-Host "  [PASS] $name" }
function Fail([string]$name, [string]$why) { $script:failed++; Write-Host "  [FAIL] $name :: $why" -ForegroundColor Red }
function Skip([string]$name, [string]$why) { $script:skipped++; Write-Host "  [SKIP] $name :: $why" -ForegroundColor Yellow }
function Check([string]$name, [bool]$condition, [string]$why = "") {
    if ($condition) { Pass $name } else { Fail $name $why }
}
function Section([string]$title) { Write-Host ""; Write-Host "== $title" }

function Quote-Arg([string]$a) { if ($a -match '\s') { return '"' + $a + '"' } return $a }

function Run([string]$file, [string[]]$arguments, [int]$timeoutMs = 15000) {
    $psi = New-Object System.Diagnostics.ProcessStartInfo
    $psi.FileName = $file
    $psi.Arguments = (($arguments | ForEach-Object { Quote-Arg $_ }) -join ' ')
    $psi.RedirectStandardOutput = $true
    $psi.RedirectStandardError = $true
    $psi.UseShellExecute = $false
    $psi.CreateNoWindow = $true
    $p = [System.Diagnostics.Process]::Start($psi)
    if (-not $p.WaitForExit($timeoutMs)) {
        try { $p.Kill() } catch { }
        return @{ Out = ""; Err = "TIMEOUT"; Code = -99 }
    }
    $out = $p.StandardOutput.ReadToEnd()
    $err = $p.StandardError.ReadToEnd()
    return @{ Out = $out; Err = $err; Code = $p.ExitCode }
}

function StartBg([string]$file, [string[]]$arguments, [string]$outFile) {
    $argLine = (($arguments | ForEach-Object { Quote-Arg $_ }) -join ' ')
    $errFile = $outFile + ".err"
    $outFile = $outFile + ".out"
    if (Test-Path $outFile) { Remove-Item $outFile -Force }
    if (Test-Path $errFile) { Remove-Item $errFile -Force }
    return Start-Process -FilePath $file -ArgumentList $argLine -PassThru -RedirectStandardOutput $outFile -RedirectStandardError $errFile
}

function Stop-Bg($proc) {
    if ($proc -and -not $proc.HasExited) {
        try { $proc.Kill() } catch { }
    }
}
function Read-BgLog([string]$outFile) {
    $text = ""
    foreach ($ext in @(".out", ".err")) {
        $f = $outFile + $ext
        if (Test-Path $f) { $text += (Get-Content $f -Raw -ErrorAction SilentlyContinue) }
    }
    return $text
}

function Wait-BgLog([string]$outFile, [string]$pattern, [int]$timeoutMs = 4000) {
    $deadline = (Get-Date).AddMilliseconds($timeoutMs)
    while ((Get-Date) -lt $deadline) {
        if ((Read-BgLog $outFile) -match $pattern) { return $true }
        Start-Sleep -Milliseconds 50
    }
    return $false
}

function InjectUntilLog([string]$key, [string]$log, [string]$pattern, [int]$tries = 3) {
    for ($i = 0; $i -lt $tries; $i++) {
        $null = Run $exe @("inject", "--key", $key, "--hold-ms", "60") 5000
        if (Wait-BgLog $log $pattern 1300) { return $true }
    }
    return $false
}

function InjectUntilMuted([string]$key, [bool]$wantMuted, [int]$tries = 3) {
    for ($i = 0; $i -lt $tries; $i++) {
        $null = Run $exe @("inject", "--key", $key, "--hold-ms", "60") 5000
        $deadline = (Get-Date).AddMilliseconds(1400)
        while ((Get-Date) -lt $deadline) {
            $s = GetState
            if ($s -and $s.Muted -eq $wantMuted) { return $true }
            Start-Sleep -Milliseconds 60
        }
    }
    return $false
}

function GetState([string]$flow = "input") {
    $r = Run $exe @("state", $flow) 6000
    if ($r.Code -ne 0) { return $null }
    $line = ($r.Out -split "`r?`n" | Where-Object { $_ -match '^\s*\*\s*\[' } | Select-Object -First 1)
    if (-not $line) { return $null }
    $muted = $null; $volume = $null
    if ($line -match '\[\s*(live|MUTED)\s*\]') { $muted = ($Matches[1] -eq 'MUTED') }
    if ($line -match '([0-9]+(?:\.[0-9]+)?)%') { $volume = [double]$Matches[1] }
    return @{ Muted = $muted; Volume = $volume; Line = $line.Trim() }
}

function SetMuted([bool]$muted) {
    if ($muted) { $null = Run $exe @("mute", "input") 6000 } else { $null = Run $exe @("unmute", "input") 6000 }
}

function CheckboxState([IntPtr]$dlg, [int]$id) {
    $c = [It]::GetDlgItem($dlg, $id)
    if ($c -eq [IntPtr]::Zero) { return -1 }
    $r = [It]::SendMessageW($c, 0x00F0, [IntPtr]::Zero, [IntPtr]::Zero)
    return [int]$r
}

$tmp = Join-Path $env:TEMP ("msl-it-" + [Guid]::NewGuid().ToString("N").Substring(0, 8))
New-Item -ItemType Directory -Path $tmp | Out-Null

Get-Process micswitchlite -ErrorAction SilentlyContinue | ForEach-Object {
    try { $_.Kill() } catch { }
}
Start-Sleep -Milliseconds 300

$orig = GetState
$origMuted = $null
if ($orig) { $origMuted = $orig.Muted }

try {
    # ---------------------------------------------------------------- audio CLI
    Section "Audio CLI"
    if (-not $orig) {
        Skip "audio device checks" "no active input endpoint found"
    } else {
        Check "state reports a device" ($orig.Muted -ne $null -and $orig.Volume -ne $null) $orig.Line
        SetMuted $true
        Check "mute sets MUTED" ((GetState).Muted -eq $true)
        SetMuted $false
        Check "unmute sets live" ((GetState).Muted -eq $false)
        $null = Run $exe @("toggle", "input") 6000
        $toggled = (GetState).Muted
        $null = Run $exe @("toggle", "input") 6000
        Check "toggle flips state and back" ($toggled -eq $true -and (GetState).Muted -eq $false)
        $target = 40
        if ([math]::Abs($orig.Volume - $target) -lt 5) { $target = 60 }
        $null = Run $exe @("volume", "$target", "input") 6000
        $got = (GetState).Volume
        Check "volume set/read roundtrip" ([math]::Abs($got - $target) -lt 1.0) "wanted $target got $got"
        $null = Run $exe @("volume", "$([int][math]::Round($orig.Volume))", "input") 6000
        $r = Run $exe @("play", "beep:440:40") 8000
        Check "play beep exits 0" ($r.Code -eq 0) $r.Err
    }

    # ---------------------------------------------------------------- hotkeys
    Section "Global hotkeys (listen + inject)"
    if (-not $orig) {
        Skip "hotkey tests" "no active input endpoint"
    } else {
        SetMuted $false

        $log = Join-Path $tmp "listen_click"
        $p = StartBg $exe @("listen", "--hotkey", "Ctrl+Alt+Shift+F11", "--action", "mic-toggle", "--once", "--max-seconds", "10") $log
        $null = Wait-BgLog $log 'listening:' 5000
        Start-Sleep -Milliseconds 300
        $null = InjectUntilLog "Ctrl+Alt+Shift+F11" $log 'hotkey Ctrl\+Alt\+Shift\+F11: Pressed'
        $exited = $p.WaitForExit(9000)
        Start-Sleep -Milliseconds 300
        $out = Read-BgLog $log
        Stop-Bg $p
        Check "click hotkey triggers action" ($exited -and $out -match 'hotkey Ctrl\+Alt\+Shift\+F11: Pressed' -and $out -match '\[MUTED\]') $out
        SetMuted $false

        $log = Join-Path $tmp "listen_ptm"
        $p = StartBg $exe @("listen", "--hotkey", "Ctrl+Alt+Shift+F10", "--action", "mic-ptm", "--max-seconds", "12") $log
        $null = Wait-BgLog $log 'listening:' 5000
        Start-Sleep -Milliseconds 300
        SetMuted $false
        $sawMuted = $false
        for ($attempt = 1; $attempt -le 2 -and -not $sawMuted; $attempt++) {
            $inj = StartBg $exe @("inject", "--key", "Ctrl+Alt+Shift+F10", "--hold-ms", "1300") (Join-Path $tmp "inj_ptm$attempt")
            $deadline = (Get-Date).AddMilliseconds(1900)
            while ((Get-Date) -lt $deadline) {
                if ((GetState).Muted -eq $true) { $sawMuted = $true; break }
                Start-Sleep -Milliseconds 70
            }
            $null = $inj.WaitForExit(5000)
            Stop-Bg $inj
        }
        $afterLive = $false
        $deadline = (Get-Date).AddMilliseconds(2500)
        while ((Get-Date) -lt $deadline) {
            $s = GetState
            if ($s -and $s.Muted -eq $false) { $afterLive = $true; break }
            Start-Sleep -Milliseconds 70
        }
        Stop-Bg $p
        Check "push-to-mute holds MUTED while held" $sawMuted
        Check "push-to-mute unmutes on release" $afterLive
        SetMuted $false

        $log = Join-Path $tmp "listen_xbutton"
        $p = StartBg $exe @("listen", "--hotkey", "Alt+XButton1", "--action", "mic-toggle", "--once", "--max-seconds", "10") $log
        $null = Wait-BgLog $log 'listening:' 5000
        Start-Sleep -Milliseconds 300
        $null = InjectUntilLog "Alt+XButton1" $log 'hotkey Alt\+XButton1: Pressed'
        $exited = $p.WaitForExit(9000)
        Start-Sleep -Milliseconds 300
        $out = Read-BgLog $log
        Stop-Bg $p
        Check "mouse XButton hotkey works" ($exited -and $out -match 'hotkey Alt\+XButton1: Pressed') $out
        SetMuted $false

        $log = Join-Path $tmp "listen_pause"
        $p = StartBg $exe @("listen", "--hotkey", "Pause", "--action", "mic-toggle", "--once", "--max-seconds", "10") $log
        $null = Wait-BgLog $log 'listening:' 5000
        Start-Sleep -Milliseconds 300
        $null = InjectUntilLog "Pause" $log 'hotkey Pause: Pressed'
        $exited = $p.WaitForExit(9000)
        Start-Sleep -Milliseconds 300
        $out = Read-BgLog $log
        Stop-Bg $p
        Check "Pause key hotkey works" ($exited -and $out -match 'hotkey Pause: Pressed') $out
        if ($origMuted -ne $null) { SetMuted $origMuted }
    }

    # ---------------------------------------------------------------- overlay
    Section "Overlay (CLI)"
    $hasDesktop = $true
    try { $bmp = New-Object System.Drawing.Bitmap 1, 1; $bmp.Dispose() } catch { $hasDesktop = $false }
    if ($SkipUi -or -not $hasDesktop) {
        Skip "overlay window tests" "no interactive desktop"
    } else {
        $log = Join-Path $tmp "overlay"
        $p = StartBg $exe @("overlay", "--pos", "200,200", "--size", "120", "--muted", "--max-seconds", "6") $log
        $h = [IntPtr]::Zero
        $deadline = (Get-Date).AddMilliseconds(5000)
        while ((Get-Date) -lt $deadline) {
            $h = [It]::FindClass("MicSwitchLiteOverlay")
            if ($h -ne [IntPtr]::Zero) { break }
            Start-Sleep -Milliseconds 100
        }
        Check "overlay window exists" ($h -ne [IntPtr]::Zero)
        if ($h -ne [IntPtr]::Zero) {
            $r = [It]::RectOf($h)
            Check "overlay at 200,200 size 120" ($r[0] -eq 200 -and $r[1] -eq 200 -and ($r[2] - $r[0]) -eq 120 -and ($r[3] - $r[1]) -eq 120) ("rect: " + ($r -join ","))
            try {
                $bmp = New-Object System.Drawing.Bitmap 1, 1
                $g = [System.Drawing.Graphics]::FromImage($bmp)
                $g.CopyFromScreen(260, 260, 0, 0, (New-Object System.Drawing.Size 1, 1))
                $c = $bmp.GetPixel(0, 0)
                $g.Dispose(); $bmp.Dispose()
                Check "muted overlay center is red slash" ($c.R -gt ($c.G + 40)) ("rgb=" + $c.R + "," + $c.G + "," + $c.B)
            } catch {
                Skip "overlay pixel check" $_.Exception.Message
            }
        }
        $null = $p.WaitForExit(7000)
        Start-Sleep -Milliseconds 300
        Check "overlay closes on timeout" ([It]::FindClass("MicSwitchLiteOverlay") -eq [IntPtr]::Zero)
        Stop-Bg $p

        $log = Join-Path $tmp "overlay_hud"
        $p = StartBg $exe @("overlay", "--pos", "200,200", "--size", "120", "--hud", "50", "--max-seconds", "3") $log
        $h = [IntPtr]::Zero
        $deadline = (Get-Date).AddMilliseconds(6000)
        while ((Get-Date) -lt $deadline) {
            $h = [It]::FindClass("MicSwitchLiteOverlay")
            if ($h -ne [IntPtr]::Zero) { break }
            Start-Sleep -Milliseconds 100
        }
        $out = Read-BgLog $log
        Check "overlay HUD preview starts (--hud)" ($h -ne [IntPtr]::Zero -and $out -match 'hud=50%') $out
        $null = $p.WaitForExit(6000)
        Stop-Bg $p

        # Mouse-wheel volume control on the overlay icon: right half raises
        # output volume, left half lowers microphone volume; must also work
        # while the overlay is locked (click-through).
        $stIn = GetState "input"
        $stOut = GetState "output"
        if ($stIn -and $stOut -and $stIn.Volume -ne $null -and $stOut.Volume -ne $null) {
            $null = Run $exe @("volume", "50", "output") 6000
            $null = Run $exe @("volume", "40", "input") 6000
            foreach ($lockMode in @($false, $true)) {
                $ovArgs = @("overlay", "--pos", "400,300", "--size", "160", "--max-seconds", "8")
                if ($lockMode) { $ovArgs += "--locked" }
                $log = Join-Path $tmp "overlay_wheel"
                $p = StartBg $exe $ovArgs $log
                $h = [IntPtr]::Zero
                $deadline = (Get-Date).AddMilliseconds(6000)
                while ((Get-Date) -lt $deadline) {
                    $h = [It]::FindClass("MicSwitchLiteOverlay")
                    if ($h -ne [IntPtr]::Zero -and [It]::IsWindowVisible($h)) { break }
                    Start-Sleep -Milliseconds 80
                }
                Start-Sleep -Milliseconds 450
                [void][It]::SetCursorPos(520, 380)
                Start-Sleep -Milliseconds 150
                [It]::mouse_event(0x0800, 0, 0, 120, [UIntPtr]::Zero)
                Start-Sleep -Milliseconds 600
                $outAfter = (GetState "output").Volume
                [void][It]::SetCursorPos(440, 380)
                Start-Sleep -Milliseconds 150
                [It]::mouse_event(0x0800, 0, 0, -120, [UIntPtr]::Zero)
                Start-Sleep -Milliseconds 600
                $inAfter = (GetState "input").Volume
                $tag = if ($lockMode) { "locked overlay" } else { "overlay" }
                Check "wheel right half raises output volume ($tag)" ($outAfter -ne $null -and [math]::Abs($outAfter - 55) -lt 1.6) "out=$outAfter"
                Check "wheel left half lowers microphone volume ($tag)" ($inAfter -ne $null -and [math]::Abs($inAfter - 35) -lt 1.6) "in=$inAfter"
                [void][It]::SetCursorPos(5, 5)
                Stop-Bg $p
                $null = Run $exe @("volume", "50", "output") 6000
                $null = Run $exe @("volume", "40", "input") 6000
            }
            # Wheel halves respect the enable options: a disabled half must
            # ignore the wheel (and pass the scroll through), the other half
            # keeps working.
            $gates = @(
                @{ Flag = "--no-wheel-output"; OutExpected = 50; InExpected = 35; OutName = "wheel right half ignored when output control is disabled"; InName = "wheel left half still works when output control is disabled" },
                @{ Flag = "--no-wheel-mic"; OutExpected = 55; InExpected = 40; OutName = "wheel right half still works when mic volume control is disabled"; InName = "wheel left half ignored when mic volume control is disabled" }
            )
            foreach ($gate in $gates) {
                $log = Join-Path $tmp "overlay_wheel_gate"
                $p = StartBg $exe @("overlay", "--pos", "400,300", "--size", "160", "--max-seconds", "8", $gate.Flag) $log
                $null = Wait-BgLog $log "overlay:" 6000
                $h = [IntPtr]::Zero
                $deadline = (Get-Date).AddMilliseconds(6000)
                while ((Get-Date) -lt $deadline) {
                    $h = [It]::FindClass("MicSwitchLiteOverlay")
                    if ($h -ne [IntPtr]::Zero -and [It]::IsWindowVisible($h)) { break }
                    Start-Sleep -Milliseconds 80
                }
                Start-Sleep -Milliseconds 500
                [void][It]::SetCursorPos(520, 380)
                Start-Sleep -Milliseconds 150
                [It]::mouse_event(0x0800, 0, 0, 120, [UIntPtr]::Zero)
                Start-Sleep -Milliseconds 600
                $outAfter = (GetState "output").Volume
                [void][It]::SetCursorPos(440, 380)
                Start-Sleep -Milliseconds 150
                [It]::mouse_event(0x0800, 0, 0, -120, [UIntPtr]::Zero)
                Start-Sleep -Milliseconds 600
                $inAfter = (GetState "input").Volume
                Check $gate.OutName ($outAfter -ne $null -and [math]::Abs($outAfter - $gate.OutExpected) -lt 1.6) "out=$outAfter expected=$($gate.OutExpected)"
                Check $gate.InName ($inAfter -ne $null -and [math]::Abs($inAfter - $gate.InExpected) -lt 1.6) "in=$inAfter expected=$($gate.InExpected)"
                [void][It]::SetCursorPos(5, 5)
                Stop-Bg $p
                $null = Run $exe @("volume", "50", "output") 6000
                $null = Run $exe @("volume", "40", "input") 6000
            }
            $null = Run $exe @("volume", "$([int][math]::Round($stOut.Volume))", "output") 6000
            $null = Run $exe @("volume", "$([int][math]::Round($stIn.Volume))", "input") 6000
        } else {
            Skip "overlay wheel volume checks" "audio endpoints unavailable"
        }

        # Transient state toast preview (opt-in OSD).
        $log = Join-Path $tmp "toast"
        $p = StartBg $exe @("overlay", "--toast", "muted", "--max-seconds", "1") $log
        $toastHwnd = [IntPtr]::Zero
        $toastVisible = $false
        $deadline = (Get-Date).AddMilliseconds(6000)
        while ((Get-Date) -lt $deadline) {
            $toastHwnd = [It]::FindClass("MicSwitchLiteToast")
            if ($toastHwnd -ne [IntPtr]::Zero -and [It]::IsWindowVisible($toastHwnd)) { $toastVisible = $true; break }
            Start-Sleep -Milliseconds 50
        }
        $out = Read-BgLog $log
        Check "state toast preview shows while animating (--toast)" $toastVisible
        $null = $p.WaitForExit(9000)
        $out = Read-BgLog $log
        Check "state toast preview finishes cleanly" ($out -match 'toast: muted shown') $out
        Stop-Bg $p
    }

    # ---------------------------------------------------------------- tray app
    Section "Tray application (settings window, hotkeys, sync, menu, exit)"
    if ($SkipUi -or -not $hasDesktop -or -not $orig) {
        Skip "tray app e2e" "needs interactive desktop and an input device"
    } else {
        SetMuted $false
        $cfgPath = Join-Path $tmp "app.json"
        $cfg = @{
            version                  = 1
            microphone               = ""
            mic_volume_enabled       = $true
            initial_state            = "any"
            mute_mode                = "toggle"
            hotkey                   = @{ key = "Ctrl+Alt+Shift+F11"; alternative = ""; suppress = $true; ignore_modifiers = $false }
            advanced_hotkeys_enabled = $false
            notifications            = @{ enabled = $false }
            overlay                  = @{ enabled = $true; x = 260; y = 160; size = 100; opacity = 100; locked = $false; visibility = "always" }
            output_control           = @{ enabled = $true; device = ""; volume_up = @{ key = "Ctrl+Alt+Shift+F8" }; volume_down = @{ key = "Ctrl+Alt+Shift+F9" } }
            logging                  = @{ enabled = $true; file = ""; max_size_kb = 256 }
            language                 = "en"
            start_minimized          = $false
            minimize_on_close        = $true
            run_at_login             = $false
        } | ConvertTo-Json -Depth 6
        [System.IO.File]::WriteAllText($cfgPath, $cfg)
        $log = Join-Path $tmp "app"
        $p = StartBg $exe @("app", "--config", $cfgPath, "--show", "--max-seconds", "90") $log
        $sw = [IntPtr]::Zero
        $deadline = (Get-Date).AddMilliseconds(9000)
        while ((Get-Date) -lt $deadline) {
            $sw = [It]::FindClass("MicSwitchLiteSettings")
            if ($sw -ne [IntPtr]::Zero -and [It]::IsWindowVisible($sw)) { break }
            Start-Sleep -Milliseconds 150
        }
        Start-Sleep -Milliseconds 400
        $tray = [It]::FindClass("MicSwitchLiteTray")
        Check "settings window opened" ($sw -ne [IntPtr]::Zero -and [It]::IsWindowVisible($sw))
        $title0 = [It]::TitleOf($sw)
        Check "settings title shows app version" ($title0 -match '^MicSwitchLite \d+\.\d+\.\d+$') "title='$title0'"
        Check "tray window exists" ($tray -ne [IntPtr]::Zero)
        Check "overlay created by app" ([It]::FindClass("MicSwitchLiteOverlay") -ne [IntPtr]::Zero)

        # "Control microphone volume" checkbox: persisted and enables/disables
        # the microphone volume slider.
        $micBox = [It]::GetDlgItem($sw, 103)
        $micSlider = [It]::GetDlgItem($sw, 104)
        Check "mic volume option restores checked and enables its slider" ([It]::IsWindowEnabled($micSlider))
        [void][It]::PostMessageW($micBox, 0x00F5, [IntPtr]::Zero, [IntPtr]::Zero) # uncheck
        Start-Sleep -Milliseconds 600
        $saved = $null
        try { $saved = Get-Content $cfgPath -Raw | ConvertFrom-Json } catch {}
        Check "unchecking mic volume control disables the slider and persists" ((-not [It]::IsWindowEnabled($micSlider)) -and ($saved -and $saved.mic_volume_enabled -eq $false)) ("enabled=" + [It]::IsWindowEnabled($micSlider) + " cfg=" + $saved.mic_volume_enabled)
        [void][It]::PostMessageW($micBox, 0x00F5, [IntPtr]::Zero, [IntPtr]::Zero) # check again
        Start-Sleep -Milliseconds 600
        try { $saved = Get-Content $cfgPath -Raw | ConvertFrom-Json } catch {}
        Check "re-enabling mic volume control enables the slider and persists" ([It]::IsWindowEnabled($micSlider) -and $saved -and $saved.mic_volume_enabled -eq $true) ("enabled=" + [It]::IsWindowEnabled($micSlider))

        $logPath = Join-Path $tmp "micswitchlite.log"
        $logText = if (Test-Path $logPath) { Get-Content $logPath -Raw } else { "" }
        Check "opt-in file logging writes app start" ($logText -match 'app started: version' -and $logText -match 'config applied') ("log length=" + $logText.Length)

        $afterHotkey = InjectUntilMuted "Ctrl+Alt+Shift+F11" $true
        Check "app hotkey toggles mic" $afterHotkey
        $box = -1
        $deadline = (Get-Date).AddMilliseconds(1500)
        while ((Get-Date) -lt $deadline) { $box = CheckboxState $sw 102; if ($box -eq 1) { break }; Start-Sleep -Milliseconds 60 }
        Check "settings Muted checkbox follows hotkey" ($box -eq 1) "checkbox=$box"
        Check "second hotkey returns to live" (InjectUntilMuted "Ctrl+Alt+Shift+F11" $false)
        $box = -1
        $deadline = (Get-Date).AddMilliseconds(1500)
        while ((Get-Date) -lt $deadline) { $box = CheckboxState $sw 102; if ($box -eq 0) { break }; Start-Sleep -Milliseconds 60 }
        Check "settings checkbox back to 0" ($box -eq 0)

        $null = Run $exe @("mute", "input") 6000
        $box = 0
        $deadline = (Get-Date).AddMilliseconds(3000)
        while ((Get-Date) -lt $deadline) { if ((CheckboxState $sw 102) -eq 1) { $box = 1; break }; Start-Sleep -Milliseconds 100 }
        Check "external CLI mute syncs into settings" ($box -eq 1)
        $null = Run $exe @("unmute", "input") 6000
        $box = 1
        $deadline = (Get-Date).AddMilliseconds(3000)
        while ((Get-Date) -lt $deadline) { if ((CheckboxState $sw 102) -eq 0) { $box = 0; break }; Start-Sleep -Milliseconds 100 }
        Check "external CLI unmute syncs into settings" ($box -eq 0)
        $logText = if (Test-Path $logPath) { Get-Content $logPath -Raw } else { "" }
        Check "COM audio events fire for external mute and unmute" ($logText -match 'audio event: input mute -> muted=true' -and $logText -match 'audio event: input mute -> muted=false')

        # Assign an advanced slot via the settings capture button (Toggle = 140):
        # it must auto-enable advanced hotkeys and then work. Retry because on a
        # live desktop a stray physical click can end the capture early.
        $advBtn = [It]::GetDlgItem($sw, 140)
        $captured = $false
        $saved = $null
        for ($attempt = 1; $attempt -le 3 -and -not $captured; $attempt++) {
            [void][It]::PostMessageW($advBtn, 0x00F5, [IntPtr]::Zero, [IntPtr]::Zero) # posted BM_CLICK
            Start-Sleep -Milliseconds 300
            $null = Run $exe @("inject", "--key", "Ctrl+Alt+Shift+F9", "--hold-ms", "60") 5000
            $deadline = (Get-Date).AddMilliseconds(7000)
            while ((Get-Date) -lt $deadline) {
                Start-Sleep -Milliseconds 120
                try { $saved = Get-Content $cfgPath -Raw | ConvertFrom-Json } catch { continue }
                if ($saved.advanced_hotkeys_enabled -eq $true -and $saved.extra_hotkeys.toggle.key -eq "Ctrl+Alt+Shift+F9") { $captured = $true; break }
                if ($saved.extra_hotkeys.toggle.key -and $saved.extra_hotkeys.toggle.key -ne "Ctrl+Alt+Shift+F9") { break }
            }
        }
        Check "advanced hotkey capture auto-enables advanced hotkeys" $captured ("enabled=" + $saved.advanced_hotkeys_enabled + " key=" + $saved.extra_hotkeys.toggle.key)
        SetMuted $false
        Start-Sleep -Milliseconds 300
        Check "captured advanced hotkey toggles mic" (InjectUntilMuted "Ctrl+Alt+Shift+F9" $true)
        Check "advanced hotkey toggles back" (InjectUntilMuted "Ctrl+Alt+Shift+F9" $false)

        # Notification sounds: enabling them and then touching any other
        # setting re-applies the config (the notifier is rebuilt). Regression:
        # Notifier::drop used to deadlock joining a worker whose channel was
        # still open, freezing the runtime thread (hotkeys dead, Exit hung).
        $notifBox = [It]::GetDlgItem($sw, 110)
        [void][It]::PostMessageW($notifBox, 0x00F5, [IntPtr]::Zero, [IntPtr]::Zero) # enable notifications
        Start-Sleep -Milliseconds 800
        $vol = [It]::GetDlgItem($sw, 115)
        [void][It]::SendMessageW($vol, 0x0405, [IntPtr]1, [IntPtr]40) # TBM_SETPOS: 40%
        [void][It]::PostMessageW($sw, 0x0114, [IntPtr]((4 -shl 16) -bor 40), $vol) # WM_HSCROLL TB_THUMBPOSITION
        Start-Sleep -Milliseconds 800
        $saved = Get-Content $cfgPath -Raw | ConvertFrom-Json
        Check "notifications enabled and volume changed" ($saved.notifications.enabled -eq $true -and $saved.notifications.volume -eq 40) ("enabled=" + $saved.notifications.enabled + " vol=" + $saved.notifications.volume)
        SetMuted $false
        Start-Sleep -Milliseconds 200
        Check "hotkey still toggles after notifier re-apply" (InjectUntilMuted "Ctrl+Alt+Shift+F11" $true)
        Check "hotkey toggles back after notifier re-apply" (InjectUntilMuted "Ctrl+Alt+Shift+F11" $false)

        [void][It]::PostMessageW($tray, 0x0111, [IntPtr]2, [IntPtr]::Zero) # CMD_TOGGLE_MUTE
        $muted = $false
        $deadline = (Get-Date).AddMilliseconds(2500)
        while ((Get-Date) -lt $deadline) { $s = GetState; if ($s -and $s.Muted -eq $true) { $muted = $true; break }; Start-Sleep -Milliseconds 70 }
        Check "tray menu toggle mutes" $muted
        [void][It]::PostMessageW($tray, 0x0111, [IntPtr]2, [IntPtr]::Zero)
        $live = $false
        $deadline = (Get-Date).AddMilliseconds(2500)
        while ((Get-Date) -lt $deadline) { $s = GetState; if ($s -and $s.Muted -eq $false) { $live = $true; break }; Start-Sleep -Milliseconds 70 }
        Check "tray menu toggle unmutes" $live

        $outBefore = GetState "output"
        if ($outBefore -and $outBefore.Volume -ne $null) {
            # Volume-up must have headroom: a fresh VM endpoint sits at 100%.
            $vOrig = $outBefore.Volume
            if ($vOrig -ge 99) {
                $null = Run $exe @("volume", "50", "output") 6000
                Start-Sleep -Milliseconds 500
            }
            $v0 = (GetState "output").Volume
            $null = Run $exe @("inject", "--key", "Ctrl+Alt+Shift+F8", "--hold-ms", "120") 5000
            $changed = $false
            $v1 = $v0
            $deadline = (Get-Date).AddMilliseconds(1800)
            while ((Get-Date) -lt $deadline) {
                $s = GetState "output"
                if ($s -and $s.Volume -ne $null -and [math]::Abs($s.Volume - $v0) -ge 0.9) { $v1 = $s.Volume; $changed = $true; break }
                Start-Sleep -Milliseconds 80
            }
            Check "output volume hotkey changes render endpoint" $changed ("before=$v0 after=$v1")
            Start-Sleep -Milliseconds 300
            $logText = if (Test-Path $logPath) { Get-Content $logPath -Raw } else { "" }
            Check "output volume HUD event logged" ($logText -match 'audio event: output volume -> \d+%')
            $null = Run $exe @("volume", "$([int][math]::Round($vOrig))", "output") 6000
        } else {
            Skip "output hotkey checks" "no active output endpoint"
        }

        # Language switch: select Russian (index 2 = system default, English, Русский).
        $langCombo = [It]::GetDlgItem($sw, 200)
        [void][It]::SendMessageW($langCombo, 0x014E, [IntPtr]2, [IntPtr]::Zero) # CB_SETCURSEL
        [void][It]::PostMessageW($sw, 0x0111, [IntPtr]((1 -shl 16) -bor 200), [IntPtr]$langCombo) # CBN_SELCHANGE
        $ruClose = -join ([char[]](0x417, 0x430, 0x43A, 0x440, 0x44B, 0x442, 0x44C))
        $swNew = [IntPtr]::Zero
        $closeText = ""
        $deadline = (Get-Date).AddMilliseconds(8000)
        while ((Get-Date) -lt $deadline) {
            $h = [It]::FindClass("MicSwitchLiteSettings")
            if ($h -ne [IntPtr]::Zero -and [It]::IsWindowVisible($h)) {
                $c = [It]::GetDlgItem($h, 190)
                if ($c -ne [IntPtr]::Zero) {
                    $closeText = [It]::TitleOf($c)
                    if ($closeText -eq $ruClose) { $swNew = $h; break }
                }
            }
            Start-Sleep -Milliseconds 100
        }
        Check "language switch rebuilds window in Russian" ($swNew -ne [IntPtr]::Zero) "close='$closeText'"
        $title1 = if ($swNew -ne [IntPtr]::Zero) { [It]::TitleOf($swNew) } else { "" }
        Check "title keeps version after language switch" ($title1 -match '^MicSwitchLite \d+\.\d+\.\d+$') "title='$title1'"
        if ($swNew -ne [IntPtr]::Zero) { $sw = $swNew }

        # --- keyboard-only navigation, tooltips, Esc, hide-when-minimized, state toast, icons
        $tip = [It]::FindOwnedClass($sw, "tooltips_class32")
        Check "settings window owns a native tooltip control" ($tip -ne [IntPtr]::Zero)
        $toolCount = if ($tip -ne [IntPtr]::Zero) { [It]::SendMessageW($tip, 0x040D, [IntPtr]::Zero, [IntPtr]::Zero).ToInt64() } else { 0 }
        Check "tooltips are registered for the settings controls" ($toolCount -gt 30) ("count=$toolCount")
        if ($tip -ne [IntPtr]::Zero -and $toolCount -gt 0) {
            [void][It]::ShowWindow($sw, 9)
            [void][It]::SetWindowPos($sw, [IntPtr](-1), 0, 0, 0, 0, 0x13)
            Start-Sleep -Milliseconds 200
            # Activate the window with a real click on its title bar; plain
            # SetForegroundWindow is often refused from a background script.
            $wr = [It]::RectOf($sw)
            [void][It]::SetCursorPos($wr[0] + 400, $wr[1] + 12)
            Start-Sleep -Milliseconds 120
            [It]::mouse_event(2, 0, 0, 0, [UIntPtr]::Zero)
            Start-Sleep -Milliseconds 40
            [It]::mouse_event(4, 0, 0, 0, [UIntPtr]::Zero)
            Start-Sleep -Milliseconds 300
            if ([It]::GetForegroundWindow() -ne $sw) {
                Skip "hovering a setting shows its tooltip" "another top-most window holds the foreground"
            } else {
                $muted = [It]::GetDlgItem($sw, 102)
                $tr = [It]::RectOf($muted)
                $hx = $tr[0] + 12; $hy = [int](($tr[1] + $tr[3]) / 2)
                [void][It]::SetCursorPos($hx - 40, $hy - 12)
                Start-Sleep -Milliseconds 100
                [void][It]::SetCursorPos($hx - 8, $hy)
                Start-Sleep -Milliseconds 100
                [void][It]::SetCursorPos($hx, $hy)
                $tipShown = $false
                for ($k = 0; $k -lt 15; $k++) {
                    Start-Sleep -Milliseconds 100
                    if ([It]::IsWindowVisible($tip)) { $tipShown = $true; break }
                }
                Check "hovering a setting shows its tooltip" $tipShown ("fg=" + [It]::GetForegroundWindow() + " sw=" + $sw)
                [void][It]::SetCursorPos(5, 5)
            }
            [void][It]::SetWindowPos($sw, [IntPtr](-2), 0, 0, 0, 0, 0x13)
        }

        [void][It]::SetForegroundWindow($sw)
        Start-Sleep -Milliseconds 350
        $visited = New-Object System.Collections.Generic.List[int]
        for ($n = 0; $n -lt 60; $n++) {
            $f = [It]::FocusOf($sw)
            if ($f -eq [IntPtr]::Zero) { break }
            $id = [It]::GetDlgCtrlID($f)
            if ($visited.Count -gt 5 -and $id -eq $visited[0]) { break }
            $visited.Add($id)
            [void][It]::PostMessageW($f, 0x0100, [IntPtr]9, [IntPtr]0x00010001) # WM_KEYDOWN Tab
            Start-Sleep -Milliseconds 120
        }
        $expectedTabs = @(100,102,103,104,110,111,112,113,114,115,117,120,121,122,124,126,202,180,201,181,182,200,130,133,134,135,136,137,140,141,142,143,144,145,146,147,148,149,160,161,162,163,164,165,166,167,168,169,170,171,190,191)
        $rot = ($visited -join ',')
        $exp = ($expectedTabs -join ',')
        $tabOk = ($visited.Count -eq $expectedTabs.Count -and (($rot + ',' + $rot).Contains($exp)))
        Check "Tab walks every setting in order (52 stops, radios once)" $tabOk ("visited=" + $rot)

        # Esc hides the window like Close (minimize on close).
        $f = [It]::FocusOf($sw)
        if ($f -eq [IntPtr]::Zero) { $f = $sw }
        [void][It]::PostMessageW($f, 0x0100, [IntPtr]0x1B, [IntPtr]0x00010001) # WM_KEYDOWN Esc
        Start-Sleep -Milliseconds 600
        Check "Esc hides the settings window" (-not [It]::IsWindowVisible($sw))
        [void][It]::PostMessageW($tray, 0x0111, [IntPtr]1, [IntPtr]::Zero) # CMD_SHOW
        $reopened = $false
        $deadline = (Get-Date).AddMilliseconds(3000)
        while ((Get-Date) -lt $deadline) { if ([It]::IsWindowVisible($sw)) { $reopened = $true; break }; Start-Sleep -Milliseconds 80 }
        Check "tray Show restores the window after Esc" $reopened

        # "Hide when minimized": minimizing drops the window (and its taskbar button).
        $hideMin = [It]::GetDlgItem($sw, 201)
        [void][It]::SendMessageW($hideMin, 0x00F5, [IntPtr]::Zero, [IntPtr]::Zero) # toggle on
        Start-Sleep -Milliseconds 250
        [void][It]::ShowWindow($sw, 6) # SW_MINIMIZE
        $hiddenMin = $false
        $deadline = (Get-Date).AddMilliseconds(3000)
        while ((Get-Date) -lt $deadline) { if (-not [It]::IsWindowVisible($sw)) { $hiddenMin = $true; break }; Start-Sleep -Milliseconds 80 }
        Check "Hide when minimized hides the window on minimize" $hiddenMin
        [void][It]::PostMessageW($tray, 0x0111, [IntPtr]1, [IntPtr]::Zero)
        $restored = $false
        $deadline = (Get-Date).AddMilliseconds(3000)
        while ((Get-Date) -lt $deadline) { if ([It]::IsWindowVisible($sw)) { $restored = $true; break }; Start-Sleep -Milliseconds 80 }
        Check "tray Show restores a hidden minimized window" $restored

        # Opt-in state toast appears on a real state change and fades out.
        $toastOpt = [It]::GetDlgItem($sw, 202)
        [void][It]::SendMessageW($toastOpt, 0x00F5, [IntPtr]::Zero, [IntPtr]::Zero) # enable state toast
        Start-Sleep -Milliseconds 250
        $st0 = GetState
        if ($st0 -and $st0.Muted -eq $true) { $null = Run $exe @("unmute") 6000; Start-Sleep -Milliseconds 300 }
        $null = Run $exe @("inject", "--key", "Ctrl+Alt+Shift+F11", "--hold-ms", "120") 5000
        $sawToast = $false
        $deadline = (Get-Date).AddMilliseconds(3000)
        while ((Get-Date) -lt $deadline) {
            $th = [It]::FindClass("MicSwitchLiteToast")
            if ($th -ne [IntPtr]::Zero -and [It]::IsWindowVisible($th)) { $sawToast = $true; break }
            Start-Sleep -Milliseconds 40
        }
        Check "state toast appears on mic state change (opt-in checkbox)" $sawToast
        $toastGone = $false
        $deadline = (Get-Date).AddMilliseconds(4000)
        while ((Get-Date) -lt $deadline) {
            $th = [It]::FindClass("MicSwitchLiteToast")
            if ($th -eq [IntPtr]::Zero -or -not [It]::IsWindowVisible($th)) { $toastGone = $true; break }
            Start-Sleep -Milliseconds 80
        }
        Check "state toast fades out by itself" $toastGone
        $null = Run $exe @("inject", "--key", "Ctrl+Alt+Shift+F11", "--hold-ms", "120") 5000
        Start-Sleep -Milliseconds 500

        # Window/taskbar icon follows the mic state; unmute via hotkey plays the
        # pre-unmute confirmation sound first (anti-leak ordering).
        $null = Run $exe @("mute") 6000
        Start-Sleep -Milliseconds 500
        $iconMuted = [It]::GetIconBig($sw)
        $null = Run $exe @("inject", "--key", "Ctrl+Alt+Shift+F11", "--hold-ms", "120") 5000
        $liveAgain = $false
        $deadline = (Get-Date).AddMilliseconds(2500)
        while ((Get-Date) -lt $deadline) { $s = GetState; if ($s -and $s.Muted -eq $false) { $liveAgain = $true; break }; Start-Sleep -Milliseconds 70 }
        Start-Sleep -Milliseconds 400
        $iconLive = [It]::GetIconBig($sw)
        Check "window/taskbar icon switches with mic state" ($liveAgain -and $iconMuted -ne [IntPtr]::Zero -and $iconLive -ne [IntPtr]::Zero -and $iconMuted -ne $iconLive) ("muted=$iconMuted live=$iconLive")
        $logText = if (Test-Path $logPath) { Get-Content $logPath -Raw } else { "" }
        Check "pre-unmute sound runs before unmute (anti-leak)" ($logText -match 'notification: pre-unmute sound before unmute')

        $close = [It]::GetDlgItem($sw, 190)
        [void][It]::SendMessageW($close, 0x00F5, [IntPtr]::Zero, [IntPtr]::Zero) # BM_CLICK Close
        Start-Sleep -Milliseconds 600
        Check "Close hides settings (minimize on close)" (-not [It]::IsWindowVisible($sw))
        [void][It]::PostMessageW($tray, 0x0111, [IntPtr]1, [IntPtr]::Zero) # CMD_SHOW
        Start-Sleep -Milliseconds 700
        Check "tray Show reopens settings" ([It]::IsWindowVisible($sw))

        [void][It]::PostMessageW($tray, 0x0111, [IntPtr]3, [IntPtr]::Zero) # CMD_EXIT
        $exited = $p.WaitForExit(6000)
        Start-Sleep -Milliseconds 300
        Check "tray Exit terminates app and windows" ($exited -and [It]::FindClass("MicSwitchLiteSettings") -eq [IntPtr]::Zero -and [It]::FindClass("MicSwitchLiteOverlay") -eq [IntPtr]::Zero)
        Stop-Bg $p
        try {
            $saved = Get-Content $cfgPath -Raw | ConvertFrom-Json
            Check "config saved and valid after session" ($saved.version -eq 1)
        } catch {
            Fail "config saved and valid after session" $_.Exception.Message
        }
    }

    # ---------------------------------------------------------------- portable
    Section "Portable mode"
    $pdir = Join-Path $tmp "portable"
    New-Item -ItemType Directory -Path $pdir | Out-Null
    $pexe = Join-Path $pdir "micswitchlite.exe"
    Copy-Item $exe $pexe
    [System.IO.File]::WriteAllText((Join-Path $pdir "portable.txt"), "portable`r`n")
    $appdataCfg = Join-Path $env:APPDATA "MicSwitchLite\config.json"
    $appdataBefore = $null
    if (Test-Path $appdataCfg) { $appdataBefore = (Get-FileHash $appdataCfg -Algorithm SHA256).Hash }
    $log = Join-Path $tmp "portable"
    if ($SkipUi -or -not $hasDesktop) {
        $r = Run $pexe @("list", "input") 8000
        Check "portable exe runs" ($r.Code -eq 0) $r.Err
    } else {
        $p = StartBg $pexe @("app", "--show", "--max-seconds", "8") $log
        $sw = [IntPtr]::Zero
        $deadline = (Get-Date).AddMilliseconds(7000)
        while ((Get-Date) -lt $deadline) {
            $sw = [It]::FindClass("MicSwitchLiteSettings")
            if ($sw -ne [IntPtr]::Zero -and [It]::IsWindowVisible($sw)) { break }
            Start-Sleep -Milliseconds 100
        }
        $title = [It]::TitleOf($sw)
        Check "portable settings window title" ($title -match '\(portable\)') "title='$title'"
        $pcPath = Join-Path $pdir "config.json"
        $deadline = (Get-Date).AddMilliseconds(3000)
        while (-not (Test-Path $pcPath) -and (Get-Date) -lt $deadline) { Start-Sleep -Milliseconds 100 }
        Check "portable config created next to exe" (Test-Path $pcPath)
        $null = $p.WaitForExit(10000)
        Stop-Bg $p
    }
    $appdataAfter = $null
    if (Test-Path $appdataCfg) { $appdataAfter = (Get-FileHash $appdataCfg -Algorithm SHA256).Hash }
    Check "portable mode leaves %APPDATA% config untouched" ($appdataBefore -eq $appdataAfter)
    $portableCfgOk = $false
    try {
        $pc = Get-Content (Join-Path $pdir "config.json") -Raw | ConvertFrom-Json
        $portableCfgOk = ($pc.version -eq 1)
    } catch { }
    Check "portable config.json is valid" $portableCfgOk

    # ---------------------------------------------------------------- updater
    Section "Updater (local feed)"
    $python = Get-Command python -ErrorAction SilentlyContinue
    if (-not $python) { $python = Get-Command python3 -ErrorAction SilentlyContinue }
    if (-not $python) {
        Skip "updater feed tests" "python not found for the local HTTP server"
    } else {
        $feed = Join-Path $tmp "feed"
        New-Item -ItemType Directory -Path $feed | Out-Null
        $feedExe = Join-Path $feed "micswitchlite.exe"
        Copy-Item $exe $feedExe
        [System.IO.File]::AppendAllText($feedExe, "`nIT-NEW-BUILD-MARKER`n", (New-Object System.Text.UTF8Encoding($false)))
        [System.IO.File]::WriteAllText((Join-Path $feed "version.txt"), "9.9.9`n")
        $feedHash = (Get-FileHash $feedExe -Algorithm SHA256).Hash.ToLower()
        [System.IO.File]::WriteAllText((Join-Path $feed "micswitchlite.exe.sha256"), "$feedHash  micswitchlite.exe`n")
        $server = Start-Process -FilePath $python.Source -ArgumentList @("-m", "http.server", "$Port", "--bind", "127.0.0.1", "--directory", $feed) -PassThru -WindowStyle Hidden
        Start-Sleep -Milliseconds 1300
        try {
            $r = Run $exe @("update", "--check", "--base", "http://127.0.0.1:$Port") 8000
            Check "update --check reports 9.9.9" ($r.Out -match 'update available: .* -> 9\.9\.9') $r.Out
            $adir = Join-Path $tmp "updapp"
            New-Item -ItemType Directory -Path $adir | Out-Null
            $aexe = Join-Path $adir "micswitchlite.exe"
            Copy-Item $exe $aexe
            $r2 = Run $aexe @("update", "--install", "--base", "http://127.0.0.1:$Port") 20000
            $installedHash = (Get-FileHash $aexe -Algorithm SHA256).Hash.ToLower()
            Check "update --install swaps verified exe" ($r2.Code -eq 0 -and $installedHash -eq $feedHash) ($r2.Out + $r2.Err)
            $r3 = Run $aexe @("--version") 8000
            Check "installed copy runs and cleans old build" ($r3.Out -match 'micswitchlite' -and -not (Test-Path (Join-Path $adir "micswitchlite.old.exe")))
        } finally {
            try { $server.Kill() } catch { }
        }
    }

    # ---------------------------------------------------------------- single instance
    Section "Single instance"
    if ($SkipUi -or -not $hasDesktop) {
        Skip "single instance dialog" "no interactive desktop"
    } else {
        $cfgPath = Join-Path $tmp "single.json"
        [System.IO.File]::WriteAllText($cfgPath, (@{ version = 1; start_minimized = $true } | ConvertTo-Json -Depth 4))
        $p = StartBg $exe @("app", "--config", $cfgPath, "--max-seconds", "30") (Join-Path $tmp "single1")
        $deadline = (Get-Date).AddMilliseconds(8000)
        while ((Get-Date) -lt $deadline) {
            if ([It]::FindClass("MicSwitchLiteTray") -ne [IntPtr]::Zero) { break }
            Start-Sleep -Milliseconds 150
        }
        $p2 = StartBg $exe @("app", "--config", $cfgPath) (Join-Path $tmp "single2")
        $dlg = [IntPtr]::Zero
        $deadline = (Get-Date).AddMilliseconds(6000)
        while ((Get-Date) -lt $deadline) {
            $dlg = [It]::FindClassTitle("#32770", "MicSwitchLite")
            if ($dlg -ne [IntPtr]::Zero) { break }
            Start-Sleep -Milliseconds 150
        }
        Check "second instance shows already-running dialog" ($dlg -ne [IntPtr]::Zero)
        if ($dlg -ne [IntPtr]::Zero) {
            # MessageBox OK buttons carry control id 2; click the button itself.
            $clicked = [It]::ClickButton($dlg, "OK")
            $secondGone = $p2.WaitForExit(4000)
            Check "second instance exits after dialog" ($clicked -and $secondGone)
        }
        Stop-Bg $p2
        $tray = [It]::FindClass("MicSwitchLiteTray")
        if ($tray -ne [IntPtr]::Zero) { [void][It]::PostMessageW($tray, 0x0111, [IntPtr]3, [IntPtr]::Zero) }
        $null = $p.WaitForExit(5000)
        Stop-Bg $p
    }
} finally {
    # Restore the original microphone state no matter what happened above.
    if ($origMuted -ne $null) {
        try { SetMuted $origMuted } catch { }
    }
    Get-Process micswitchlite -ErrorAction SilentlyContinue | ForEach-Object {
        try { $_.Kill() } catch { }
    }
    if (-not $KeepTemp) { Remove-Item $tmp -Recurse -Force -ErrorAction SilentlyContinue }
}

Write-Host ""
Write-Host ("RESULT: {0} passed, {1} failed, {2} skipped" -f $script:passed, $script:failed, $script:skipped)
if ($script:failed -gt 0) { exit 1 }
exit 0