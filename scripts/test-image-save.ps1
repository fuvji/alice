# Prove the page right-click menu saves images.
#
# Launches the isolated release app with --menu-check (the single-instance
# guard is skipped, so the user's own Alice window stays open) against a local
# page with three images, then drives the real right-click menu:
#   1. a regular image: the menu has four image rows (233 px tall at 96 DPI),
#      clicking "Save image" downloads it through WinHTTP into the download
#      folder and adds it to the Downloads list (unseen icon, done);
#   2. a data: URL image: decoded in the app and saved as image.png;
#   3. an image whose download fails (HTTP 404): the save is logged as failed
#      and listed as Interrupted, with no file written;
#   4. a CSS background image: the menu offers the image rows, and "Set as
#      desktop wallpaper" decodes the picture with GDI+ and writes a 24-bit
#      wallpaper.bmp (the isolated check window never changes the desktop).
$ErrorActionPreference = "Stop"

$root = Split-Path -Parent $PSScriptRoot
$exe = Join-Path $root "target\release\alice-app.exe"
if (-not (Test-Path $exe)) {
    throw "build the app first: cargo build --release -p alice-app"
}
. (Join-Path $PSScriptRoot "lib\http-server.ps1")
Add-Type -AssemblyName System.Drawing
Add-Type -TypeDefinition @"
using System;
using System.Text;
using System.Runtime.InteropServices;
public static class ImageNative {
    public delegate bool EnumProc(IntPtr h, IntPtr l);
    [StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left, Top, Right, Bottom; }
    [StructLayout(LayoutKind.Sequential)] public struct POINT { public int X, Y; }
    [DllImport("user32.dll")] public static extern bool GetClientRect(IntPtr h, out RECT r);
    [DllImport("user32.dll")] public static extern bool ClientToScreen(IntPtr h, ref POINT p);
    [DllImport("user32.dll")] public static extern uint GetDpiForWindow(IntPtr h);
    [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
    [DllImport("user32.dll")] public static extern void mouse_event(uint flags, uint dx, uint dy, uint data, UIntPtr extra);
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
    [DllImport("user32.dll")] public static extern bool ShowWindowAsync(IntPtr h, int cmd);
    [DllImport("user32.dll")] public static extern bool BringWindowToTop(IntPtr h);
    [DllImport("user32.dll")] public static extern bool AttachThreadInput(uint a, uint b, bool attach);
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
    [DllImport("kernel32.dll")] public static extern uint GetCurrentThreadId();
    [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint msg, IntPtr w, IntPtr l);
    [DllImport("user32.dll")] public static extern bool IsWindow(IntPtr h);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetClassName(IntPtr h, StringBuilder text, int max);
    [DllImport("user32.dll")] static extern bool EnumWindows(EnumProc cb, IntPtr l);
    public static IntPtr FindForProcess(string cls, int pid) {
        IntPtr found = IntPtr.Zero;
        EnumWindows((h, l) => {
            uint id; GetWindowThreadProcessId(h, out id);
            if ((int)id != pid) return true;
            StringBuilder name = new StringBuilder(128);
            GetClassName(h, name, name.Capacity);
            if (name.ToString() == cls) { found = h; return false; }
            return true;
        }, IntPtr.Zero);
        return found;
    }
    public static IntPtr Point(int x, int y) {
        uint value = (((uint)y & 0xffffu) << 16) | ((uint)x & 0xffffu);
        return new IntPtr(unchecked((int)value));
    }
}
"@

function Read-Log([string]$Path) {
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

function Test-OurForeground([int]$ProcessId) {
    $fg = [ImageNative]::GetForegroundWindow()
    if ($fg -eq [IntPtr]::Zero) { return $false }
    $fgPid = [uint32]0
    $null = [ImageNative]::GetWindowThreadProcessId($fg, [ref]$fgPid)
    return ([int]$fgPid -eq $ProcessId)
}

function Focus-Main([IntPtr]$Main, [int]$ProcessId) {
    # The check window starts maximized; never restore it here, because the
    # resize animation moves the client area under the pointer before the
    # click lands. Bring it to the foreground without changing its size.
    if (Test-OurForeground $ProcessId) { return $true }
    for ($i = 0; $i -lt 80; $i++) {
        if (Test-OurForeground $ProcessId) { return $true }
        $fg = [ImageNative]::GetForegroundWindow()
        $fgPid = [uint32]0
        $fgThread = [ImageNative]::GetWindowThreadProcessId($fg, [ref]$fgPid)
        $cur = [ImageNative]::GetCurrentThreadId()
        $attached = $false
        if ($fgThread -ne 0 -and $fgThread -ne $cur) {
            $attached = [ImageNative]::AttachThreadInput($cur, $fgThread, $true)
        }
        $null = [ImageNative]::BringWindowToTop($Main)
        $null = [ImageNative]::SetForegroundWindow($Main)
        if ($attached) { $null = [ImageNative]::AttachThreadInput($cur, $fgThread, $false) }
        Start-Sleep -Milliseconds 40
    }
    return (Test-OurForeground $ProcessId)
}

function Pump([int]$Milliseconds) {
    $until = [DateTime]::UtcNow.AddMilliseconds($Milliseconds)
    while ([DateTime]::UtcNow -lt $until) {
        if ($server.Listener.Pending()) { Receive-AliceHttpRequest -Server $server -Handler $handler }
        Start-Sleep -Milliseconds 15
    }
}

function Wait-Log([string]$Path, [string]$Pattern, [int]$Milliseconds = 10000) {
    $until = [DateTime]::UtcNow.AddMilliseconds($Milliseconds)
    while ([DateTime]::UtcNow -lt $until) {
        if ($server.Listener.Pending()) { Receive-AliceHttpRequest -Server $server -Handler $handler }
        if ((Read-Log $Path) -match $Pattern) { return $true }
        Start-Sleep -Milliseconds 20
    }
    return $false
}

function Wait-Window([string]$Class, [int]$ProcessId, [int]$Milliseconds = 4000) {
    $until = [DateTime]::UtcNow.AddMilliseconds($Milliseconds)
    while ([DateTime]::UtcNow -lt $until) {
        if ($server.Listener.Pending()) { Receive-AliceHttpRequest -Server $server -Handler $handler }
        $found = [ImageNative]::FindForProcess($Class, $ProcessId)
        if ($found -ne [IntPtr]::Zero) { return $found }
        Start-Sleep -Milliseconds 25
    }
    return [IntPtr]::Zero
}

# Viewport CSS point to a client point of the main window. The web area starts
# below the 36 px toolbar; a fresh profile has no bookmarks bar.
function Css-Point([IntPtr]$Main, [int]$X, [int]$Y) {
    $d = [int][ImageNative]::GetDpiForWindow($Main)
    if ($d -le 0) { $d = 96 }
    $s = $d / 96.0
    $pt = New-Object ImageNative+POINT
    $pt.X = [int][Math]::Round($X * $s)
    $pt.Y = [int][Math]::Round((36 + $Y) * $s)
    return $pt
}

function RightClick-Css([IntPtr]$Main, [int]$X, [int]$Y) {
    $pt = Css-Point $Main $X $Y
    $null = [ImageNative]::ClientToScreen($Main, [ref]$pt)
    $null = [ImageNative]::SetCursorPos($pt.X, $pt.Y)
    Start-Sleep -Milliseconds 100
    [ImageNative]::mouse_event(0x0008, 0, 0, 0, [UIntPtr]::Zero)
    Start-Sleep -Milliseconds 40
    [ImageNative]::mouse_event(0x0010, 0, 0, 0, [UIntPtr]::Zero)
}

# Click one image row of the page menu opened on a plain image. Rows at 96 DPI:
# pad 7, Back/Forward/Reload (3 x 30), separator 9, then Open image (0),
# Save image (1), Set as desktop wallpaper (2) and Copy image address (3),
# 30 px each.
function Click-ImageRow([IntPtr]$Popup, [int]$ImageRow) {
    $d = [int][ImageNative]::GetDpiForWindow($Popup)
    if ($d -le 0) { $d = 96 }
    $s = $d / 96.0
    $x = [int][Math]::Round(100 * $s)
    $y = [int][Math]::Round((7 + 3 * 30 + 9 + $ImageRow * 30 + 15) * $s)
    $null = [ImageNative]::PostMessage($Popup, 0x0201, [IntPtr]1, [ImageNative]::Point($x, $y))
    Start-Sleep -Milliseconds 30
    $null = [ImageNative]::PostMessage($Popup, 0x0202, [IntPtr]0, [ImageNative]::Point($x, $y))
}

function Find-Popup([int]$ProcessId) {
    $until = [DateTime]::UtcNow.AddMilliseconds(4000)
    while ([DateTime]::UtcNow -lt $until) {
        if ($server.Listener.Pending()) { Receive-AliceHttpRequest -Server $server -Handler $handler }
        $found = [ImageNative]::FindForProcess("AliceContextWindow", $ProcessId)
        if ($found -ne [IntPtr]::Zero) { return $found }
        Start-Sleep -Milliseconds 25
    }
    return [IntPtr]::Zero
}

function Wait-PopupClosed([IntPtr]$Popup, [int]$Milliseconds = 3000) {
    $until = [DateTime]::UtcNow.AddMilliseconds($Milliseconds)
    while ([DateTime]::UtcNow -lt $until) {
        if ($Popup -eq [IntPtr]::Zero -or -not [ImageNative]::IsWindow($Popup)) { return $true }
        Start-Sleep -Milliseconds 25
    }
    return $false
}

# A small real PNG served for both the page image and its save.
$bitmap = New-Object System.Drawing.Bitmap(8, 8)
$gfx = [System.Drawing.Graphics]::FromImage($bitmap)
$gfx.Clear([System.Drawing.Color]::FromArgb(139, 150, 255))
$stream = New-Object System.IO.MemoryStream
$bitmap.Save($stream, [System.Drawing.Imaging.ImageFormat]::Png)
$pngBytes = $stream.ToArray()
$gfx.Dispose()
$bitmap.Dispose()
$stream.Dispose()
$dataUrl = "data:image/png;base64," + [Convert]::ToBase64String($pngBytes)

$page = @"
<!doctype html>
<html><head><meta charset="utf-8"><title>IMAGE MENU</title></head>
<body style="margin:0;background:#14161c">
<img id="art" src="/art/pixel.png" alt="pixel" style="position:fixed;left:40px;top:40px;width:240px;height:140px">
<img id="data" src="$dataUrl" alt="inline" style="position:fixed;left:320px;top:40px;width:200px;height:140px">
<img id="gone" src="/art/gone.png" alt="gone" style="position:fixed;left:560px;top:40px;width:200px;height:140px;background:#1c2030">
<div id="bg" style="position:fixed;left:40px;top:220px;width:200px;height:120px;background-image:url('/art/pixel.png');background-size:cover"></div>
</body></html>
"@

$server = Start-AliceHttpServer
$port = $server.Port
$script:pageHits = 0
$handler = {
    param($request)
    $path = $request.Path
    if ($path -eq "/page") {
        $script:pageHits = [int]$script:pageHits + 1
        Send-AliceHttpResponse -Request $request -ContentType "text/html; charset=utf-8" -Body $page
    } elseif ($path -eq "/art/pixel.png") {
        Send-AliceHttpResponse -Request $request -ContentType "image/png" -Body $pngBytes
    } elseif ($path -eq "/art/gone.png") {
        $ua = [string]$request.Headers["user-agent"]
        if ($ua.StartsWith("Mozilla")) {
            # The page shows the image; the save request (WinHTTP, Alice/...)
            # gets a 404 so the failure path is proven.
            Send-AliceHttpResponse -Request $request -ContentType "image/png" -Body $pngBytes
        } else {
            Send-AliceHttpResponse -Request $request -Status "404 Not Found"
        }
    } else {
        Send-AliceHttpResponse -Request $request -Status "404 Not Found"
    }
}

$data = Join-Path $env:TEMP ("alice-image-data-" + [guid]::NewGuid().ToString("N"))
$downloads = Join-Path $env:TEMP ("alice-image-out-" + [guid]::NewGuid().ToString("N"))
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
try {
    $pageUrl = "http://127.0.0.1:$port/page"
    $app = Start-Process -FilePath $exe -ArgumentList @("--menu-check", $pageUrl) -PassThru
    $main = [IntPtr]::Zero
    $until = [DateTime]::UtcNow.AddSeconds(25)
    while ([DateTime]::UtcNow -lt $until) {
        if ($server.Listener.Pending()) { Receive-AliceHttpRequest -Server $server -Handler $handler }
        if ($main -eq [IntPtr]::Zero) {
            $app.Refresh()
            if (-not $app.HasExited -and $app.MainWindowHandle -ne [IntPtr]::Zero) { $main = $app.MainWindowHandle }
        }
        if ($main -ne [IntPtr]::Zero -and $script:pageHits -ge 1 -and (Read-Log $logPath) -match "tab 1 ready") { break }
        Start-Sleep -Milliseconds 25
    }
    if ($main -eq [IntPtr]::Zero) { throw "main window did not appear" }
    Pump 900
    $focused = Focus-Main $main $app.Id
    $checks.Add(@{ Name = "isolated check window reached the image page in the foreground"; Ok = ($focused -and (Test-OurForeground $app.Id)) })

    # 1. Regular image: the menu has three image rows, then Save image saves it.
    RightClick-Css $main 160 110
    $popup = Find-Popup $app.Id
    $menuShown = Wait-Log $logPath "context menu . shown . \d+x233" 4000
    $checks.Add(@{ Name = "right-click on an image opens the menu with its four image rows"; Ok = ($popup -ne [IntPtr]::Zero -and $menuShown) })
    if ($popup -ne [IntPtr]::Zero) { Click-ImageRow $popup 1 }
    $savedLog = Wait-Log $logPath ("image saved . pixel\.png . " + $pngBytes.Length + " bytes") 8000
    $downloadLog = Wait-Log $logPath "download . pixel\.png . " 4000
    $iconLog = Wait-Log $logPath "download icon . unseen . complete" 4000
    $closed = Wait-PopupClosed $popup
    $file = Join-Path $downloads "pixel.png"
    $bytesOk = $false
    if (Test-Path -LiteralPath $file) {
        $written = [System.IO.File]::ReadAllBytes($file)
        $bytesOk = ($written.Length -eq $pngBytes.Length)
        if ($bytesOk) {
            for ($i = 0; $i -lt $written.Length; $i++) {
                if ($written[$i] -ne $pngBytes[$i]) { $bytesOk = $false; break }
            }
        }
    }
    $log = Read-Log $logPath
    $checks.Add(@{ Name = "Save image downloads the image into the download folder"; Ok = ($savedLog -and $bytesOk) })
    $checks.Add(@{ Name = "saved image is listed in the Downloads list and lights the download icon"; Ok = ($downloadLog -and $iconLog -and ($log -match "page menu . saving image . http://127\.0\.0\.1:$port/art/pixel\.png")) })
    $checks.Add(@{ Name = "the menu closes after the command"; Ok = $closed })

    # 2. data: URL image is decoded in the app and saved as image.png.
    if (-not (Test-OurForeground $app.Id)) { $null = Focus-Main $main $app.Id }
    Pump 250
    RightClick-Css $main 420 110
    $popup2 = Find-Popup $app.Id
    if ($popup2 -ne [IntPtr]::Zero) { Click-ImageRow $popup2 1 }
    $dataLog = Wait-Log $logPath ("image saved . image\.png . " + $pngBytes.Length + " bytes") 8000
    $dataFile = Join-Path $downloads "image.png"
    $dataOk = $false
    if (Test-Path -LiteralPath $dataFile) {
        $writtenData = [System.IO.File]::ReadAllBytes($dataFile)
        $dataOk = ($writtenData.Length -eq $pngBytes.Length)
        if ($dataOk) {
            for ($i = 0; $i -lt $writtenData.Length; $i++) {
                if ($writtenData[$i] -ne $pngBytes[$i]) { $dataOk = $false; break }
            }
        }
    }
    $checks.Add(@{ Name = "Save image decodes a data: URL image into image.png"; Ok = ($popup2 -ne [IntPtr]::Zero -and $dataLog -and $dataOk) })

    # 3. A failed transfer (HTTP 404) is listed as Interrupted and writes no file.
    if (-not (Test-OurForeground $app.Id)) { $null = Focus-Main $main $app.Id }
    Pump 250
    RightClick-Css $main 660 110
    $popup3 = Find-Popup $app.Id
    if ($popup3 -ne [IntPtr]::Zero) { Click-ImageRow $popup3 1 }
    $failLog = Wait-Log $logPath "image save failed . HTTP 404 . http://127\.0\.0\.1:$port/art/gone\.png" 8000
    $interruptedLog = Wait-Log $logPath "download interrupted . gone\.png" 4000
    $interruptedIcon = Wait-Log $logPath "download icon . unseen . interrupted" 4000
    $noFile = -not (Test-Path -LiteralPath (Join-Path $downloads "gone.png"))
    $checks.Add(@{ Name = "a failed image save logs the error and is listed as Interrupted with no file"; Ok = ($popup3 -ne [IntPtr]::Zero -and $failLog -and $interruptedLog -and $interruptedIcon -and $noFile) })

    # 4. A CSS background image offers the image rows, and Set as desktop
    #    wallpaper decodes it into wallpaper.bmp in the isolated data folder.
    if (-not (Test-OurForeground $app.Id)) { $null = Focus-Main $main $app.Id }
    Pump 250
    RightClick-Css $main 140 280
    $popup4 = Find-Popup $app.Id
    if ($popup4 -ne [IntPtr]::Zero) { Click-ImageRow $popup4 2 }
    $wallLog = Wait-Log $logPath ("wallpaper ready . 8x8 . \d+ bytes . http://127\.0\.0\.1:$port/art/pixel\.png") 8000
    $wallClosed = Wait-PopupClosed $popup4
    $wallFile = Join-Path $data "wallpaper.bmp"
    $wallOk = $false
    if (Test-Path -LiteralPath $wallFile) {
        $bmp = [System.IO.File]::ReadAllBytes($wallFile)
        # 8x8 at 24 bits: 24-byte rows (192 bytes) + 54-byte header. The image
        # is solid RGB(139,150,255), stored as BGR(255,150,139) in every pixel.
        if ($bmp.Length -eq 246 -and $bmp[0] -eq 0x42 -and $bmp[1] -eq 0x4D -and
            [BitConverter]::ToInt32($bmp, 18) -eq 8 -and [BitConverter]::ToInt32($bmp, 22) -eq 8 -and
            [BitConverter]::ToUInt16($bmp, 28) -eq 24) {
            $wallOk = $true
            for ($i = 54; $i -lt $bmp.Length; $i += 3) {
                if ($bmp[$i] -ne 255 -or $bmp[$i + 1] -ne 150 -or $bmp[$i + 2] -ne 139) { $wallOk = $false; break }
            }
        }
    }
    $checks.Add(@{ Name = "a CSS background image offers the image menu and Set as desktop wallpaper writes a 24-bit wallpaper.bmp"; Ok = ($popup4 -ne [IntPtr]::Zero -and $wallLog -and $wallClosed -and $wallOk) })

    $log = Read-Log $logPath
    foreach ($check in $checks) {
        if ($check.Ok) { Write-Output ("PASS  " + $check.Name) }
        else { Write-Output ("FAIL  " + $check.Name); $failed = $true }
    }
    if ($failed) {
        Write-Output ("info  downloads dir: " + ((Get-ChildItem -LiteralPath $downloads -ErrorAction SilentlyContinue | ForEach-Object { $_.Name }) -join ", "))
        Write-Output "--- app.log ---"
        Write-Output $log
    } else {
        Write-Output "all image save checks passed"
    }
}
catch {
    Write-Output ("FAIL  proof error: " + $_.Exception.Message)
    Write-Output ("log: " + (Read-Log $logPath))
    $failed = $true
}
finally {
    if ($app -and -not $app.HasExited) { Stop-Process -Id $app.Id -Force -ErrorAction SilentlyContinue }
    Stop-AliceHttpServer $server
    $null = [ImageNative]::SetCursorPos(960, 540)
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
