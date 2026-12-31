# Prove engine downloads save into the download folder without a dialog and
# drive the downloads panel, which is the only downloads UI (there is no
# bottom toast and no Downloads page).
# Checks: saved file and bytes, trace entry, icon active then unseen, the
# panel opens by itself when a download starts, the toolbar download button
# opens the panel window (not a tab), clicking a finished row in the panel
# opens and checks the file and hides the icon, a second download shows the
# icon again and reopens the panel, right-clicking a row opens the per-download
# menu (Copy link, Remove from list) without dismissing the panel, the round
# icon buttons (Open, Show in folder, Pause, Resume, Cancel) work, Clear list
# leaves the panel open in its empty state, typing alice:downloads opens the
# empty panel, panel footer actions work, a form POST that opens a new window
# (the OBS Studio download flow) is adopted into an Alice tab and saves the
# file, a slow streamed download proves live percent/speed progress, Pause,
# Resume, completion and Cancel, and the download menu proves Open when done,
# Always open files of this type (saved to open_types.txt) and Show all / Show
# less expanding the panel in place.
$ErrorActionPreference = "Stop"

$root = Split-Path -Parent $PSScriptRoot
$exe = Join-Path $root "target\release\alice-app.exe"
if (-not (Test-Path $exe)) {
    throw "build the app first: cargo build --release -p alice-app"
}
. (Join-Path $PSScriptRoot "lib\http-server.ps1")
Add-Type -TypeDefinition @"
using System;
using System.Text;
using System.Collections.Generic;
using System.Runtime.InteropServices;
public static class DownloadNative {
    public delegate bool EnumProc(IntPtr h, IntPtr l);
    [StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left, Top, Right, Bottom; }
    [StructLayout(LayoutKind.Sequential)] public struct POINT { public int X, Y; }
    [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr hwnd, uint msg, IntPtr w, IntPtr l);
    [DllImport("user32.dll")] public static extern bool GetClientRect(IntPtr hwnd, out RECT rect);
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr hwnd, out RECT rect);
    [DllImport("user32.dll")] public static extern uint GetDpiForWindow(IntPtr hwnd);
    [DllImport("user32.dll")] public static extern IntPtr GetDlgItem(IntPtr parent, int id);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr SendMessage(IntPtr hwnd, uint msg, IntPtr w, string l);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindow(string cls, string title);
    [DllImport("user32.dll")] public static extern bool IsWindow(IntPtr hwnd);
    [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc cb, IntPtr l);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetWindowText(IntPtr h, StringBuilder text, int max);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetClassName(IntPtr h, StringBuilder text, int max);
    [DllImport("user32.dll")] public static extern bool ClientToScreen(IntPtr hwnd, ref POINT p);
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
    [DllImport("user32.dll")] public static extern bool ShowWindowAsync(IntPtr h, int cmd);
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] public static extern bool BringWindowToTop(IntPtr h);
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
    [DllImport("kernel32.dll")] public static extern uint GetCurrentThreadId();
    [DllImport("user32.dll")] public static extern bool AttachThreadInput(uint a, uint b, bool attach);
    [DllImport("user32.dll")] public static extern void keybd_event(byte vk, byte scan, uint flags, UIntPtr extra);
    [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
    [DllImport("user32.dll")] public static extern IntPtr WindowFromPoint(POINT p);
    [DllImport("user32.dll")] public static extern IntPtr GetAncestor(IntPtr h, uint flags);
    [DllImport("user32.dll")] public static extern void mouse_event(uint flags, uint dx, uint dy, uint data, UIntPtr extra);
    public static IntPtr Point(int x, int y) {
        uint value = (((uint)y & 0xffffu) << 16) | ((uint)x & 0xffffu);
        return new IntPtr(unchecked((int)value));
    }
    public static string WindowTitle(IntPtr hwnd) {
        StringBuilder sb = new StringBuilder(512);
        GetWindowText(hwnd, sb, sb.Capacity);
        return sb.ToString();
    }
    public static IntPtr[] Windows(string cls, string titlePart) {
        List<IntPtr> found = new List<IntPtr>();
        EnumWindows((h, l) => {
            StringBuilder name = new StringBuilder(128);
            GetClassName(h, name, name.Capacity);
            if (name.ToString() == cls) {
                string title = WindowTitle(h);
                if (String.IsNullOrEmpty(titlePart) || title.IndexOf(titlePart, StringComparison.OrdinalIgnoreCase) >= 0) {
                    found.Add(h);
                }
            }
            return true;
        }, IntPtr.Zero);
        return found.ToArray();
    }
}
"@

function Read-AliceLog([string]$Path) {
    if (-not (Test-Path -LiteralPath $Path)) { return "" }
    try {
        $stream = [System.IO.File]::Open($Path, [System.IO.FileMode]::Open, [System.IO.FileAccess]::Read, [System.IO.FileShare]::ReadWrite)
        try {
            $buffer = New-Object System.IO.MemoryStream
            $stream.CopyTo($buffer)
            return [System.Text.Encoding]::UTF8.GetString($buffer.ToArray())
        } finally { $stream.Dispose() }
    } catch { return "" }
}

function Wait-Log([string]$Path, [string]$Pattern, [int]$Milliseconds = 4000) {
    $until = [DateTime]::UtcNow.AddMilliseconds($Milliseconds)
    while ([DateTime]::UtcNow -lt $until) {
        if ((Read-AliceLog $Path) -match $Pattern) { return $true }
        Start-Sleep -Milliseconds 20
    }
    return $false
}

function Wait-LogCount([string]$Path, [string]$Pattern, [int]$Count, [int]$Milliseconds = 5000) {
    $until = [DateTime]::UtcNow.AddMilliseconds($Milliseconds)
    while ([DateTime]::UtcNow -lt $until) {
        if ([regex]::Matches((Read-AliceLog $Path), $Pattern).Count -ge $Count) { return $true }
        Start-Sleep -Milliseconds 20
    }
    return $false
}

function Scale([int]$Dpi, [int]$Value) {
    $scaled = [int]($Value * $Dpi / 96)
    if ($scaled -lt 1) { $scaled = 1 }
    return $scaled
}

function Post-Mouse([IntPtr]$Hwnd, [uint32]$Msg, [int]$X, [int]$Y, [int]$Buttons) {
    $null = [DownloadNative]::PostMessage($Hwnd, $Msg, [IntPtr]$Buttons, [DownloadNative]::Point($X, $Y))
}

function Click-Panel([IntPtr]$Hwnd, [int]$X, [int]$Y) {
    Post-Mouse $Hwnd 0x0201 $X $Y 1
    Start-Sleep -Milliseconds 30
    Post-Mouse $Hwnd 0x0202 $X $Y 0
}

function Find-Panel([int]$Milliseconds = 2500) {
    $until = [DateTime]::UtcNow.AddMilliseconds($Milliseconds)
    while ([DateTime]::UtcNow -lt $until) {
        $panel = [DownloadNative]::FindWindow("AliceDownloadsWindow", $null)
        if ($panel -ne [IntPtr]::Zero) { return $panel }
        Start-Sleep -Milliseconds 25
    }
    return [IntPtr]::Zero
}

