# Prove background media holds: a tone and a live capture track keep the session
# awake and the page ticking while Alice is minimized; when both end the normal
# rest path resumes, and restoring wakes the page again. Also checks that pages
# see prefers-color-scheme: dark and that microphone permission is allowed.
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
public static class MediaNative {
    [DllImport("user32.dll")] public static extern bool ShowWindowAsync(IntPtr hWnd, int nCmdShow);
    [DllImport("user32.dll")] public static extern bool IsIconic(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
}
public static class MediaFocus {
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

function New-ToneWav([int]$Rate = 8000, [double]$Seconds = 1.0, [double]$Freq = 440) {
    $count = [int]($Rate * $Seconds)
    $dataLen = $count * 2
    $bytes = New-Object byte[] (44 + $dataLen)
    $ascii = [System.Text.Encoding]::ASCII
    [Array]::Copy($ascii.GetBytes("RIFF"), 0, $bytes, 0, 4)
    [BitConverter]::GetBytes([int](36 + $dataLen)).CopyTo($bytes, 4)
    [Array]::Copy($ascii.GetBytes("WAVEfmt "), 0, $bytes, 8, 8)
    [BitConverter]::GetBytes([int]16).CopyTo($bytes, 16)
    [BitConverter]::GetBytes([int16]1).CopyTo($bytes, 20)
    [BitConverter]::GetBytes([int16]1).CopyTo($bytes, 22)
    [BitConverter]::GetBytes([int]$Rate).CopyTo($bytes, 24)
    [BitConverter]::GetBytes([int]($Rate * 2)).CopyTo($bytes, 28)
    [BitConverter]::GetBytes([int16]2).CopyTo($bytes, 32)
    [BitConverter]::GetBytes([int16]16).CopyTo($bytes, 34)
    [Array]::Copy($ascii.GetBytes("data"), 0, $bytes, 36, 4)
    [BitConverter]::GetBytes([int]$dataLen).CopyTo($bytes, 40)
    for ($i = 0; $i -lt $count; $i++) {
        $sample = [int16]([Math]::Sin(2 * [Math]::PI * $Freq * $i / $Rate) * 7000)
        $bytes[44 + $i * 2] = [byte]($sample -band 0xff)
        $bytes[45 + $i * 2] = [byte](($sample -shr 8) -band 0xff)
    }
    return $bytes
}

$server = Start-AliceHttpServer
$port = $server.Port
$tone = New-ToneWav
$page = "<!doctype html><meta charset=utf-8><title>Media Hold Proof</title>" +
        "<style>body{font-family:Segoe UI,sans-serif;background:#111318;color:#f4f5f8;padding:40px}</style>" +
        "<h1>Media hold proof</h1><p id=status>starting</p>" +
        "<audio id=a autoplay loop src='/tone.wav'></audio>" +
        "<script>" +
        "function hit(p){ (new Image()).src = p; }" +
        "var mq = matchMedia('(prefers-color-scheme: dark)');" +
        "var dark = mq.matches;" +
        "hit('/report?dark=' + (dark ? '1' : '0'));" +
        "mq.addEventListener('change', function(){ hit('/scheme-change?dark=' + (mq.matches ? '1' : '0')); });" +
        "setTimeout(function(){ hit('/report2?dark=' + (matchMedia('(prefers-color-scheme: dark)').matches ? '1' : '0')); }, 1500);" +
        "var n = 0; function beat(){ n += 1; hit('/tick?n=' + n); document.getElementById('status').textContent = 'ticks ' + n; }" +
        "beat(); setInterval(beat, 100);" +
        "var a = document.getElementById('a');" +
        "a.play().then(function(){ hit('/audio?ev=playing'); }).catch(function(e){ hit('/audio?ev=blocked&name=' + e.name); });" +
        "setTimeout(function(){ a.pause(); hit('/audio?ev=paused'); }, 7000);" +
        "var stream = null;" +
        "if (navigator.mediaDevices && navigator.mediaDevices.getUserMedia) {" +
        "  navigator.mediaDevices.getUserMedia({audio:true}).then(function(s){" +
        "    stream = s; hit('/call?ok=1&tracks=' + s.getAudioTracks().length);" +
        "    setTimeout(function(){ s.getTracks().forEach(function(t){ t.stop(); }); hit('/call?stopped=1'); }, 12000);" +
        "  }).catch(function(e){ hit('/call?ok=0&name=' + e.name); });" +
        "} else { hit('/call?ok=0&name=nodevices'); }" +
        "</script>"
$pageBytes = [System.Text.Encoding]::UTF8.GetBytes($page)
$gif = [Convert]::FromBase64String("R0lGODlhAQABAIAAAAAAAP///yH5BAEAAAAALAAAAAABAAEAAAIBRAA7")

$data = Join-Path $env:TEMP ("alice-media-" + [guid]::NewGuid().ToString("N"))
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
# Test fixture has no microphone; Alice adds Chromium's fake capture device.
$env:ALICE_FAKE_MEDIA = "1"

$app = $null
$keeper = $false
$failed = $false
$clock = [System.Diagnostics.Stopwatch]::StartNew()
$ticks = New-Object System.Collections.Generic.List[object]
$events = New-Object System.Collections.Generic.List[object]
$pageLoads = 0
$checks = New-Object System.Collections.Generic.List[object]
$logPath = Join-Path $data "app.log"

$handler = {
    param($request)
    $path = $request.Path
    $now = $clock.ElapsedMilliseconds
    if ($path -eq "/page") {
        $script:pageLoads += 1
        Send-AliceHttpResponse -Request $request -ContentType "text/html; charset=utf-8" -Body $pageBytes
    } elseif ($path -eq "/tone.wav") {
        Send-AliceHttpResponse -Request $request -ContentType "audio/wav" -Body $tone
    } elseif ($path -match '^/tick\?n=(\d+)$') {
        $ticks.Add([pscustomobject]@{ N = [int]$Matches[1]; Ms = $now })
        Send-AliceHttpResponse -Request $request -ContentType "image/gif" -Body $gif
    } elseif ($path -like "/report*" -or $path -like "/scheme-change*" -or $path -like "/audio*" -or $path -like "/call*") {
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
                [MediaFocus]::Start($hwnd)
                $keeper = $true
            }
        }
        $logNow = Read-AliceLog $logPath
        if ($hwnd -ne [IntPtr]::Zero -and $ticks.Count -ge 3 -and
            $logNow -match "tab 1 ready") { break }
        Start-Sleep -Milliseconds 25
    }
    # Wait up to 5 s for the page's audio play promise and the permission event.
    $mediaUntil = [DateTime]::UtcNow.AddSeconds(5)
    while ([DateTime]::UtcNow -lt $mediaUntil) {
        Receive-AliceHttpRequests -Server $server -Handler $handler
        $eventsNow = ($events | ForEach-Object { $_.Path }) -join " "
        $logNow = Read-AliceLog $logPath
        $toneSeen = ($eventsNow -match "/audio\?ev=(playing|blocked)") -and ($logNow -match "tab 1 audio audible=")
        $callSeen = ($eventsNow -match "/call\?ok=")
        if ($toneSeen -and $callSeen) { break }
        Start-Sleep -Milliseconds 25
    }
    Receive-Until 200
    $log = Read-AliceLog $logPath
    $ready = ($hwnd -ne [IntPtr]::Zero) -and ($ticks.Count -ge 3) -and ($log -match "tab 1 ready")
    $checks.Add(@{ Name = "fixture page ready"; Ok = $ready })
    if (-not $ready) { throw "app window or fixture page did not become ready" }

