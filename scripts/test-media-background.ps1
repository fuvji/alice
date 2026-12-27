# Prove background media holds for sources the audio flag cannot see: a muted
# playing <video> element in the active tab and a connected WebRTC peer
# connection with a live remote media track. Each case minimizes Alice while
# media is live, checks the session stays awake and the page keeps ticking,
# then checks rest begins after the media stops. A third case checks that a
# looping muted <video> reports media=0 and still lets Alice rest.
$ErrorActionPreference = "Stop"

$root = Split-Path -Parent $PSScriptRoot
$exe = Join-Path $root "target\release\alice-app.exe"
if (-not (Test-Path $exe)) {
    throw "build the app first: cargo build --release -p alice-app"
}
. (Join-Path $PSScriptRoot "lib\http-server.ps1")
Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
public static class BgNative {
    [DllImport("user32.dll")] public static extern bool ShowWindowAsync(IntPtr hWnd, int nCmdShow);
    [DllImport("user32.dll")] public static extern bool IsIconic(IntPtr hWnd);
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

$gif = [Convert]::FromBase64String("R0lGODlhAQABAIAAAAAAAP///yH5BAEAAAAALAAAAAABAAEAAAIBRAA7")
$server = Start-AliceHttpServer
$port = $server.Port
$script:ticks = New-Object System.Collections.Generic.List[long]
$script:events = New-Object System.Collections.Generic.List[string]
$clock = [System.Diagnostics.Stopwatch]::StartNew()
$handler = {
    param($request)
    $path = $request.Path
    $now = $clock.ElapsedMilliseconds
    if ($path -eq "/page") {
        Send-AliceHttpResponse -Request $request -ContentType "text/html; charset=utf-8" -Body $pageBytes
    } elseif ($path -match '^/tick\?n=(\d+)$') {
        $script:ticks.Add($now)
        Send-AliceHttpResponse -Request $request -ContentType "image/gif" -Body $gif
    } elseif ($path -like "/event*") {
        $script:events.Add($path)
        Send-AliceHttpResponse -Request $request -ContentType "image/gif" -Body $gif
    } elseif ($path -eq "/favicon.ico") {
        Send-AliceHttpResponse -Request $request -Status "404 Not Found"
    } else {
        Send-AliceHttpResponse -Request $request -Status "404 Not Found"
    }
}

$common = "<!doctype html><meta charset=utf-8><style>body{background:#111318;color:#f4f5f8;font-family:Segoe UI,sans-serif;padding:40px}</style>" +
    "<p id=status>media background proof</p><script>" +
    "function hit(p){ (new Image()).src = p; }" +
    "var n = 0; function beat(){ n += 1; hit('/tick?n=' + n); document.getElementById('status').textContent = 'ticks ' + n; }" +
    "beat(); setInterval(beat, 100);"
$videoPage = $common +
    "var canvas = document.createElement('canvas'); canvas.width = 160; canvas.height = 90; document.body.appendChild(canvas);" +
    "var g = canvas.getContext('2d'); g.fillStyle = '#7c8cff'; g.fillRect(0, 0, 160, 90);" +
    "var draw = setInterval(function(){ g.fillStyle = n % 2 ? '#7c8cff' : '#74e0c0'; g.fillRect(0, 0, 160, 90); }, 50);" +
    "var video = document.createElement('video'); video.muted = true; video.playsInline = true; document.body.appendChild(video);" +
    "video.srcObject = canvas.captureStream(20);" +
    "video.play().then(function(){ hit('/event?video=playing&paused=' + video.paused + '&ready=' + video.readyState + '&media=' + (window.__aliceMediaPlaying ? window.__aliceMediaPlaying() : 'missing')); }).catch(function(e){ hit('/event?video=blocked&name=' + e.name); });" +
    "setTimeout(function(){ hit('/event?video=stop&probe=' + (window.__aliceCaptureActive ? window.__aliceCaptureActive() : 'missing') + '&media=' + (window.__aliceMediaPlaying ? window.__aliceMediaPlaying() : 'missing')); video.pause(); video.srcObject.getTracks().forEach(function(t){ t.stop(); }); clearInterval(draw); }, 4300);" +
    "</script>"
# A muted looping video is decoration, not a call or a stream: it must not pin
# the session awake. The page keeps looping the video until the view rests.
$loopPage = $common +
    "var canvas = document.createElement('canvas'); canvas.width = 160; canvas.height = 90; document.body.appendChild(canvas);" +
    "var g = canvas.getContext('2d'); g.fillStyle = '#7c8cff'; g.fillRect(0, 0, 160, 90);" +
    "setInterval(function(){ g.fillStyle = n % 2 ? '#7c8cff' : '#74e0c0'; g.fillRect(0, 0, 160, 90); }, 50);" +
    "var video = document.createElement('video'); video.muted = true; video.loop = true; video.playsInline = true; document.body.appendChild(video);" +
    "video.srcObject = canvas.captureStream(20);" +
    "video.play().then(function(){ hit('/event?loop=playing&paused=' + video.paused + '&media=' + (window.__aliceMediaPlaying ? window.__aliceMediaPlaying() : 'missing')); }).catch(function(e){ hit('/event?loop=blocked&name=' + e.name); });" +
    "</script>"
$peerPage = $common +
    "var pcs = null, ctx = null, osc = null;" +
    "function signal(s){ hit('/event?peer=' + s); }" +
    "async function startPeer(){" +
    "  ctx = new (window.AudioContext || window.webkitAudioContext)();" +
    "  osc = ctx.createOscillator(); var dst = ctx.createMediaStreamDestination(); osc.connect(dst); osc.start();" +
    "  var cfg = { iceServers: [] };" +
    "  var a = new RTCPeerConnection(cfg), b = new RTCPeerConnection(cfg);" +
    "  a.onicecandidate = function(e){ if (e.candidate) b.addIceCandidate(e.candidate).catch(function(){}); };" +
    "  b.onicecandidate = function(e){ if (e.candidate) a.addIceCandidate(e.candidate).catch(function(){}); };" +
    "  var remote = 0; b.ontrack = function(e){ remote += 1; };" +
    "  dst.stream.getTracks().forEach(function(t){ a.addTrack(t, dst.stream); });" +
    "  b.onconnectionstatechange = function(){" +
    "    if (b.connectionState === 'connected') signal('connected&remote=' + remote + 'probe=' + (window.__aliceCaptureActive ? window.__aliceCaptureActive() : 'missing'));" +
    "  };" +
    "  var offer = await a.createOffer(); await a.setLocalDescription(offer); await b.setRemoteDescription(offer);" +
    "  var answer = await b.createAnswer(); await b.setLocalDescription(answer); await a.setRemoteDescription(answer);" +
    "  pcs = [a, b];" +
    "}" +
    "startPeer().catch(function(e){ signal('error&name=' + e.name + '&message=' + encodeURIComponent(e.message || '')); });" +
    "setTimeout(function(){" +
    "  hit('/event?peer=stop&probe=' + (window.__aliceCaptureActive ? window.__aliceCaptureActive() : 'missing'));" +
    "  if (pcs) { pcs[0].close(); pcs[1].close(); }" +
    "  try { osc.stop(); ctx.close(); } catch (_) {}" +
    "}, 5000);" +
    "</script>"

function Invoke-Case([string]$Mode, [string]$Html) {
    $script:pageBytes = [System.Text.Encoding]::UTF8.GetBytes($Html)
    $data = Join-Path $env:TEMP ("alice-bg-" + $Mode + "-" + [guid]::NewGuid().ToString("N"))
    New-Item -ItemType Directory -Path $data | Out-Null
    $logPath = Join-Path $data "app.log"
    $oldDataDir = $env:ALICE_DATA_DIR
    $oldTrace = $env:ALICE_TRACE
    $oldNoUpdate = $env:ALICE_NO_UPDATE
    $env:ALICE_DATA_DIR = $data
    $env:ALICE_TRACE = "1"
    $env:ALICE_NO_UPDATE = "1"
    Remove-Item Env:ALICE_NO_REST -ErrorAction SilentlyContinue
    $app = $null
    $checks = New-Object System.Collections.Generic.List[object]
    try {
        $app = Start-Process -FilePath $exe -ArgumentList @("http://127.0.0.1:$port/page") -PassThru
        $main = [IntPtr]::Zero
        $until = [DateTime]::UtcNow.AddSeconds(20)
        while ([DateTime]::UtcNow -lt $until) {
            if ($server.Listener.Pending()) { Receive-AliceHttpRequest -Server $server -Handler $handler }
            if ($main -eq [IntPtr]::Zero) {
                $main = Get-AliceWindow $app
                if ($main -ne [IntPtr]::Zero) { [BgNative]::ShowWindowAsync($main, 9) | Out-Null }
            }
            if ($main -ne [IntPtr]::Zero -and $script:ticks.Count -ge 3 -and (Read-AliceLog $logPath) -match "tab 1 ready") { break }
            Start-Sleep -Milliseconds 25
        }
        if ($main -eq [IntPtr]::Zero) { throw "main window did not appear" }
        # Let the video start or the peer connection reach connected.
        $mediaReady = $false
        $mediaUntil = [DateTime]::UtcNow.AddSeconds(6)
        while ([DateTime]::UtcNow -lt $mediaUntil) {
            if ($server.Listener.Pending()) { Receive-AliceHttpRequest -Server $server -Handler $handler }
            $eventsText = ($script:events) -join " "
            if ($Mode -eq "video" -and $eventsText -match "/event\?video=playing[^ ]*media=1") { $mediaReady = $true; break }
            if ($Mode -eq "loop" -and $eventsText -match "/event\?loop=playing[^ ]*media=0") { $mediaReady = $true; break }
            if ($Mode -eq "peer" -and $eventsText -match "/event\?peer=connected") { $mediaReady = $true; break }
            Start-Sleep -Milliseconds 25
        }
        $checks.Add(@{ Name = "$Mode fixture media active"; Ok = $mediaReady })
        if (-not $mediaReady) {
            Write-Output ("info  events: " + (($script:events) -join " | "))
            throw "$Mode fixture did not become active"
        }
        Start-Sleep -Milliseconds 200
        $minStart = $clock.ElapsedMilliseconds
        $minTicks = $script:ticks.Count
        $minOffset = (Read-AliceLog $logPath).Length
        [BgNative]::ShowWindowAsync($main, 6) | Out-Null

        $holdUntil = [DateTime]::UtcNow.AddMilliseconds(2400)
        while ([DateTime]::UtcNow -lt $holdUntil) {
            if ($server.Listener.Pending()) { Receive-AliceHttpRequest -Server $server -Handler $handler }
            Start-Sleep -Milliseconds 15
        }
        $holdLog = Read-AliceLog $logPath
        $segment = if ($holdLog.Length -ge $minOffset) { $holdLog.Substring($minOffset) } else { "" }
        $holdTicks = $script:ticks.Count - $minTicks
        if ($Mode -eq "loop") {
            $checks.Add(@{ Name = "looping muted video does not hold rest"; Ok = (($segment -match "session resting") -and ($segment -notmatch "tab 1 media playing")) })
            Write-Output ("info  loop hold ticks=" + $holdTicks + " rested=" + ([bool]($segment -match "session resting")))
        } else {
            $activeLine = if ($Mode -eq "video") { "tab 1 media playing" } else { "tab 1 capture active" }
            # The guard logs the active line once when the probe first sees media;
            # a foreground probe can log it before the minimize offset, so check
            # the full log while still requiring no rest during the hold.
            $activeSeen = ($holdLog -match $activeLine)
            $checks.Add(@{ Name = "$Mode hold kept the session awake and page ticking"; Ok = (($segment -notmatch "session resting") -and $activeSeen -and ($holdTicks -ge 14)) })
            Write-Output ("info  $Mode hold ticks=" + $holdTicks + " active=" + [bool]$activeSeen)

            $rested = $false
            $restUntil = [DateTime]::UtcNow.AddSeconds(14)
            while ([DateTime]::UtcNow -lt $restUntil) {
                if ($server.Listener.Pending()) { Receive-AliceHttpRequest -Server $server -Handler $handler }
                $logNow = Read-AliceLog $logPath
                $restSeg = if ($logNow.Length -ge $minOffset) { $logNow.Substring($minOffset) } else { "" }
                if ($restSeg -match "session resting") { $rested = $true; break }
                Start-Sleep -Milliseconds 25
            }
            $finalLog = Read-AliceLog $logPath
            $finalSeg = if ($finalLog.Length -ge $minOffset) { $finalLog.Substring($minOffset) } else { "" }
            $restIndex = $finalSeg.IndexOf("session resting")
            $stopLine = if ($Mode -eq "video") { "tab 1 media stopped" } else { "tab 1 capture stopped" }
            $stopIndex = $finalSeg.LastIndexOf($stopLine)
            $checks.Add(@{ Name = "$Mode media ended then rest began"; Ok = ($rested -and $stopIndex -ge 0 -and $restIndex -gt $stopIndex) })
            if (-not $rested) { Write-Output ("info  $Mode log tail: " + $finalSeg.Substring([Math]::Max(0, $finalSeg.Length - 600))) }
        }

        [BgNative]::ShowWindowAsync($main, 9) | Out-Null
        Start-Sleep -Milliseconds 600
        foreach ($check in $checks) {
            if ($check.Ok) { Write-Output ("PASS  " + $check.Name) }
            else { Write-Output ("FAIL  " + $check.Name); $script:failed = $true }
        }
    }
    catch {
        Write-Output ("FAIL  $Mode proof error: " + $_.Exception.Message)
        Write-Output ("log: " + (Read-AliceLog $logPath))
        $script:failed = $true
    }
    finally {
        if ($app -and -not $app.HasExited) { Stop-Process -Id $app.Id -Force -ErrorAction SilentlyContinue }
        if ($null -eq $oldDataDir) { Remove-Item Env:ALICE_DATA_DIR -ErrorAction SilentlyContinue } else { $env:ALICE_DATA_DIR = $oldDataDir }
        if ($null -eq $oldTrace) { Remove-Item Env:ALICE_TRACE -ErrorAction SilentlyContinue } else { $env:ALICE_TRACE = $oldTrace }
        if ($null -eq $oldNoUpdate) { Remove-Item Env:ALICE_NO_UPDATE -ErrorAction SilentlyContinue } else { $env:ALICE_NO_UPDATE = $oldNoUpdate }
        for ($try = 0; $try -lt 15 -and (Test-Path $data); $try++) {
            Remove-Item -Recurse -Force $data -ErrorAction SilentlyContinue
            if (Test-Path $data) { Start-Sleep -Milliseconds 200 }
        }
    }
}

$script:failed = $false
try {
    Invoke-Case "video" $videoPage
    $script:ticks.Clear()
    $script:events.Clear()
    Invoke-Case "peer" $peerPage
    $script:ticks.Clear()
    $script:events.Clear()
    Invoke-Case "loop" $loopPage
    if (-not $script:failed) { Write-Output "all muted video, WebRTC and looping video checks passed" }
}
catch {
    Write-Output ("FAIL  proof error: " + $_.Exception.Message)
    $script:failed = $true
}
finally {
    Stop-AliceHttpServer $server
}
if ($script:failed) { exit 1 }
exit 0
