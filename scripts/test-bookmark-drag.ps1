# Prove bookmark bar drag reorder with posted mouse messages, plus click opens
# and Escape cancels a drag. The fixture serves three local bookmarks, drags the
# first chip past the last one twice, checks bookmarks.tsv order and the move
# log, then clicks a chip and waits for the navigation request. It also focuses
# the address bar with Ctrl+L, checks a bookmark press moves keyboard focus to
# the main window, and cancels that drag with a real Escape key press.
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
using System.Runtime.InteropServices;
public static class DragNative {
    [StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left, Top, Right, Bottom; }
    [StructLayout(LayoutKind.Sequential)] public struct GUITHREADINFO {
        public int cbSize; public uint flags;
        public IntPtr hwndActive, hwndFocus, hwndCapture, hwndMenuOwner, hwndMoveSize, hwndCaret;
        public RECT rcCaret;
    }
    [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr hwnd, uint msg, IntPtr w, IntPtr l);
    [DllImport("user32.dll")] public static extern bool GetClientRect(IntPtr hwnd, out RECT rect);
    [DllImport("user32.dll")] public static extern uint GetDpiForWindow(IntPtr hwnd);
    [DllImport("user32.dll")] public static extern bool ShowWindowAsync(IntPtr hWnd, int nCmdShow);
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern bool BringWindowToTop(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr hWnd, out uint pid);
    [DllImport("kernel32.dll")] public static extern uint GetCurrentThreadId();
    [DllImport("user32.dll")] public static extern bool AttachThreadInput(uint idAttach, uint idAttachTo, bool attach);
    [DllImport("user32.dll")] public static extern void keybd_event(byte bVk, byte bScan, uint dwFlags, UIntPtr dwExtraInfo);
    [DllImport("user32.dll")] public static extern bool GetGUIThreadInfo(uint idThread, ref GUITHREADINFO info);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetClassName(IntPtr hWnd, StringBuilder text, int max);
    public static string ClassOf(IntPtr hwnd) {
        StringBuilder sb = new StringBuilder(128);
        GetClassName(hwnd, sb, sb.Capacity);
        return sb.ToString();
    }
    public static IntPtr Point(int x, int y) {
        uint value = (((uint)y & 0xffffu) << 16) | ((uint)x & 0xffffu);
        return new IntPtr(unchecked((int)value));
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

function Scale([int]$Dpi, [int]$Value) {
    $scaled = [int]($Value * $Dpi / 96)
    if ($scaled -lt 1) { $scaled = 1 }
    return $scaled
}

function Post-Mouse([IntPtr]$Hwnd, [uint32]$Msg, [int]$X, [int]$Y, [int]$Buttons) {
    $null = [DragNative]::PostMessage($Hwnd, $Msg, [IntPtr]$Buttons, [DragNative]::Point($X, $Y))
}

function Invoke-Drag([IntPtr]$Hwnd, [int]$FromX, [int]$ToX, [int]$Y) {
    Post-Mouse $Hwnd 0x0201 $FromX $Y 1
    Start-Sleep -Milliseconds 40
    $mid = [int](($FromX + $ToX) / 2)
    Post-Mouse $Hwnd 0x0200 $mid $Y 1
    Start-Sleep -Milliseconds 40
    Post-Mouse $Hwnd 0x0200 $ToX $Y 1
    Start-Sleep -Milliseconds 40
    Post-Mouse $Hwnd 0x0202 $ToX $Y 0
    Start-Sleep -Milliseconds 120
}

function Focus-Main([IntPtr]$Main) {
    $null = [DragNative]::ShowWindowAsync($Main, 9)
    Start-Sleep -Milliseconds 80
    for ($i = 0; $i -lt 80; $i++) {
        if ([DragNative]::GetForegroundWindow() -eq $Main) { return $true }
        $fg = [DragNative]::GetForegroundWindow()
        $fgPid = [uint32]0
        $fgThread = [DragNative]::GetWindowThreadProcessId($fg, [ref]$fgPid)
        $cur = [DragNative]::GetCurrentThreadId()
        $attached = $false
        if ($fgThread -ne 0 -and $fgThread -ne $cur) { $attached = [DragNative]::AttachThreadInput($cur, $fgThread, $true) }
        $null = [DragNative]::BringWindowToTop($Main)
        $null = [DragNative]::SetForegroundWindow($Main)
        if ($attached) { $null = [DragNative]::AttachThreadInput($cur, $fgThread, $false) }
        Start-Sleep -Milliseconds 50
    }
    return ([DragNative]::GetForegroundWindow() -eq $Main)
}

function Key-Down([byte]$Vk) { [DragNative]::keybd_event($Vk, 0, 0, [UIntPtr]::Zero) }
function Key-Up([byte]$Vk) { [DragNative]::keybd_event($Vk, 0, 2, [UIntPtr]::Zero) }
function Key-Tap([byte]$Vk) { Key-Down $Vk; Start-Sleep -Milliseconds 30; Key-Up $Vk; Start-Sleep -Milliseconds 30 }

function Get-Focus([IntPtr]$Main) {
    $pidOut = [uint32]0
    $tid = [DragNative]::GetWindowThreadProcessId($Main, [ref]$pidOut)
    $info = New-Object DragNative+GUITHREADINFO
    $info.cbSize = [System.Runtime.InteropServices.Marshal]::SizeOf([type][DragNative+GUITHREADINFO])
    if ([DragNative]::GetGUIThreadInfo($tid, [ref]$info)) { return $info.hwndFocus }
    return [IntPtr]::Zero
}

function Wait-Bookmarks([string]$Path, [string]$Pattern, [int]$Milliseconds = 2500) {
    $until = [DateTime]::UtcNow.AddMilliseconds($Milliseconds)
    while ([DateTime]::UtcNow -lt $until) {
        if ((Read-AliceLog $Path) -match $Pattern) { return $true }
        Start-Sleep -Milliseconds 20
    }
    return $false
}

$server = Start-AliceHttpServer
$port = $server.Port
$page = [System.Text.Encoding]::UTF8.GetBytes("<!doctype html><meta charset=utf-8><title>Bookmark Drag Proof</title><p>drag proof</p>")
$requests = New-Object System.Collections.Generic.List[string]
$handler = {
    param($request)
    $requests.Add($request.Path)
    Send-AliceHttpResponse -Request $request -ContentType "text/html; charset=utf-8" -Body $page
}
$data = Join-Path $env:TEMP ("alice-drag-" + [guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Path $data | Out-Null
$bookmarksPath = Join-Path $data "bookmarks.tsv"
$logPath = Join-Path $data "app.log"
$base = "http://127.0.0.1:$port"
$initial = "$base/alpha`tAlpha`n$base/beta`tBeta`n$base/gamma`tGamma`n"
[System.IO.File]::WriteAllText($bookmarksPath, $initial, (New-Object System.Text.UTF8Encoding($false)))
$oldDataDir = $env:ALICE_DATA_DIR
$oldNoUpdate = $env:ALICE_NO_UPDATE
$oldTrace = $env:ALICE_TRACE
$oldNoRest = $env:ALICE_NO_REST
$env:ALICE_DATA_DIR = $data
$env:ALICE_NO_UPDATE = "1"
$env:ALICE_TRACE = "1"
$env:ALICE_NO_REST = "1"
$app = $null
$failed = $false
$checks = New-Object System.Collections.Generic.List[object]
try {
    $app = Start-Process -FilePath $exe -ArgumentList @("$base/page") -PassThru
    $main = [IntPtr]::Zero
    $until = [DateTime]::UtcNow.AddSeconds(20)
    while ([DateTime]::UtcNow -lt $until) {
        if ($server.Listener.Pending()) { Receive-AliceHttpRequest -Server $server -Handler $handler }
        if ($main -eq [IntPtr]::Zero) {
            $app.Refresh()
            if (-not $app.HasExited -and $app.MainWindowHandle -ne [IntPtr]::Zero) { $main = $app.MainWindowHandle }
        }
        if ($main -ne [IntPtr]::Zero -and (Read-AliceLog $logPath) -match "tab 1 ready") { break }
        Start-Sleep -Milliseconds 25
    }
    if ($main -eq [IntPtr]::Zero) {
        $app.Refresh()
        throw ("main window did not appear; exited=" + $app.HasExited + " log=" + (Read-AliceLog $logPath))
    }
    $rect = New-Object DragNative+RECT
    $null = [DragNative]::GetClientRect($main, [ref]$rect)
    $dpi = [int][DragNative]::GetDpiForWindow($main)
    if ($dpi -le 0) { $dpi = 96 }
    # Chip row: bar 36 px, chip top 39 px, chip height 22 px (96 DPI). The first
    # chip starts at the 6 px pad, so its centre-left is at 14 px.
    $startX = Scale $dpi 14
    $rowY = Scale $dpi 50
    $dropX = $rect.Right - (Scale $dpi 30)
    $checks.Add(@{ Name = "bookmark chips fit inside the client width for the drag"; Ok = ($rect.Right -gt (Scale $dpi 320)) })

    # 1. Drag the first chip (Alpha) past the last chip to the far right.
    Invoke-Drag $main $startX $dropX $rowY
    $moved = Wait-Bookmarks $logPath "bookmark moved . $([regex]::Escape($base))/alpha"
    $afterFirst = [System.IO.File]::ReadAllText($bookmarksPath)
    $order = (($afterFirst -split "`n") | Where-Object { $_ -match "`t" } | ForEach-Object { ($_ -split "`t")[1] }) -join ","
    $log = Read-AliceLog $logPath
    $checks.Add(@{ Name = "dragging the first chip to the end moves Alpha last"; Ok = ($moved -and ($order -eq "Beta,Gamma,Alpha") -and ($log -match "bookmark moved . $([regex]::Escape($base))/alpha . position 3")) })

    # 2. Drag again: Beta (now first) to the far right.
    Invoke-Drag $main $startX $dropX $rowY
    $moved = Wait-Bookmarks $logPath "bookmark moved . $([regex]::Escape($base))/beta"
    $afterSecond = [System.IO.File]::ReadAllText($bookmarksPath)
    $order = (($afterSecond -split "`n") | Where-Object { $_ -match "`t" } | ForEach-Object { ($_ -split "`t")[1] }) -join ","
    $checks.Add(@{ Name = "dragging again moves Beta last and persists bookmarks.tsv"; Ok = ($moved -and ($order -eq "Gamma,Alpha,Beta")) })

    # 3. Escape cancels a drag before release: order stays the same.
    Post-Mouse $main 0x0201 $startX $rowY 1
    Start-Sleep -Milliseconds 30
    Post-Mouse $main 0x0200 $dropX $rowY 1
    Start-Sleep -Milliseconds 30
    $null = [DragNative]::PostMessage($main, 0x0100, [IntPtr]0x1B, [IntPtr]0)
    Start-Sleep -Milliseconds 30
    Post-Mouse $main 0x0202 $dropX $rowY 0
    Start-Sleep -Milliseconds 120
    $afterCancel = [System.IO.File]::ReadAllText($bookmarksPath)
    $order = (($afterCancel -split "`n") | Where-Object { $_ -match "`t" } | ForEach-Object { ($_ -split "`t")[1] }) -join ","
    $checks.Add(@{ Name = "Escape cancels a drag and keeps the order"; Ok = ($order -eq "Gamma,Alpha,Beta") })

    # 4. Real focus path: focus the address bar with Ctrl+L, start a drag and
    #    check the press moves keyboard focus to the main window. A real Escape
    #    key press (not a posted message) must then cancel the drag, so the
    #    release at the far right keeps the order.
    $foreground = Focus-Main $main
    $checks.Add(@{ Name = "proof can bring Alice to the foreground for real key input"; Ok = $foreground })
    $addressFocus = [IntPtr]::Zero
    $addressClass = ""
    if ($foreground) {
        Key-Down 0x11  # Ctrl
        Start-Sleep -Milliseconds 30
        Key-Tap 0x4C  # L
        Key-Up 0x11
        $focusUntil = [DateTime]::UtcNow.AddMilliseconds(800)
        while ([DateTime]::UtcNow -lt $focusUntil) {
            $addressFocus = Get-Focus $main
            if ($addressFocus -ne [IntPtr]::Zero -and $addressFocus -ne $main) { break }
            Start-Sleep -Milliseconds 20
        }
        if ($addressFocus -ne [IntPtr]::Zero) { $addressClass = [DragNative]::ClassOf($addressFocus) }
    }
    $addressFocused = ($addressFocus -ne [IntPtr]::Zero -and $addressFocus -ne $main -and $addressClass -ieq "Edit")
    $checks.Add(@{ Name = "Ctrl+L focuses the address bar before the drag"; Ok = $addressFocused })
    $afterFocus = [System.IO.File]::ReadAllText($bookmarksPath)
    $orderBefore = (($afterFocus -split "`n") | Where-Object { $_ -match "`t" } | ForEach-Object { ($_ -split "`t")[1] }) -join ","
    Post-Mouse $main 0x0201 $startX $rowY 1
    Start-Sleep -Milliseconds 40
    Post-Mouse $main 0x0200 $dropX $rowY 1
    $focusUntil = [DateTime]::UtcNow.AddMilliseconds(800)
    $dragFocus = [IntPtr]::Zero
    while ([DateTime]::UtcNow -lt $focusUntil) {
        $dragFocus = Get-Focus $main
        if ($dragFocus -eq $main) { break }
        Start-Sleep -Milliseconds 20
    }
    $checks.Add(@{ Name = "bookmark press moves keyboard focus from the address bar to the main window"; Ok = ($foreground -and ($dragFocus -eq $main)) })
    Start-Sleep -Milliseconds 40
    if ($foreground) { Key-Tap 0x1B }  # real Escape
    Start-Sleep -Milliseconds 60
    Post-Mouse $main 0x0202 $dropX $rowY 0
    Start-Sleep -Milliseconds 150
    $afterRealEsc = [System.IO.File]::ReadAllText($bookmarksPath)
    $order = (($afterRealEsc -split "`n") | Where-Object { $_ -match "`t" } | ForEach-Object { ($_ -split "`t")[1] }) -join ","
    $checks.Add(@{ Name = "a real Escape key cancels a drag that started while the address bar had focus"; Ok = ($foreground -and ($order -eq $orderBefore) -and ($order -eq "Gamma,Alpha,Beta")) })
    Write-Output ("info  focus: address=" + $addressClass + " drag=" + [DragNative]::ClassOf($dragFocus) + " foreground=" + $foreground)

    # 5. A plain click (no drag) still opens the bookmark in the page.
    $before = $requests.Count
    Post-Mouse $main 0x0201 $startX $rowY 1
    Start-Sleep -Milliseconds 30
    Post-Mouse $main 0x0202 $startX $rowY 0
    $opened = $false
    $until = [DateTime]::UtcNow.AddSeconds(6)
    while ([DateTime]::UtcNow -lt $until) {
        Receive-AliceHttpRequests -Server $server -Handler $handler
        if (($requests | Select-Object -Skip $before) -contains "/gamma") { $opened = $true; break }
        Start-Sleep -Milliseconds 25
    }
    $checks.Add(@{ Name = "a click without dragging still opens the bookmark"; Ok = $opened })

    foreach ($check in $checks) {
        if ($check.Ok) { Write-Output ("PASS  " + $check.Name) }
        else { Write-Output ("FAIL  " + $check.Name); $failed = $true }
    }
    Write-Output ("info  bookmarks.tsv: " + (($afterCancel -replace "`n", " | ") -replace "`t", " / "))
    Write-Output ("info  requests: " + (($requests | Select-Object -Unique) -join " "))
    if (-not $failed) { Write-Output "all bookmark drag, cancel and click checks passed" }
}
catch {
    Write-Output ("FAIL  proof error: " + $_.Exception.Message)
    Write-Output ("log: " + (Read-AliceLog $logPath))
    $failed = $true
}
finally {
    if ($app -and -not $app.HasExited) { Stop-Process -Id $app.Id -Force -ErrorAction SilentlyContinue }
    Stop-AliceHttpServer $server
    if ($null -eq $oldDataDir) { Remove-Item Env:ALICE_DATA_DIR -ErrorAction SilentlyContinue } else { $env:ALICE_DATA_DIR = $oldDataDir }
    if ($null -eq $oldNoUpdate) { Remove-Item Env:ALICE_NO_UPDATE -ErrorAction SilentlyContinue } else { $env:ALICE_NO_UPDATE = $oldNoUpdate }
    if ($null -eq $oldTrace) { Remove-Item Env:ALICE_TRACE -ErrorAction SilentlyContinue } else { $env:ALICE_TRACE = $oldTrace }
    if ($null -eq $oldNoRest) { Remove-Item Env:ALICE_NO_REST -ErrorAction SilentlyContinue } else { $env:ALICE_NO_REST = $oldNoRest }
    for ($i = 0; $i -lt 15 -and (Test-Path $data); $i++) {
        Remove-Item -Recurse -Force $data -ErrorAction SilentlyContinue
        if (Test-Path $data) { Start-Sleep -Milliseconds 200 }
    }
}
if ($failed) { exit 1 }
exit 0
