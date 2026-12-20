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

$listener = New-Object System.Net.Sockets.TcpListener([System.Net.IPAddress]::Any, 0)
$listener.Start()
$port = $listener.LocalEndpoint.Port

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

function Read-Request($stream) {
    $buffer = New-Object System.Collections.Generic.List[byte]
    $one = New-Object byte[] 1
    $stream.ReadTimeout = 1500
    try {
        while ($buffer.Count -lt 16384) {
            $n = $stream.Read($one, 0, 1)
            if ($n -le 0) { break }
            $buffer.Add($one[0])
            $count = $buffer.Count
            if ($count -ge 4 -and
                $buffer[$count - 4] -eq 13 -and $buffer[$count - 3] -eq 10 -and
                $buffer[$count - 2] -eq 13 -and $buffer[$count - 1] -eq 10) {
                break
            }
        }
    } catch {
        return $null
    }
    if ($buffer.Count -eq 0) { return $null }
    return [System.Text.Encoding]::ASCII.GetString($buffer.ToArray())
}

function Serve-One($listener) {
    $client = $listener.AcceptTcpClient()
    try {
        $stream = $client.GetStream()
        $text = Read-Request $stream
        if ($null -eq $text) { return }
        $lines = $text -split "`r`n"
        $parts = $lines[0] -split " "
        $path = if ($parts.Length -ge 2) { $parts[1] } else { "/" }
        foreach ($line in $lines) {
            if ($line.StartsWith("Host:", [System.StringComparison]::OrdinalIgnoreCase)) {
                $hosts.Add($line.Substring(5).Trim())
            }
        }
        if ($path -eq "/") {
            $script:served += 1
            $type = "text/html; charset=utf-8"
            $body = $pageBytes
            $status = "200 OK"
        } else {
            $type = "text/plain"
            $body = [byte[]]@()
            $status = "404 Not Found"
        }
        $head = "HTTP/1.1 $status`r`nContent-Type: $type`r`nContent-Length: $($body.Length)`r`nCache-Control: no-store`r`nConnection: close`r`n`r`n"
        $headBytes = [System.Text.Encoding]::ASCII.GetBytes($head)
        $stream.Write($headBytes, 0, $headBytes.Length)
        if ($body.Length -gt 0) { $stream.Write($body, 0, $body.Length) }
        $stream.Flush()
    } finally {
        $client.Close()
    }
}

try {
    $uri = "http://24ur.com:$port/"
    $app = Start-Process -FilePath $exe -ArgumentList @("--cosmetic-check", $uri) -PassThru
    $resultPath = Join-Path $data "cosmetic-check.json"
    $deadline = (Get-Date).AddSeconds(25)
    while ((Get-Date) -lt $deadline -and -not (Test-Path $resultPath)) {
        while ($listener.Pending()) { Serve-One $listener }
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
    try { $listener.Stop() } catch { }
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
    Remove-Item -Recurse -Force $data -ErrorAction SilentlyContinue
}

if ($failed) { exit 1 }
exit 0
