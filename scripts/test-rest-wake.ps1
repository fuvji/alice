# Prove the full rest, trim, restore and stay-awake lifecycle.
#
# Starts a raw local HTTP listener whose page ticks a counter every 100 ms.
# The real app window opens the page in an isolated ALICE_DATA_DIR. The script
# minimizes the window until the trace log shows full rest, tab suspension and
# the working-set trim. It then restores and focuses the window, and checks
# that the page resumes with the same counter and that the session stays awake
# while Alice keeps the foreground for 2.5 seconds. A second minimize checks
# that rest and trim arm again after wake.
#
# The FocusKeeper helper only reacquires the foreground window when another
# desktop window takes it. Alice still decides rest and wake from the real
# foreground window and its own trace log.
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
public static class RestWakeNative {
    [DllImport("user32.dll")] public static extern bool ShowWindowAsync(IntPtr hWnd, int nCmdShow);
    [DllImport("user32.dll")] public static extern bool IsIconic(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern bool IsWindow(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
}
public static class RestEnergy {
    [StructLayout(LayoutKind.Sequential)] struct State { public uint Version, Control, Flags; }
    [DllImport("kernel32.dll")] static extern IntPtr OpenProcess(uint access, bool inherit, int pid);
    // GetProcessInformation(ProcessPowerThrottling) returns error 87 on Windows 11
    // 22621; the kernel answers the same 12-byte state through
    // NtQueryInformationProcess class 77 (ProcessPowerThrottlingState).
    [DllImport("ntdll.dll")] static extern int NtQueryInformationProcess(IntPtr process, int cls, out State info, int size, out int len);
    [DllImport("kernel32.dll")] static extern bool GetProcessTimes(IntPtr process, out long creation, out long exit, out long kernel, out long user);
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
    public static double CpuMs(int pid) {
        IntPtr h = OpenProcess(0x1000, false, pid);
        if (h == IntPtr.Zero) return -1;
        try {
            long c, e, k, u;
            if (!GetProcessTimes(h, out c, out e, out k, out u)) return -1;
            return (k + u) / 10000.0;
        } finally { CloseHandle(h); }
    }
}
public static class FocusKeeper {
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
                if (IsIconic(target)) {
                    ShowWindowAsync(target, 9);
                }
                IntPtr fg = GetForegroundWindow();
                if (fg != target) {
                    uint pid;
                    uint fgThread = GetWindowThreadProcessId(fg, out pid);
                    uint current = GetCurrentThreadId();
                    bool attached = fgThread != 0 && fgThread != current &&
                        AttachThreadInput(current, fgThread, true);
                    BringWindowToTop(target);
                    SetForegroundWindow(target);
                    if (attached) {
                        AttachThreadInput(current, fgThread, false);
                    }
                    Interlocked.Increment(ref Reacquired);
                }
            }
            Thread.Sleep(5);
        }
    }
    public static void Stop() {
        running = false;
        Thread t = worker;
        if (t != null && t.IsAlive) {
            t.Join(500);
        }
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
        } finally {
            $stream.Dispose()
        }
    } catch {
        return ""
    }
}

