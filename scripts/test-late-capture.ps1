# Prove capture that starts just after minimize still holds the session awake.
# The fixture starts its microphone track 120 ms after the page becomes hidden.
# Alice must run a probe after the background transition, detect that track,
# stay awake while it is live, then rest normally after the track stops.
$ErrorActionPreference = "Stop"

$root = Split-Path -Parent $PSScriptRoot
$exe = Join-Path $root "target\release\alice-app.exe"
if (-not (Test-Path $exe)) {
    throw "build the app first: cargo build --release -p alice-app"
}
. (Join-Path $PSScriptRoot "lib\http-server.ps1")
Add-Type -TypeDefinition @"
using System;
using System.Threading;
using System.Runtime.InteropServices;
public static class LateNative {
    [DllImport("user32.dll")] public static extern bool ShowWindowAsync(IntPtr hWnd, int nCmdShow);
    [DllImport("user32.dll")] public static extern bool IsIconic(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
}
public static class LateFocus {
    [DllImport("user32.dll")] static extern bool SetForegroundWindow(IntPtr hWnd);
    [DllImport("user32.dll")] static extern bool BringWindowToTop(IntPtr hWnd);
    [DllImport("user32.dll")] static extern bool ShowWindowAsync(IntPtr hWnd, int nCmdShow);
    [DllImport("user32.dll")] static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] static extern bool IsIconic(IntPtr hWnd);
    [DllImport("user32.dll")] static extern bool IsWindow(IntPtr hWnd);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr hWnd, out uint pid);
    [DllImport("kernel32.dll")] static extern uint GetCurrentThreadId();
    [DllImport("user32.dll")] static extern bool AttachThreadInput(uint idAttach, uint idAttachTo, bool attach);
    static volatile bool running;
    static IntPtr target;
    static Thread worker;
    public static int Reacquired = 0;
    public static void Start(IntPtr hwnd) {
        Stop();
        target = hwnd;
        Reacquired = 0;
        running = true;
        worker = new Thread(Loop);
        worker.IsBackground = true;
        worker.Start();
    }
    static void Loop() {
        while (running) {
            if (IsWindow(target)) {
                if (IsIconic(target)) { ShowWindowAsync(target, 9); }
                IntPtr fg = GetForegroundWindow();
                if (fg != target) {
                    uint pid;
                    uint fgThread = GetWindowThreadProcessId(fg, out pid);
                    uint current = GetCurrentThreadId();
                    bool attached = fgThread != 0 && fgThread != current &&
                        AttachThreadInput(current, fgThread, true);
                    BringWindowToTop(target);
                    SetForegroundWindow(target);
                    if (attached) { AttachThreadInput(current, fgThread, false); }
                    Interlocked.Increment(ref Reacquired);
                }
            }
            Thread.Sleep(5);
        }
    }
    public static void Stop() {
        running = false;
        Thread t = worker;
        if (t != null && t.IsAlive) { t.Join(500); }
        worker = null;
    }
}
"@

function Read-AliceLog([string]$Path) {
    if (-not (Test-Path -LiteralPath $Path)) { return "" }
    try {
        $stream = [System.IO.File]::Open($Path, [System.IO.FileMode]::Open, [System.IO.FileAccess]::Read, [System.IO.FileShare]::ReadWrite)
        try {
            $buffer = New-Object System.IO.MemoryStream
            $stream.CopyTo($buffer)
            return [System.Text.Encoding]::UTF8.GetString($buffer.ToArray())
        } finally { $stream.Dispose() }
    } catch { return "" }
}

function Get-AliceWindow($Process) {
    try {
        $Process.Refresh()
        if ($Process.HasExited) { return [IntPtr]::Zero }
        return $Process.MainWindowHandle
    } catch { return [IntPtr]::Zero }
}

function Receive-Until([int]$Milliseconds) {
    $until = [DateTime]::UtcNow.AddMilliseconds($Milliseconds)
    while ([DateTime]::UtcNow -lt $until) {
        Receive-AliceHttpRequests -Server $server -Handler $handler
        Start-Sleep -Milliseconds 15
    }
}

