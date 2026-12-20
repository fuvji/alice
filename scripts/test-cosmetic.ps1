# Prove that the bundled cosmetic rules hide elements in the live app.
#
# Runs the release app with --cosmetic-check against http://24ur.com:PORT/.
# That mode adds a host-resolver rule that maps 24ur.com to loopback, so the
# real bundled rule for 24ur.com (24ur.com##.cookies) is chosen by the page
# host. The fixture also carries a generic ad selector and a visible control
# element. The app reports computed display states through the document title.
$ErrorActionPreference = "Stop"

$root = Split-Path -Parent $PSScriptRoot
$exe = Join-Path $root "target\release\alice-app.exe"
if (-not (Test-Path $exe)) {
    throw "build the app first: cargo build --release -p alice-app"
}
. (Join-Path $PSScriptRoot "lib\http-server.ps1")

$server = Start-AliceHttpServer
$port = $server.Port

$page = "<!doctype html><meta charset=utf-8><title>Cosmetic</title>" +
        "<style>div{display:block;width:24px;height:12px}</style>" +
        "<div class=`"ad-slot`" id=`"generic-ad`">generic ad</div>" +
        "<div class=`"cookies`" id=`"site-cookie`">cookie notice</div>" +
        "<div id=`"cookie-consent-wrapper`">another site's selector</div>" +
        "<div id=`"keep-me`">content</div>"
$pageBytes = [System.Text.Encoding]::UTF8.GetBytes($page)

$data = Join-Path $env:TEMP ("alice-cosmetic-" + [guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Path $data | Out-Null
$oldDataDir = $env:ALICE_DATA_DIR
$oldTrace = $env:ALICE_TRACE
$env:ALICE_DATA_DIR = $data
$env:ALICE_TRACE = "1"

$app = $null
$failed = $false
$served = 0
$hosts = New-Object System.Collections.Generic.List[string]

$handler = {
    param($request)
    if ($request.Headers.ContainsKey("host")) {
        $hosts.Add($request.Headers["host"])
    }
    if ($request.Path -eq "/") {
        $script:served += 1
        Send-AliceHttpResponse -Request $request -ContentType "text/html; charset=utf-8" -Body $pageBytes
    } else {
        Send-AliceHttpResponse -Request $request -Status "404 Not Found"
    }
}

try {
    $uri = "http://24ur.com:$port/"
    $app = Start-Process -FilePath $exe -ArgumentList @("--cosmetic-check", $uri) -PassThru
    $resultPath = Join-Path $data "cosmetic-check.json"
    $deadline = (Get-Date).AddSeconds(25)
    while ((Get-Date) -lt $deadline -and -not (Test-Path $resultPath)) {
        Receive-AliceHttpRequests -Server $server -Handler $handler
        Start-Sleep -Milliseconds 20
        $app.Refresh()
        if ($app.HasExited -and -not (Test-Path $resultPath)) { break }
    }

    if (-not (Test-Path $resultPath)) {
        Write-Output "FAIL  cosmetic check produced no result"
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
    $mappedHost = @($hosts | Where-Object { $_.StartsWith("24ur.com", [System.StringComparison]::OrdinalIgnoreCase) }).Count -ge 1

    $checks = @(
        @{ Name = "mapped host reached the local server"; Ok = $mappedHost },
        @{ Name = "fixture page was served"; Ok = ($served -ge 1) },
        @{ Name = "generic rule hid its element"; Ok = ($result.genericHidden -eq $true) },
        @{ Name = "24ur.com site rule hid its element"; Ok = ($result.siteHidden -eq $true) },
        @{ Name = "another site's rule did not apply"; Ok = ($result.otherSiteVisible -eq $true) },
        @{ Name = "control element stayed visible"; Ok = ($result.contentVisible -eq $true) },
        @{ Name = "no runtime error"; Ok = ($null -eq $result.error) },
        @{ Name = "trace log shows the mapped host"; Ok = ($log -match "tab 1 ready · http://24ur\.com") }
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
        Write-Output "--- cosmetic-check.json ---"
        Get-Content $resultPath | Write-Output
        Write-Output "--- hosts ---"
        foreach ($hostName in $hosts) { Write-Output ("  " + $hostName) }
        Write-Output "--- app.log ---"
        if (Test-Path $logPath) { Get-Content $logPath | Write-Output }
    } else {
        Write-Output "all cosmetic-rule checks passed"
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
