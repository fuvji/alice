# Prove engine downloads save into the download folder without a dialog,
# drive the toolbar download button and its Chromium-style downloads panel,
# and exercise the Downloads page actions.
# Checks: saved file and bytes, trace entry, icon active then unseen, button
# click opens the panel window (not a tab), clicking a finished row in the
# panel opens and checks the file and hides the icon, a second download shows
# the icon again, Show all opens the Downloads page and closes the panel, a
# real keyboard activation of the page Clear list link (web message bridge)
# clears the list, the Open Downloads folder action logs and runs, and a form
# POST that opens a new window (the OBS Studio download flow) is adopted into
# an Alice tab and saves the file.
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
}
$names = @{ "/file" = "alice-proof.txt"; "/file2" = "alice-proof2.txt"; "/file3" = "alice-proof3.txt"; "/file4" = "alice-proof4.exe" }
$server = Start-AliceHttpServer
$port = $server.Port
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
$notepadBefore = @(Get-Process -Name Notepad -ErrorAction SilentlyContinue | ForEach-Object { $_.Id })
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

    # 2. The toolbar download button opens the small panel window, not a tab.
    Click-DownloadButton
    $shown = Wait-Log $logPath "downloads panel . shown" 4000
    $panel = Find-Panel
    $logAtPanel = Read-AliceLog $logPath
    $noTab = -not ($logAtPanel -match "tab 2 opened")
    $panelFound = ($shown -and $panel -ne [IntPtr]::Zero)
    $checks.Add(@{ Name = "download button opens the small downloads panel, not a tab"; Ok = ($panelFound -and $noTab) })

    # 2b. A click outside the panel closes it without taking focus away.
    $outsideClosed = $false
    if ($panel -ne [IntPtr]::Zero) {
        Post-Mouse $panel 0x0201 -6 12 1
        $outsideClosed = Wait-PanelClosed $panel 2500
    }
    $checks.Add(@{ Name = "clicking outside the downloads panel closes it"; Ok = $outsideClosed })

    # 2c. Escape closes the panel too.
    $escClosed = $false
    if ($outsideClosed) {
        Click-DownloadButton
        $shownEsc = Wait-LogCount $logPath "downloads panel . shown" 2 4000
        $panelEsc = Find-Panel
        if ($shownEsc -and $panelEsc -ne [IntPtr]::Zero) {
            $null = [DownloadNative]::PostMessage($panelEsc, 0x0100, [IntPtr]0x1B, [IntPtr]::Zero)
            $escClosed = Wait-PanelClosed $panelEsc 2500
        }
    }
    $checks.Add(@{ Name = "Escape closes the downloads panel"; Ok = $escClosed })

    # 3. Reopen the panel and click the first (finished) row: opens and checks
    #    the file, hides the icon and closes the panel. Panel row geometry at
    #    96 DPI: pad 10 + header 36, first row 52 tall, width 368.
    $checkedRow = $false
    $hiddenRow = $false
    $panelClosed = $false
    if ($escClosed) {
        Click-DownloadButton
        $shownRow = Wait-LogCount $logPath "downloads panel . shown" 3 4000
        $panel = Find-Panel
        if ($shownRow -and $panel -ne [IntPtr]::Zero) {
            Click-Panel $panel 184 72
            $checkedRow = Wait-Log $logPath "download checked . alice-proof\.txt" 5000
            $hiddenRow = Wait-Log $logPath "download icon . hidden . checked" 3000
            $panelClosed = Wait-PanelClosed $panel 3000
        }
    }
    $checks.Add(@{ Name = "clicking a finished download in the panel opens and checks it"; Ok = $checkedRow })
    $checks.Add(@{ Name = "checking the last download hides the icon and closes the panel"; Ok = ($hiddenRow -and $panelClosed) })

    # 4. Start a second download through the address bar; the icon returns.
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
    $checks.Add(@{ Name = "a second download saves and shows the toolbar icon again"; Ok = ($typed -and $secondSaved -and $secondIcon) })

    # 5. Open the panel again and click Show all (header link, right side).
    Click-DownloadButton
    $shownAgain = Wait-LogCount $logPath "downloads panel . shown" 4 4000
    $panel2 = Find-Panel
    $showAll = $false
    $pageReady = $false
    if ($panel2 -ne [IntPtr]::Zero) {
        Click-Panel $panel2 320 28
        $showAll = Wait-Log $logPath "tab 2 ready . alice:downloads" 6000
        $pageReady = Wait-PanelClosed $panel2 2500
    }
    $checks.Add(@{ Name = "Show all in the panel opens the Downloads page and closes the panel"; Ok = ($shownAgain -and $showAll -and $pageReady) })

    # 6. On the Downloads page, focus the page with a real click on empty page
    #    background, then use real Tab/Enter keys on the page links (a real
    #    click event -> window.chrome.webview.postMessage -> host command).
    #    The page lists 2 entries, then Open Downloads folder, then Clear list.
    function Close-NewNotepads {
        for ($i = 0; $i -lt 10; $i++) {
            $killed = $false
            foreach ($p in @(Get-Process -Name Notepad -ErrorAction SilentlyContinue)) {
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
    function Invoke-PageKeys([int]$Tabs) {
        Close-NewNotepads
        if (-not (Focus-Page)) { return }
        for ($k = 0; $k -lt $Tabs; $k++) { Key-Tap 0x09 }
        Start-Sleep -Milliseconds 150
        Key-Tap 0x0D
    }
    function Try-PageAction([int]$Tabs, [string]$Pattern, [int]$WaitMs) {
        for ($try = 0; $try -lt 3; $try++) {
            Invoke-PageKeys $Tabs
            if (Wait-Log $logPath $Pattern $WaitMs) { return $true }
            Start-Sleep -Milliseconds 300
        }
        return $false
    }
    $pageEntry = Try-PageAction 1 "download checked . alice-proof2\.txt" 2500
    Start-Sleep -Milliseconds 600
    $cleared = Try-PageAction 4 "downloads cleared" 2500
    Start-Sleep -Milliseconds 600
    $folderPage = Try-PageAction 1 "download folder opened . .*alice-download-out-" 3000
    if ($folderPage) {
        $folderPage = (Read-AliceLog $logPath) -match "web message . alice:downloads\?action=folder"
    }
    Start-Sleep -Milliseconds 600
    $checks.Add(@{ Name = "file name link on the Downloads page opens and checks the file (page link click)"; Ok = $pageEntry })
    $checks.Add(@{ Name = "Clear list on the Downloads page clears the list (page link click)"; Ok = $cleared })
    $checks.Add(@{ Name = "Open Downloads folder link on the page opens the folder (page link click)"; Ok = $folderPage })

    # 7. A third download brings the icon back; the panel footer buttons work:
    #    Open folder opens the folder and closes the panel, Clear list clears
    #    the list, hides the icon and closes the panel. One entry panel footer
    #    at 96 DPI: folder pill center (62,121), clear pill center (166,121).
    Close-NewNotepads
    Close-NewExplorers
    $thirdSaved = $false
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
    $checks.Add(@{ Name = "a third download saves and shows the toolbar icon again"; Ok = ($typedThree -and $thirdSaved -and $thirdIcon) })

    Click-DownloadButton
    $shownThree = Wait-LogCount $logPath "downloads panel . shown" 5 4000
    $panel3 = Find-Panel
    $panelFolder = $false
    if ($panel3 -ne [IntPtr]::Zero) {
        Click-Panel $panel3 62 121
        $panelFolder = Wait-LogCount $logPath "download folder opened . " 2 3500
        if ($panelFolder) { $panelFolder = Wait-PanelClosed $panel3 2500 }
        Start-Sleep -Milliseconds 500
    }
    $checks.Add(@{ Name = "Open folder button in the panel opens the folder and closes the panel"; Ok = ($shownThree -and $panelFolder) })
    Close-NewExplorers
    Start-Sleep -Milliseconds 300

    Click-DownloadButton
    $shownFour = Wait-LogCount $logPath "downloads panel . shown" 6 4000
    $panel4 = Find-Panel
    $panelClear = $false
    if ($panel4 -ne [IntPtr]::Zero) {
        Click-Panel $panel4 166 121
        $panelClear = Wait-LogCount $logPath "downloads cleared" 2 3500
        if ($panelClear) { $panelClear = Wait-Log $logPath "download icon . hidden . clear" 2500 }
        if ($panelClear) { $panelClear = Wait-PanelClosed $panel4 2500 }
    }
    $checks.Add(@{ Name = "Clear list button in the panel clears the list, hides the icon and closes the panel"; Ok = ($shownFour -and $panelClear) })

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
        ($logPost -match "tab 3 adopted new window . http://127\.0\.0\.1:$port/welcome"))
    $checks.Add(@{ Name = "form POST in a new window is adopted into an Alice tab"; Ok = $adopted })
    $checks.Add(@{ Name = "download from the adopted new-window POST saves the served bytes"; Ok = ($postSaved -and $postBytes -and ($logPost -match "download . alice-proof4\.exe . ")) })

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
    Stop-AliceHttpServer $server
    foreach ($p in @(Get-Process -Name Notepad -ErrorAction SilentlyContinue)) {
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
