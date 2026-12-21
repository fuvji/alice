# Compare cold start of two Alice builds in alternating back-to-back runs.
#
# Each run uses a fresh temporary profile. Window time is when the main window
# handle appears; "New Tab ready" is when the first tab logs "tab 1 ready".
# Both builds run in turn (A/B, then B/A) so desktop load affects both equally.
# Builds with startup timing marks (1.1.4 and later) also report stage medians.
# Use -Json for machine-readable output.
param(
    [Parameter(Mandatory = $true)][string]$BaselineExe,
    [string]$Exe = "",
    [int]$Pairs = 10,
    [int]$StartTimeoutMs = 15000,
    [switch]$Json
)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
if (-not $Exe) { $Exe = Join-Path $root "target\release\alice-app.exe" }
if (-not (Test-Path $BaselineExe)) { throw "missing baseline executable: $BaselineExe" }
if (-not (Test-Path $Exe)) { throw "missing executable: $Exe" }
$BaselineExe = (Resolve-Path $BaselineExe).Path
$Exe = (Resolve-Path $Exe).Path

$Stages = @(
    "run_start", "prefs", "init", "window_created", "session_ready",
    "app_ready", "chrome_ready", "window_shown", "env_requested",
    "env_call_returned", "env_ready", "tab_opened", "controller_requested",
    "controller_ready_callback", "controller_handlers", "navigated"
)

