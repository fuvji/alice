# Repeatable find-in-page runtime check.
#
# Launches the release app against tests/find/index.html with --find-check. The
# app injects the real find bar, drives its real listeners, records the observed
# state and writes it to an isolated profile directory. No real profile is used
# and the single-instance guard is skipped for this mode.
$ErrorActionPreference = "Stop"

$root = Split-Path -Parent $PSScriptRoot
$exe = Join-Path $root "target\release\alice-app.exe"
$fixture = Join-Path $root "tests\find\index.html"

if (-not (Test-Path $exe)) {
    throw "build the app first: cargo build --release -p alice-app"
}
if (-not (Test-Path $fixture)) {
    throw "missing fixture: $fixture"
}

$data = Join-Path $env:TEMP ("alice-find-" + [guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Path $data | Out-Null

$oldDataDir = $env:ALICE_DATA_DIR
$env:ALICE_DATA_DIR = $data
$app = $null
$failed = $false

try {
    $uri = ([System.Uri]$fixture).AbsoluteUri
    $app = Start-Process -FilePath $exe -ArgumentList @("--find-check", $uri) -PassThru
    $resultPath = Join-Path $data "find-check.json"
    $deadline = (Get-Date).AddSeconds(30)
    while ((Get-Date) -lt $deadline -and -not (Test-Path $resultPath)) {
        Start-Sleep -Milliseconds 200
        $app.Refresh()
        if ($app.HasExited -and -not (Test-Path $resultPath)) { break }
    }

    if (-not (Test-Path $resultPath)) {
        Write-Output "FAIL  find check produced no result"
        exit 1
    }

    $result = Get-Content $resultPath -Raw | ConvertFrom-Json
    $checks = @(
        @{ Name = "find bar opens on injection"; Value = $result.injectedOpen; Expected = $true },
        @{ Name = "Ctrl+F reopens the bar"; Value = $result.shortcutOpen; Expected = $true },
        @{ Name = "match count is five"; Value = $result.count; Expected = 5 },
        @{ Name = "first match is active"; Value = $result.activeStart; Expected = 0 },
        @{ Name = "next twice reaches the third match"; Value = $result.activeNext; Expected = 2 },
        @{ Name = "previous returns to the second match"; Value = $result.activePrev; Expected = 1 },
        @{ Name = "five highlights are present"; Value = $result.highlightsBefore; Expected = 5 },
        @{ Name = "query round-trips"; Value = $result.query; Expected = "quiet" },
        @{ Name = "Esc closes the bar"; Value = $result.escClosed; Expected = $true },
        @{ Name = "closing clears highlights"; Value = $result.highlightsAfter; Expected = 0 },
        @{ Name = "closing resets the count"; Value = $result.countAfter; Expected = 0 },
        @{ Name = "no runtime error"; Value = $result.error; Expected = $null }
    )

    foreach ($check in $checks) {
        if ($check.Value -eq $check.Expected) {
            Write-Output ("PASS  " + $check.Name)
        } else {
            Write-Output ("FAIL  " + $check.Name + " (got '" + $check.Value + "', expected '" + $check.Expected + "')")
            $failed = $true
        }
    }
    if ($failed) {
        Write-Output "--- find-check.json ---"
        Get-Content $resultPath | Write-Output
    } else {
        Write-Output "all find-in-page checks passed"
    }
}
finally {
    if ($app -and -not $app.HasExited) {
        Stop-Process -Id $app.Id -Force -ErrorAction SilentlyContinue
    }
    if ($null -eq $oldDataDir) {
        Remove-Item Env:ALICE_DATA_DIR -ErrorAction SilentlyContinue
    } else {
        $env:ALICE_DATA_DIR = $oldDataDir
    }
    # WebView2 child processes can hold files for a moment after the app exits.
    for ($try = 0; $try -lt 10 -and (Test-Path $data); $try++) {
        Remove-Item -Recurse -Force $data -ErrorAction SilentlyContinue
        if (Test-Path $data) { Start-Sleep -Milliseconds 200 }
    }
}

if ($failed) { exit 1 }
exit 0
