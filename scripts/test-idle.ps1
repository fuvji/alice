# Prove that hidden tabs suspend, stop running script, and resume in place.
#
# Starts a raw local HTTP listener. Page one increments a counter and requests
# /tick?n=N every 100 ms. The app runs with --idle-check URL1 URL2 in an
# isolated ALICE_DATA_DIR: it hides tab one behind a second tab, waits for the
# idle governor to suspend it, keeps it suspended for two seconds, then
# activates it again. The script checks the request timeline and the app's
# result file.
$ErrorActionPreference = "Stop"

$root = Split-Path -Parent $PSScriptRoot
$exe = Join-Path $root "target\release\alice-app.exe"
if (-not (Test-Path $exe)) {
    throw "build the app first: cargo build --release -p alice-app"
}
. (Join-Path $PSScriptRoot "lib\http-server.ps1")

$server = Start-AliceHttpServer
$port = $server.Port

$first = "<!doctype html><meta charset=utf-8><title>First Page</title><h1>first</h1>" +
         "<script>let n = 0; window.__mark = 'kept';" +
         "setInterval(function(){ n += 1; var i = new Image(); i.src = '/tick?n=' + n; }, 100);" +
         "</script>"
$second = "<!doctype html><meta charset=utf-8><title>Second Page</title><h1>second</h1>"
$firstBytes = [System.Text.Encoding]::UTF8.GetBytes($first)
$secondBytes = [System.Text.Encoding]::UTF8.GetBytes($second)
$gif = [Convert]::FromBase64String("R0lGODlhAQABAIAAAAAAAP///yH5BAEAAAAALAAAAAABAAEAAAIBRAA7")

