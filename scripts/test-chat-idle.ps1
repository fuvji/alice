# Prove chat apps use moderate idle instead of full rest.
# Serves a page that keeps a real WebSocket open (the same shape Discord uses).
# The script minimizes Alice and checks that the session logs "session moderate"
# and never enters full rest, never suspends or releases the tab, and keeps the
# page timers running. Restoring focuses the window and checks that the session
# wakes at once with the same page and socket still alive (no reload).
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
public static class ChatIdleNative {
    [DllImport("user32.dll")] public static extern bool ShowWindowAsync(IntPtr hWnd, int nCmdShow);
    [DllImport("user32.dll")] public static extern bool IsIconic(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
}
public static class ChatEnergy {
    [StructLayout(LayoutKind.Sequential)] struct State { public uint Version, Control, Flags; }
    [DllImport("kernel32.dll")] static extern IntPtr OpenProcess(uint access, bool inherit, int pid);
    // The kernel answers the 12-byte EcoQoS state through
    // NtQueryInformationProcess class 77 (ProcessPowerThrottlingState).
    [DllImport("ntdll.dll")] static extern int NtQueryInformationProcess(IntPtr process, int cls, out State info, int size, out int len);
    [DllImport("kernel32.dll")] static extern bool CloseHandle(IntPtr handle);
    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)] struct Entry { public uint Size, Usage, Pid; public UIntPtr Heap; public uint Module, Threads, Parent; public int PriClass; public uint Flags; [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 260)] public string Exe; }
    [DllImport("kernel32.dll")] static extern IntPtr CreateToolhelp32Snapshot(uint flags, uint pid);
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode)] static extern bool Process32First(IntPtr snap, ref Entry entry);
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode)] static extern bool Process32Next(IntPtr snap, ref Entry entry);
    public static int Flags(int pid) {
        IntPtr h = OpenProcess(0x0400, false, pid);
        if (h == IntPtr.Zero) return -1;
        try {
            State s; int len;
            int status = NtQueryInformationProcess(h, 77, out s, Marshal.SizeOf(typeof(State)), out len);
            return status == 0 ? (int)s.Flags : -1;
        } finally { CloseHandle(h); }
    }
    // Flags of every living descendant of root (Alice's WebView2 child processes).
    public static int[] TreeFlags(int root) {
        var pairs = new System.Collections.Generic.List<uint[]>();
        IntPtr snap = CreateToolhelp32Snapshot(2, 0);
        if (snap == IntPtr.Zero || snap == new IntPtr(-1)) return new int[0];
        try {
            Entry e = new Entry(); e.Size = (uint)Marshal.SizeOf(typeof(Entry));
            if (Process32First(snap, ref e)) {
                do { if (e.Pid != (uint)root) pairs.Add(new uint[] { e.Pid, e.Parent }); } while (Process32Next(snap, ref e));
            }
        } finally { CloseHandle(snap); }
        var tree = new System.Collections.Generic.List<uint>(); tree.Add((uint)root);
        for (int i = 0; i < tree.Count; i++) {
            foreach (uint[] p in pairs) { if (p[1] == tree[i] && !tree.Contains(p[0])) tree.Add(p[0]); }
        }
        var flags = new System.Collections.Generic.List<int>();
        for (int i = 1; i < tree.Count; i++) { int f = Flags((int)tree[i]); if (f >= 0) flags.Add(f); }
        return flags.ToArray();
    }
}
public static class ChatFocusKeeper {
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
                if (IsIconic(target)) ShowWindowAsync(target, 9);
                IntPtr fg = GetForegroundWindow();
                if (fg != target) {
                    uint pid;
                    uint fgThread = GetWindowThreadProcessId(fg, out pid);
                    uint current = GetCurrentThreadId();
                    bool attached = fgThread != 0 && fgThread != current &&
                        AttachThreadInput(current, fgThread, true);
                    BringWindowToTop(target);
                    SetForegroundWindow(target);
                    if (attached) AttachThreadInput(current, fgThread, false);
                }
            }
            Thread.Sleep(5);
        }
    }
    public static void Stop() {
        running = false;
        Thread t = worker;
        if (t != null && t.IsAlive) t.Join(500);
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

$gif = [Convert]::FromBase64String("R0lGODlhAQABAIAAAAAAAP///yH5BAEAAAAALAAAAAABAAEAAAIBRAA7")
$server = Start-AliceHttpServer
$port = $server.Port
$wsListener = New-Object System.Net.Sockets.TcpListener([System.Net.IPAddress]::Any, 0)
$wsListener.Start()
$wsPort = $wsListener.LocalEndpoint.Port
$wsClients = New-Object System.Collections.Generic.List[object]
$script:ticks = New-Object System.Collections.Generic.List[long]
$script:events = New-Object System.Collections.Generic.List[string]
$clock = [System.Diagnostics.Stopwatch]::StartNew()
$page = "<!doctype html><meta charset=utf-8><title>Chat Idle Proof</title>" +
    "<style>body{background:#111318;color:#f4f5f8;font-family:Segoe UI,sans-serif;padding:40px}</style>" +
    "<p id=status>chat idle proof</p><script>" +
    "function hit(p){ (new Image()).src = p; }" +
    "var n = 0; function beat(){ n += 1; hit('/tick?n=' + n); document.getElementById('status').textContent = 'ticks ' + n; }" +
    "beat(); setInterval(beat, 100);" +
    "var ws = new WebSocket('ws://127.0.0.1:" + $wsPort + "/ws');" +
    "ws.onopen = function(){ hit('/event?ws=open&live=' + (window.__aliceLiveSockets ? window.__aliceLiveSockets() : 'missing')); };" +
    "ws.onclose = function(){ hit('/event?ws=closed'); };" +
    "ws.onerror = function(){ hit('/event?ws=error'); };" +
    "</script>"
$pageBytes = [System.Text.Encoding]::UTF8.GetBytes($page)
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
    } else {
        Send-AliceHttpResponse -Request $request -Status "404 Not Found"
    }
}

