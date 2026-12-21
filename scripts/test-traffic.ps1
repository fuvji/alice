# Prove that the native app sends WebView2 traffic through alice-core.
#
# Runs the release app against a local file page that requests an ad, a tracker
# and a telemetry endpoint, then clicks a link with an HTTPS upgrade and tracking
# parameters. The app writes to an isolated ALICE_DATA_DIR, so the real profile
# is untouched.
$ErrorActionPreference = "Stop"

$root = Split-Path -Parent $PSScriptRoot
$exe = Join-Path $root "target\release\alice-app.exe"
$fixture = Join-Path $root "tests\traffic\index.html"

if (-not (Test-Path $exe)) {
    throw "build the app first: cargo build --release -p alice-app"
}
if (-not (Test-Path $fixture)) {
    throw "missing fixture: $fixture"
}

$data = Join-Path $env:TEMP ("alice-traffic-" + [guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Path $data | Out-Null

$oldDataDir = $env:ALICE_DATA_DIR
$oldTrace = $env:ALICE_TRACE
$oldNoRest = $env:ALICE_NO_REST
$env:ALICE_DATA_DIR = $data
$env:ALICE_TRACE = "1"
# The unattended test window is never foreground, so keep the idle governor
# from resting before the fixture's scripted link click runs.
$env:ALICE_NO_REST = "1"
$uri = "file:///" + ($fixture -replace '\\', '/')
$app = $null
$failed = $false
try {
    $app = Start-Process -FilePath $exe -ArgumentList $uri -PassThru
    $logPath = Join-Path $data "app.log"
    $deadline = (Get-Date).AddSeconds(25)
    $log = ""
    while ((Get-Date) -lt $deadline) {
        Start-Sleep -Milliseconds 300
        if (Test-Path $logPath) {
            $log = Get-Content $logPath -Raw
            if ($log -match "rewrote navigation" -and $log -match "incoming\.telemetry\.mozilla\.org") {
                break
            }
        }
    }

    $checks = @(
        @{ Name = "ad subresource blocked"; Pattern = "blocked subresource .*securepubads\.g\.doubleclick\.net" },
        @{ Name = "tracker subresource blocked"; Pattern = "blocked subresource .*www\.google-analytics\.com" },
        @{ Name = "telemetry subresource blocked"; Pattern = "blocked subresource .*incoming\.telemetry\.mozilla\.org" },
        @{ Name = "clicked link upgraded and de-tracked"; Pattern = "rewrote navigation .*http://example\.com/\?utm_source=alice&fbclid=x&id=7.*https://example\.com/\?id=7" }
    )

    foreach ($check in $checks) {
        if ($log -match $check.Pattern) {
            Write-Output ("PASS  " + $check.Name)
        } else {
            Write-Output ("FAIL  " + $check.Name)
            $failed = $true
        }
    }
    if ($failed) {
        Write-Output "--- app.log ---"
        if (Test-Path $logPath) { Get-Content $logPath | Write-Output }
    } else {
        Write-Output "all four traffic checks passed"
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
    if ($null -eq $oldTrace) {
        Remove-Item Env:ALICE_TRACE -ErrorAction SilentlyContinue
    } else {
        $env:ALICE_TRACE = $oldTrace
    }
    if ($null -eq $oldNoRest) {
        Remove-Item Env:ALICE_NO_REST -ErrorAction SilentlyContinue
    } else {
        $env:ALICE_NO_REST = $oldNoRest
    }
    # WebView2 child processes can hold files for a moment after the app exits.
    for ($try = 0; $try -lt 10 -and (Test-Path $data); $try++) {
        Remove-Item -Recurse -Force $data -ErrorAction SilentlyContinue
        if (Test-Path $data) { Start-Sleep -Milliseconds 200 }
    }
}

if ($failed) { exit 1 }
exit 0
