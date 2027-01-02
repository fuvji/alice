# Measure real cold start, memory and CPU of an Alice app build.
#
# Each run uses two fresh temporary data folders: one launch holds the app
# awake with ALICE_NO_REST=1 so desktop focus changes cannot sleep it during
# the foreground sample, and one launch is minimized without that switch for
# the resting sample. Memory sums Alice and its WebView2 child processes.
# Use -Runs 1 for a quick check, -Runs 3 for a stable median.
param(
    [string]$Exe = "",
    [int]$Runs = 3,
    [int]$SampleSeconds = 15,
    [int]$RestSeconds = 12,
    [int]$WarmupSeconds = 4,
    [string[]]$AppArgs = @(),
    [switch]$Json
)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
if (-not $Exe) { $Exe = Join-Path $root "target\release\alice-app.exe" }
if (-not (Test-Path $Exe)) { throw "missing executable: $Exe" }
$Exe = (Resolve-Path $Exe).Path

Add-Type @"
using System;
using System.Runtime.InteropServices;
public static class AliceMeasureWin {
    [DllImport("user32.dll")] public static extern bool ShowWindowAsync(IntPtr hWnd, int nCmdShow);
}
"@

function Get-Median([double[]]$Values) {
    if ($Values.Count -eq 0) { return 0 }
    $sorted = @($Values | Sort-Object)
    $mid = [int][math]::Floor($sorted.Count / 2)
    if ($sorted.Count % 2 -eq 1) { return $sorted[$mid] }
    return ($sorted[$mid - 1] + $sorted[$mid]) / 2
}