$server = Start-AliceHttpServer
$port = $server.Port
$page = "<!doctype html><meta charset=utf-8><title>Late Capture Proof</title>" +
        "<style>body{font-family:Segoe UI,sans-serif;background:#111318;color:#f4f5f8;padding:40px}</style>" +
        "<h1>Late capture proof</h1><p id=status>starting</p>" +
        "<script>" +
        "function hit(p){ (new Image()).src = p; }" +
        "var n = 0; function beat(){ n += 1; hit('/tick?n=' + n); document.getElementById('status').textContent = 'ticks ' + n; }" +
        "beat(); setInterval(beat, 100);" +
        "hit('/late?probe=' + (typeof window.__aliceCaptureActive === 'function' ? window.__aliceCaptureActive() : 'missing'));" +
        "var started = false;" +
        "document.addEventListener('visibilitychange', function(){" +
        "  if (document.visibilityState !== 'hidden' || started) return;" +
        "  started = true; hit('/late?phase=hidden');" +
        "  setTimeout(function(){" +
        "    navigator.mediaDevices.getUserMedia({audio:true}).then(function(s){" +
        "      hit('/late?ok=1&tracks=' + s.getAudioTracks().length + '&probe=' + (typeof window.__aliceCaptureActive === 'function' ? window.__aliceCaptureActive() : 'missing'));" +
        "      setTimeout(function(){ s.getTracks().forEach(function(t){ t.stop(); }); hit('/late?stopped=1'); }, 6000);" +
        "    }).catch(function(e){ hit('/late?ok=0&name=' + e.name); });" +
        "  }, 120);" +
        "});" +
        "</script>"
$pageBytes = [System.Text.Encoding]::UTF8.GetBytes($page)
$gif = [Convert]::FromBase64String("R0lGODlhAQABAIAAAAAAAP///yH5BAEAAAAALAAAAAABAAEAAAIBRAA7")

