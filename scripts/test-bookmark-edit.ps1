# Prove bookmark editing saves and cancels with real button clicks, not only
# with the Enter key. The test opens the same native edit dialog the bookmarks
# page and the chip menu use, sets both fields, clicks Save, checks
# bookmarks.tsv, opens it again, clicks Cancel, checks nothing changed, and
# saves with Enter, then clears one title and checks an unnamed bookmark saves
# and reopens empty. This guards the WM_COMMAND notification bug where clicks
# on Save and Cancel did nothing, and the optional bookmark name.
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
public static class BookmarkNative {
    public delegate bool EnumProc(IntPtr h, IntPtr l);
    [DllImport("user32.dll")] static extern bool EnumWindows(EnumProc cb, IntPtr l);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetClassName(IntPtr hwnd, StringBuilder text, int max);
    public static IntPtr FindDialog(string cls) {
        IntPtr found = IntPtr.Zero;
        EnumWindows((h, l) => {
            StringBuilder name = new StringBuilder(128);
            GetClassName(h, name, name.Capacity);
            if (name.ToString() == cls) { found = h; return false; }
            return true;
        }, IntPtr.Zero);
        return found;
    }
    [DllImport("user32.dll")] public static extern IntPtr GetDlgItem(IntPtr parent, int id);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr SendMessage(IntPtr hwnd, uint msg, IntPtr w, string l);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetWindowText(IntPtr hwnd, StringBuilder text, int max);
    [DllImport("user32.dll")] public static extern IntPtr SendMessage(IntPtr hwnd, uint msg, IntPtr w, IntPtr l);
    [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr hwnd, uint msg, IntPtr w, IntPtr l);
    [DllImport("user32.dll")] public static extern bool IsWindow(IntPtr hwnd);
    [DllImport("user32.dll")] public static extern bool IsWindowEnabled(IntPtr hwnd);
    public static string Text(IntPtr hwnd) {
        StringBuilder sb = new StringBuilder(1024);
        GetWindowText(hwnd, sb, sb.Capacity);
        return sb.ToString();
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

function Wait-Ready([IntPtr]$Main, [int]$Milliseconds = 2500) {
    # Destroying the dialog is the first step of saving; the host rewrites
    # bookmarks.tsv and re-enables the main window just after. Wait for that.
    $until = [DateTime]::UtcNow.AddMilliseconds($Milliseconds)
    while ([DateTime]::UtcNow -lt $until) {
        $dlg = [BookmarkNative]::FindDialog("AliceBookmarkDialog")
        if ($dlg -eq [IntPtr]::Zero -and [BookmarkNative]::IsWindowEnabled($Main)) { return $true }
        Start-Sleep -Milliseconds 15
    }
    return $false
}

function Open-Edit([IntPtr]$Main, [int]$BookmarkIndex) {
    # WM_APP_EDIT_BOOKMARK = 0x8007; wParam is the tab index, lParam the
    # bookmark index. This is the same message the bookmarks page posts.
    $null = [BookmarkNative]::PostMessage($Main, 0x8007, [IntPtr]0, [IntPtr]$BookmarkIndex)
    # Wait for the dialog and all its children: the window exists briefly
    # before the host creates the edits and buttons.
    $until = [DateTime]::UtcNow.AddMilliseconds(3000)
    while ([DateTime]::UtcNow -lt $until) {
        $dlg = [BookmarkNative]::FindDialog("AliceBookmarkDialog")
        if ($dlg -ne [IntPtr]::Zero -and
            [BookmarkNative]::GetDlgItem($dlg, 11) -ne [IntPtr]::Zero -and
            [BookmarkNative]::GetDlgItem($dlg, 12) -ne [IntPtr]::Zero -and
            [BookmarkNative]::GetDlgItem($dlg, 1) -ne [IntPtr]::Zero -and
            [BookmarkNative]::GetDlgItem($dlg, 2) -ne [IntPtr]::Zero) {
            return $dlg
        }
        Start-Sleep -Milliseconds 15
    }
    return [BookmarkNative]::FindDialog("AliceBookmarkDialog")
}

$server = Start-AliceHttpServer
$port = $server.Port
$page = [System.Text.Encoding]::UTF8.GetBytes("<!doctype html><meta charset=utf-8><title>Bookmark Edit Proof</title><p>bookmarks</p>")
$handler = {
    param($request)
    Send-AliceHttpResponse -Request $request -ContentType "text/html; charset=utf-8" -Body $page
}
$data = Join-Path $env:TEMP ("alice-bookmark-" + [guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Path $data | Out-Null
$bookmarksPath = Join-Path $data "bookmarks.tsv"
[System.IO.File]::WriteAllText($bookmarksPath, "https://example.com/`tExample`nhttps://second.example/`tSecond`n", (New-Object System.Text.UTF8Encoding($false)))
$oldDataDir = $env:ALICE_DATA_DIR
$oldNoUpdate = $env:ALICE_NO_UPDATE
$oldTrace = $env:ALICE_TRACE
$env:ALICE_DATA_DIR = $data
$env:ALICE_NO_UPDATE = "1"
$env:ALICE_TRACE = "1"
$app = $null
$failed = $false
$checks = New-Object System.Collections.Generic.List[object]
try {
    $app = Start-Process -FilePath $exe -ArgumentList @("http://127.0.0.1:$port/") -PassThru
    $main = [IntPtr]::Zero
    $until = [DateTime]::UtcNow.AddSeconds(20)
    while ([DateTime]::UtcNow -lt $until) {
        if ($server.Listener.Pending()) { Receive-AliceHttpRequest -Server $server -Handler $handler }
        if ($main -eq [IntPtr]::Zero) {
            $app.Refresh()
            if (-not $app.HasExited -and $app.MainWindowHandle -ne [IntPtr]::Zero) { $main = $app.MainWindowHandle }
        }
        if ($main -ne [IntPtr]::Zero -and (Read-AliceLog (Join-Path $data "app.log")) -match "tab 1 ready") { break }
        Start-Sleep -Milliseconds 25
    }
    if ($main -eq [IntPtr]::Zero) {
        $app.Refresh()
        throw ("main window did not appear; exited=" + $app.HasExited + " log=" + (Read-AliceLog (Join-Path $data "app.log")))
    }

    # 1. Save with the real Save button.
    $dlg = Open-Edit $main 0
    $checks.Add(@{ Name = "edit dialog opens on WM_APP_EDIT_BOOKMARK"; Ok = ($dlg -ne [IntPtr]::Zero) })
    if ($dlg -eq [IntPtr]::Zero) { throw "bookmark dialog did not open" }
    $titleEdit = [BookmarkNative]::GetDlgItem($dlg, 11)
    $urlEdit = [BookmarkNative]::GetDlgItem($dlg, 12)
    $saveButton = [BookmarkNative]::GetDlgItem($dlg, 1)
    $cancelButton = [BookmarkNative]::GetDlgItem($dlg, 2)
    $checks.Add(@{ Name = "dialog has title, address, Save and Cancel controls"; Ok = (($titleEdit -ne [IntPtr]::Zero) -and ($urlEdit -ne [IntPtr]::Zero) -and ($saveButton -ne [IntPtr]::Zero) -and ($cancelButton -ne [IntPtr]::Zero)) })
    $checks.Add(@{ Name = "dialog starts with the bookmark title and address"; Ok = ([BookmarkNative]::Text($titleEdit) -eq "Example") -and ([BookmarkNative]::Text($urlEdit) -eq "https://example.com/") })
    # WM_SETTEXT with SendMessage puts the text in the edit buffer. Calling
    # SetWindowText from another process only changes the cached title.
    $null = [BookmarkNative]::SendMessage($titleEdit, 0x000C, [IntPtr]::Zero, "Example Docs")
    $null = [BookmarkNative]::SendMessage($urlEdit, 0x000C, [IntPtr]::Zero, "example.org/docs")
    $null = [BookmarkNative]::SendMessage($saveButton, 0x00F5, [IntPtr]::Zero, [IntPtr]::Zero) # BM_CLICK
    $ready = Wait-Ready $main
    $saved = [System.IO.File]::ReadAllText($bookmarksPath)
    $log = Read-AliceLog (Join-Path $data "app.log")
    $checks.Add(@{ Name = "clicking Save closes the dialog"; Ok = $ready })
    $checks.Add(@{ Name = "clicking Save writes the new title and normalized address"; Ok = (($saved -match "https://example\.org/docs`tExample Docs`n") -and ($saved -match "https://second\.example/`tSecond`n") -and ($log -match "bookmark edited . https://example\.org/docs")) })

    # 2. Cancel with the real Cancel button leaves the bookmark unchanged.
    $dlg = Open-Edit $main 0
    if ($dlg -eq [IntPtr]::Zero) { throw "dialog did not reopen for cancel" }
    $titleEdit = [BookmarkNative]::GetDlgItem($dlg, 11)
    $cancelButton = [BookmarkNative]::GetDlgItem($dlg, 2)
    $null = [BookmarkNative]::SendMessage($titleEdit, 0x000C, [IntPtr]::Zero, "Should Not Save")
    $null = [BookmarkNative]::SendMessage($cancelButton, 0x00F5, [IntPtr]::Zero, [IntPtr]::Zero)
    $ready = Wait-Ready $main
    Start-Sleep -Milliseconds 40
    $afterCancel = [System.IO.File]::ReadAllText($bookmarksPath)
    $checks.Add(@{ Name = "clicking Cancel closes the dialog without changing bookmarks"; Ok = ($ready -and ($afterCancel -eq $saved)) })

    # 3. Enter saves the second bookmark (title edit has focus).
    $dlg = Open-Edit $main 1
    if ($dlg -eq [IntPtr]::Zero) { throw "dialog did not open for second bookmark" }
    $titleEdit = [BookmarkNative]::GetDlgItem($dlg, 11)
    $null = [BookmarkNative]::SendMessage($titleEdit, 0x000C, [IntPtr]::Zero, "Second Edited")
    $null = [BookmarkNative]::PostMessage($dlg, 0x0100, [IntPtr]0x0D, [IntPtr]::Zero) # WM_KEYDOWN VK_RETURN
    $ready = Wait-Ready $main
    $afterEnter = [System.IO.File]::ReadAllText($bookmarksPath)
    $log = Read-AliceLog (Join-Path $data "app.log")
    $checks.Add(@{ Name = "Enter saves and keeps the first bookmark unchanged"; Ok = ($ready -and ($afterEnter -match "https://second\.example/`tSecond Edited`n") -and ($afterEnter -match "https://example\.org/docs`tExample Docs`n") -and ($log -match "bookmark edited . https://second\.example/")) })

    # 4. Clearing the title saves an unnamed bookmark and reopens with an empty title.
    $dlg = Open-Edit $main 1
    if ($dlg -eq [IntPtr]::Zero) { throw "dialog did not open to clear the title" }
    $titleEdit = [BookmarkNative]::GetDlgItem($dlg, 11)
    $urlEdit = [BookmarkNative]::GetDlgItem($dlg, 12)
    $saveButton = [BookmarkNative]::GetDlgItem($dlg, 1)
    $null = [BookmarkNative]::SendMessage($titleEdit, 0x000C, [IntPtr]::Zero, "")
    $null = [BookmarkNative]::SendMessage($saveButton, 0x00F5, [IntPtr]::Zero, [IntPtr]::Zero) # BM_CLICK
    $ready = Wait-Ready $main
    $afterEmpty = [System.IO.File]::ReadAllText($bookmarksPath)
    $checks.Add(@{ Name = "saving an empty title keeps the address and clears the name"; Ok = ($ready -and ($afterEmpty -match "https://example\.org/docs`tExample Docs`n") -and ($afterEmpty -match "https://second\.example/`t`n")) })
    $dlg = Open-Edit $main 1
    if ($dlg -eq [IntPtr]::Zero) { throw "dialog did not reopen after saving an empty title" }
    $titleEdit = [BookmarkNative]::GetDlgItem($dlg, 11)
    $urlEdit = [BookmarkNative]::GetDlgItem($dlg, 12)
    $cancelButton = [BookmarkNative]::GetDlgItem($dlg, 2)
    $emptyTitle = [BookmarkNative]::Text($titleEdit)
    $emptyUrl = [BookmarkNative]::Text($urlEdit)
    $null = [BookmarkNative]::SendMessage($cancelButton, 0x00F5, [IntPtr]::Zero, [IntPtr]::Zero)
    $ready = Wait-Ready $main
    $checks.Add(@{ Name = "reopening an unnamed bookmark shows an empty title and the same address"; Ok = ($ready -and ($emptyTitle -eq "") -and ($emptyUrl -eq "https://second.example/")) })

    foreach ($check in $checks) {
        if ($check.Ok) { Write-Output ("PASS  " + $check.Name) }
        else { Write-Output ("FAIL  " + $check.Name); $failed = $true }
    }
    Write-Output ("info  bookmarks.tsv: " + ($afterEmpty -replace "`n", " | "))
    if (-not $failed) { Write-Output "all bookmark dialog edit, save and cancel checks passed" }
}
catch {
    Write-Output ("FAIL  proof error: " + $_.Exception.Message)
    Write-Output ("log: " + (Read-AliceLog (Join-Path $data "app.log")))
    $failed = $true
}
finally {
    if ($app -and -not $app.HasExited) { Stop-Process -Id $app.Id -Force -ErrorAction SilentlyContinue }
    Stop-AliceHttpServer $server
    if ($null -eq $oldDataDir) { Remove-Item Env:ALICE_DATA_DIR -ErrorAction SilentlyContinue } else { $env:ALICE_DATA_DIR = $oldDataDir }
    if ($null -eq $oldNoUpdate) { Remove-Item Env:ALICE_NO_UPDATE -ErrorAction SilentlyContinue } else { $env:ALICE_NO_UPDATE = $oldNoUpdate }
    if ($null -eq $oldTrace) { Remove-Item Env:ALICE_TRACE -ErrorAction SilentlyContinue } else { $env:ALICE_TRACE = $oldTrace }
    for ($i = 0; $i -lt 15 -and (Test-Path $data); $i++) {
        Remove-Item -Recurse -Force $data -ErrorAction SilentlyContinue
        if (Test-Path $data) { Start-Sleep -Milliseconds 200 }
    }
}
if ($failed) { exit 1 }
exit 0