    $eventsText = ($events | ForEach-Object { $_.Path }) -join " "
    $checks.Add(@{ Name = "page saw prefers-color-scheme: dark"; Ok = ($eventsText -match "/report\?dark=1") })
    $checks.Add(@{ Name = "autoplay tone played"; Ok = ($eventsText -match "/audio\?ev=playing") -and ($log -match "tab 1 audio audible=true") })
    $callOk = ($eventsText -match "/call\?ok=1")
    $callPermission = ($log -match "permission allowed . tab 1 . kind 1")
    if (-not $callOk -or -not ($log -match "tab 1 audio audible=true")) {
        Write-Output ("info  early events: " + $eventsText)
    }

    # Minimize while both the tone and the capture track are live.
    [MediaFocus]::Stop()
    $keeper = $false
    $minOffset = (Read-AliceLog $logPath).Length
    $minStartTick = $ticks.Count
    $minStart = $clock.ElapsedMilliseconds
    [MediaNative]::ShowWindowAsync($hwnd, 6) | Out-Null

    # 2.6 s of minimized media hold: no rest, no sleep, page keeps ticking.
    $holdUntil = [DateTime]::UtcNow.AddMilliseconds(2600)
    while ([DateTime]::UtcNow -lt $holdUntil) {
        Receive-AliceHttpRequests -Server $server -Handler $handler
        Start-Sleep -Milliseconds 15
    }
    $holdLog = Read-AliceLog $logPath
    $holdSegment = if ($holdLog.Length -ge $minOffset) { $holdLog.Substring($minOffset) } else { "" }
    $holdTicks = $ticks.Count - $minStartTick
    $holdElapsed = $clock.ElapsedMilliseconds - $minStart
    $holdEvents = ($events | Where-Object { $_.Ms -ge $minStart -and $_.Ms -le ($minStart + $holdElapsed) } | ForEach-Object { $_.Path }) -join " "
    $captureActive = ($callOk -and $callPermission -and ($holdLog -match "tab 1 capture active"))
    $checks.Add(@{ Name = "microphone capture allowed and detected"; Ok = $captureActive })
    if (-not $callOk) {
        $callEvent = $events | Where-Object { $_.Path -like "/call*" } | Select-Object -First 1
        Write-Output ("info  call request: " + $callEvent.Path)
    }
    $checks.Add(@{ Name = "minimized audio+capture held the session awake (no rest, no sleep)"; Ok = (($holdSegment -notmatch "session resting") -and ($holdSegment -notmatch "tab 1 sleeping") -and ($holdLog -match "tab 1 capture active") -and ($holdLog -match "tab 1 audio audible=true")) })
    $checks.Add(@{ Name = "page kept ticking during minimized media hold"; Ok = ($holdTicks -ge 15 -and $holdEvents -notmatch "ev=paused" -and $holdEvents -notmatch "stopped=1") })
    Write-Output ("info  hold window: ticks=" + $holdTicks + " elapsedMs=" + $holdElapsed + " events=" + $holdEvents)