function Shown-Count {
    return [regex]::Matches((Read-AliceLog $logPath), "downloads panel . shown").Count
}

function Find-Window([string]$Cls, [int]$Milliseconds = 2000) {
    $until = [DateTime]::UtcNow.AddMilliseconds($Milliseconds)
    while ([DateTime]::UtcNow -lt $until) {
        $found = [DownloadNative]::FindWindow($Cls, $null)
        if ($found -ne [IntPtr]::Zero) { return $found }
        Start-Sleep -Milliseconds 25
    }
    return [IntPtr]::Zero
}

function Get-WindowSize([IntPtr]$Hwnd) {
    $rect = New-Object DownloadNative+RECT
    $null = [DownloadNative]::GetWindowRect($Hwnd, [ref]$rect)
    return @{ W = ($rect.Right - $rect.Left); H = ($rect.Bottom - $rect.Top) }
}

# Panel rows are 60 px tall at 96 DPI and start at y 46: right-click the body
# of row `Row` (0 = newest).
function Open-RowMenu([IntPtr]$Panel, [int]$Row, [int]$OffsetY = 30) {
    $y = 46 + 60 * $Row + $OffsetY
    Post-Mouse $Panel 0x0204 120 $y 0
    Start-Sleep -Milliseconds 40
    Post-Mouse $Panel 0x0205 120 $y 0
}

# Click a menu row by its vertical center (menu rows are 30 px tall, pad 7).
function Click-Menu([IntPtr]$Menu, [int]$Y) {
    $size = Get-WindowSize $Menu
    $x = [int]($size.W / 2)
    Post-Mouse $Menu 0x0201 $x $Y 1
    Start-Sleep -Milliseconds 30
    Post-Mouse $Menu 0x0202 $x $Y 0
}

# Close text viewers opened by the shell when the test opens a download. The
# system Notepad may be a packaged app (for example wintools-notepad), so match
# any process name containing "notepad" that was not running before the test.
function Close-NewNotepads {
    param([switch]$Wait)
    if ($Wait) {
        $until = [DateTime]::UtcNow.AddMilliseconds(2500)
        while ([DateTime]::UtcNow -lt $until) {
            $new = @(Get-Process | Where-Object { $_.ProcessName -match "notepad" -and $notepadBefore -notcontains $_.Id })
            if ($new.Count -gt 0) { break }
            Start-Sleep -Milliseconds 100
        }
    }
    for ($i = 0; $i -lt 16; $i++) {
        $killed = $false
        foreach ($p in @(Get-Process | Where-Object { $_.ProcessName -match "notepad" })) {
            if ($notepadBefore -notcontains $p.Id) {
                Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue
                $killed = $true
            }
        }
        Start-Sleep -Milliseconds 150
        if ($killed) { $i = 0 }
    }
    Start-Sleep -Milliseconds 150
}
function Close-NewExplorers {
    Close-NewNotepads
    foreach ($h in @([DownloadNative]::Windows("CabinetWClass", ""))) {
        if ($explorersBefore -notcontains $h.ToInt64()) {
            $null = [DownloadNative]::PostMessage($h, 0x0010, [IntPtr]::Zero, [IntPtr]::Zero)
        }
    }
    Start-Sleep -Milliseconds 250
}

function Wait-PanelClosed([IntPtr]$Panel, [int]$Milliseconds = 2500) {
    $until = [DateTime]::UtcNow.AddMilliseconds($Milliseconds)
    while ([DateTime]::UtcNow -lt $until) {
        if ($Panel -eq [IntPtr]::Zero -or -not [DownloadNative]::IsWindow($Panel)) { return $true }
        Start-Sleep -Milliseconds 25
    }
    return $false
}

function Set-Address([IntPtr]$Main, [string]$Text) {
    $edit = [DownloadNative]::GetDlgItem($Main, 4)
    if ($edit -eq [IntPtr]::Zero) { return $false }
    $null = [DownloadNative]::SendMessage($edit, 0x000C, [IntPtr]::Zero, $Text)
    $null = [DownloadNative]::PostMessage($edit, 0x0100, [IntPtr]0x0D, [IntPtr]::Zero)
    return $true
}

function Focus-Main([IntPtr]$Main) {
    $null = [DownloadNative]::ShowWindowAsync($Main, 9)
    Start-Sleep -Milliseconds 80
    for ($i = 0; $i -lt 60; $i++) {
        if ([DownloadNative]::GetForegroundWindow() -eq $Main) { return $true }
        $fg = [DownloadNative]::GetForegroundWindow()
        $fgPid = [uint32]0
        $fgThread = [DownloadNative]::GetWindowThreadProcessId($fg, [ref]$fgPid)
        $cur = [DownloadNative]::GetCurrentThreadId()
        $attached = $false
        if ($fgThread -ne 0 -and $fgThread -ne $cur) { $attached = [DownloadNative]::AttachThreadInput($cur, $fgThread, $true) }
        $null = [DownloadNative]::BringWindowToTop($Main)
        $null = [DownloadNative]::SetForegroundWindow($Main)
        if ($attached) { $null = [DownloadNative]::AttachThreadInput($cur, $fgThread, $false) }
        Start-Sleep -Milliseconds 50
    }
    return ([DownloadNative]::GetForegroundWindow() -eq $Main)
}

function Key-Down([byte]$Vk) { [DownloadNative]::keybd_event($Vk, 0, 0, [UIntPtr]::Zero) }
function Key-Up([byte]$Vk) { [DownloadNative]::keybd_event($Vk, 0, 2, [UIntPtr]::Zero) }
function Key-Tap([byte]$Vk) { Key-Down $Vk; Start-Sleep -Milliseconds 35; Key-Up $Vk; Start-Sleep -Milliseconds 45 }