function Pump([int]$Milliseconds) {
    $until = [DateTime]::UtcNow.AddMilliseconds($Milliseconds)
    while ([DateTime]::UtcNow -lt $until) {
        if ($server.Listener.Pending()) { Receive-AliceHttpRequest -Server $server -Handler $handler }
        while ($wsListener.Pending()) {
            $client = $wsListener.AcceptTcpClient()
            try {
                $stream = $client.GetStream()
                $text = Read-AliceHttpRequest $stream
                if ($text -and $text -match '(?im)^Sec-WebSocket-Key:\s*(\S+)') {
                    $key = $Matches[1]
                    $sha = [System.Security.Cryptography.SHA1]::Create()
                    $accept = [Convert]::ToBase64String($sha.ComputeHash([System.Text.Encoding]::ASCII.GetBytes($key + "258EAFA5-E914-47DA-95CA-C5AB0DC85B11")))
                    $response = "HTTP/1.1 101 Switching Protocols`r`nUpgrade: websocket`r`nConnection: Upgrade`r`nSec-WebSocket-Accept: $accept`r`n`r`n"
                    $bytes = [System.Text.Encoding]::ASCII.GetBytes($response)
                    $stream.Write($bytes, 0, $bytes.Length)
                    $stream.Flush()
                    $wsClients.Add($client)
                } else {
                    $client.Close()
                }
            } catch { $client.Close() }
        }
        Start-Sleep -Milliseconds 10
    }
}

