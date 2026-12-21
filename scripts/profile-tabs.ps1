# Profile Alice memory and CPU with 1, 5 and 15 open tabs.
#
# Every tab loads a small local page from a loopback fixture server. Tabs are
# opened through the real UI (Ctrl+T and typing the address into New Tab), so
# the profile uses the same path a user follows. Each run uses a fresh profile
# with ALICE_NO_REST=1 so desktop focus changes cannot put the session to rest.
# Memory and CPU are split by process role: app, WebView2 browser, renderer,
# GPU, utility and other helpers.
#
# Three awake phases are recorded for each tab count:
#   live    - shortly after the last tab loads (hidden tabs are still in their
#             8 s grace window, so every renderer is live)
#   settled - after hidden tabs report that they are asleep (awake, idle)
#   released - after hidden tabs confirmed asleep for 30 s release their
#             view and renderer (about 38 s hidden; Alice 1.1.5 and later.
#             Hidden tabs in 1.1.4 stay asleep, so pass -ReleaseTimeoutMs 0
#             to skip this wait)
#
# Use -Json for machine-readable output.
param(
    [string]$Exe = "",
    [string]$Counts = "1,5,15",
    [string]$SiteMode = "mixed",
    [int]$WarmupMs = 1500,
    [double]$CpuSeconds = 3,
    [int]$SettleTimeoutMs = 20000,
    [int]$ReleaseTimeoutMs = 45000,
    [switch]$Json
)

$ErrorActionPreference = "Stop"
if ($SiteMode -ne "mixed" -and $SiteMode -ne "same") { throw "SiteMode must be mixed or same" }
$tabCounts = @($Counts -split ',' | ForEach-Object { [int]$_.Trim() })
if ($tabCounts.Count -eq 0 -or @($tabCounts | Where-Object { $_ -lt 1 -or $_ -gt 64 }).Count -gt 0) {
    throw "Counts must list tab counts between 1 and 64"
}
$root = Split-Path -Parent $PSScriptRoot
if (-not $Exe) { $Exe = Join-Path $root "target\release\alice-app.exe" }
if (-not (Test-Path $Exe)) { throw "missing executable: $Exe" }
$Exe = (Resolve-Path $Exe).Path
. (Join-Path $PSScriptRoot "lib\http-server.ps1")
Add-Type -AssemblyName System.Windows.Forms
Add-Type -TypeDefinition @"
using System;
using System.Threading;
using System.Runtime.InteropServices;
public static class AliceProfileWin {
    [DllImport("user32.dll")] public static extern bool ShowWindowAsync(IntPtr hWnd, int nCmdShow);
    [DllImport("user32.dll")] static extern bool SetForegroundWindow(IntPtr hWnd);
    [DllImport("user32.dll")] static extern bool BringWindowToTop(IntPtr hWnd);
    [DllImport("user32.dll")] static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] static extern bool IsWindow(IntPtr hWnd);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr hWnd, out uint pid);
    [DllImport("kernel32.dll")] static extern uint GetCurrentThreadId();
    [DllImport("user32.dll")] static extern bool AttachThreadInput(uint idAttach, uint idAttachTo, bool attach);
    public static void Focus(IntPtr target) {
        if (!IsWindow(target)) { return; }
        IntPtr fg = GetForegroundWindow();
        if (fg == target) { return; }
        uint pid;
        uint fgThread = GetWindowThreadProcessId(fg, out pid);
        uint current = GetCurrentThreadId();
        bool attached = fgThread != 0 && fgThread != current && AttachThreadInput(current, fgThread, true);
        BringWindowToTop(target);
        SetForegroundWindow(target);
        if (attached) { AttachThreadInput(current, fgThread, false); }
    }
    public static bool IsForeground(IntPtr target) {
        return GetForegroundWindow() == target;
    }
}
"@

function Read-SharedLog([string]$Path) {
    if (-not (Test-Path -LiteralPath $Path)) { return "" }
    for ($i = 0; $i -lt 20; $i++) {
        try {
            $stream = [System.IO.File]::Open($Path, [System.IO.FileMode]::Open, [System.IO.FileAccess]::Read, [System.IO.FileShare]::ReadWrite)
            try {
                $reader = New-Object System.IO.StreamReader($stream)
                try { return $reader.ReadToEnd() } finally { $reader.Dispose() }
            } finally { $stream.Dispose() }
        } catch { Start-Sleep -Milliseconds 2 }
    }
    return ""
}