$bodies = @{
    "/file" = [System.Text.Encoding]::UTF8.GetBytes("alice download proof 0123456789`n")
    "/file2" = [System.Text.Encoding]::UTF8.GetBytes("alice download proof two`n")
    "/file3" = [System.Text.Encoding]::UTF8.GetBytes("alice download proof three`n")
    "/file4" = [System.Text.Encoding]::UTF8.GetBytes("alice new window post proof`n")
    "/file6" = [System.Text.Encoding]::UTF8.GetBytes("alice download proof six`n")
}
$names = @{ "/file" = "alice-proof.txt"; "/file2" = "alice-proof2.txt"; "/file3" = "alice-proof3.txt"; "/file4" = "alice-proof4.exe"; "/file6" = "alice-proof6.txt" }
$server = Start-AliceHttpServer
$port = $server.Port
$slowJob = $null
$slowPort = 0
$slowReady = $false
$slowTotal = 1536 * 1024
$probe = New-Object System.Net.Sockets.TcpListener([System.Net.IPAddress]::Loopback, 0)
$probe.Start()
$slowPort = $probe.LocalEndpoint.Port
$probe.Stop()
# Slow fixture: a background job streams 1.5 MiB in 24 KiB chunks every
# 110 ms (about seven seconds), so the panel can show live progress, speed,
# pause, resume and cancel while the main test keeps running.
$slowJob = Start-Job -ArgumentList $slowPort -ScriptBlock {
    param($port)
    $listener = New-Object System.Net.Sockets.TcpListener([System.Net.IPAddress]::Loopback, $port)
    $listener.Start()
    $deadline = [DateTime]::UtcNow.AddMinutes(4)
    try {
        while ([DateTime]::UtcNow -lt $deadline) {
            if (-not $listener.Pending()) { Start-Sleep -Milliseconds 20; continue }
            $client = $listener.AcceptTcpClient()
            try {
                $stream = $client.GetStream()
                $stream.ReadTimeout = 1500
                $buf = New-Object byte[] 4096
                $read = 0
                try { $read = $stream.Read($buf, 0, $buf.Length) } catch { $read = 0 }
                if ($read -le 0) { continue }
                $text = [System.Text.Encoding]::ASCII.GetString($buf, 0, $read)
                $parts = ($text -split "`r`n")[0] -split " "
                $path = if ($parts.Length -ge 2) { $parts[1] } else { "/" }
                if ($path -like "/slow*") {
                    $name = if ($path -like "/slow2*") { "alice-slow2.bin" } elseif ($path -like "/slow3*") { "alice-slow3.txt" } else { "alice-slow.bin" }
                    $total = 1536 * 1024
                    $head = "HTTP/1.1 200 OK`r`nContent-Type: application/octet-stream`r`nContent-Disposition: attachment; filename=`"$name`"`r`nContent-Length: $total`r`nCache-Control: no-store`r`nConnection: close`r`n`r`n"
                    $headBytes = [System.Text.Encoding]::ASCII.GetBytes($head)
                    $stream.Write($headBytes, 0, $headBytes.Length)
                    $stream.Flush()
                    $chunk = New-Object byte[] (24 * 1024)
                    for ($i = 0; $i -lt $chunk.Length; $i++) { $chunk[$i] = 65 }
                    $sent = 0
                    while ($sent -lt $total -and [DateTime]::UtcNow -lt $deadline) {
                        $n = [Math]::Min($chunk.Length, $total - $sent)
                        try { $stream.Write($chunk, 0, $n); $stream.Flush() } catch { break }
                        $sent += $n
                        Start-Sleep -Milliseconds 110
                    }
                } else {
                    $body = [System.Text.Encoding]::ASCII.GetBytes("ok")
                    $head = "HTTP/1.1 200 OK`r`nContent-Type: text/plain`r`nContent-Length: 2`r`nConnection: close`r`n`r`n"
                    $hb = [System.Text.Encoding]::ASCII.GetBytes($head)
                    $stream.Write($hb, 0, $hb.Length)
                    $stream.Write($body, 0, $body.Length)
                    $stream.Flush()
                }
            } catch { } finally { $client.Close() }
        }
    } finally { $listener.Stop() }
}
for ($i = 0; $i -lt 80 -and -not $slowReady; $i++) {
    try {
        $probeClient = New-Object System.Net.Sockets.TcpClient
        $probeClient.ReceiveTimeout = 1500
        $probeClient.SendTimeout = 1500
        $probeClient.Connect("127.0.0.1", $slowPort)
        $probeStream = $probeClient.GetStream()
        $probeReq = [System.Text.Encoding]::ASCII.GetBytes("GET /ping HTTP/1.1`r`nHost: 127.0.0.1`r`nConnection: close`r`n`r`n")
        $probeStream.Write($probeReq, 0, $probeReq.Length)
        $probeBuf = New-Object byte[] 128
        $null = $probeStream.Read($probeBuf, 0, $probeBuf.Length)
        $probeClient.Close()
        $slowReady = $true
    } catch { Start-Sleep -Milliseconds 100 }
}
$script:postSeen = $false
$script:formSeen = $false
$handler = {
    param($request)
    if ($request.Path -eq "/form") {
        $script:formSeen = $true
        $html = '<!doctype html><html><head><title>FORM</title></head><body style="margin:0;background:#14161c"><form method="post" action="/welcome" target="_blank"><button id="dl" type="submit">Download</button></form></body></html>'
        Send-AliceHttpResponse -Request $request -ContentType "text/html; charset=utf-8" -Body $html
    } elseif ($request.Path -eq "/welcome" -and $request.Method -eq "POST") {
        $script:postSeen = $true
        $head = "HTTP/1.1 302 Found`r`nLocation: http://127.0.0.1:$port/download-page`r`nContent-Length: 0`r`nCache-Control: no-store`r`nConnection: close`r`n`r`n"
        $bytes = [System.Text.Encoding]::ASCII.GetBytes($head)
        try { $request.Stream.Write($bytes, 0, $bytes.Length); $request.Stream.Flush() } catch { }
    } elseif ($request.Path -eq "/download-page") {
        $html = '<!doctype html><html><head><title>GET READY</title></head><body><script>location.href="/file4";</script></body></html>'
        Send-AliceHttpResponse -Request $request -ContentType "text/html; charset=utf-8" -Body $html
    } elseif ($bodies.ContainsKey($request.Path)) {
        $stream = $request.Stream
        $body = $bodies[$request.Path]
        $name = $names[$request.Path]
        $head = "HTTP/1.1 200 OK`r`nContent-Type: text/plain`r`nContent-Disposition: attachment; filename=`"$name`"`r`nContent-Length: $($body.Length)`r`nCache-Control: no-store`r`nConnection: close`r`n`r`n"
        $bytes = [System.Text.Encoding]::ASCII.GetBytes($head)
        $stream.Write($bytes, 0, $bytes.Length)
        $stream.Write($body, 0, $body.Length)
        $stream.Flush()
    } else {
        Send-AliceHttpResponse -Request $request -Status "404 Not Found"
    }
}

$data = Join-Path $env:TEMP ("alice-download-data-" + [guid]::NewGuid().ToString("N"))
$downloads = Join-Path $env:TEMP ("alice-download-out-" + [guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Path $data, $downloads | Out-Null
$logPath = Join-Path $data "app.log"
$oldDataDir = $env:ALICE_DATA_DIR
$oldDownloadDir = $env:ALICE_DOWNLOAD_DIR
$oldTrace = $env:ALICE_TRACE
$oldNoUpdate = $env:ALICE_NO_UPDATE
$oldNoRest = $env:ALICE_NO_REST
$env:ALICE_DATA_DIR = $data
$env:ALICE_DOWNLOAD_DIR = $downloads
$env:ALICE_TRACE = "1"
$env:ALICE_NO_UPDATE = "1"
$env:ALICE_NO_REST = "1"

$app = $null
$failed = $false
$checks = New-Object System.Collections.Generic.List[object]
$target = Join-Path $downloads "alice-proof.txt"
$target2 = Join-Path $downloads "alice-proof2.txt"
$notepadBefore = @(Get-Process | Where-Object { $_.ProcessName -match "notepad" } | ForEach-Object { $_.Id })
$explorersBefore = @([DownloadNative]::Windows("CabinetWClass", "") | ForEach-Object { $_.ToInt64() })
try {
    $url = "http://127.0.0.1:$port/file"
    $app = Start-Process -FilePath $exe -ArgumentList @($url) -PassThru
    $main = [IntPtr]::Zero
    $saved = $false
    $until = [DateTime]::UtcNow.AddSeconds(25)
    while ([DateTime]::UtcNow -lt $until) {
        if ($server.Listener.Pending()) { Receive-AliceHttpRequest -Server $server -Handler $handler }
        if ($main -eq [IntPtr]::Zero) {
            $app.Refresh()
            if (-not $app.HasExited -and $app.MainWindowHandle -ne [IntPtr]::Zero) { $main = $app.MainWindowHandle }
        }
        if (Test-Path -LiteralPath $target) {
            $written = [System.IO.File]::ReadAllBytes($target)
            if ($written.Length -eq $bodies["/file"].Length) { $saved = $true; break }
        }
        Start-Sleep -Milliseconds 25
    }
    $settled = Wait-Log $logPath "download icon . unseen . complete" 6000
    $log = Read-AliceLog $logPath
    $contentOk = $false
    if (Test-Path -LiteralPath $target) {
        $text = [System.Text.Encoding]::UTF8.GetString([System.IO.File]::ReadAllBytes($target))
        $contentOk = ($text -eq "alice download proof 0123456789`n")
    }
    $activeMatch = [regex]::Match($log, "download icon . active . start")
    $completeMatch = [regex]::Match($log, "download complete . alice-proof\.txt")
    $unseenMatch = [regex]::Match($log, "download icon . unseen . complete")
    $iconLifecycle = ($activeMatch.Success -and $completeMatch.Success -and $unseenMatch.Success -and $completeMatch.Index -gt $activeMatch.Index -and $unseenMatch.Index -gt $activeMatch.Index)
    $checks.Add(@{ Name = "download saved into the download folder"; Ok = $saved })
    $checks.Add(@{ Name = "saved file has the served bytes"; Ok = $contentOk })
    $checks.Add(@{ Name = "trace logged the download entry"; Ok = ($log -match "download . alice-proof\.txt . ") })
    $checks.Add(@{ Name = "no extra downloaded copy in the profile"; Ok = -not (Test-Path -LiteralPath (Join-Path $data "alice-proof.txt")) })
    $checks.Add(@{ Name = "download icon starts active and becomes unseen when the file is complete"; Ok = $iconLifecycle })

    if ($main -eq [IntPtr]::Zero) { throw "main window did not appear" }
    function Click-DownloadButton {
        $r = New-Object DownloadNative+RECT
        $null = [DownloadNative]::GetClientRect($main, [ref]$r)
        $d = [int][DownloadNative]::GetDpiForWindow($main)
        if ($d -le 0) { $d = 96 }
        $size = Scale $d 28
        $x = $r.Right - (Scale $d 6) - $size - (Scale $d 3) - [int]($size / 2)
        $y = Scale $d 18
        Post-Mouse $main 0x0201 $x $y 1
        Start-Sleep -Milliseconds 30
        Post-Mouse $main 0x0202 $x $y 0
    }

    # 1b. The download itself opened the downloads panel; there is no bottom
    #     toast any more.
    $autoPanel = Find-Panel 4000
    $logAuto = Read-AliceLog $logPath
    $autoShown = ($logAuto -match "downloads panel . shown")
    $noToast = -not ($logAuto -match "download toast")
    $checks.Add(@{ Name = "starting a download opens the downloads panel automatically, with no bottom toast"; Ok = ($autoShown -and $noToast -and $autoPanel -ne [IntPtr]::Zero) })

    # 2. A click outside the auto-opened panel closes it without taking focus away.
    $outsideClosed = $false
    if ($autoPanel -ne [IntPtr]::Zero) {
        Post-Mouse $autoPanel 0x0201 -6 12 1
        $outsideClosed = Wait-PanelClosed $autoPanel 2500
    }
    $checks.Add(@{ Name = "clicking outside the downloads panel closes it"; Ok = $outsideClosed })

    # 2b. The toolbar download button opens the panel, not a tab; Escape closes it.
    $escClosed = $false
    if ($outsideClosed) {
        $before = Shown-Count
        Click-DownloadButton
        $shownEsc = Wait-LogCount $logPath "downloads panel . shown" ($before + 1) 4000
        $panelEsc = Find-Panel
        $noTab = -not ((Read-AliceLog $logPath) -match "tab 2 opened")
        $checks.Add(@{ Name = "download button opens the small downloads panel, not a tab"; Ok = ($shownEsc -and $panelEsc -ne [IntPtr]::Zero -and $noTab) })
        if ($shownEsc -and $panelEsc -ne [IntPtr]::Zero) {
            $null = [DownloadNative]::PostMessage($panelEsc, 0x0100, [IntPtr]0x1B, [IntPtr]::Zero)
            $escClosed = Wait-PanelClosed $panelEsc 2500
        }
    }
    $checks.Add(@{ Name = "Escape closes the downloads panel"; Ok = $escClosed })

    # 3. Reopen the panel and click the first (finished) row: opens and checks
    #    the file, hides the icon and closes the panel. Panel row geometry at
    #    96 DPI: pad 10 + header 36, first row 60 tall, width 384 (y 46..106);
    #    its round icon buttons start at x 280, so (120, 76) hits the row body.
    $checkedRow = $false
    $hiddenRow = $false
    $panelClosed = $false
    if ($escClosed) {
        $before = Shown-Count
        Click-DownloadButton
        $shownRow = Wait-LogCount $logPath "downloads panel . shown" ($before + 1) 4000
        $panel = Find-Panel
        if ($shownRow -and $panel -ne [IntPtr]::Zero) {
            Click-Panel $panel 120 76
            $checkedRow = Wait-Log $logPath "download checked . alice-proof\.txt" 5000
            $hiddenRow = Wait-Log $logPath "download icon . hidden . checked" 3000
            $panelClosed = Wait-PanelClosed $panel 3000
            # The opened text file shows up in a viewer that would take the
            # foreground from the next auto-opened panel; close it first.
            Start-Sleep -Milliseconds 400
            Close-NewNotepads -Wait
        }
    }
    $checks.Add(@{ Name = "clicking a finished download in the panel opens and checks it"; Ok = $checkedRow })
    $checks.Add(@{ Name = "checking the last download hides the icon and closes the panel"; Ok = ($hiddenRow -and $panelClosed) })

    # 4. Start a second download through the address bar; the icon returns and
    #    the panel opens by itself.
    $beforeSecond = Shown-Count
    $typed = Set-Address $main ("http://127.0.0.1:$port/file2")
    $secondSaved = $false
    $until = [DateTime]::UtcNow.AddSeconds(15)
    while ([DateTime]::UtcNow -lt $until) {
        if ($server.Listener.Pending()) { Receive-AliceHttpRequest -Server $server -Handler $handler }
        if (Test-Path -LiteralPath $target2) {
            $writtenTwo = [System.IO.File]::ReadAllBytes($target2)
            if ($writtenTwo.Length -eq $bodies["/file2"].Length) { $secondSaved = $true; break }
        }
        Start-Sleep -Milliseconds 25
    }
    $secondIcon = Wait-LogCount $logPath "download icon . unseen . complete" 2 5000
    $secondShown = Wait-LogCount $logPath "downloads panel . shown" ($beforeSecond + 1) 3000
    $checks.Add(@{ Name = "a second download saves, shows the toolbar icon again and opens the panel"; Ok = ($typed -and $secondSaved -and $secondIcon -and $secondShown) })

    # 5. Row menu (right click on a row). A finished row menu is Open, Always
    #    open files of this type, Show in folder, Copy link, Remove from list.
    #    It never dismisses the panel: Copy link returns to the panel, Remove
    #    from list drops only that row, and the round Open icon button on the
    #    row opens and checks the file and closes the panel.
    $panel2 = Find-Panel 1500
    $ctx = [IntPtr]::Zero
    $menuShown = $false
    $menuCopy = $false
    $menuReturned = $false
    if ($panel2 -ne [IntPtr]::Zero) {
        Open-RowMenu $panel2 0
        $menuShown = Wait-Log $logPath "download menu . shown . alice-proof2\.txt" 3000
        $ctx = Find-Window "AliceContextWindow" 2000
        if ($menuShown -and $ctx -ne [IntPtr]::Zero) {
            Click-Menu $ctx 121
            $menuCopy = Wait-Log $logPath "download link copied . alice-proof2\.txt" 3000
            $menuReturned = (Wait-PanelClosed $ctx 2000) -and [DownloadNative]::IsWindow($panel2)
        }
    }
    $checks.Add(@{ Name = "right-clicking a download row opens the download menu and keeps the panel open"; Ok = ($panel2 -ne [IntPtr]::Zero -and $menuShown -and $ctx -ne [IntPtr]::Zero) })
    $checks.Add(@{ Name = "Copy link in the download menu copies the address and returns to the panel"; Ok = ($menuCopy -and $menuReturned) })

    $ctxTwo = [IntPtr]::Zero
    $menuDismiss = $false
    $dismissReturned = $false
    if ($menuCopy -and [DownloadNative]::IsWindow($panel2)) {
        Open-RowMenu $panel2 1
        $dismissShown = Wait-Log $logPath "download menu . shown . alice-proof\.txt" 3000
        $ctxTwo = Find-Window "AliceContextWindow" 2000
        if ($dismissShown -and $ctxTwo -ne [IntPtr]::Zero) {
            Click-Menu $ctxTwo 160
            $menuDismiss = Wait-Log $logPath "download dismissed . alice-proof\.txt" 3000
            $dismissReturned = (Wait-PanelClosed $ctxTwo 2000) -and [DownloadNative]::IsWindow($panel2)
        }
    }
    $checks.Add(@{ Name = "Remove from list in the download menu removes that row and keeps the panel"; Ok = ($menuDismiss -and $dismissReturned) })

    $openIcon = $false
    $openIconClosed = $false
    $hiddenIconTwo = $false
    if ($dismissReturned) {
        Click-Panel $panel2 293 65
        $openIcon = Wait-Log $logPath "download checked . alice-proof2\.txt" 5000
        $hiddenIconTwo = Wait-LogCount $logPath "download icon . hidden . checked" 2 3000
        $openIconClosed = Wait-PanelClosed $panel2 3000
        Start-Sleep -Milliseconds 400
        Close-NewNotepads -Wait
    }
    $checks.Add(@{ Name = "Open icon button on a finished row opens and checks the file"; Ok = ($openIcon -and $hiddenIconTwo) })
    $checks.Add(@{ Name = "opening a download from the panel closes it"; Ok = $openIconClosed })
    # 6. Third download: the round Show in folder icon on row 0 (x 323, y 65)
    #    reveals the file and closes the panel. Reopened, Clear list clears
    #    the list, hides the icon and leaves the panel open in its empty state.
    Close-NewNotepads
    Close-NewExplorers
    $thirdSaved = $false
    $beforeThird = Shown-Count
    $typedThree = Set-Address $main ("http://127.0.0.1:$port/file3")
    $target3 = Join-Path $downloads "alice-proof3.txt"
    $until = [DateTime]::UtcNow.AddSeconds(15)
    while ([DateTime]::UtcNow -lt $until) {
        if ($server.Listener.Pending()) { Receive-AliceHttpRequest -Server $server -Handler $handler }
        if (Test-Path -LiteralPath $target3) {
            $writtenThree = [System.IO.File]::ReadAllBytes($target3)
            if ($writtenThree.Length -eq $bodies["/file3"].Length) { $thirdSaved = $true; break }
        }
        Start-Sleep -Milliseconds 25
    }
    $thirdIcon = Wait-LogCount $logPath "download icon . unseen . complete" 3 5000
    $thirdShown = Wait-LogCount $logPath "downloads panel . shown" ($beforeThird + 1) 3000
    $checks.Add(@{ Name = "a third download saves, shows the toolbar icon again and opens the panel"; Ok = ($typedThree -and $thirdSaved -and $thirdIcon -and $thirdShown) })

    $panel3 = Find-Panel 1500
    $revealIcon = $false
    $revealClosed = $false
    if ($panel3 -ne [IntPtr]::Zero) {
        Click-Panel $panel3 323 65
        $revealIcon = Wait-Log $logPath "download revealed . alice-proof3\.txt" 3500
        $revealClosed = Wait-PanelClosed $panel3 2500
        Start-Sleep -Milliseconds 400
    }
    $checks.Add(@{ Name = "Show in folder icon button on a finished row reveals the file and closes the panel"; Ok = ($panel3 -ne [IntPtr]::Zero -and $revealIcon -and $revealClosed) })
    Close-NewExplorers
    Start-Sleep -Milliseconds 300

    # Two entries (proof3, proof2): footer buttons sit at y 186; Clear list x 155.
    $beforeFour = Shown-Count
    Click-DownloadButton
    $shownFour = Wait-LogCount $logPath "downloads panel . shown" ($beforeFour + 1) 4000
    $panel4 = Find-Panel
    $panelClear = $false
    $emptyOpen = $false
    if ($panel4 -ne [IntPtr]::Zero) {
        Click-Panel $panel4 155 186
        $panelClear = Wait-LogCount $logPath "downloads cleared" 1 3500
        if ($panelClear) { $panelClear = Wait-Log $logPath "download icon . hidden . clear" 2500 }
        $emptyOpen = ($panel4 -ne [IntPtr]::Zero) -and [DownloadNative]::IsWindow($panel4)
        if ($emptyOpen) {
            $null = [DownloadNative]::PostMessage($panel4, 0x0100, [IntPtr]0x1B, [IntPtr]::Zero)
            $null = Wait-PanelClosed $panel4 2000
        }
    }
    $checks.Add(@{ Name = "Clear list in the panel clears the list, hides the icon and keeps the panel open (empty state)"; Ok = ($shownFour -and $panelClear -and $emptyOpen) })

    # 7. Typed alice:downloads with an empty list opens the same panel (not a
    #    tab); Open folder in the empty footer (58, 126) opens the folder and
    #    closes the panel.
    $beforeTyped = Shown-Count
    $typedDownloads = Set-Address $main "alice:downloads"
    $typedShown = Wait-LogCount $logPath "downloads panel . shown" ($beforeTyped + 1) 4000
    $emptyPanel = Find-Panel 1500
    $noNewTab = -not ((Read-AliceLog $logPath) -match "tab [2-9] opened")
    $emptyLog = (Read-AliceLog $logPath) -match "downloads panel . shown . 0 entries"
    $checks.Add(@{ Name = "typing alice:downloads opens the empty downloads panel, not a tab"; Ok = ($typedDownloads -and $typedShown -and $emptyPanel -ne [IntPtr]::Zero -and $noNewTab -and $emptyLog) })
    $emptyFolder = $false
    if ($emptyPanel -ne [IntPtr]::Zero) {
        $foldersBeforeTyped = [regex]::Matches((Read-AliceLog $logPath), "download folder opened . ").Count
        Click-Panel $emptyPanel 58 126
        $emptyFolder = Wait-LogCount $logPath "download folder opened . " ($foldersBeforeTyped + 1) 3500
        if ($emptyFolder) { $emptyFolder = Wait-PanelClosed $emptyPanel 2500 }
        Start-Sleep -Milliseconds 400
    }
    $checks.Add(@{ Name = "Open folder in the empty panel opens the folder and closes the panel"; Ok = $emptyFolder })
    Close-NewExplorers
    Start-Sleep -Milliseconds 300
    # Real pointer click on empty page background: closes any open panel and
    # gives the main window keyboard focus so real Tab/Enter keys reach the
    # page. Used by the form POST proof below.
    function Focus-Page {
        for ($try = 0; $try -lt 15; $try++) {
            if (Focus-Main $main) {
                $r = New-Object DownloadNative+RECT
                $null = [DownloadNative]::GetClientRect($main, [ref]$r)
                $pt = New-Object DownloadNative+POINT
                $pt.X = $r.Right - 40
                $pt.Y = 320
                $null = [DownloadNative]::ClientToScreen($main, [ref]$pt)
                $hit = [DownloadNative]::GetAncestor([DownloadNative]::WindowFromPoint($pt), 2)
                if ($hit -eq $main) {
                    $null = [DownloadNative]::SetCursorPos($pt.X, $pt.Y)
                    Start-Sleep -Milliseconds 70
                    [DownloadNative]::mouse_event(0x0002, 0, 0, 0, [UIntPtr]::Zero)
                    Start-Sleep -Milliseconds 45
                    [DownloadNative]::mouse_event(0x0004, 0, 0, 0, [UIntPtr]::Zero)
                    Start-Sleep -Milliseconds 300
                    if ([DownloadNative]::GetForegroundWindow() -eq $main) { return $true }
                }
            }
            Start-Sleep -Milliseconds 150
        }
        return $false
    }

    # 8. OBS-style flow: a form POST with target=_blank opens a new window.
    #    Alice adopts it into a tab, follows the 302 and the script redirect,
    #    and saves the attachment. The Download button gets keyboard focus,
    #    then real Tab/Enter keys submit the form with a user gesture.
    function Wait-Server([string]$Pattern, [int]$Ms) {
        $until = [DateTime]::UtcNow.AddMilliseconds($Ms)
        while ([DateTime]::UtcNow -lt $until) {
            if ($server.Listener.Pending()) { Receive-AliceHttpRequest -Server $server -Handler $handler }
            if ($Pattern -and (Read-AliceLog $logPath) -match $Pattern) { return $true }
            Start-Sleep -Milliseconds 25
        }
        return $false
    }
    Close-NewExplorers
    $typedForm = Set-Address $main ("http://127.0.0.1:$port/form")
    $formReady = $false
    $until = [DateTime]::UtcNow.AddSeconds(10)
    while ([DateTime]::UtcNow -lt $until) {
        if ($server.Listener.Pending()) { Receive-AliceHttpRequest -Server $server -Handler $handler }
        if ($script:formSeen) { $formReady = $true; break }
        Start-Sleep -Milliseconds 25
    }
    Start-Sleep -Milliseconds 500
    $submitted = Focus-Page
    if ($submitted) {
        Key-Tap 0x09
        Start-Sleep -Milliseconds 200
        Key-Tap 0x0D
    }
    $target4 = Join-Path $downloads "alice-proof4.exe"
    $postSaved = $false
    $postBytes = $false
    $until = [DateTime]::UtcNow.AddSeconds(18)
    while ([DateTime]::UtcNow -lt $until) {
        if ($server.Listener.Pending()) { Receive-AliceHttpRequest -Server $server -Handler $handler }
        if (Test-Path -LiteralPath $target4) {
            $writtenFour = [System.IO.File]::ReadAllBytes($target4)
            if ($writtenFour.Length -eq $bodies["/file4"].Length) {
                $postSaved = $true
                $postBytes = ([System.Text.Encoding]::UTF8.GetString($writtenFour) -eq "alice new window post proof`n")
                break
            }
        }
        Start-Sleep -Milliseconds 25
    }
    $null = Wait-Server "" 300
    $logPost = Read-AliceLog $logPath
    $adopted = ($typedForm -and $formReady -and $submitted -and $script:postSeen -and $postSaved -and
        ($logPost -match "new window . http://127\.0\.0\.1:$port/welcome") -and
        ($logPost -match "tab 2 adopted new window . http://127\.0\.0\.1:$port/welcome"))
    $checks.Add(@{ Name = "form POST in a new window is adopted into an Alice tab"; Ok = $adopted })
    $proof4Complete = Wait-Log $logPath "download complete . alice-proof4\.exe" 5000
    $checks.Add(@{ Name = "download from the adopted new-window POST saves the served bytes"; Ok = ($postSaved -and $postBytes -and ($logPost -match "download . alice-proof4\.exe . ")) })
    $checks.Add(@{ Name = "download from the adopted new-window POST reports completion"; Ok = $proof4Complete })

    # 9. Slow streamed download: live percent/speed, auto-opened panel, Pause,
    #    Resume, completion, Show in folder from the panel, then Cancel on a
    #    second slow download. Panel row 0 (newest) at 96 DPI: the round icon
    #    buttons sit at y 65; Pause and Resume (293, 65), Cancel (323, 65),
    #    Show in folder (323, 65), and the row menu button (353, 65).
    Close-NewNotepads
    Close-NewExplorers
    $slowTarget = Join-Path $downloads "alice-slow.bin"
    $typedSlow = Set-Address $main ("http://127.0.0.1:$slowPort/slow")
    $slowStarted = Wait-Log $logPath "download . alice-slow\.bin" 6000
    $progressSeen = Wait-Log $logPath "download progress . alice-slow\.bin . (2[5-9]|[3-9][0-9])%" 8000
    $progressLine = [regex]::Match((Read-AliceLog $logPath), "download progress . alice-slow\.bin . [^\r\n]+").Value
    $progressHasSpeed = ($progressLine -match "\d+(\.\d+)? (B|KB|MB)/s")
    Start-Sleep -Milliseconds 300
    $panelSlow = Find-Panel 1500
    $slowPanelAuto = ($panelSlow -ne [IntPtr]::Zero)
    $slowNoToast = -not ((Read-AliceLog $logPath) -match "download toast")
    $checks.Add(@{ Name = "slow download logs live progress milestones with speed and the panel is open"; Ok = ($slowReady -and $typedSlow -and $slowStarted -and $progressSeen -and $progressHasSpeed -and $slowPanelAuto -and $slowNoToast) })

    $slowPaused = $false
    $pausePanelOpen = $false
    $pauseHeld = $false
    $slowResumed = $false
    if ($slowPanelAuto) {
        Click-Panel $panelSlow 293 65
        $slowPaused = Wait-Log $logPath "download paused . alice-slow\.bin" 3000
        $pausePanelOpen = [DownloadNative]::IsWindow($panelSlow)
        if ($slowPaused) {
            Start-Sleep -Milliseconds 350
            $lenA = if (Test-Path -LiteralPath $slowTarget) { (Get-Item -LiteralPath $slowTarget).Length } else { 0 }
            Start-Sleep -Milliseconds 700
            $lenB = if (Test-Path -LiteralPath $slowTarget) { (Get-Item -LiteralPath $slowTarget).Length } else { 0 }
            $pauseHeld = ($lenA -gt 0 -and $lenA -eq $lenB)
            Click-Panel $panelSlow 293 65
            $slowResumed = Wait-Log $logPath "download resumed . alice-slow\.bin" 3000
        }
    }
    $checks.Add(@{ Name = "Pause in the panel stops the transfer and keeps the panel open"; Ok = ($slowPaused -and $pausePanelOpen -and $pauseHeld) })
    $checks.Add(@{ Name = "Resume in the panel continues the same download"; Ok = ($slowPaused -and $slowResumed) })

    $slowDone = Wait-Log $logPath "download complete . alice-slow\.bin" 18000
    $slowFileOk = $false
    if ($slowDone) {
        $until = [DateTime]::UtcNow.AddSeconds(4)
        while ([DateTime]::UtcNow -lt $until) {
            if (Test-Path -LiteralPath $slowTarget) {
                if ((Get-Item -LiteralPath $slowTarget).Length -eq $slowTotal) { $slowFileOk = $true; break }
            }
            Start-Sleep -Milliseconds 50
        }
    }
    $checks.Add(@{ Name = "slow download completes at the advertised size after pause and resume"; Ok = ($slowDone -and $slowFileOk) })

    $slowRevealed = $false
    $slowRevealClosed = $false
    if ($slowDone -and [DownloadNative]::IsWindow($panelSlow)) {
        Start-Sleep -Milliseconds 300
        Click-Panel $panelSlow 323 65
        $slowRevealed = Wait-Log $logPath "download revealed . alice-slow\.bin" 3500
        $slowRevealClosed = Wait-PanelClosed $panelSlow 2500
    }
    $checks.Add(@{ Name = "Show in folder in the panel reveals the finished file and closes the panel"; Ok = ($slowRevealed -and $slowRevealClosed) })
    Close-NewExplorers
    Start-Sleep -Milliseconds 300

    $beforeSlow2 = Shown-Count
    $typedSlow2 = Set-Address $main ("http://127.0.0.1:$slowPort/slow2")
    $slow2Started = Wait-Log $logPath "download . alice-slow2\.bin" 5000
    $slow2Progress = Wait-Log $logPath "download progress . alice-slow2\.bin" 6000
    $slowCanceled = $false
    $cancelPanelOpen = $false
    if ($slow2Started -and $slow2Progress) {
        $slow2PanelShown = Wait-LogCount $logPath "downloads panel . shown" ($beforeSlow2 + 1) 3000
        $panelSlow2 = Find-Panel 1500
        if ($slow2PanelShown -and $panelSlow2 -ne [IntPtr]::Zero) {
            Click-Panel $panelSlow2 323 65
            $slowCanceled = Wait-Log $logPath "download canceled . alice-slow2\.bin" 3000
            $cancelPanelOpen = [DownloadNative]::IsWindow($panelSlow2)
            $null = [DownloadNative]::PostMessage($panelSlow2, 0x0100, [IntPtr]0x1B, [IntPtr]::Zero)
            $null = Wait-PanelClosed $panelSlow2 2000
        }
    }
    $slowCancelInterrupted = (Read-AliceLog $logPath) -match "download interrupted . alice-slow2\.bin"
    $checks.Add(@{ Name = "Cancel in the panel stops a running download and marks it canceled"; Ok = ($typedSlow2 -and $slow2Started -and $slow2Progress -and $slowCanceled -and $slowCancelInterrupted -and $cancelPanelOpen) })

    # 10. Per-download menu on a running transfer: Open when done. The slow
    #     .txt fixture streams long enough to right-click row 0 and pick the
    #     first row (Open when done: y 22) of the running-download menu (Open
    #     when done, Always open files of this type, separator, Pause, Show in
    #     folder, Copy link, separator, Cancel). The file opens and checks
    #     itself on completion. On the finished row, Always open files of this
    #     type (y 52) is saved to open_types.txt and the next .txt download
    #     opens by itself.
    Close-NewNotepads
    Close-NewExplorers
    $typedSlow3 = Set-Address $main ("http://127.0.0.1:$slowPort/slow3")
    $slow3Started = Wait-Log $logPath "download . alice-slow3\.txt" 5000
    $whenDone = $false
    $menuKeptPanel = $false
    if ($slow3Started) {
        $slow3Progress = Wait-Log $logPath "download progress . alice-slow3\.txt" 6000
        $panelSlow3 = Find-Panel 1500
        if ($slow3Progress -and $panelSlow3 -ne [IntPtr]::Zero) {
            Open-RowMenu $panelSlow3 0
            $menuShown3 = Wait-Log $logPath "download menu . shown . alice-slow3\.txt" 3000
            $ctxThree = Find-Window "AliceContextWindow" 2000
            if ($menuShown3 -and $ctxThree -ne [IntPtr]::Zero) {
                Click-Menu $ctxThree 22
                $whenDone = Wait-Log $logPath "download open-when-done . alice-slow3\.txt . on" 3000
                $menuKeptPanel = (Wait-PanelClosed $ctxThree 2000) -and [DownloadNative]::IsWindow($panelSlow3) -and ([DownloadNative]::GetForegroundWindow() -eq $panelSlow3)
            }
        }
    }
    $checks.Add(@{ Name = "running-download menu toggles Open when done and returns to the panel"; Ok = ($typedSlow3 -and $whenDone -and $menuKeptPanel) })

    $autoOpened = $false
    if ($whenDone) {
        $autoOpened = Wait-Log $logPath "download auto-opened . alice-slow3\.txt . open when done" 20000
        if ($autoOpened) { $autoOpened = Wait-Log $logPath "download checked . alice-slow3\.txt" 4000 }
        Start-Sleep -Milliseconds 600
        Close-NewNotepads -Wait
    }
    $checks.Add(@{ Name = "Open when done opens and checks the file as soon as it completes"; Ok = $autoOpened })
    $alwaysSaved = $false
    $alwaysFile = $false
    $panelSlow3b = Find-Panel 800
    if ($autoOpened -and $panelSlow3b -eq [IntPtr]::Zero) {
        Click-DownloadButton
        $panelSlow3b = Find-Panel 2000
    }
    if ($autoOpened -and $panelSlow3b -ne [IntPtr]::Zero) {
        Open-RowMenu $panelSlow3b 0
        $menuShown4 = Wait-Log $logPath "download menu . shown . alice-slow3\.txt" 2000
        $ctxFour = Find-Window "AliceContextWindow" 2000
        if ($menuShown4 -and $ctxFour -ne [IntPtr]::Zero) {
            Click-Menu $ctxFour 52
            $alwaysSaved = Wait-Log $logPath "download always-open . txt . added" 3000
            $typesPath = Join-Path $data "open_types.txt"
            $alwaysFile = (Test-Path -LiteralPath $typesPath) -and ((Get-Content -LiteralPath $typesPath -Raw) -match "txt")
            Start-Sleep -Milliseconds 300
        }
    }
    $checks.Add(@{ Name = "Always open files of this type in the download menu is saved"; Ok = ($alwaysSaved -and $alwaysFile) })

    $typedSix = Set-Address $main ("http://127.0.0.1:$port/file6")
    $sixSaved = $false
    $target6 = Join-Path $downloads "alice-proof6.txt"
    $until = [DateTime]::UtcNow.AddSeconds(12)
    while ([DateTime]::UtcNow -lt $until) {
        if ($server.Listener.Pending()) { Receive-AliceHttpRequest -Server $server -Handler $handler }
        if (Test-Path -LiteralPath $target6) {
            if ((Get-Item -LiteralPath $target6).Length -eq $bodies["/file6"].Length) { $sixSaved = $true; break }
        }
        Start-Sleep -Milliseconds 25
    }
    $byType = $false
    if ($sixSaved) {
        $byType = Wait-Log $logPath "download auto-opened . alice-proof6\.txt . always open \.txt" 6000
        if ($byType) { $byType = Wait-Log $logPath "download checked . alice-proof6\.txt" 4000 }
        Start-Sleep -Milliseconds 600
        Close-NewNotepads -Wait
    }
    $checks.Add(@{ Name = "a saved type opens the next .txt download by itself on completion"; Ok = ($typedSix -and $sixSaved -and $byType) })
    # 10b. Five entries now (proof6, slow3, slow2, slow, proof4): the collapsed
    #      panel lists four with Show all; clicking it expands the same panel in
    #      place (336 -> 396 px at 96 DPI) and Show less brings it back.
    Close-NewNotepads
    Close-NewExplorers
    $panelFive = Find-Panel 800
    if ($panelFive -eq [IntPtr]::Zero) {
        Click-DownloadButton
        $panelFive = Find-Panel 2000
    }
    $expandedOk = $false
    $collapsedOk = $false
    if ($panelFive -ne [IntPtr]::Zero) {
        $dpi = [int][DownloadNative]::GetDpiForWindow($panelFive)
        if ($dpi -le 0) { $dpi = 96 }
        $collapsedH = Scale $dpi 336
        $expandedH = Scale $dpi 396
        $sizeBefore = Get-WindowSize $panelFive
        Click-Panel $panelFive 340 28
        $expandedLog = Wait-Log $logPath "downloads panel . expanded . " 2500
        Start-Sleep -Milliseconds 250
        $sizeOpen = Get-WindowSize $panelFive
        $expandedOk = ($expandedLog -and $sizeBefore.H -eq $collapsedH -and $sizeOpen.H -eq $expandedH)
        Click-Panel $panelFive 340 28
        $collapsedLog = Wait-Log $logPath "downloads panel . collapsed . " 2500
        Start-Sleep -Milliseconds 250
        $sizeBack = Get-WindowSize $panelFive
        $collapsedOk = ($collapsedLog -and $sizeBack.H -eq $collapsedH)
        $null = [DownloadNative]::PostMessage($panelFive, 0x0100, [IntPtr]0x1B, [IntPtr]::Zero)
        $null = Wait-PanelClosed $panelFive 2000
    }
    $checks.Add(@{ Name = "Show all expands the panel in place with more rows and a taller panel"; Ok = $expandedOk })
    $checks.Add(@{ Name = "Show less collapses the panel back to four rows"; Ok = $collapsedOk })
    # 11. Enter in the address bar with a multibyte character must not crash:
    #     the text is neither alice:downloads nor an internal page, so Alice
    #     treats it as a search and stays open.
    Start-Sleep -Milliseconds 300
    $typedEmoji = Set-Address $main ("how are you " + [char]::ConvertFromUtf32(0x1F600))
    Start-Sleep -Milliseconds 1000
    $afterEmoji = (-not $app.HasExited) -and [DownloadNative]::IsWindow($main)
    $checks.Add(@{ Name = "typing a search with an emoji and pressing Enter keeps Alice open"; Ok = ($typedEmoji -and $afterEmoji) })
    $log = Read-AliceLog $logPath
    foreach ($check in $checks) {
        if ($check.Ok) { Write-Output ("PASS  " + $check.Name) }
        else { Write-Output ("FAIL  " + $check.Name); $failed = $true }
    }
    if ($failed) {
        Write-Output ("info  downloads dir: " + ((Get-ChildItem -LiteralPath $downloads -ErrorAction SilentlyContinue | ForEach-Object { $_.Name }) -join ", "))
        Write-Output "--- app.log ---"
        Write-Output $log
    } else {
        Write-Output "all download checks passed"
    }
}
catch {
    Write-Output ("FAIL  proof error: " + $_.Exception.Message)
    Write-Output ("log: " + (Read-AliceLog $logPath))
    $failed = $true
}
finally {
    if ($app -and -not $app.HasExited) { Stop-Process -Id $app.Id -Force -ErrorAction SilentlyContinue }
    if ($slowJob) {
        Stop-Job $slowJob -ErrorAction SilentlyContinue
        Remove-Job $slowJob -Force -ErrorAction SilentlyContinue
    }
    Stop-AliceHttpServer $server
    foreach ($p in @(Get-Process | Where-Object { $_.ProcessName -match "notepad" })) {
        if ($notepadBefore -notcontains $p.Id) { Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue }
    }
    Start-Sleep -Milliseconds 300
    foreach ($h in @([DownloadNative]::Windows("CabinetWClass", ""))) {
        if ($explorersBefore -notcontains $h.ToInt64()) {
            $null = [DownloadNative]::PostMessage($h, 0x0010, [IntPtr]::Zero, [IntPtr]::Zero)
        }
    }
    if ($null -eq $oldDataDir) { Remove-Item Env:ALICE_DATA_DIR -ErrorAction SilentlyContinue } else { $env:ALICE_DATA_DIR = $oldDataDir }
    if ($null -eq $oldDownloadDir) { Remove-Item Env:ALICE_DOWNLOAD_DIR -ErrorAction SilentlyContinue } else { $env:ALICE_DOWNLOAD_DIR = $oldDownloadDir }
    if ($null -eq $oldTrace) { Remove-Item Env:ALICE_TRACE -ErrorAction SilentlyContinue } else { $env:ALICE_TRACE = $oldTrace }
    if ($null -eq $oldNoUpdate) { Remove-Item Env:ALICE_NO_UPDATE -ErrorAction SilentlyContinue } else { $env:ALICE_NO_UPDATE = $oldNoUpdate }
    if ($null -eq $oldNoRest) { Remove-Item Env:ALICE_NO_REST -ErrorAction SilentlyContinue } else { $env:ALICE_NO_REST = $oldNoRest }
    for ($try = 0; $try -lt 15 -and (Test-Path $data); $try++) {
        Remove-Item -Recurse -Force $data -ErrorAction SilentlyContinue
        if (Test-Path $data) { Start-Sleep -Milliseconds 200 }
    }
    Remove-Item -Recurse -Force $downloads -ErrorAction SilentlyContinue
}
if ($failed) { exit 1 }
exit 0