function Read-SharedLog([string]$Path) {
    for ($i = 0; $i -lt 30; $i++) {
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

function Stop-Tree([int]$RootPid, [string]$DataDir) {
    Stop-Process -Id $RootPid -Force -ErrorAction SilentlyContinue
    Start-Sleep -Milliseconds 120
    $needle = $DataDir.ToLowerInvariant()
    try {
        Get-CimInstance Win32_Process -Filter "Name='msedgewebview2.exe'" -ErrorAction SilentlyContinue | Where-Object {
            $_.CommandLine -and $_.CommandLine.ToLowerInvariant().Contains($needle)
        } | ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }
    } catch {}
}

function Start-One([string]$ExePath, [string]$Tag) {
    $dir = Join-Path ([System.IO.Path]::GetTempPath()) ("alice-start-" + [guid]::NewGuid().ToString("N"))
    New-Item -ItemType Directory -Path $dir | Out-Null
    $log = Join-Path $dir "app.log"
    $env:ALICE_DATA_DIR = $dir
    $env:ALICE_TRACE = "1"
    $env:ALICE_NO_UPDATE = "1"
    $env:ALICE_NO_REST = "1"
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    $app = Start-Process -FilePath $ExePath -PassThru
    $windowMs = -1
    $readyMs = -1
    try {
        while ($sw.ElapsedMilliseconds -lt $StartTimeoutMs) {
            $app.Refresh()
            if ($app.HasExited) { throw "Alice exited during cold start with code $($app.ExitCode)" }
            if ($windowMs -lt 0 -and $app.MainWindowHandle -ne [IntPtr]::Zero) {
                $windowMs = $sw.ElapsedMilliseconds
            }
            if ($readyMs -lt 0 -and (Test-Path $log)) {
                if ((Read-SharedLog $log) -match "tab 1 ready") { $readyMs = $sw.ElapsedMilliseconds }
            }
            if ($windowMs -ge 0 -and $readyMs -ge 0) { break }
            Start-Sleep -Milliseconds 3
        }
    } finally {
        Stop-Tree $app.Id $dir
    }
    $text = if (Test-Path $log) { Read-SharedLog $log } else { "" }
    Start-Sleep -Milliseconds 60
    Remove-Item -Recurse -Force $dir -ErrorAction SilentlyContinue
    if ($windowMs -lt 0 -or $readyMs -lt 0) {
        $tail = (@($text -split "`r?`n" | Select-Object -Last 8) -join " | ")
        throw "startup timeout for ${Tag}: window=$windowMs ready=$readyMs log: $tail"
    }
    $marks = @{}
    foreach ($line in ($text -split "`r?`n")) {
        if ($line -match '^boot ([a-z_]+) ([0-9.]+) ms$') { $marks[$Matches[1]] = [double]$Matches[2] }
    }
    if ($marks.ContainsKey("run_start") -and -not $marks.ContainsKey("navigated")) {
        throw "incomplete boot marks for ${Tag}: log tail: $((@($text -split "`r?`n" | Select-Object -Last 8) -join " | "))"
    }
    return [pscustomobject]@{
        Tag = $Tag
        WindowMs = [int]$windowMs
        ReadyMs = [int]$readyMs
        Marks = $marks
    }
}

function Get-MedianOf([object[]]$Rows, [string]$Field) {
    $values = @($Rows | ForEach-Object { [double]$_.$Field } | Sort-Object)
    if ($values.Count -eq 0) { return [double]::NaN }
    $mid = [int][math]::Floor($values.Count / 2)
    if ($values.Count % 2 -eq 1) { return $values[$mid] }
    return ($values[$mid - 1] + $values[$mid]) / 2
}

$rows = New-Object System.Collections.ArrayList
$savedData = $env:ALICE_DATA_DIR
$savedTrace = $env:ALICE_TRACE
$savedNoUpdate = $env:ALICE_NO_UPDATE
$savedNoRest = $env:ALICE_NO_REST

try {
    for ($pair = 1; $pair -le $Pairs; $pair++) {
        if ($pair % 2 -eq 1) {
            $base = Start-One $BaselineExe "baseline"
            [void]$rows.Add($base)
            $current = Start-One $Exe "current"
            [void]$rows.Add($current)
        } else {
            $current = Start-One $Exe "current"
            [void]$rows.Add($current)
            $base = Start-One $BaselineExe "baseline"
            [void]$rows.Add($base)
        }
        if (-not $Json) {
            Write-Output ("pair {0}: baseline window={1} ms ready={2} ms | current window={3} ms ready={4} ms" -f $pair, $base.WindowMs, $base.ReadyMs, $current.WindowMs, $current.ReadyMs)
        }
    }
} finally {
    if ($null -eq $savedData) { Remove-Item Env:ALICE_DATA_DIR -ErrorAction SilentlyContinue } else { $env:ALICE_DATA_DIR = $savedData }
    if ($null -eq $savedTrace) { Remove-Item Env:ALICE_TRACE -ErrorAction SilentlyContinue } else { $env:ALICE_TRACE = $savedTrace }
    if ($null -eq $savedNoUpdate) { Remove-Item Env:ALICE_NO_UPDATE -ErrorAction SilentlyContinue } else { $env:ALICE_NO_UPDATE = $savedNoUpdate }
    if ($null -eq $savedNoRest) { Remove-Item Env:ALICE_NO_REST -ErrorAction SilentlyContinue } else { $env:ALICE_NO_REST = $savedNoRest }
}

$baseRows = @($rows | Where-Object { $_.Tag -eq "baseline" })
$currentRows = @($rows | Where-Object { $_.Tag -eq "current" })

function Get-Summary([object[]]$RunRows) {
    $windows = @($RunRows | ForEach-Object { $_.WindowMs })
    $readys = @($RunRows | ForEach-Object { $_.ReadyMs })
    $gaps = @($RunRows | ForEach-Object { $_.ReadyMs - $_.WindowMs })
    return [pscustomobject]@{
        Runs = $RunRows.Count
        WindowMedianMs = [math]::Round((Get-MedianOf $RunRows "WindowMs"), 1)
        WindowMinMs = ($windows | Measure-Object -Minimum).Minimum
        WindowMaxMs = ($windows | Measure-Object -Maximum).Maximum
        ReadyMedianMs = [math]::Round((Get-MedianOf $RunRows "ReadyMs"), 1)
        ReadyMinMs = ($readys | Measure-Object -Minimum).Minimum
        ReadyMaxMs = ($readys | Measure-Object -Maximum).Maximum
        ReadyAfterWindowMedianMs = [math]::Round((Get-Median $gaps), 1)
    }
}

function Get-Median($Values) {
    $sorted = @($Values | Sort-Object)
    if ($sorted.Count -eq 0) { return [double]::NaN }
    $mid = [int][math]::Floor($sorted.Count / 2)
    if ($sorted.Count % 2 -eq 1) { return [double]$sorted[$mid] }
    return ([double]$sorted[$mid - 1] + [double]$sorted[$mid]) / 2
}

$baseSummary = Get-Summary $baseRows
$currentSummary = Get-Summary $currentRows

$stageRows = @()
$baseHasMarks = (@($baseRows | Where-Object { $_.Marks.ContainsKey("run_start") }).Count -gt 0)
$currentHasMarks = (@($currentRows | Where-Object { $_.Marks.ContainsKey("run_start") }).Count -gt 0)
if ($baseHasMarks -or $currentHasMarks) {
    foreach ($stage in $Stages) {
        $baseMark = $null
        $currentMark = $null
        if ($baseHasMarks) {
            $baseMark = [math]::Round((Get-Median @($baseRows | Where-Object { $_.Marks.ContainsKey($stage) } | ForEach-Object { $_.Marks[$stage] })), 1)
        }
        if ($currentHasMarks) {
            $currentMark = [math]::Round((Get-Median @($currentRows | Where-Object { $_.Marks.ContainsKey($stage) } | ForEach-Object { $_.Marks[$stage] })), 1)
        }
        $stageRows += [pscustomobject]@{
            Stage = $stage
            BaselineMs = $baseMark
            CurrentMs = $currentMark
        }
    }
}

$result = [pscustomobject]@{
    BaselineExe = $BaselineExe
    Exe = $Exe
    Pairs = $Pairs
    Baseline = $baseSummary
    Current = $currentSummary
    WindowMedianDeltaMs = [math]::Round($currentSummary.WindowMedianMs - $baseSummary.WindowMedianMs, 1)
    ReadyMedianDeltaMs = [math]::Round($currentSummary.ReadyMedianMs - $baseSummary.ReadyMedianMs, 1)
    Stages = $stageRows
}

if ($Json) {
    $result | ConvertTo-Json -Depth 5
} else {
    Write-Output ""
    foreach ($part in @(@("baseline", $baseSummary), @("current", $currentSummary))) {
        $name = $part[0]
        $s = $part[1]
        Write-Output ("{0}: n={1} | window median {2} ms (min {3}, max {4}) | New Tab ready median {5} ms (min {6}, max {7}) | ready after window {8} ms" -f $name, $s.Runs, $s.WindowMedianMs, $s.WindowMinMs, $s.WindowMaxMs, $s.ReadyMedianMs, $s.ReadyMinMs, $s.ReadyMaxMs, $s.ReadyAfterWindowMedianMs)
    }
    Write-Output ("delta current - baseline: window {0} ms | New Tab ready {1} ms" -f $result.WindowMedianDeltaMs, $result.ReadyMedianDeltaMs)
    if ($stageRows.Count -gt 0) {
        Write-Output ""
        Write-Output "Startup stage medians (ms since run_start; marks exist only in builds that log them):"
        foreach ($stage in $stageRows) {
            $baseText = if ($null -eq $stage.BaselineMs) { "n/a" } else { ("{0:N1}" -f $stage.BaselineMs) }
            $currentText = if ($null -eq $stage.CurrentMs) { "n/a" } else { ("{0:N1}" -f $stage.CurrentMs) }
            Write-Output ("  {0,-26} baseline {1,7} | current {2,7}" -f $stage.Stage, $baseText, $currentText)
        }
    }
}