function Get-Median([double[]]$Values) {
    if ($Values.Count -eq 0) { return 0 }
    $sorted = @($Values | Sort-Object)
    $mid = [int][math]::Floor($sorted.Count / 2)
    if ($sorted.Count % 2 -eq 1) { return $sorted[$mid] }
    return ($sorted[$mid - 1] + $sorted[$mid]) / 2
}

function Get-Role([string]$Name, [string]$CommandLine) {
    if ($Name -eq "alice-app.exe") { return "app" }
    if ($Name -ne "msedgewebview2.exe") { return "other" }
    if ($CommandLine -and $CommandLine -match '--type=([a-z0-9-]+)') {
        $type = $Matches[1].ToLowerInvariant()
        switch ($type) {
            "renderer" { return "renderer" }
            "gpu-process" { return "gpu" }
            "utility" { return "utility" }
            "browser" { return "browser" }
            "crashpad-handler" { return "other" }
            default { return "other" }
        }
    }
    return "browser"
}

function Get-ProcessTree([int]$RootPid, [string]$DataDir) {
    $all = @(Get-CimInstance Win32_Process -Property ProcessId, ParentProcessId, Name, CommandLine, WorkingSetSize, PrivatePageCount, KernelModeTime, UserModeTime)
    $children = @{}
    foreach ($proc in $all) {
        $parent = [int]$proc.ParentProcessId
        if (-not $children.ContainsKey($parent)) { $children[$parent] = New-Object System.Collections.Generic.List[int] }
        [void]$children[$parent].Add([int]$proc.ProcessId)
    }
    $selected = New-Object System.Collections.Generic.HashSet[int]
    $queue = New-Object System.Collections.Generic.Queue[int]
    $queue.Enqueue($RootPid)
    [void]$selected.Add($RootPid)
    while ($queue.Count -gt 0) {
        $current = $queue.Dequeue()
        if ($children.ContainsKey($current)) {
            foreach ($child in $children[$current]) {
                if ($selected.Add($child)) { $queue.Enqueue($child) }
            }
        }
    }
    $needle = ""
    if ($DataDir) { $needle = $DataDir.TrimEnd('\').ToLowerInvariant() }
    foreach ($proc in $all) {
        if ($selected.Contains([int]$proc.ProcessId)) { continue }
        if ($needle -and $proc.Name -eq "msedgewebview2.exe" -and $proc.CommandLine -and $proc.CommandLine.ToLowerInvariant().Contains($needle)) {
            [void]$selected.Add([int]$proc.ProcessId)
        }
    }
    $rows = @($all | Where-Object { $selected.Contains([int]$_.ProcessId) })
    $perf = @(Get-CimInstance Win32_PerfFormattedData_PerfProc_Process -Property IDProcess, WorkingSetPrivate -ErrorAction SilentlyContinue)
    $perfMap = @{}
    foreach ($pf in $perf) { $perfMap[[int]$pf.IDProcess] = [double]$pf.WorkingSetPrivate }
    $roles = @{}
    foreach ($roleName in @("app", "browser", "renderer", "gpu", "utility", "other")) {
        $roles[$roleName] = [pscustomobject]@{
            Role = $roleName
            Count = 0
            WorkingSetMB = 0.0
            PrivateWorkingSetMB = 0.0
            CommitMB = 0.0
            CpuSeconds = 0.0
        }
    }
    foreach ($row in $rows) {
        $roleName = Get-Role $row.Name $row.CommandLine
        $entry = $roles[$roleName]
        $entry.Count += 1
        $entry.WorkingSetMB += [double]$row.WorkingSetSize
        $entry.CommitMB += [double]$row.PrivatePageCount
        $entry.CpuSeconds += ([double]$row.KernelModeTime + [double]$row.UserModeTime) / 10000000.0
        if ($perfMap.ContainsKey([int]$row.ProcessId)) { $entry.PrivateWorkingSetMB += $perfMap[[int]$row.ProcessId] }
    }
    $total = [pscustomobject]@{
        Count = $rows.Count
        WorkingSetMB = 0.0
        PrivateWorkingSetMB = 0.0
        CommitMB = 0.0
        CpuSeconds = 0.0
    }
    $list = @()
    foreach ($roleName in @("app", "browser", "renderer", "gpu", "utility", "other")) {
        $entry = $roles[$roleName]
        $entry.WorkingSetMB = [math]::Round($entry.WorkingSetMB / 1MB, 1)
        $entry.PrivateWorkingSetMB = [math]::Round($entry.PrivateWorkingSetMB / 1MB, 1)
        $entry.CommitMB = [math]::Round($entry.CommitMB / 1MB, 1)
        $total.WorkingSetMB += $entry.WorkingSetMB
        $total.PrivateWorkingSetMB += $entry.PrivateWorkingSetMB
        $total.CommitMB += $entry.CommitMB
        $total.CpuSeconds += $entry.CpuSeconds
        if ($entry.Count -gt 0) { $list += $entry }
    }
    $total.WorkingSetMB = [math]::Round($total.WorkingSetMB, 1)
    $total.PrivateWorkingSetMB = [math]::Round($total.PrivateWorkingSetMB, 1)
    $total.CommitMB = [math]::Round($total.CommitMB, 1)
    return [pscustomobject]@{
        Total = $total
        Roles = $list
    }
}

function Measure-Phase([int]$RootPid, [string]$DataDir, [string]$Phase, [double]$Seconds) {
    $start = Get-ProcessTree -RootPid $RootPid -DataDir $DataDir
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    Start-Sleep -Milliseconds ([int]($Seconds * 1000))
    $sw.Stop()
    $end = Get-ProcessTree -RootPid $RootPid -DataDir $DataDir
    $elapsed = [math]::Max(0.001, $sw.Elapsed.TotalSeconds)
    $delta = [math]::Max(0.0, $end.Total.CpuSeconds - $start.Total.CpuSeconds)
    return [pscustomobject]@{
        Phase = $Phase
        Processes = $end.Total.Count
        WorkingSetMB = $end.Total.WorkingSetMB
        PrivateWorkingSetMB = $end.Total.PrivateWorkingSetMB
        CommitMB = $end.Total.CommitMB
        CpuMsPerSec = [math]::Round($delta * 1000.0 / $elapsed, 3)
        CpuAllPct = [math]::Round($delta / $elapsed / [Environment]::ProcessorCount * 100.0, 4)
        Roles = $end.Roles
    }
}

function Stop-AliceRun([int]$RootPid, [string]$DataDir) {
    Stop-Process -Id $RootPid -Force -ErrorAction SilentlyContinue
    Start-Sleep -Milliseconds 300
    $needle = $DataDir.TrimEnd('\').ToLowerInvariant()
    try {
        Get-CimInstance Win32_Process -Filter "Name='msedgewebview2.exe'" -ErrorAction SilentlyContinue | Where-Object {
            $_.CommandLine -and $_.CommandLine.ToLowerInvariant().Contains($needle)
        } | ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }
    } catch {}
}

$page = "<!doctype html><meta charset=utf-8><title>Profile Page</title>" +
        "<style>body{font-family:Segoe UI,sans-serif;background:#111318;color:#f4f5f8;padding:36px}" +
        "p{max-width:620px;line-height:1.6}</style>" +
        "<h1>Profile page</h1><p>This local page gives each tab real document content, layout and text rendering without network access.</p>" +
        "<p>Second paragraph for layout and paint work. Memory per tab is mostly the renderer process baseline.</p>"
$pageBytes = [System.Text.Encoding]::UTF8.GetBytes($page)

$results = @()
$savedData = $env:ALICE_DATA_DIR
$savedTrace = $env:ALICE_TRACE
$savedNoUpdate = $env:ALICE_NO_UPDATE
$savedNoRest = $env:ALICE_NO_REST

try {
    foreach ($count in $tabCounts) {
        $server = Start-AliceHttpServer
        $port = $server.Port
        $hits = 0
        $handler = {
            param($request)
            if ($request.Path -match '^/page/\d+$') {
                $script:hits += 1
                Send-AliceHttpResponse -Request $request -ContentType "text/html; charset=utf-8" -Body $pageBytes
            } else {
                Send-AliceHttpResponse -Request $request -Status "404 Not Found"
            }
        }
        $data = Join-Path ([System.IO.Path]::GetTempPath()) ("alice-tabs-" + [guid]::NewGuid().ToString("N"))
        New-Item -ItemType Directory -Path $data | Out-Null
        $logPath = Join-Path $data "app.log"
        $env:ALICE_DATA_DIR = $data
        $env:ALICE_TRACE = "1"
        $env:ALICE_NO_UPDATE = "1"
        $env:ALICE_NO_REST = "1"
        $app = $null
        try {
            $hostFor = {
                param([int]$Index)
                if ($SiteMode -eq "same") { return "127.0.0.1" }
                return ("127.0.0." + ((($Index - 1) % 250) + 1))
            }
            $url = "http://$(& $hostFor 1):$port/page/1"
            $app = Start-Process -FilePath $Exe -ArgumentList @($url) -PassThru
            $hwnd = [IntPtr]::Zero
            $openUntil = [DateTime]::UtcNow.AddSeconds(20)
            while ([DateTime]::UtcNow -lt $openUntil) {
                Receive-AliceHttpRequests -Server $server -Handler $handler
                if ($hwnd -eq [IntPtr]::Zero) {
                    $app.Refresh()
                    if ($app.HasExited) { throw "Alice exited during startup with code $($app.ExitCode)" }
                    if ($app.MainWindowHandle -ne [IntPtr]::Zero) { $hwnd = $app.MainWindowHandle }
                }
                if ($hwnd -ne [IntPtr]::Zero -and $hits -ge 1 -and (Read-SharedLog $logPath) -match "tab 1 ready") { break }
                Start-Sleep -Milliseconds 20
            }
            if ($hwnd -eq [IntPtr]::Zero -or $hits -lt 1) { throw "Alice did not open the first tab" }
            [AliceProfileWin]::Focus($hwnd)

            $opened = 1
            $openFailed = $false
            for ($tab = 2; $tab -le $count; $tab++) {
                $beforeHits = $hits
                $sent = $false
                for ($attempt = 0; $attempt -lt 3 -and -not $sent; $attempt++) {
                    [AliceProfileWin]::Focus($hwnd)
                    Start-Sleep -Milliseconds 60
                    [System.Windows.Forms.SendKeys]::SendWait("^t")
                    $tabUntil = [DateTime]::UtcNow.AddSeconds(3)
                    $openedTab = $false
                    while ([DateTime]::UtcNow -lt $tabUntil) {
                        if ((Read-SharedLog $logPath) -match ("tab " + $tab + " opened")) { $openedTab = $true; break }
                        Start-Sleep -Milliseconds 25
                    }
                    if (-not $openedTab) { continue }
                    Start-Sleep -Milliseconds 350
                    [AliceProfileWin]::Focus($hwnd)
                    [System.Windows.Forms.SendKeys]::SendWait("$(& $hostFor $tab):$port/page/" + $tab + "{ENTER}")
                    $loadUntil = [DateTime]::UtcNow.AddSeconds(4)
                    while ([DateTime]::UtcNow -lt $loadUntil) {
                        Receive-AliceHttpRequests -Server $server -Handler $handler
                        if ($hits -gt $beforeHits) { $sent = $true; break }
                        Start-Sleep -Milliseconds 25
                    }
                    if (-not $sent) {
                        # The next attempt must not open an extra tab: only retry
                        # the address when the tab already exists.
                        [AliceProfileWin]::Focus($hwnd)
                        [System.Windows.Forms.SendKeys]::SendWait("^l")
                        Start-Sleep -Milliseconds 80
                        [System.Windows.Forms.SendKeys]::SendWait("$(& $hostFor $tab):$port/page/" + $tab + "{ENTER}")
                        $retryUntil = [DateTime]::UtcNow.AddSeconds(3)
                        while ([DateTime]::UtcNow -lt $retryUntil) {
                            Receive-AliceHttpRequests -Server $server -Handler $handler
                            if ($hits -gt $beforeHits) { $sent = $true; break }
                            Start-Sleep -Milliseconds 25
                        }
                        if ($sent) { break }
                    }
                }
                if ($sent) { $opened = $tab } else { $openFailed = $true; break }
            }
            if ($openFailed) { throw "could only open $opened of $count tabs" }

            $endWarmup = [DateTime]::UtcNow.AddMilliseconds($WarmupMs)
            while ([DateTime]::UtcNow -lt $endWarmup) {
                Receive-AliceHttpRequests -Server $server -Handler $handler
                Start-Sleep -Milliseconds 30
            }
            $live = Measure-Phase -RootPid $app.Id -DataDir $data -Phase "live" -Seconds $CpuSeconds

            $settleUntil = [DateTime]::UtcNow.AddMilliseconds($SettleTimeoutMs)
            while ([DateTime]::UtcNow -lt $settleUntil) {
                Receive-AliceHttpRequests -Server $server -Handler $handler
                $text = Read-SharedLog $logPath
                $sleeping = @([regex]::Matches($text, "tab \d+ sleeping")).Count
                if ($count -eq 1 -or $sleeping -ge ($count - 1)) { break }
                Start-Sleep -Milliseconds 100
            }
            $settleText = Read-SharedLog $logPath
            $sleepCount = @([regex]::Matches($settleText, "tab \d+ sleeping")).Count
            $settled = Measure-Phase -RootPid $app.Id -DataDir $data -Phase "settled" -Seconds $CpuSeconds

            $releaseUntil = [DateTime]::UtcNow.AddMilliseconds($ReleaseTimeoutMs)
            while ($ReleaseTimeoutMs -gt 0 -and [DateTime]::UtcNow -lt $releaseUntil) {
                Receive-AliceHttpRequests -Server $server -Handler $handler
                $text = Read-SharedLog $logPath
                $released = @([regex]::Matches($text, "tab \d+ released")).Count
                if ($count -eq 1 -or $released -ge ($count - 1)) { break }
                Start-Sleep -Milliseconds 150
            }
            $releaseText = Read-SharedLog $logPath
            $releaseCount = @([regex]::Matches($releaseText, "tab \d+ released")).Count
            $releasedPhase = Measure-Phase -RootPid $app.Id -DataDir $data -Phase "released" -Seconds $CpuSeconds

            $results += [pscustomobject]@{
                Tabs = $count
                SiteMode = $SiteMode
                Opened = $opened
                PageLoads = $hits
                SleepingTabs = $sleepCount
                ReleasedTabs = $releaseCount
                Live = $live
                Settled = $settled
                Released = $releasedPhase
            }
            if (-not $Json) {
                Write-Output ("tabs={0} opened={1} pageLoads={2} sleeping={3} released={4}" -f $count, $opened, $hits, $sleepCount, $releaseCount)
                foreach ($phase in @($live, $settled, $releasedPhase)) {
                    Write-Output ("  {0,-7} procs={1,2} ws={2,6} MB privWS={3,6} MB commit={4,6} MB cpu={5,6} ms/s" -f $phase.Phase, $phase.Processes, $phase.WorkingSetMB, $phase.PrivateWorkingSetMB, $phase.CommitMB, $phase.CpuMsPerSec)
                    foreach ($role in $phase.Roles) {
                        Write-Output ("    {0,-8} n={1,2} ws={2,6} MB privWS={3,6} MB commit={4,6} MB" -f $role.Role, $role.Count, $role.WorkingSetMB, $role.PrivateWorkingSetMB, $role.CommitMB)
                    }
                }
            }
        } finally {
            if ($app) { Stop-AliceRun -RootPid $app.Id -DataDir $data }
            Stop-AliceHttpServer $server
            Start-Sleep -Milliseconds 200
            for ($try = 0; $try -lt 10 -and (Test-Path $data); $try++) {
                Remove-Item -Recurse -Force $data -ErrorAction SilentlyContinue
                if (Test-Path $data) { Start-Sleep -Milliseconds 150 }
            }
        }
    }
} finally {
    if ($null -eq $savedData) { Remove-Item Env:ALICE_DATA_DIR -ErrorAction SilentlyContinue } else { $env:ALICE_DATA_DIR = $savedData }
    if ($null -eq $savedTrace) { Remove-Item Env:ALICE_TRACE -ErrorAction SilentlyContinue } else { $env:ALICE_TRACE = $savedTrace }
    if ($null -eq $savedNoUpdate) { Remove-Item Env:ALICE_NO_UPDATE -ErrorAction SilentlyContinue } else { $env:ALICE_NO_UPDATE = $savedNoUpdate }
    if ($null -eq $savedNoRest) { Remove-Item Env:ALICE_NO_REST -ErrorAction SilentlyContinue } else { $env:ALICE_NO_REST = $savedNoRest }
}

if ($Json) {
    [pscustomobject]@{
        Exe = $Exe
        Counts = $tabCounts
        SiteMode = $SiteMode
        Results = $results
    } | ConvertTo-Json -Depth 6
}