$data = Join-Path $env:TEMP ("alice-late-" + [guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Path $data | Out-Null
$logPath = Join-Path $data "app.log"
$oldDataDir = $env:ALICE_DATA_DIR
$oldTrace = $env:ALICE_TRACE
$oldNoUpdate = $env:ALICE_NO_UPDATE
$oldNoRest = $env:ALICE_NO_REST
$oldFakeMedia = $env:ALICE_FAKE_MEDIA
$env:ALICE_DATA_DIR = $data
$env:ALICE_TRACE = "1"
$env:ALICE_NO_UPDATE = "1"
Remove-Item Env:ALICE_NO_REST -ErrorAction SilentlyContinue
# This PC has no microphone; Alice adds Chromium's fake capture device.
$env:ALICE_FAKE_MEDIA = "1"

$app = $null
$keeper = $false
$failed = $false
$clock = [System.Diagnostics.Stopwatch]::StartNew()
$ticks = New-Object System.Collections.Generic.List[object]
$events = New-Object System.Collections.Generic.List[object]
$checks = New-Object System.Collections.Generic.List[object]

$handler = {
    param($request)
    $path = $request.Path
    $now = $clock.ElapsedMilliseconds
    if ($path -eq "/page") {
        Send-AliceHttpResponse -Request $request -ContentType "text/html; charset=utf-8" -Body $pageBytes
    } elseif ($path -match '^/tick\?n=(\d+)$') {
        $ticks.Add([pscustomobject]@{ N = [int]$Matches[1]; Ms = $now })
        Send-AliceHttpResponse -Request $request -ContentType "image/gif" -Body $gif
    } elseif ($path -like "/late?*") {
        $events.Add([pscustomobject]@{ Path = $path; Ms = $now })
        Send-AliceHttpResponse -Request $request -ContentType "image/gif" -Body $gif
    } else {
        Send-AliceHttpResponse -Request $request -Status "404 Not Found"
    }
}

try {
    $url = "http://127.0.0.1:$port/page"
    $app = Start-Process -FilePath $exe -ArgumentList @($url) -PassThru

    $hwnd = [IntPtr]::Zero
    $readyUntil = [DateTime]::UtcNow.AddSeconds(20)
    while ([DateTime]::UtcNow -lt $readyUntil) {
        Receive-AliceHttpRequests -Server $server -Handler $handler
        if ($hwnd -eq [IntPtr]::Zero) {
            $hwnd = Get-AliceWindow $app
            if ($hwnd -ne [IntPtr]::Zero) {
                [LateFocus]::Start($hwnd)
                $keeper = $true
            }
        }
        $logNow = Read-AliceLog $logPath
        if ($hwnd -ne [IntPtr]::Zero -and $ticks.Count -ge 3 -and
            $logNow -match "tab 1 ready") { break }
        Start-Sleep -Milliseconds 25
    }
    Receive-Until 200
    $log = Read-AliceLog $logPath
    $ready = ($hwnd -ne [IntPtr]::Zero) -and ($ticks.Count -ge 3) -and ($log -match "tab 1 ready")
    $checks.Add(@{ Name = "fixture page ready before minimize"; Ok = $ready })
    if (-not $ready) { throw "app window or fixture page did not become ready" }

    # Minimize with no capture or audio. The page starts its track 120 ms
    # after it becomes hidden, just after the background transition probe.
    [LateFocus]::Stop()
    $keeper = $false
    $minOffset = (Read-AliceLog $logPath).Length
    $minStartTick = $ticks.Count
    $minStart = $clock.ElapsedMilliseconds
    [LateNative]::ShowWindowAsync($hwnd, 6) | Out-Null

    # The late track must be detected before the session rests.
    $activeUntil = [DateTime]::UtcNow.AddSeconds(3)
    $activeSeen = $false
    $permissionMs = -1
    $restMs = -1
    $activeMs = -1
    while ([DateTime]::UtcNow -lt $activeUntil) {
        Receive-AliceHttpRequests -Server $server -Handler $handler
        $logNow = Read-AliceLog $logPath
        $segment = if ($logNow.Length -ge $minOffset) { $logNow.Substring($minOffset) } else { "" }
        $offsetMs = $clock.ElapsedMilliseconds - $minStart
        if ($permissionMs -lt 0 -and $segment -match "permission allowed") { $permissionMs = $offsetMs }
        if ($segment -match "tab 1 capture active") {
            $activeSeen = $true
            if ($activeMs -lt 0) { $activeMs = $offsetMs }
            break
        }
        if ($segment -match "session resting") {
            if ($restMs -lt 0) { $restMs = $offsetMs }
            break
        }
        Start-Sleep -Milliseconds 20
    }
    Write-Output ("info  timeline: permissionMs=" + $permissionMs + " restMs=" + $restMs + " activeMs=" + $activeMs)
    $eventsEarly = ($events | ForEach-Object { $_.Path }) -join " "
    $logNow = Read-AliceLog $logPath
    $segment = if ($logNow.Length -ge $minOffset) { $logNow.Substring($minOffset) } else { "" }
    $checks.Add(@{ Name = "late microphone request allowed and counted by the probe"; Ok = (($eventsEarly -match "/late\?ok=1&tracks=1&probe=1") -and ($eventsEarly -match "/late\?probe=0") -and ($eventsEarly -match "/late\?phase=hidden") -and ($logNow -match "permission allowed . tab 1 . kind 1")) })
    $checks.Add(@{ Name = "capture started just after minimize was detected"; Ok = $activeSeen })
    if (-not $activeSeen) {
        $tail = if ($logNow.Length -gt 2000) { $logNow.Substring($logNow.Length - 2000) } else { $logNow }
        Write-Output "info  events: $eventsEarly"
        Write-Output "info  log tail:"
        Write-Output $tail
    }

    # Once detected, the live track must hold the session awake and keep the
    # page running while Alice is minimized.
    $holdStartTick = $ticks.Count
    $holdStart = $clock.ElapsedMilliseconds
    Receive-Until 2200
    $holdLog = Read-AliceLog $logPath
    $holdSegment = if ($holdLog.Length -ge $minOffset) { $holdLog.Substring($minOffset) } else { "" }
    $holdTicks = $ticks.Count - $holdStartTick
    $checks.Add(@{ Name = "late capture held the session awake"; Ok = ($activeSeen -and ($holdSegment -notmatch "session resting") -and ($holdSegment -notmatch "tab 1 sleeping") -and ($holdSegment -match "tab 1 capture active")) })
    $checks.Add(@{ Name = "page kept ticking during the late capture hold"; Ok = ($holdTicks -ge 12) })
    Write-Output ("info  late hold: ticks=" + $holdTicks + " elapsedMs=" + ($clock.ElapsedMilliseconds - $holdStart) + " events=" + $eventsEarly)

    # Track stops 6 s after it starts, then the normal rest path must run.
    $rested = $false
    $restUntil = [DateTime]::UtcNow.AddSeconds(12)
    while ([DateTime]::UtcNow -lt $restUntil) {
        Receive-AliceHttpRequests -Server $server -Handler $handler
        $logNow = Read-AliceLog $logPath
        $segment = if ($logNow.Length -ge $minOffset) { $logNow.Substring($minOffset) } else { "" }
        if ($segment -match "tab 1 capture stopped" -and $segment -match "session resting" -and $segment -match "tab 1 sleeping" -and $segment -match "rest trim") {
            $rested = $true
            break
        }
        Start-Sleep -Milliseconds 25
    }
    $finalLog = Read-AliceLog $logPath
    $stoppedIndex = $finalLog.LastIndexOf("tab 1 capture stopped")
    $restIndex = $finalLog.LastIndexOf("session resting")
    $checks.Add(@{ Name = "late capture stopped before session rest"; Ok = ($rested -and $stoppedIndex -ge $minOffset -and $restIndex -gt $stoppedIndex) })
    if (-not $rested) {
        $tail = if ($finalLog.Length -gt 2500) { $finalLog.Substring($finalLog.Length - 2500) } else { $finalLog }
        Write-Output "info  log tail:"
        Write-Output $tail
    }

    foreach ($check in $checks) {
        if ($check.Ok) { Write-Output ("PASS  " + $check.Name) }
        else { Write-Output ("FAIL  " + $check.Name); $failed = $true }
    }
    $eventsText = ($events | ForEach-Object { $_.Path + "@" + ($_.Ms - $minStart) + "ms" }) -join " "
    Write-Output ("info  ticks=" + $ticks.Count + " events=" + $eventsText)
    if (-not $failed) {
        Write-Output "all late capture hold checks passed"
    }
}
catch {
    Write-Output ("FAIL  proof error: " + $_.Exception.Message)
    if (Test-Path $logPath) {
        Write-Output "--- app.log ---"
        Get-Content $logPath -Encoding UTF8 | Write-Output
    }
    $failed = $true
}
finally {
    if ($keeper) { [LateFocus]::Stop() }
    if ($app -and -not $app.HasExited) {
        Stop-Process -Id $app.Id -Force -ErrorAction SilentlyContinue
    }
    Stop-AliceHttpServer $server
    if ($null -eq $oldDataDir) { Remove-Item Env:ALICE_DATA_DIR -ErrorAction SilentlyContinue } else { $env:ALICE_DATA_DIR = $oldDataDir }
    if ($null -eq $oldTrace) { Remove-Item Env:ALICE_TRACE -ErrorAction SilentlyContinue } else { $env:ALICE_TRACE = $oldTrace }
    if ($null -eq $oldNoUpdate) { Remove-Item Env:ALICE_NO_UPDATE -ErrorAction SilentlyContinue } else { $env:ALICE_NO_UPDATE = $oldNoUpdate }
    if ($null -eq $oldNoRest) { Remove-Item Env:ALICE_NO_REST -ErrorAction SilentlyContinue } else { $env:ALICE_NO_REST = $oldNoRest }
    if ($null -eq $oldFakeMedia) { Remove-Item Env:ALICE_FAKE_MEDIA -ErrorAction SilentlyContinue } else { $env:ALICE_FAKE_MEDIA = $oldFakeMedia }
    for ($try = 0; $try -lt 15 -and (Test-Path $data); $try++) {
        Remove-Item -Recurse -Force $data -ErrorAction SilentlyContinue
        if (Test-Path $data) { Start-Sleep -Milliseconds 200 }
    }
}

if ($failed) { exit 1 }
exit 0