function Get-AliceWindow($Process) {
    try {
        $Process.Refresh()
        if ($Process.HasExited) { return [IntPtr]::Zero }
        return $Process.MainWindowHandle
    } catch {
        return [IntPtr]::Zero
    }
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
$page = "<!doctype html><meta charset=utf-8><title>Rest Wake Proof</title>" +
        "<style>body{font-family:Segoe UI,sans-serif;background:#111318;color:#f4f5f8;padding:40px}</style>" +
        "<h1>Rest wake proof</h1><p id=status>starting</p>" +
        "<script>let n = 0; function beat(){ n += 1; var i = new Image(); i.src = '/tick?n=' + n; " +
        "document.getElementById('status').textContent = 'ticks ' + n; } " +
        "beat(); setInterval(beat, 100);</script>"
$pageBytes = [System.Text.Encoding]::UTF8.GetBytes($page)
$gif = [Convert]::FromBase64String("R0lGODlhAQABAIAAAAAAAP///yH5BAEAAAAALAAAAAABAAEAAAIBRAA7")

$data = Join-Path $env:TEMP ("alice-rest-wake-" + [guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Path $data | Out-Null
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
$clock = [System.Diagnostics.Stopwatch]::StartNew()
$ticks = New-Object System.Collections.Generic.List[object]
$pageLoads = 0
$focusLosses = 0
$checks = New-Object System.Collections.Generic.List[object]
$logPath = Join-Path $data "app.log"

$handler = {
    param($request)
    $path = $request.Path
    $now = $clock.ElapsedMilliseconds
    if ($path -eq "/page") {
        $script:pageLoads += 1
        Send-AliceHttpResponse -Request $request -ContentType "text/html; charset=utf-8" -Body $pageBytes
    } elseif ($path -match '^/tick\?n=(\d+)$') {
        $ticks.Add([pscustomobject]@{ N = [int]$Matches[1]; Ms = $now })
        Send-AliceHttpResponse -Request $request -ContentType "image/gif" -Body $gif
    } else {
        Send-AliceHttpResponse -Request $request -Status "404 Not Found"
    }
}

try {
    $url = "http://127.0.0.1:$port/page"
    $app = Start-Process -FilePath $exe -ArgumentList @($url) -PassThru

    # Wait for the window and for the fixture page to tick while Alice holds
    # the foreground. FocusKeeper reacquires focus if another window takes it.
    $hwnd = [IntPtr]::Zero
    $readyUntil = [DateTime]::UtcNow.AddSeconds(20)
    while ([DateTime]::UtcNow -lt $readyUntil) {
        Receive-AliceHttpRequests -Server $server -Handler $handler
        if ($hwnd -eq [IntPtr]::Zero) {
            $hwnd = Get-AliceWindow $app
            if ($hwnd -ne [IntPtr]::Zero) {
                [FocusKeeper]::Start($hwnd)
                $keeper = $true
            }
        }
        if ($hwnd -ne [IntPtr]::Zero -and $ticks.Count -ge 3 -and
            [RestWakeNative]::GetForegroundWindow() -eq $hwnd) {
            break
        }
        Start-Sleep -Milliseconds 25
    }
    Receive-Until 150
    $ready = ($hwnd -ne [IntPtr]::Zero) -and ($ticks.Count -ge 3) -and
             ([RestWakeNative]::GetForegroundWindow() -eq $hwnd)
    $checks.Add(@{ Name = "fixture page ticked while Alice was awake"; Ok = $ready })
    if (-not $ready) { throw "app window or fixture page did not become ready" }

    # Let a few more ticks land and wait until Alice is awake and restored,
    # then record the log boundary before the intentional minimize.
    Receive-Until 350
    $stableUntil = [DateTime]::UtcNow.AddSeconds(5)
    while ([DateTime]::UtcNow -lt $stableUntil) {
        Receive-AliceHttpRequests -Server $server -Handler $handler
        $logNow = Read-AliceLog $logPath
        $hasRest = $logNow.IndexOf("session resting") -ge 0
        $awakeNow = (-not $hasRest) -or ($logNow.LastIndexOf("session awake") -gt $logNow.LastIndexOf("session resting"))
        if ($awakeNow -and -not [RestWakeNative]::IsIconic($hwnd) -and
            [RestWakeNative]::GetForegroundWindow() -eq $hwnd) {
            break
        }
        Start-Sleep -Milliseconds 25
    }
    $minLogOffset = (Read-AliceLog $logPath).Length

    # Minimize and wait for full rest, suspension and the working-set trim.
    [FocusKeeper]::Stop()
    $keeper = $false
    [RestWakeNative]::ShowWindowAsync($hwnd, 6) | Out-Null
    $rested = $false
    $restUntil = [DateTime]::UtcNow.AddSeconds(12)
    $restSegment = ""
    while ([DateTime]::UtcNow -lt $restUntil) {
        Receive-AliceHttpRequests -Server $server -Handler $handler
        $logNow = Read-AliceLog $logPath
        $segment = if ($logNow.Length -ge $minLogOffset) { $logNow.Substring($minLogOffset) } else { "" }
        if ($segment -match "session resting" -and $segment -match "tab 1 sleeping" -and $segment -match "rest trim") {
            $rested = $true
            $restSegment = $segment
            break
        }
        Start-Sleep -Milliseconds 25
    }
    $checks.Add(@{ Name = "minimize put the session into full rest"; Ok = ($rested -and $restSegment -match "session resting") })
    $checks.Add(@{ Name = "rest suspended the tab and trimmed working sets"; Ok = ($rested -and $restSegment -match "tab 1 sleeping" -and $restSegment -match "rest trim") })
    # Windows efficiency mode (EcoQoS): execution speed + ignore timer resolution.
    $restFlags = [RestEnergy]::Flags($app.Id)
    $checks.Add(@{ Name = "rest switched the process to efficiency mode (EcoQoS)"; Ok = ($rested -and $restFlags -eq 5 -and $restSegment -match "energy efficiency") })
    # The whole tree (WebView2 browser, GPU, renderer and helper processes)
    # follows. A helper that starts during rest is caught by the periodic
    # tree sweep, so allow a few seconds for every child to report flags 5.
    $kidUntil = [DateTime]::UtcNow.AddSeconds(10)
    $restKids = @()
    do {
        $restKids = @([RestEnergy]::TreeFlags($app.Id))
        $kidsRest = ($restKids.Count -gt 0) -and (@($restKids | Where-Object { $_ -ne 5 }).Count -eq 0)
        if ($kidsRest) { break }
        Receive-Until 150
    } while ([DateTime]::UtcNow -lt $kidUntil)
    $checks.Add(@{ Name = "rest put every WebView2 child process in efficiency mode"; Ok = ($rested -and $kidsRest -and $restSegment -match "energy tree") })
    Write-Output ("info  rest children=" + $restKids.Count + " flags=" + ($restKids -join ","))

    # The script and the governor must both be quiet once the trim confirms
    # every tab is suspended.
    Receive-Until 250
    $ticksAtRest = $ticks.Count
    $cpuAtRest = [RestEnergy]::CpuMs($app.Id)
    Receive-Until 1000
    $ticksQuiet = $ticks.Count
    $cpuRestDelta = [RestEnergy]::CpuMs($app.Id) - $cpuAtRest
    $checks.Add(@{ Name = "page script stopped during rest"; Ok = ($rested -and $ticksAtRest -gt 0 -and $ticksQuiet -eq $ticksAtRest) })
    $checks.Add(@{ Name = "rest used under 100 ms of CPU during the quiet second"; Ok = ($rested -and $cpuRestDelta -ge 0 -and $cpuRestDelta -lt 100) })
    Write-Output ("info  rest CPU over 1 s: " + [math]::Round($cpuRestDelta, 2) + " ms")

    # Restore and focus. The trace must show the tab resumed and the session
    # awake, and the page counter must continue from where it stopped.
    $logBeforeWake = Read-AliceLog $logPath
    $logOffset = $logBeforeWake.Length
    [RestWakeNative]::ShowWindowAsync($hwnd, 9) | Out-Null
    $restoreUntil = [DateTime]::UtcNow.AddSeconds(3)
    while ([DateTime]::UtcNow -lt $restoreUntil -and [RestWakeNative]::IsIconic($hwnd)) {
        Start-Sleep -Milliseconds 25
    }
    $restored = -not [RestWakeNative]::IsIconic($hwnd)
    [FocusKeeper]::Start($hwnd)
    $keeper = $true
    $woke = $false
    $wakeUntil = [DateTime]::UtcNow.AddSeconds(15)
    while ([DateTime]::UtcNow -lt $wakeUntil) {
        Receive-AliceHttpRequests -Server $server -Handler $handler
        $logNow = Read-AliceLog $logPath
        $segment = if ($logNow.Length -ge $logOffset) { $logNow.Substring($logOffset) } else { "" }
        if ($segment -match "tab 1 resumed" -and $segment -match "session awake" -and $ticks.Count -gt $ticksQuiet) {
            $woke = $true
            break
        }
        Start-Sleep -Milliseconds 25
    }
    $wakeLog = Read-AliceLog $logPath
    $wakeSegment = if ($wakeLog.Length -ge $logOffset) { $wakeLog.Substring($logOffset) } else { $wakeLog }
    $checks.Add(@{ Name = "restore resumed the tab and woke the session"; Ok = ($restored -and $woke -and $wakeSegment -match "tab 1 resumed" -and $wakeSegment -match "session awake") })
    $wakeFlags = [RestEnergy]::Flags($app.Id)
    $checks.Add(@{ Name = "wake returned the process to normal speed"; Ok = ($woke -and $wakeFlags -eq 0 -and $wakeSegment -match "energy normal") })
    $kidUntil = [DateTime]::UtcNow.AddSeconds(8)
    $wakeKids = @()
    do {
        $wakeKids = @([RestEnergy]::TreeFlags($app.Id))
        $kidsAwake = ($wakeKids.Count -gt 0) -and (@($wakeKids | Where-Object { $_ -ne 0 }).Count -eq 0)
        if ($kidsAwake) { break }
        Receive-Until 150
    } while ([DateTime]::UtcNow -lt $kidUntil)
    $checks.Add(@{ Name = "wake returned every WebView2 child process to normal speed"; Ok = ($woke -and $kidsAwake -and $wakeSegment -match "energy tree .* normal") })

    # Hold Alice in the foreground for 2.5 continuous seconds. If the desktop
    # steals focus, FocusKeeper takes it back; the hold timer restarts if the
    # foreground check or the trace shows any sleep during the window.
    $held = $false
    $holdStart = $null
    $holdUntil = [DateTime]::UtcNow.AddSeconds(30)
    $lastAwake = $false
    while ([DateTime]::UtcNow -lt $holdUntil) {
        Receive-AliceHttpRequests -Server $server -Handler $handler
        $logNow = Read-AliceLog $logPath
        $segment = if ($logNow.Length -ge $logOffset) { $logNow.Substring($logOffset) } else { $logNow }
        $lastAwake = ($segment.LastIndexOf("session awake") -ge 0) -and
                     ($segment.LastIndexOf("session awake") -gt $segment.LastIndexOf("session resting"))
        $fg = [RestWakeNative]::GetForegroundWindow()
        if ($fg -ne $hwnd -or [RestWakeNative]::IsIconic($hwnd)) {
            if ($null -ne $holdStart) { $focusLosses += 1; $holdStart = $null }
        } elseif ($lastAwake) {
            if ($null -eq $holdStart) { $holdStart = [System.Diagnostics.Stopwatch]::StartNew() }
            if ($holdStart.ElapsedMilliseconds -ge 2500) { $held = $true; break }
        } else {
            $holdStart = $null
        }
        Start-Sleep -Milliseconds 25
    }
    $finalFg = ([RestWakeNative]::GetForegroundWindow() -eq $hwnd)
    $logNow = Read-AliceLog $logPath
    $segment = if ($logNow.Length -ge $logOffset) { $logNow.Substring($logOffset) } else { $logNow }
    $checks.Add(@{ Name = "Alice held the foreground for 2.5 seconds"; Ok = ($held -and $finalFg) })
    $checks.Add(@{ Name = "session stayed awake while foreground"; Ok = ($held -and $lastAwake -and $segment -match "session awake" -and $segment.LastIndexOf("session awake") -gt $segment.LastIndexOf("session resting")) })

    # Restore traffic: counter continued, never reset, and ran again.
    $after = @($ticks | Select-Object -Skip $ticksQuiet)
    $before = @($ticks | Select-Object -First $ticksQuiet)
    $monotonic = $true
    for ($i = 1; $i -lt $ticks.Count; $i++) {
        if ($ticks[$i].N -le $ticks[$i - 1].N) { $monotonic = $false }
    }
    $continued = ($after.Count -ge 8) -and ($before.Count -ge 1) -and ($after[0].N -gt $before[$before.Count - 1].N)
    $checks.Add(@{ Name = "page counter continued after resume"; Ok = $continued })
    $checks.Add(@{ Name = "page counter never reset"; Ok = ($ticks.Count -ge 10 -and $monotonic) })

    # Second minimize: rest and trim must arm again after wake.
    [FocusKeeper]::Stop()
    $keeper = $false
    $reacquired = [FocusKeeper]::Reacquired
    $secondOffset = (Read-AliceLog $logPath).Length
    [RestWakeNative]::ShowWindowAsync($hwnd, 6) | Out-Null
    $restedAgain = $false
    $secondUntil = [DateTime]::UtcNow.AddSeconds(12)
    while ([DateTime]::UtcNow -lt $secondUntil) {
        Receive-AliceHttpRequests -Server $server -Handler $handler
        $logNow = Read-AliceLog $logPath
        $segment = if ($logNow.Length -ge $secondOffset) { $logNow.Substring($secondOffset) } else { "" }
        if ($segment -match "session resting" -and $segment -match "tab 1 sleeping" -and $segment -match "rest trim") {
            $restedAgain = $true
            break
        }
        Start-Sleep -Milliseconds 25
    }
    $checks.Add(@{ Name = "second minimize rested and trimmed again"; Ok = $restedAgain })

    foreach ($check in $checks) {
        if ($check.Ok) {
            Write-Output ("PASS  " + $check.Name)
        } else {
            Write-Output ("FAIL  " + $check.Name)
            $failed = $true
        }
    }
    Write-Output ("info  ticks=" + $ticks.Count + " pageLoads=" + $pageLoads + " focusReacquisitions=" + $reacquired + " heldForegroundLosses=" + $focusLosses)
    if ($failed) {
        Write-Output "--- app.log ---"
        if (Test-Path $logPath) { Get-Content $logPath -Encoding UTF8 | Write-Output }
        Write-Output "--- tick timeline ---"
        foreach ($tick in $ticks) { Write-Output ("  " + $tick.Ms + " ms  n=" + $tick.N) }
    } else {
        Write-Output "all rest, trim, resume and stay-awake checks passed"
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
    if ($keeper) { [FocusKeeper]::Stop() }
    if ($app -and -not $app.HasExited) {
        Stop-Process -Id $app.Id -Force -ErrorAction SilentlyContinue
    }
    Stop-AliceHttpServer $server
    if ($null -eq $oldDataDir) { Remove-Item Env:ALICE_DATA_DIR -ErrorAction SilentlyContinue } else { $env:ALICE_DATA_DIR = $oldDataDir }
    if ($null -eq $oldTrace) { Remove-Item Env:ALICE_TRACE -ErrorAction SilentlyContinue } else { $env:ALICE_TRACE = $oldTrace }
    if ($null -eq $oldNoUpdate) { Remove-Item Env:ALICE_NO_UPDATE -ErrorAction SilentlyContinue } else { $env:ALICE_NO_UPDATE = $oldNoUpdate }
    if ($null -eq $oldNoRest) { Remove-Item Env:ALICE_NO_REST -ErrorAction SilentlyContinue } else { $env:ALICE_NO_REST = $oldNoRest }
    # WebView2 child processes can hold files for a moment after the app exits.
    for ($try = 0; $try -lt 15 -and (Test-Path $data); $try++) {
        Remove-Item -Recurse -Force $data -ErrorAction SilentlyContinue
        if (Test-Path $data) { Start-Sleep -Milliseconds 200 }
    }
}

if ($failed) { exit 1 }
exit 0