    # Wait through the audio pause (7 s page timer) and capture stop (12 s),
    # then for rest, sleep and trim while Alice is still minimized.
    $rested = $false
    $restUntil = [DateTime]::UtcNow.AddSeconds(16)
    $restSegment = ""
    while ([DateTime]::UtcNow -lt $restUntil) {
        Receive-AliceHttpRequests -Server $server -Handler $handler
        $logNow = Read-AliceLog $logPath
        $segment = if ($logNow.Length -ge $minOffset) { $logNow.Substring($minOffset) } else { "" }
        if ($segment -match "session resting" -and $segment -match "tab 1 sleeping" -and $segment -match "rest trim") {
            $rested = $true
            $restSegment = $segment
            break
        }
        Start-Sleep -Milliseconds 25
    }
    $finalLog = Read-AliceLog $logPath
    $audioPaused = ($finalLog -match "tab 1 audio audible=false")
    $captureStopped = ($finalLog -match "tab 1 capture stopped")
    $restIndex = $finalLog.LastIndexOf("session resting")
    $stoppedIndex = $finalLog.LastIndexOf("tab 1 capture stopped")
    $pausedIndex = $finalLog.LastIndexOf("tab 1 audio audible=false")
    $checks.Add(@{ Name = "tone ended and capture stopped before rest"; Ok = ($audioPaused -and $captureStopped -and $rested) })
    if ($callOk) {
        $checks.Add(@{ Name = "capture kept the session awake after the tone paused"; Ok = ($pausedIndex -ge 0 -and $stoppedIndex -gt $pausedIndex -and $restIndex -gt $stoppedIndex) })
    } else {
        $checks.Add(@{ Name = "session rested after the tone paused (capture unavailable on this device)"; Ok = ($audioPaused -and $rested) })
    }

    # Script must go quiet in rest.
    Receive-Until 250
    $ticksAtRest = $ticks.Count
    Receive-Until 900
    $ticksQuiet = $ticks.Count
    $checks.Add(@{ Name = "page script stopped during rest"; Ok = ($rested -and $ticksAtRest -gt 0 -and $ticksQuiet -eq $ticksAtRest) })

    # Restore and confirm wake + continuing page.
    [MediaNative]::ShowWindowAsync($hwnd, 9) | Out-Null
    Start-Sleep -Milliseconds 150
    [MediaFocus]::Start($hwnd)
    $keeper = $true
    $woke = $false
    $wakeUntil = [DateTime]::UtcNow.AddSeconds(12)
    $wakeOffset = $finalLog.Length
    while ([DateTime]::UtcNow -lt $wakeUntil) {
        Receive-AliceHttpRequests -Server $server -Handler $handler
        $logNow = Read-AliceLog $logPath
        $segment = if ($logNow.Length -ge $wakeOffset) { $logNow.Substring($wakeOffset) } else { "" }
        if ($segment -match "tab 1 resumed" -and $segment -match "session awake" -and $ticks.Count -gt $ticksQuiet) {
            $woke = $true
            break
        }
        Start-Sleep -Milliseconds 25
    }
    $checks.Add(@{ Name = "restore resumed the tab and woke the session"; Ok = $woke })
    Receive-Until 400
    $checks.Add(@{ Name = "page continued ticking after restore"; Ok = ($woke -and $ticks.Count -ge ($ticksQuiet + 3)) })

    foreach ($check in $checks) {
        if ($check.Ok) { Write-Output ("PASS  " + $check.Name) }
        else { Write-Output ("FAIL  " + $check.Name); $failed = $true }
    }
    Write-Output ("info  ticks=" + $ticks.Count + " pageLoads=" + $pageLoads + " events=" + $eventsText)
    if ($failed) {
        Write-Output "--- app.log ---"
        if (Test-Path $logPath) { Get-Content $logPath -Encoding UTF8 | Write-Output }
        Write-Output "--- tick timeline ---"
        foreach ($tick in $ticks) { Write-Output ("  " + $tick.Ms + " ms  n=" + $tick.N) }
    } else {
        Write-Output "all media hold, dark scheme and rest checks passed"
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
    if ($keeper) { [MediaFocus]::Stop() }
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