$data = Join-Path $env:TEMP ("alice-idle-" + [guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Path $data | Out-Null
$oldDataDir = $env:ALICE_DATA_DIR
$oldTrace = $env:ALICE_TRACE
$env:ALICE_DATA_DIR = $data
$env:ALICE_TRACE = "1"

$app = $null
$failed = $false
$clock = [System.Diagnostics.Stopwatch]::StartNew()
$ticks = New-Object System.Collections.Generic.List[object]
$firstLoads = 0
$secondLoads = 0
$secondMs = $null

$handler = {
    param($request)
    $path = $request.Path
    $now = $clock.ElapsedMilliseconds
    if ($path -eq "/first") {
        $script:firstLoads += 1
        Send-AliceHttpResponse -Request $request -ContentType "text/html; charset=utf-8" -Body $firstBytes
    } elseif ($path -eq "/second") {
        if ($script:secondLoads -eq 0) { $script:secondMs = $now }
        $script:secondLoads += 1
        Send-AliceHttpResponse -Request $request -ContentType "text/html; charset=utf-8" -Body $secondBytes
    } elseif ($path -match '^/tick\?n=(\d+)$') {
        $n = [int]$Matches[1]
        $ticks.Add([pscustomobject]@{ N = $n; Ms = $now })
        Send-AliceHttpResponse -Request $request -ContentType "image/gif" -Body $gif
    } else {
        Send-AliceHttpResponse -Request $request -Status "404 Not Found"
    }
}

try {
    $firstUrl = "http://127.0.0.1:$port/first"
    $secondUrl = "http://127.0.0.1:$port/second"
    $app = Start-Process -FilePath $exe -ArgumentList @("--idle-check", $firstUrl, $secondUrl) -PassThru
    $resultPath = Join-Path $data "idle-check.json"
    $deadline = (Get-Date).AddSeconds(35)
    while ((Get-Date) -lt $deadline -and -not (Test-Path $resultPath)) {
        Receive-AliceHttpRequests -Server $server -Handler $handler
        Start-Sleep -Milliseconds 15
        $app.Refresh()
        if ($app.HasExited -and -not (Test-Path $resultPath)) { break }
    }
    # Collect any request that was still in flight when the result appeared.
    $drain = (Get-Date).AddMilliseconds(300)
    while ((Get-Date) -lt $drain) {
        Receive-AliceHttpRequests -Server $server -Handler $handler
        Start-Sleep -Milliseconds 15
    }

    if (-not (Test-Path $resultPath)) {
        Write-Output "FAIL  idle check produced no result"
        $logPath = Join-Path $data "app.log"
        if (Test-Path $logPath) {
            Write-Output "--- app.log ---"
            Get-Content $logPath | Write-Output
        }
        exit 1
    }

    $result = Get-Content $resultPath -Raw | ConvertFrom-Json
    $logPath = Join-Path $data "app.log"
    $log = if (Test-Path $logPath) { Get-Content $logPath -Raw } else { "" }

    $sorted = @($ticks | Sort-Object Ms)
    $maxGap = 0
    $gapBefore = $null
    $gapAfter = $null
    for ($i = 1; $i -lt $sorted.Count; $i++) {
        $gap = $sorted[$i].Ms - $sorted[$i - 1].Ms
        if ($gap -gt $maxGap) {
            $maxGap = $gap
            $gapBefore = $sorted[$i - 1]
            $gapAfter = $sorted[$i]
        }
    }
    $hiddenBefore = 0
    if ($null -ne $gapBefore -and $null -ne $secondMs) {
        $hiddenBefore = @($sorted | Where-Object { $_.Ms -gt $secondMs -and $_.Ms -le $gapBefore.Ms }).Count
    }
    $afterCount = 0
    if ($null -ne $gapAfter) {
        $afterCount = @($sorted | Where-Object { $_.Ms -ge $gapAfter.Ms }).Count
    }
    $monotonic = $true
    for ($i = 1; $i -lt $sorted.Count; $i++) {
        if ($sorted[$i].N -le $sorted[$i - 1].N) { $monotonic = $false }
    }

    $checks = @(
        @{ Name = "app confirmed the hidden tab suspended"; Ok = ($result.suspended -eq $true) },
        @{ Name = "app confirmed the tab resumed"; Ok = ($result.resumed -eq $true) },
        @{ Name = "resumed tab kept its URL"; Ok = ($result.urlKept -eq $true) },
        @{ Name = "resumed tab kept its title"; Ok = ($result.title -eq "First Page") },
        @{ Name = "no runtime error"; Ok = ($null -eq $result.error) },
        @{ Name = "first page loaded exactly once"; Ok = ($firstLoads -eq 1) },
        @{ Name = "second page loaded"; Ok = ($secondLoads -ge 1) },
        @{ Name = "hidden tab still ticked before suspension"; Ok = ($hiddenBefore -ge 1) },
        @{ Name = "script stopped while suspended"; Ok = ($ticks.Count -ge 4 -and $maxGap -ge 1500) },
        @{ Name = "script counter continued after resume"; Ok = ($null -ne $gapBefore -and $null -ne $gapAfter -and $gapAfter.N -gt $gapBefore.N) },
        @{ Name = "script counter never reset"; Ok = ($sorted.Count -ge 4 -and $monotonic) },
        @{ Name = "script ran again after resume"; Ok = ($afterCount -ge 3) },
        @{ Name = "trace log shows sleeping and resumed"; Ok = ($log -match "tab 1 sleeping" -and $log -match "tab 1 resumed") }
    )

    foreach ($check in $checks) {
        if ($check.Ok) {
            Write-Output ("PASS  " + $check.Name)
        } else {
            Write-Output ("FAIL  " + $check.Name)
            $failed = $true
        }
    }
    if ($failed) {
        Write-Output "--- idle-check.json ---"
        Get-Content $resultPath | Write-Output
        Write-Output ("ticks: count=" + $ticks.Count + " maxGapMs=" + $maxGap + " hiddenBefore=" + $hiddenBefore +
                      " gapBefore=" + $(if ($null -ne $gapBefore) { $gapBefore.N } else { "none" }) +
                      " gapAfter=" + $(if ($null -ne $gapAfter) { $gapAfter.N } else { "none" }) +
                      " afterCount=" + $afterCount)
        Write-Output "--- tick timeline ---"
        foreach ($tick in $sorted) { Write-Output ("  " + $tick.Ms + " ms  n=" + $tick.N) }
        Write-Output "--- app.log ---"
        if (Test-Path $logPath) { Get-Content $logPath | Write-Output }
    } else {
        Write-Output "all suspend and resume checks passed"
    }
}
finally {
    if ($app -and -not $app.HasExited) {
        Stop-Process -Id $app.Id -Force -ErrorAction SilentlyContinue
    }
    Stop-AliceHttpServer $server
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
    # WebView2 child processes can hold files for a moment after the app exits.
    for ($try = 0; $try -lt 10 -and (Test-Path $data); $try++) {
        Remove-Item -Recurse -Force $data -ErrorAction SilentlyContinue
        if (Test-Path $data) { Start-Sleep -Milliseconds 200 }
    }
}

if ($failed) { exit 1 }
exit 0
