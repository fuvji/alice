# Prove cross-origin iframe capture holds the session and that page scripts
# cannot replace the capture probe to pin the session awake. The top page is
# served from 127.0.0.1 and embeds an iframe from 127.0.0.2 (another origin).
# The iframe holds a microphone track; the top page has no capture or audio
# and tries to overwrite the probe with a function that returns a positive
# count. Alice must stay awake while the iframe captures, then rest after the
# iframe stops even though the top page's overwrite attempt failed.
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
public static class FrameNative {
    [DllImport("user32.dll")] public static extern bool ShowWindowAsync(IntPtr hWnd, int nCmdShow);
    [DllImport("user32.dll")] public static extern bool IsIconic(IntPtr hWnd);
}
public static class FrameFocus {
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
    public static void Start(IntPtr hwnd) {
        Stop();
        target = hwnd;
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

function Pump([int]$Milliseconds) {
    $until = [DateTime]::UtcNow.AddMilliseconds($Milliseconds)
    while ([DateTime]::UtcNow -lt $until) {
        if ($topServer.Listener.Pending()) { Receive-AliceHttpRequest -Server $topServer -Handler $topHandler }
        if ($frameServer.Listener.Pending()) { Receive-AliceHttpRequest -Server $frameServer -Handler $frameHandler }
        Start-Sleep -Milliseconds 12
    }
}

$topServer = Start-AliceHttpServer
$frameServer = Start-AliceHttpServer
$topPort = $topServer.Port
$framePort = $frameServer.Port
$frameOrigin = "http://127.0.0.2:$framePort"
$topOrigin = "http://127.0.0.1:$topPort"

$topPage = "<!doctype html><meta charset=utf-8><title>Frame Capture Proof</title>" +
    "<style>body{background:#12141a;color:#f4f5f8;font-family:Segoe UI,sans-serif;padding:24px}iframe{width:320px;height:180px;border:1px solid #444}</style>" +
    "<h1>Cross-origin frame capture proof</h1><p id=s>top</p>" +
    "<iframe id=frame src='$frameOrigin/iframe' allow='microphone; camera; autoplay'></iframe>" +
    "<script>" +
    "function hit(p){ (new Image()).src = p; }" +
    "var n = 0; function beat(){ n += 1; hit('/tick?n=' + n); document.getElementById('s').textContent = 'ticks ' + n; }" +
    "beat(); setInterval(beat, 100);" +
    "var nativeProbe = window.__aliceCaptureActive;" +
    "var kept1 = false, defineThrew = false, kept2 = false, value = -1, cross = 0;" +
    "try { window.__aliceCaptureActive = function(){ return 9; }; } catch (_) {}" +
    "kept1 = (window.__aliceCaptureActive === nativeProbe);" +
    "try { Object.defineProperty(window, '__aliceCaptureActive', { value: function(){ return 9; } }); } catch (_) { defineThrew = true; }" +
    "kept2 = (window.__aliceCaptureActive === nativeProbe);" +
    "try { value = window.__aliceCaptureActive(); } catch (_) { value = -2; }" +
    "setTimeout(function(){" +
    "  try { var d = document.getElementById('frame').contentWindow.document; cross = d ? 0 : 0; } catch (_) { cross = 1; }" +
    "  hit('/top?kept1=' + (kept1 ? 1 : 0) + '&define=' + (defineThrew ? 1 : 0) + '&kept2=' + (kept2 ? 1 : 0) + '&value=' + value + '&cross=' + cross);" +
    "}, 500);" +
    "</script>";

$iframePage = "<!doctype html><meta charset=utf-8><title>Capture Frame</title>" +
    "<style>body{background:#161a24;color:#dfe3f0;font-family:Segoe UI,sans-serif;margin:0;padding:10px}</style>" +
    "<p id=s>frame</p><script>" +
    "function hit(p){ (new Image()).src = p; }" +
    "var nativeProbe = window.__aliceCaptureActive;" +
    "var kept = false, defineThrew = false, value = -1;" +
    "try { window.__aliceCaptureActive = function(){ return 7; }; } catch (_) {}" +
    "kept = (window.__aliceCaptureActive === nativeProbe);" +
    "try { Object.defineProperty(window, '__aliceCaptureActive', { value: function(){ return 7; } }); } catch (_) { defineThrew = true; }" +
    "try { value = window.__aliceCaptureActive(); } catch (_) { value = -2; }" +
    "hit('/iframe-loaded?origin=' + encodeURIComponent(location.origin));" +
    "hit('/itamper?kept=' + (kept ? 1 : 0) + '&define=' + (defineThrew ? 1 : 0) + '&value=' + value);" +
    "var ticks = 0; function beat(){ ticks += 1; document.getElementById('s').textContent = 'frame ticks ' + ticks; } beat(); setInterval(beat, 100);" +
    "setTimeout(function(){" +
    "  if (navigator.mediaDevices && navigator.mediaDevices.getUserMedia) {" +
    "    navigator.mediaDevices.getUserMedia({audio:true}).then(function(s){" +
    "      hit('/icall?ok=1&tracks=' + s.getAudioTracks().length + '&origin=' + encodeURIComponent(location.origin));" +
    "      setTimeout(function(){ s.getTracks().forEach(function(t){ t.stop(); }); hit('/icall?stopped=1'); }, 7000);" +
    "    }).catch(function(e){ hit('/icall?ok=0&name=' + e.name); });" +
    "  } else { hit('/icall?ok=0&name=nodevices'); }" +
    "}, 1200);" +
    "</script>";

$topBytes = [System.Text.Encoding]::UTF8.GetBytes($topPage)
$frameBytes = [System.Text.Encoding]::UTF8.GetBytes($iframePage)
$gif = [Convert]::FromBase64String("R0lGODlhAQABAIAAAAAAAP///yH5BAEAAAAALAAAAAABAAEAAAIBRAA7")

$data = Join-Path $env:TEMP ("alice-frame-" + [guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Path $data | Out-Null
$oldDataDir = $env:ALICE_DATA_DIR
$oldTrace = $env:ALICE_TRACE
$oldNoUpdate = $env:ALICE_NO_UPDATE
$oldNoRest = $env:ALICE_NO_REST
$oldFakeMedia = $env:ALICE_FAKE_MEDIA
$env:ALICE_DATA_DIR = $data
$env:ALICE_TRACE = "1"
$env:ALICE_NO_UPDATE = "1"
Remove-Item Env:ALICE_NO_REST -ErrorAction SilentlyContinue
$env:ALICE_FAKE_MEDIA = "1"

$app = $null
$keeper = $false
$failed = $false
$clock = [System.Diagnostics.Stopwatch]::StartNew()
$ticks = New-Object System.Collections.Generic.List[object]
$topEvents = New-Object System.Collections.Generic.List[object]
$frameEvents = New-Object System.Collections.Generic.List[object]
$checks = New-Object System.Collections.Generic.List[object]
$logPath = Join-Path $data "app.log"

$topHandler = {
    param($request)
    $path = $request.Path
    $now = $clock.ElapsedMilliseconds
    if ($path -eq "/frame") {
        Send-AliceHttpResponse -Request $request -ContentType "text/html; charset=utf-8" -Body $topBytes
    } elseif ($path -match '^/tick\?n=(\d+)$') {
        $ticks.Add([pscustomobject]@{ N = [int]$Matches[1]; Ms = $now })
        Send-AliceHttpResponse -Request $request -ContentType "image/gif" -Body $gif
    } elseif ($path -like "/top?*") {
        $topEvents.Add([pscustomobject]@{ Path = $path; Ms = $now })
        Send-AliceHttpResponse -Request $request -ContentType "image/gif" -Body $gif
    } else {
        Send-AliceHttpResponse -Request $request -Status "404 Not Found"
    }
}
$frameHandler = {
    param($request)
    $path = $request.Path
    $now = $clock.ElapsedMilliseconds
    if ($path -eq "/iframe") {
        Send-AliceHttpResponse -Request $request -ContentType "text/html; charset=utf-8" -Body $frameBytes
    } elseif ($path -like "/iframe-loaded*" -or $path -like "/itamper*" -or $path -like "/icall*") {
        $frameEvents.Add([pscustomobject]@{ Path = $path; Ms = $now })
        Send-AliceHttpResponse -Request $request -ContentType "image/gif" -Body $gif
    } else {
        Send-AliceHttpResponse -Request $request -Status "404 Not Found"
    }
}

try {
    $url = "$topOrigin/frame"
    $app = Start-Process -FilePath $exe -ArgumentList @($url) -PassThru

    $hwnd = [IntPtr]::Zero
    $readyUntil = [DateTime]::UtcNow.AddSeconds(25)
    while ([DateTime]::UtcNow -lt $readyUntil) {
        if ($topServer.Listener.Pending()) { Receive-AliceHttpRequest -Server $topServer -Handler $topHandler }
        if ($frameServer.Listener.Pending()) { Receive-AliceHttpRequest -Server $frameServer -Handler $frameHandler }
        if ($hwnd -eq [IntPtr]::Zero) {
            $hwnd = Get-AliceWindow $app
            if ($hwnd -ne [IntPtr]::Zero) {
                [FrameFocus]::Start($hwnd)
                $keeper = $true
            }
        }
        $frameText = ($frameEvents | ForEach-Object { $_.Path }) -join " "
        $logNow = Read-AliceLog $logPath
        if ($hwnd -ne [IntPtr]::Zero -and $ticks.Count -ge 3 -and
            ($frameText -match "/icall\?ok=") -and ($logNow -match "tab 1 ready")) { break }
        Start-Sleep -Milliseconds 20
    }
    Pump 300
    $frameText = ($frameEvents | ForEach-Object { $_.Path }) -join " "
    $log = Read-AliceLog $logPath
    $ready = ($hwnd -ne [IntPtr]::Zero) -and ($ticks.Count -ge 3) -and ($frameText -match "/iframe-loaded") -and ($log -match "tab 1 ready")
    $checks.Add(@{ Name = "top page and cross-origin iframe loaded"; Ok = $ready })
    if (-not $ready) { throw ("fixture did not become ready; frame events: " + $frameText) }

    $topText = ($topEvents | ForEach-Object { $_.Path }) -join " "
    $checks.Add(@{ Name = "iframe is cross-origin"; Ok = ($frameText -match "origin=http%3A%2F%2F127\.0\.0\.2") -and ($topText -match "cross=1") })
    $checks.Add(@{ Name = "top page could not pin the probe with assignment or defineProperty"; Ok = ($topText -match "kept1=1") -and ($topText -match "define=1") -and ($topText -match "kept2=1") -and ($topText -match "value=0") })
    $checks.Add(@{ Name = "iframe page could not overwrite its probe"; Ok = ($frameText -match "kept=1") -and ($frameText -match "define=1") -and ($frameText -match "value=0") })
    $callOk = ($frameText -match "/icall\?ok=1")
    $checks.Add(@{ Name = "iframe microphone request allowed with fake capture device"; Ok = ($callOk -and ($log -match "permission allowed . tab 1 . kind 1")) })
    if (-not $callOk) {
        Write-Output ("info  iframe call: " + $frameText)
    }

    # Minimize while only the iframe holds the microphone.
    [FrameFocus]::Stop()
    $keeper = $false
    $minOffset = (Read-AliceLog $logPath).Length
    $minStartTick = $ticks.Count
    $minStart = $clock.ElapsedMilliseconds
    [FrameNative]::ShowWindowAsync($hwnd, 6) | Out-Null

    Pump 2800
    $holdLog = Read-AliceLog $logPath
    $holdSegment = if ($holdLog.Length -ge $minOffset) { $holdLog.Substring($minOffset) } else { "" }
    $holdTicks = $ticks.Count - $minStartTick
    $holdElapsed = $clock.ElapsedMilliseconds - $minStart
    $holdFrameText = ($frameEvents | Where-Object { $_.Ms -ge $minStart -and $_.Ms -le ($minStart + $holdElapsed) } | ForEach-Object { $_.Path }) -join " "
    $checks.Add(@{ Name = "iframe capture detected as active by the top-level probe"; Ok = ($holdLog -match "tab 1 capture active") })
    $checks.Add(@{ Name = "minimized session stayed awake while the iframe captured"; Ok = (($holdSegment -notmatch "session resting") -and ($holdSegment -notmatch "tab 1 sleeping") -and ($holdLog -match "tab 1 capture active")) })
    $checks.Add(@{ Name = "top page kept ticking during the iframe hold"; Ok = ($holdTicks -ge 15 -and $holdFrameText -notmatch "stopped=1") })
    Write-Output ("info  hold window: ticks=" + $holdTicks + " elapsedMs=" + $holdElapsed + " iframe=" + $holdFrameText)

    # The iframe stops its track after 7 s. The host must notice and rest even
    # though the top page tried to overwrite the probe with a positive result.
    $rested = $false
    $restUntil = [DateTime]::UtcNow.AddSeconds(18)
    $restSegment = ""
    while ([DateTime]::UtcNow -lt $restUntil) {
        if ($topServer.Listener.Pending()) { Receive-AliceHttpRequest -Server $topServer -Handler $topHandler }
        if ($frameServer.Listener.Pending()) { Receive-AliceHttpRequest -Server $frameServer -Handler $frameHandler }
        $logNow = Read-AliceLog $logPath
        $segment = if ($logNow.Length -ge $minOffset) { $logNow.Substring($minOffset) } else { "" }
        if ($segment -match "tab 1 capture stopped" -and $segment -match "session resting" -and $segment -match "tab 1 sleeping" -and $segment -match "rest trim") {
            $rested = $true
            $restSegment = $segment
            break
        }
        Start-Sleep -Milliseconds 25
    }
    $finalLog = Read-AliceLog $logPath
    $stoppedIndex = $finalLog.LastIndexOf("tab 1 capture stopped")
    $restIndex = $finalLog.LastIndexOf("session resting")
    $checks.Add(@{ Name = "iframe capture end detected and session rested"; Ok = ($rested -and $stoppedIndex -ge 0 -and $restIndex -gt $stoppedIndex) })
    if (-not $rested) {
        $tail = if ($finalLog.Length -gt 2500) { $finalLog.Substring($finalLog.Length - 2500) } else { $finalLog }
        Write-Output "info  log tail:"
        Write-Output $tail
    }

    foreach ($check in $checks) {
        if ($check.Ok) { Write-Output ("PASS  " + $check.Name) }
        else { Write-Output ("FAIL  " + $check.Name); $failed = $true }
    }
    Write-Output ("info  ticks=" + $ticks.Count + " top=" + $topText + " frame=" + $frameText)
    if (-not $failed) {
        Write-Output "all cross-origin frame capture and probe tamper checks passed"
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
    if ($keeper) { [FrameFocus]::Stop() }
    if ($app -and -not $app.HasExited) {
        Stop-Process -Id $app.Id -Force -ErrorAction SilentlyContinue
    }
    Stop-AliceHttpServer $topServer
    Stop-AliceHttpServer $frameServer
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
