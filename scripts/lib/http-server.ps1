# Shared raw-socket HTTP helper for the live runtime proof scripts.
#
# The checks need a tiny HTTP server with full control over timing and headers
# without admin rights or URL reservations. This helper starts a listener on an
# ephemeral port, reads one request at a time and lets the test script decide
# the response. Dot-source it from a test script:
#
#   . (Join-Path $PSScriptRoot "lib\http-server.ps1")
#   $server = Start-AliceHttpServer
#   try {
#       Receive-AliceHttpRequests -Server $server -Handler {
#           param($request)
#           Send-AliceHttpResponse -Request $request -ContentType "text/html" -Body $bytes
#       }
#   } finally { Stop-AliceHttpServer $server }
#
# A handler reads $request.Path (path plus query) and $request.Headers (lower-case
# names), and replies through Send-AliceHttpResponse.

function Start-AliceHttpServer {
    param([int]$Port = 0)
    # Any loopback address (127.0.0.1, 127.0.0.2, ::1, ...) must reach the
    # fixture, because clients resolve localhost to both families. Prefer the
    # IPv6 wildcard in dual-stack mode and fall back to the IPv4 wildcard when
    # the system refuses it. Port 0 picks a free ephemeral port; a fixed port
    # (for example 80, for clean captures on http://localhost/...) throws when
    # it is already taken.
    $listener = $null
    try {
        $candidate = New-Object System.Net.Sockets.TcpListener([System.Net.IPAddress]::IPv6Any, $Port)
        $candidate.Server.DualMode = $true
        $candidate.Start()
        $listener = $candidate
    } catch {
        $listener = $null
    }
    if ($null -eq $listener) {
        $listener = New-Object System.Net.Sockets.TcpListener([System.Net.IPAddress]::Any, $Port)
        $listener.Start()
    }
    [pscustomobject]@{
        Listener = $listener
        Port = $listener.LocalEndpoint.Port
    }
}

function Stop-AliceHttpServer($Server) {
    if ($null -ne $Server -and $null -ne $Server.Listener) {
        try { $Server.Listener.Stop() } catch { }
    }
}

function Read-AliceHttpRequest($Stream) {
    $buffer = New-Object System.Collections.Generic.List[byte]
    $one = New-Object byte[] 1
    $Stream.ReadTimeout = 1500
    try {
        while ($buffer.Count -lt 16384) {
            $n = $Stream.Read($one, 0, 1)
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

function Send-AliceHttpResponse {
    param(
        $Request,
        [string]$Status = "200 OK",
        [string]$ContentType = "text/plain; charset=utf-8",
        $Body = $null
    )
    if ($null -eq $Body) {
        [byte[]]$bytes = @()
    } elseif ($Body -is [string]) {
        [byte[]]$bytes = [System.Text.Encoding]::UTF8.GetBytes($Body)
    } else {
        [byte[]]$bytes = $Body
    }
    $head = "HTTP/1.1 $Status`r`nContent-Type: $ContentType`r`nContent-Length: $($bytes.Length)`r`nCache-Control: no-store`r`nConnection: close`r`n`r`n"
    $headBytes = [System.Text.Encoding]::ASCII.GetBytes($head)
    $stream = $Request.Stream
    try {
        $stream.Write($headBytes, 0, $headBytes.Length)
        if ($bytes.Length -gt 0) { $stream.Write($bytes, 0, $bytes.Length) }
        $stream.Flush()
    } catch {
        # The browser can close a connection before the response lands.
    }
}

function Receive-AliceHttpRequest {
    param($Server, [scriptblock]$Handler)
    $client = $Server.Listener.AcceptTcpClient()
    try {
        $stream = $client.GetStream()
        $text = Read-AliceHttpRequest $stream
        if ($null -eq $text) { return }
        $lines = $text -split "`r`n"
        $parts = $lines[0] -split " "
        $method = if ($parts.Length -ge 1 -and $parts[0]) { $parts[0] } else { "GET" }
        $path = if ($parts.Length -ge 2) { $parts[1] } else { "/" }
        $headers = @{}
        for ($i = 1; $i -lt $lines.Length; $i++) {
            $line = $lines[$i]
            $colon = $line.IndexOf(":")
            if ($colon -gt 0) {
                $name = $line.Substring(0, $colon).Trim().ToLowerInvariant()
                $value = $line.Substring($colon + 1).Trim()
                $headers[$name] = $value
            }
        }
        $request = [pscustomobject]@{
            Method = $method
            Path = $path
            Headers = $headers
            Stream = $stream
        }
        $null = & $Handler $request
    } finally {
        $client.Close()
    }
}

function Receive-AliceHttpRequests {
    param($Server, [scriptblock]$Handler)
    while ($Server.Listener.Pending()) {
        Receive-AliceHttpRequest -Server $Server -Handler $Handler
    }
}