# Read the opt-in trace log without blocking the app's next append. Opening
# with ReadAllText takes read-only sharing, so a poll that lands beside a
# write can make the app drop a line (including "tab 1 ready").
function Read-TraceLog([string]$Path) {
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

function Get-AliceTree([int]$RootPid, [string]$DataDir) {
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
    # WebView2 can re-parent helper processes; include any browser process that
    # carries our temporary profile folder in its command line.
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
    $cpu = 0.0
    $ws = 0.0
    $priv = 0.0
    $pws = 0.0
    foreach ($row in $rows) {
        $ws += [double]$row.WorkingSetSize
        $priv += [double]$row.PrivatePageCount
        $cpu += ([double]$row.KernelModeTime + [double]$row.UserModeTime) / 10000000.0
        if ($perfMap.ContainsKey([int]$row.ProcessId)) { $pws += $perfMap[[int]$row.ProcessId] }
    }
    return [pscustomobject]@{
        Count = $rows.Count
        WorkingSetMB = [math]::Round($ws / 1MB, 1)
        PrivateWorkingSetMB = [math]::Round($pws / 1MB, 1)
        PrivateMB = [math]::Round($priv / 1MB, 1)
        CpuSeconds = $cpu
    }
}

function Measure-Cpu([int]$RootPid, [string]$DataDir, [double]$Seconds) {
    $start = Get-AliceTree -RootPid $RootPid -DataDir $DataDir
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    Start-Sleep -Milliseconds ([int]($Seconds * 1000))
    $sw.Stop()
    $end = Get-AliceTree -RootPid $RootPid -DataDir $DataDir
    $elapsed = [math]::Max(0.001, $sw.Elapsed.TotalSeconds)
    $delta = [math]::Max(0.0, $end.CpuSeconds - $start.CpuSeconds)
    $cores = [Environment]::ProcessorCount
    return [pscustomobject]@{
        AllCorePct = [math]::Round($delta / $elapsed / $cores * 100.0, 4)
        OneCorePct = [math]::Round($delta / $elapsed * 100.0, 3)
        CpuMsPerSec = [math]::Round($delta * 1000.0 / $elapsed, 3)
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

function Start-MeasuredApp([string]$ExePath, [string]$DataDir, [string]$LogPath) {
    $env:ALICE_DATA_DIR = $DataDir
    $env:ALICE_TRACE = "1"
    $env:ALICE_NO_UPDATE = "1"
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    $app = if ($AppArgs.Count -gt 0) { Start-Process -FilePath $ExePath -ArgumentList $AppArgs -PassThru } else { Start-Process -FilePath $ExePath -PassThru }
    $windowMs = $null
    $readyMs = $null
    try {
        while ($sw.ElapsedMilliseconds -lt 20000) {
            $app.Refresh()
            if ($app.HasExited) { throw "Alice exited during cold start with code $($app.ExitCode)" }
            $hwnd = $app.MainWindowHandle
            if ($null -eq $windowMs -and $hwnd -ne [IntPtr]::Zero) { $windowMs = $sw.ElapsedMilliseconds }
            if ($null -eq $readyMs -and (Test-Path $LogPath)) {
                $text = Read-TraceLog $LogPath
                if ($text -match "tab 1 ready") { $readyMs = $sw.ElapsedMilliseconds }
            }
            if ($null -ne $windowMs -and $null -ne $readyMs) { break }
            Start-Sleep -Milliseconds 10
        }
    } catch {
        Stop-Process -Id $app.Id -Force -ErrorAction SilentlyContinue
        throw
    }
    if ($null -eq $windowMs) { $windowMs = -1 }
    if ($null -eq $readyMs) { $readyMs = -1 }
    return [pscustomobject]@{ Process = $app; WindowMs = $windowMs; ReadyMs = $readyMs }
}

$results = @()
$savedData = $env:ALICE_DATA_DIR
$savedTrace = $env:ALICE_TRACE
$savedNoUpdate = $env:ALICE_NO_UPDATE
$savedNoRest = $env:ALICE_NO_REST

try {
    for ($run = 1; $run -le $Runs; $run++) {
        # Foreground-like sample: hold awake so focus changes cannot sleep it.
        $fgData = Join-Path ([System.IO.Path]::GetTempPath()) ("alice-fg-" + [guid]::NewGuid().ToString("N"))
        New-Item -ItemType Directory -Path $fgData | Out-Null
        $env:ALICE_NO_REST = "1"
        $fgLogPath = Join-Path $fgData "app.log"
        $fg = $null
        try {
            $fg = Start-MeasuredApp -ExePath $Exe -DataDir $fgData -LogPath $fgLogPath
            Start-Sleep -Milliseconds ($WarmupSeconds * 1000)
            $fgMem = Get-AliceTree -RootPid $fg.Process.Id -DataDir $fgData
            $fgCpu = Measure-Cpu -RootPid $fg.Process.Id -DataDir $fgData -Seconds $SampleSeconds
            $fgLog = if (Test-Path $fgLogPath) { Read-TraceLog $fgLogPath } else { "" }
            $fgResting = $fgLog -match "session resting"
        } finally {
            if ($fg) { Stop-AliceRun -RootPid $fg.Process.Id -DataDir $fgData }
            Start-Sleep -Milliseconds 200
            if (Test-Path $fgData) { Remove-Item -Recurse -Force $fgData -ErrorAction SilentlyContinue }
        }

        # Resting sample: normal build, minimize and let the governor rest it.
        $restData = Join-Path ([System.IO.Path]::GetTempPath()) ("alice-rest-" + [guid]::NewGuid().ToString("N"))
        New-Item -ItemType Directory -Path $restData | Out-Null
        Remove-Item Env:ALICE_NO_REST -ErrorAction SilentlyContinue
        $restLogPath = Join-Path $restData "app.log"
        $rest = $null
        try {
            $rest = Start-MeasuredApp -ExePath $Exe -DataDir $restData -LogPath $restLogPath
            [void][AliceMeasureWin]::ShowWindowAsync($rest.Process.MainWindowHandle, 6)
            Start-Sleep -Milliseconds (($RestSeconds + 1) * 1000)
            $restMem = Get-AliceTree -RootPid $rest.Process.Id -DataDir $restData
            $restCpu = Measure-Cpu -RootPid $rest.Process.Id -DataDir $restData -Seconds $SampleSeconds
            $restLog = if (Test-Path $restLogPath) { Read-TraceLog $restLogPath } else { "" }
            $restState = @($restLog -split "`n" | Where-Object { $_ -match "session (resting|awake)" } | Select-Object -Last 1)
            $resting = ($restState.Count -gt 0 -and $restState[0] -match "resting")
            $sleeping = $restLog -match "tab 1 sleeping"
            $trimmed = $restLog -match "rest trim"
            $restTrace = (@($restLog -split "`r?`n" | Where-Object { $_ -match "session|sleeping|resumed|trim" } | Select-Object -Last 6) -join " | ")
        } finally {
            if ($rest) { Stop-AliceRun -RootPid $rest.Process.Id -DataDir $restData }
            Start-Sleep -Milliseconds 200
            if (Test-Path $restData) { Remove-Item -Recurse -Force $restData -ErrorAction SilentlyContinue }
        }

        $results += [pscustomobject]@{
            Run = $run
            WindowMs = $fg.WindowMs
            ReadyMs = $fg.ReadyMs
            ForegroundHeld = (-not $fgResting)
            FgProcesses = $fgMem.Count
            FgWorkingSetMB = $fgMem.WorkingSetMB
            FgPrivateWorkingSetMB = $fgMem.PrivateWorkingSetMB
            FgCommitMB = $fgMem.PrivateMB
            FgCpuMsPerSec = $fgCpu.CpuMsPerSec
            FgCpuAllPct = $fgCpu.AllCorePct
            FgCpuOneCorePct = $fgCpu.OneCorePct
            Resting = $resting
            Sleeping = $sleeping
            Trimmed = $trimmed
            RestProcesses = $restMem.Count
            RestWorkingSetMB = $restMem.WorkingSetMB
            RestPrivateWorkingSetMB = $restMem.PrivateWorkingSetMB
            RestCommitMB = $restMem.PrivateMB
            RestCpuMsPerSec = $restCpu.CpuMsPerSec
            RestTrace = $restTrace
            RestCpuAllPct = $restCpu.AllCorePct
            RestCpuOneCorePct = $restCpu.OneCorePct
        }
    }
} finally {
    if ($null -eq $savedData) { Remove-Item Env:ALICE_DATA_DIR -ErrorAction SilentlyContinue } else { $env:ALICE_DATA_DIR = $savedData }
    if ($null -eq $savedTrace) { Remove-Item Env:ALICE_TRACE -ErrorAction SilentlyContinue } else { $env:ALICE_TRACE = $savedTrace }
    if ($null -eq $savedNoUpdate) { Remove-Item Env:ALICE_NO_UPDATE -ErrorAction SilentlyContinue } else { $env:ALICE_NO_UPDATE = $savedNoUpdate }
    if ($null -eq $savedNoRest) { Remove-Item Env:ALICE_NO_REST -ErrorAction SilentlyContinue } else { $env:ALICE_NO_REST = $savedNoRest }
}

function Get-MedianOf([string]$Field) {
    return Get-Median ([double[]]@($results | ForEach-Object { $_.$Field }))
}

$summary = [pscustomobject]@{
    Exe = $Exe
    Runs = $Runs
    Cores = [Environment]::ProcessorCount
    ColdStartWindowMs = [math]::Round((Get-MedianOf "WindowMs"), 0)
    ColdStartReadyMs = [math]::Round((Get-MedianOf "ReadyMs"), 0)
    ForegroundWorkingSetMB = [math]::Round((Get-MedianOf "FgWorkingSetMB"), 1)
    ForegroundPrivateWorkingSetMB = [math]::Round((Get-MedianOf "FgPrivateWorkingSetMB"), 1)
    ForegroundCommitMB = [math]::Round((Get-MedianOf "FgCommitMB"), 1)
    ForegroundCpuMsPerSec = [math]::Round((Get-MedianOf "FgCpuMsPerSec"), 3)
    ForegroundCpuAllPct = [math]::Round((Get-MedianOf "FgCpuAllPct"), 4)
    ForegroundCpuOneCorePct = [math]::Round((Get-MedianOf "FgCpuOneCorePct"), 3)
    RestWorkingSetMB = [math]::Round((Get-MedianOf "RestWorkingSetMB"), 1)
    RestPrivateWorkingSetMB = [math]::Round((Get-MedianOf "RestPrivateWorkingSetMB"), 1)
    RestCommitMB = [math]::Round((Get-MedianOf "RestCommitMB"), 1)
    RestCpuMsPerSec = [math]::Round((Get-MedianOf "RestCpuMsPerSec"), 3)
    RestCpuAllPct = [math]::Round((Get-MedianOf "RestCpuAllPct"), 4)
    RestCpuOneCorePct = [math]::Round((Get-MedianOf "RestCpuOneCorePct"), 3)
    ForegroundHeldAllRuns = (@($results | Where-Object { -not $_.ForegroundHeld }).Count -eq 0)
    RestConfirmedAllRuns = (@($results | Where-Object { -not $_.Resting }).Count -eq 0)
    TabSleepConfirmedAllRuns = (@($results | Where-Object { -not $_.Sleeping }).Count -eq 0)
    RestTrimmedAllRuns = (@($results | Where-Object { -not $_.Trimmed }).Count -eq 0)
}

if ($Json) {
    $summary | Add-Member -NotePropertyName Details -NotePropertyValue $results
    $summary | ConvertTo-Json -Depth 4
} else {
    Write-Output "Alice measurement: $($summary.Exe)"
    Write-Output "Runs: $($summary.Runs) | logical cores: $($summary.Cores)"
    Write-Output ("Cold start: window {0} ms | New Tab ready {1} ms" -f $summary.ColdStartWindowMs, $summary.ColdStartReadyMs)
    Write-Output ("Awake idle (ALICE_NO_REST=1): working set {0} MB | private working set {1} MB | commit {2} MB | CPU {3} ms/s | {4}% all cores ({5}% of one core)" -f $summary.ForegroundWorkingSetMB, $summary.ForegroundPrivateWorkingSetMB, $summary.ForegroundCommitMB, $summary.ForegroundCpuMsPerSec, $summary.ForegroundCpuAllPct, $summary.ForegroundCpuOneCorePct)
    Write-Output ("Resting: working set {0} MB | private working set {1} MB | commit {2} MB | CPU {3} ms/s | {4}% all cores ({5}% of one core)" -f $summary.RestWorkingSetMB, $summary.RestPrivateWorkingSetMB, $summary.RestCommitMB, $summary.RestCpuMsPerSec, $summary.RestCpuAllPct, $summary.RestCpuOneCorePct)
    Write-Output ("Foreground held all runs: {0} | rest confirmed: {1} | tab sleep confirmed: {2} | working sets trimmed: {3}" -f $summary.ForegroundHeldAllRuns, $summary.RestConfirmedAllRuns, $summary.TabSleepConfirmedAllRuns, $summary.RestTrimmedAllRuns)
}