$data = Join-Path $env:TEMP ("alice-chat-idle-" + [guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Path $data | Out-Null
$logPath = Join-Path $data "app.log"
$oldDataDir = $env:ALICE_DATA_DIR
$oldTrace = $env:ALICE_TRACE
$oldNoUpdate = $env:ALICE_NO_UPDATE
$oldNoRest = $env:ALICE_NO_REST
$env:ALICE_DATA_DIR = $data
$env:ALICE_TRACE = "1"
$env:ALICE_NO_UPDATE = "1"
Remove-Item Env:ALICE_NO_REST -ErrorAction SilentlyContinue

$app = $null
$keeper = $false
$failed = $false
$checks = New-Object System.Collections.Generic.List[object]
try {
    $app = Start-Process -FilePath $exe -ArgumentList @("http://127.0.0.1:$port/page") -PassThru
    $hwnd = [IntPtr]::Zero
    $readyUntil = [DateTime]::UtcNow.AddSeconds(25)
    while ([DateTime]::UtcNow -lt $readyUntil) {
        Pump 10
        if ($hwnd -eq [IntPtr]::Zero) {
            $hwnd = Get-AliceWindow $app
            if ($hwnd -ne [IntPtr]::Zero) {
                [ChatFocusKeeper]::Start($hwnd)
                $keeper = $true
            }
        }
        if ($hwnd -ne [IntPtr]::Zero -and $script:ticks.Count -ge 3 -and
            (($script:events) -join " ") -match "/event\?ws=open" -and
            (Read-AliceLog $logPath) -match "tab 1 ready") { break }
    }
    $opened = (($script:events) -join " ") -match "/event\?ws=open&live=1"
    $checks.Add(@{ Name = "fixture WebSocket opened and the guard counts it"; Ok = $opened })
    if (-not $opened -or $hwnd -eq [IntPtr]::Zero) {
        Write-Output ("info  events: " + (($script:events) -join " | "))
        throw "chat fixture did not become ready"
    }
    Pump 300
    $minOffset = (Read-AliceLog $logPath).Length
    $minTicks = $script:ticks.Count
    $pageLoadsBefore = ((Read-AliceLog $logPath) -split "tab 1 ready").Count - 1

    # Minimize: a chat socket must hold moderate idle, not full rest.
    [ChatFocusKeeper]::Stop()
    $keeper = $false
    [ChatIdleNative]::ShowWindowAsync($hwnd, 6) | Out-Null
    Pump 3600
    $holdLog = Read-AliceLog $logPath
    $segment = if ($holdLog.Length -ge $minOffset) { $holdLog.Substring($minOffset) } else { "" }
    $holdTicks = $script:ticks.Count - $minTicks
    $moderated = ($segment -match "session moderate")
    $socketSeen = ($holdLog -match "tab 1 socket live") -and ($segment -notmatch "tab 1 socket closed")
    $checks.Add(@{ Name = "chat socket put the session into moderate idle"; Ok = ($moderated -and $socketSeen) })
    $checks.Add(@{ Name = "moderate idle never entered full rest or trimmed"; Ok = ($moderated -and $segment -notmatch "session resting" -and $segment -notmatch "rest trim") })
    $checks.Add(@{ Name = "moderate idle never suspended or released the chat tab"; Ok = ($moderated -and $segment -notmatch "tab 1 sleeping" -and $segment -notmatch "tab 1 released") })
    $checks.Add(@{ Name = "chat page kept ticking in moderate idle"; Ok = ($moderated -and $holdTicks -ge 10) })
    # Efficiency mode (EcoQoS) speed throttling only: timer resolution stays
    # untouched, so the chat socket and page timers answer as before.
    $modFlags = [ChatEnergy]::Flags($app.Id)
    $checks.Add(@{ Name = "moderate idle used efficiency mode without ignoring timers"; Ok = ($moderated -and $modFlags -eq 1 -and $segment -match "energy efficiency . moderate") })
    # Every WebView2 child process gets execution-speed throttling only; the
    # timer-resolution bit stays clear, so chat timers and the socket keep time.
    $kidUntil = [DateTime]::UtcNow.AddSeconds(8)
    $chatKids = @()
    do {
        $chatKids = @([ChatEnergy]::TreeFlags($app.Id))
        $kidsMod = ($chatKids.Count -gt 0) -and (@($chatKids | Where-Object { $_ -ne 1 }).Count -eq 0)
        if ($kidsMod) { break }
        Pump 150
    } while ([DateTime]::UtcNow -lt $kidUntil)
    $checks.Add(@{ Name = "moderate idle put every WebView2 child process in efficiency mode without ignoring timers"; Ok = ($moderated -and $kidsMod -and $segment -match "energy tree") })
    Write-Output ("info  moderate children=" + $chatKids.Count + " flags=" + ($chatKids -join ","))
    Write-Output ("info  moderate hold ticks=" + $holdTicks)

    # Restore: the session wakes at once and the same page stays connected.
    $wakeOffset = (Read-AliceLog $logPath).Length
    $wakeTicks = $script:ticks.Count
    [ChatIdleNative]::ShowWindowAsync($hwnd, 9) | Out-Null
    $restoreUntil = [DateTime]::UtcNow.AddSeconds(3)
    while ([DateTime]::UtcNow -lt $restoreUntil -and [ChatIdleNative]::IsIconic($hwnd)) { Pump 20 }
    [ChatFocusKeeper]::Start($hwnd)
    $keeper = $true
    $woke = $false
    $wakeUntil = [DateTime]::UtcNow.AddSeconds(12)
    while ([DateTime]::UtcNow -lt $wakeUntil) {
        Pump 25
        $logNow = Read-AliceLog $logPath
        $wakeSeg = if ($logNow.Length -ge $wakeOffset) { $logNow.Substring($wakeOffset) } else { "" }
        if (($wakeSeg -match "session awake") -and $script:ticks.Count -gt $wakeTicks -and
            [ChatIdleNative]::GetForegroundWindow() -eq $hwnd) { $woke = $true; break }
    }
    $finalLog = Read-AliceLog $logPath
    $wakeSeg = if ($finalLog.Length -ge $wakeOffset) { $finalLog.Substring($wakeOffset) } else { "" }
    $events = ($script:events) -join " "
    $pageLoadsAfter = ($finalLog -split "tab 1 ready").Count - 1
    $checks.Add(@{ Name = "returning woke the session from moderate idle"; Ok = ($woke -and $wakeSeg -match "session awake") })
    $checks.Add(@{ Name = "chat tab never reloaded and the socket stayed open"; Ok = ($pageLoadsAfter -eq $pageLoadsBefore -and $events -notmatch "/event\?ws=(closed|error)") })
    $checks.Add(@{ Name = "page counter continued after return"; Ok = ($script:ticks.Count -gt $wakeTicks) })
    $wakeFlags = [ChatEnergy]::Flags($app.Id)
    $checks.Add(@{ Name = "returning cleared efficiency mode and kept the chat connected"; Ok = ($woke -and $wakeFlags -eq 0 -and $wakeSeg -match "energy normal" -and $pageLoadsAfter -eq $pageLoadsBefore) })
    $kidUntil = [DateTime]::UtcNow.AddSeconds(8)
    $wakeKids = @()
    do {
        $wakeKids = @([ChatEnergy]::TreeFlags($app.Id))
        $kidsAwake = ($wakeKids.Count -gt 0) -and (@($wakeKids | Where-Object { $_ -ne 0 }).Count -eq 0)
        if ($kidsAwake) { break }
        Pump 150
    } while ([DateTime]::UtcNow -lt $kidUntil)
    $checks.Add(@{ Name = "returning returned every WebView2 child process to normal speed"; Ok = ($woke -and $kidsAwake -and $wakeSeg -match "energy tree .* normal") })

    foreach ($check in $checks) {
        if ($check.Ok) { Write-Output ("PASS  " + $check.Name) }
        else { Write-Output ("FAIL  " + $check.Name); $failed = $true }
    }
    if ($failed) {
        Write-Output "--- app.log ---"
        Write-Output $finalLog
        Write-Output ("info  events: " + $events)
    } else {
        Write-Output "all chat moderate-idle checks passed"
    }
}
catch {
    Write-Output ("FAIL  proof error: " + $_.Exception.Message)
    $failed = $true
}
finally {
    if ($keeper) { [ChatFocusKeeper]::Stop() }
    if ($app -and -not $app.HasExited) { Stop-Process -Id $app.Id -Force -ErrorAction SilentlyContinue }
    Stop-AliceHttpServer $server
    foreach ($client in $wsClients) { try { $client.Close() } catch { } }
    try { $wsListener.Stop() } catch { }
    if ($null -eq $oldDataDir) { Remove-Item Env:ALICE_DATA_DIR -ErrorAction SilentlyContinue } else { $env:ALICE_DATA_DIR = $oldDataDir }
    if ($null -eq $oldTrace) { Remove-Item Env:ALICE_TRACE -ErrorAction SilentlyContinue } else { $env:ALICE_TRACE = $oldTrace }
    if ($null -eq $oldNoUpdate) { Remove-Item Env:ALICE_NO_UPDATE -ErrorAction SilentlyContinue } else { $env:ALICE_NO_UPDATE = $oldNoUpdate }
    if ($null -eq $oldNoRest) { Remove-Item Env:ALICE_NO_REST -ErrorAction SilentlyContinue } else { $env:ALICE_NO_REST = $oldNoRest }
    for ($try = 0; $try -lt 15 -and (Test-Path $data); $try++) {
        Remove-Item -Recurse -Force $data -ErrorAction SilentlyContinue
        if (Test-Path $data) { Start-Sleep -Milliseconds 200 }
    }
}
if ($failed) { exit 1 }
exit 0
