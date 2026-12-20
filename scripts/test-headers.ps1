# Prove that the native app shapes live WebView2 request headers.
#
# Starts a raw local HTTP listener, opens a page on 127.0.0.1 that embeds one
# cross-site image (127.0.0.2) and one same-site image, then inspects the
# headers WebView2 actually put on the wire. The app runs against an isolated
# ALICE_DATA_DIR and the server closes every connection, so nothing is left
# behind.
$ErrorActionPreference = "Stop"

$root = Split-Path -Parent $PSScriptRoot
$exe = Join-Path $root "target\release\alice-app.exe"
if (-not (Test-Path $exe)) {
    throw "build the app first: cargo build --release -p alice-app"
}

$listener = New-Object System.Net.Sockets.TcpListener([System.Net.IPAddress]::Any, 0)
$listener.Start()
$port = $listener.LocalEndpoint.Port
$page = "<!doctype html><meta charset=utf-8><title>headers</title>" +
        "<img src=`"http://127.0.0.2:$port/cross.png`" alt=`"`">" +
        "<img src=`"http://127.0.0.1:$port/same.png`" alt=`"`">" +
        "<a id=`"go`" href=`"http://127.0.0.2:$port/clicked`">next</a>" +
        "<script>setTimeout(function(){document.getElementById('go').click()},450)</script>"
$pageBytes = [System.Text.Encoding]::UTF8.GetBytes($page)
$gif = [Convert]::FromBase64String("R0lGODlhAQABAIAAAAAAAP///yH5BAEAAAAALAAAAAABAAEAAAIBRAA7")

$data = Join-Path $env:TEMP ("alice-headers-" + [guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Path $data | Out-Null
$oldDataDir = $env:ALICE_DATA_DIR
$oldTrace = $env:ALICE_TRACE
$env:ALICE_DATA_DIR = $data
$env:ALICE_TRACE = "1"

$captured = @{}
$app = $null
$failed = $false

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

try {
    $uri = "http://127.0.0.1:$port/"
    $app = Start-Process -FilePath $exe -ArgumentList $uri -PassThru
    $deadline = (Get-Date).AddSeconds(25)
    while ((Get-Date) -lt $deadline) {
        while ($listener.Pending()) {
            $client = $listener.AcceptTcpClient()
            try {
                $stream = $client.GetStream()
                $text = Read-Request $stream
                if ($null -ne $text) {
                    $lines = $text -split "`r`n"
                    $parts = $lines[0] -split " "
                    $path = if ($parts.Length -ge 2) { $parts[1] } else { "/" }
                    $headers = @{}
                    foreach ($line in $lines) {
                        $colon = $line.IndexOf(":")
                        if ($colon -gt 0) {
                            $name = $line.Substring(0, $colon).Trim().ToLowerInvariant()
                            $value = $line.Substring($colon + 1).Trim()
                            $headers[$name] = $value
                        }
                    }
                    if (-not $captured.ContainsKey($path)) {
                        $captured[$path] = $headers
                    }
                    if ($path -eq "/") {
                        $type = "text/html; charset=utf-8"
                        $body = $pageBytes
                        $status = "200 OK"
                    } elseif ($path -eq "/cross.png" -or $path -eq "/same.png") {
                        $type = "image/gif"
                        $body = $gif
                        $status = "200 OK"
                    } elseif ($path -eq "/clicked") {
                        $type = "text/html; charset=utf-8"
                        $body = [System.Text.Encoding]::UTF8.GetBytes("<!doctype html><title>arrived</title>ok")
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
                }
            } finally {
                $client.Close()
            }
        }
        if ($captured.ContainsKey("/") -and $captured.ContainsKey("/cross.png") -and $captured.ContainsKey("/same.png") -and $captured.ContainsKey("/clicked")) {
            break
        }
        Start-Sleep -Milliseconds 100
    }

    $doc = $captured["/"]
    $cross = $captured["/cross.png"]
    $same = $captured["/same.png"]
    $link = $captured["/clicked"]

    function Has-Client-Hint($headers) {
        foreach ($name in $headers.Keys) {
            if ($name.StartsWith("sec-ch-") -or $name -eq "x-client-data") { return $true }
        }
        return $false
    }

    $checks = @(
        @{ Name = "document carries DNT: 1"; Ok = ($null -ne $doc -and $doc["dnt"] -eq "1") },
        @{ Name = "document carries Sec-GPC: 1"; Ok = ($null -ne $doc -and $doc["sec-gpc"] -eq "1") },
        @{ Name = "document carries no client hints"; Ok = ($null -ne $doc -and -not (Has-Client-Hint $doc)) },
        @{ Name = "cross-site image is requested"; Ok = ($null -ne $cross) },
        @{ Name = "cross-site image carries DNT: 1 and Sec-GPC: 1"; Ok = ($null -ne $cross -and $cross["dnt"] -eq "1" -and $cross["sec-gpc"] -eq "1") },
        @{ Name = "cross-site referrer withheld"; Ok = ($null -ne $cross -and -not $cross.ContainsKey("referer")) },
        @{ Name = "cross-site image carries no client hints"; Ok = ($null -ne $cross -and -not (Has-Client-Hint $cross)) },
        @{ Name = "same-site image is requested"; Ok = ($null -ne $same) },
        @{ Name = "same-site referrer kept"; Ok = ($null -ne $same -and $same.ContainsKey("referer")) },
        @{ Name = "same-site image carries no client hints"; Ok = ($null -ne $same -and -not (Has-Client-Hint $same)) },
        @{ Name = "clicked cross-site link navigates"; Ok = ($null -ne $link) },
        @{ Name = "clicked cross-site link carries DNT: 1 and Sec-GPC: 1"; Ok = ($null -ne $link -and $link["dnt"] -eq "1" -and $link["sec-gpc"] -eq "1") },
        @{ Name = "clicked cross-site link withholds referrer"; Ok = ($null -ne $link -and -not $link.ContainsKey("referer")) }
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
        Write-Output "--- captured request headers ---"
        foreach ($key in ($captured.Keys | Sort-Object)) {
            Write-Output ("[" + $key + "]")
            foreach ($name in ($captured[$key].Keys | Sort-Object)) {
                Write-Output ("  " + $name + ": " + $captured[$key][$name])
            }
        }
        $logPath = Join-Path $data "app.log"
        if (Test-Path $logPath) {
            Write-Output "--- app.log ---"
            Get-Content $logPath | Write-Output
        }
    } else {
        Write-Output "all header-shaping checks passed"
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
