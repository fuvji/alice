# Capture the website preview screenshots from the real Alice window.
#
# The script runs the release app in an isolated profile and download folder,
# sizes the client area to 1280 x 800, opens the New Tab, Settings, Bookmarks,
# a local "Field Notes" fixture (with the rounded link context menu open), a
# local "Aurora Study" picture page (with the rounded image context menu open),
# the downloads panel and the main menu, and saves one PNG per slide into
# site/previews/. Nothing outside the temp folders and site/previews/ changes.
# Needs an interactive Windows desktop. The app starts with --menu-check, which
# skips the single-instance guard, so the capture runs in its own profile while
# the user's own Alice window stays open untouched. The fixture is served on
# port 80 as http://localhost/... when port 80 is free (a clean address bar);
# otherwise it falls back to an ephemeral port.
$ErrorActionPreference = "Stop"

$root = Split-Path -Parent $PSScriptRoot
$exe = Join-Path $root "target\release\alice-app.exe"
if (-not (Test-Path $exe)) {
    throw "build the app first: cargo build --release -p alice-app"
}
. (Join-Path $PSScriptRoot "lib\http-server.ps1")
Add-Type -AssemblyName System.Drawing
Add-Type -TypeDefinition @'
using System;
using System.Text;
using System.Runtime.InteropServices;
public static class PreviewNative {
    public delegate bool EnumProc(IntPtr h, IntPtr l);
    [StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left, Top, Right, Bottom; }
    [StructLayout(LayoutKind.Sequential)] public struct POINT { public int X, Y; }
    [DllImport("user32.dll")] static extern bool EnumWindows(EnumProc cb, IntPtr l);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetClassName(IntPtr hwnd, StringBuilder text, int max);
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint pid);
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
    [DllImport("user32.dll")] public static extern bool GetClientRect(IntPtr h, out RECT r);
    [DllImport("user32.dll")] public static extern bool ClientToScreen(IntPtr h, ref POINT p);
    [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr h, IntPtr after, int x, int y, int cx, int cy, uint flags);
    [DllImport("user32.dll")] public static extern bool AdjustWindowRectEx(ref RECT r, uint style, bool menu, uint exstyle);
    [DllImport("user32.dll", EntryPoint = "GetWindowLongPtrW")] public static extern IntPtr GetWindowLongPtr(IntPtr h, int index);
    [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int cmd);
    [DllImport("user32.dll")] public static extern bool ShowWindowAsync(IntPtr h, int cmd);
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] public static extern bool BringWindowToTop(IntPtr h);
    [DllImport("user32.dll")] public static extern bool AttachThreadInput(uint a, uint b, bool attach);
    [DllImport("kernel32.dll")] public static extern uint GetCurrentThreadId();
    [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint msg, IntPtr w, IntPtr l);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr SendMessage(IntPtr h, uint msg, IntPtr w, string l);
    [DllImport("user32.dll")] public static extern IntPtr GetDlgItem(IntPtr parent, int id);
    [DllImport("user32.dll")] public static extern bool IsWindow(IntPtr h);
    [DllImport("user32.dll")] public static extern uint GetDpiForWindow(IntPtr h);
    [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
    [DllImport("user32.dll")] public static extern void mouse_event(uint flags, uint dx, uint dy, uint data, UIntPtr extra);
    [DllImport("user32.dll")] public static extern void keybd_event(byte vk, byte scan, uint flags, UIntPtr extra);
}
'@

$width = 1280
$height = 800
$outDir = Join-Path $root "site\previews"
New-Item -ItemType Directory -Force -Path $outDir | Out-Null

$journalHtml = @'
<!doctype html><html lang="en"><head><meta charset="utf-8"><meta name="color-scheme" content="dark"><title>Field Notes</title><style>
html{color-scheme:dark}
body{margin:0;min-height:100vh;background:radial-gradient(860px 520px at 16% -12%,#202a46 0,#12141b 58%,#0f1116 100%);color:#f2f4f9;font-family:'Segoe UI Variable Display','Segoe UI',system-ui;font-weight:100;line-height:1.6}
main{max-width:1000px;margin:0 auto;padding:54px 48px 0;display:grid;grid-template-columns:1.08fr .92fr;gap:52px;align-items:center}
.kicker{display:flex;align-items:center;gap:12px;font-size:11px;letter-spacing:.24em;text-transform:uppercase;color:#8e96ab}
.kicker i{display:block;width:22px;height:1px;background:#8b96ff}
h1{font-size:47px;font-weight:100;letter-spacing:-.035em;line-height:1.06;margin:18px 0 16px}
.lede{font-size:16.5px;color:#b3bac9;margin:0 0 22px}
.byline{display:flex;align-items:center;gap:10px;color:#8e96ab;font-size:12.5px;margin-bottom:28px}
.avatar{width:26px;height:26px;border-radius:50%;background:linear-gradient(140deg,#b3bcff,#5563d8);box-shadow:0 6px 16px -8px rgba(110,124,255,.8)}
.cta-row{display:flex;align-items:center;gap:14px}
a.cta{display:inline-flex;align-items:center;justify-content:center;height:42px;padding:0 24px;border-radius:999px;background:#8b96ff;color:#0d0e13;font-size:14px;text-decoration:none;box-shadow:0 18px 40px -22px rgba(120,132,255,.9),inset 0 1px 0 rgba(255,255,255,.35)}
.cta-row small{color:#8e96ab;font-size:12.5px}
.cover{position:relative;height:352px;border-radius:28px;border:1px solid rgba(255,255,255,.08);background:radial-gradient(360px 240px at 26% 28%,rgba(154,166,255,.85) 0,rgba(60,74,160,.55) 40%,rgba(15,18,30,.2) 78%),linear-gradient(135deg,#1d2440,#0f1220);overflow:hidden;box-shadow:0 40px 80px -46px rgba(0,0,0,.95)}
.cover::after{content:"";position:absolute;right:34px;top:34px;width:150px;height:150px;border-radius:50%;border:1px solid rgba(255,255,255,.22);background:radial-gradient(circle at 36% 32%,rgba(255,255,255,.5),rgba(255,255,255,0) 62%)}
.cover span{position:absolute;left:28px;bottom:24px;font-size:12px;letter-spacing:.16em;text-transform:uppercase;color:rgba(255,255,255,.82)}
</style></head><body><main>
<div>
<div class="kicker"><i></i>Field notes &middot; Issue 12</div>
<h1>The quiet web,<br>kept close.</h1>
<p class="lede">A slower read on the tools we open every day: what they ask of us, what they send, and what a browser can leave behind.</p>
<div class="byline"><span class="avatar"></span><span>Mara Lin &middot; 6 min read &middot; December 2026</span></div>
<div class="cta-row"><a class="cta" id="continue" href="/essay">Read the full essay</a><small>8 pages &middot; no sign-up</small></div>
</div>
<div class="cover"><span>On attention, and the small machines</span></div>
</main></body></html>
'@

$essayHtml = @'
<!doctype html><html lang="en"><head><meta charset="utf-8"><meta name="color-scheme" content="dark"><title>The quiet web - Field Notes</title><style>
html{color-scheme:dark}body{margin:0;background:#0f1116;color:#f2f4f9;font-family:'Segoe UI',system-ui;font-weight:100;line-height:1.65}
main{max-width:680px;margin:0 auto;padding:56px 32px}h1{font-size:38px;font-weight:100;letter-spacing:-.03em;margin:0 0 18px}p{color:#b3bac9;font-size:15.5px}
</style></head><body><main><h1>The quiet web, kept close.</h1>
<p>Most browsers treat the open web as a place to sell. Alice treats it as a document. Every request is upgraded, stripped and judged against a host list before a socket opens, and a tab you cannot see is a tab that rests quietly.</p>
<p>This essay looks at the small choices that make that possible: compiled filter rules that load in under a millisecond, a context menu with real rounded corners, and a download flow that never asks where to put the file.</p>
</main></body></html>
'@

$photoHtml = @'
<!doctype html><html lang="en"><head><meta charset="utf-8"><meta name="color-scheme" content="dark"><title>Aurora Study</title><style>
html{color-scheme:dark}
body{margin:0;min-height:100vh;background:radial-gradient(900px 560px at 18% -10%,#232c4c 0,#11131a 60%,#0d0f14 100%);color:#f2f4f9;font-family:'Segoe UI Variable Display','Segoe UI',system-ui;font-weight:100;line-height:1.5}
main{max-width:1060px;margin:0 auto;padding:34px 44px 0}
.top{display:flex;align-items:baseline;justify-content:space-between;margin-bottom:18px}
.kicker{font-size:11px;letter-spacing:.24em;text-transform:uppercase;color:#8e96ab}
h1{font-size:26px;font-weight:100;letter-spacing:-.02em;margin:0}
figure{margin:0;border-radius:26px;overflow:hidden;border:1px solid rgba(255,255,255,.09);box-shadow:0 40px 80px -40px rgba(0,0,0,.95)}
figure img{display:block;width:100%;height:auto}
figcaption{display:flex;justify-content:space-between;gap:18px;margin-top:12px;color:#8e96ab;font-size:12.5px}
</style></head><body><main>
<div class="top"><div class="kicker">Aurora Study &middot; Plate 04</div><h1>Northern light, kept still.</h1></div>
<figure><img src="/art/aurora.svg" width="960" height="430" alt="Aurora Study"></figure>
<figcaption><span>Right-click the picture: save it, copy its address or set it as your wallpaper.</span><span>Alice preview &middot; 960 &times; 430</span></figcaption>
</main></body></html>
'@

$auroraSvg = @'
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 960 430" width="960" height="430">
<defs>
<linearGradient id="sky" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#070a18"/><stop offset=".55" stop-color="#0f1c3a"/><stop offset="1" stop-color="#16294f"/></linearGradient>
<linearGradient id="g1" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="#7de0c0" stop-opacity="0"/><stop offset=".45" stop-color="#7de0c0" stop-opacity=".85"/><stop offset="1" stop-color="#8b96ff" stop-opacity="0"/></linearGradient>
<linearGradient id="g2" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="#8b96ff" stop-opacity="0"/><stop offset=".5" stop-color="#a78bfa" stop-opacity=".7"/><stop offset="1" stop-color="#7de0c0" stop-opacity="0"/></linearGradient>
<linearGradient id="g3" x1="0" y1="0" x2="1" y2="0"><stop offset="0" stop-color="#7de0c0" stop-opacity="0"/><stop offset=".5" stop-color="#b7f5df" stop-opacity=".8"/><stop offset="1" stop-color="#8b96ff" stop-opacity="0"/></linearGradient>
<linearGradient id="hill" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#141c34"/><stop offset="1" stop-color="#080b16"/></linearGradient>
<linearGradient id="hill2" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#0d1428"/><stop offset="1" stop-color="#05070f"/></linearGradient>
<linearGradient id="lake" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#1b2c52" stop-opacity=".9"/><stop offset="1" stop-color="#0a1122" stop-opacity=".95"/></linearGradient>
<radialGradient id="glow" cx=".5" cy=".5" r=".5"><stop offset="0" stop-color="#7de0c0" stop-opacity=".32"/><stop offset="1" stop-color="#7de0c0" stop-opacity="0"/></radialGradient>
<filter id="soft" x="-20%" y="-20%" width="140%" height="140%"><feGaussianBlur stdDeviation="14"/></filter>
<filter id="line" x="-20%" y="-20%" width="140%" height="140%"><feGaussianBlur stdDeviation="3"/></filter>
</defs>
<rect width="960" height="430" fill="url(#sky)"/>
<g fill="#fff"><circle cx="70" cy="48" r="1.2" opacity=".8"/><circle cx="132" cy="96" r="1" opacity=".55"/><circle cx="210" cy="34" r="1.1" opacity=".7"/><circle cx="286" cy="72" r=".9" opacity=".5"/><circle cx="352" cy="28" r="1.3" opacity=".8"/><circle cx="430" cy="64" r="1" opacity=".55"/><circle cx="498" cy="30" r="1.1" opacity=".7"/><circle cx="564" cy="82" r=".9" opacity=".5"/><circle cx="640" cy="40" r="1.2" opacity=".8"/><circle cx="712" cy="70" r="1" opacity=".55"/><circle cx="790" cy="32" r="1.1" opacity=".7"/><circle cx="858" cy="88" r=".9" opacity=".5"/><circle cx="912" cy="46" r="1.2" opacity=".75"/><circle cx="40" cy="120" r=".9" opacity=".5"/><circle cx="904" cy="128" r="1" opacity=".55"/><circle cx="606" cy="124" r=".8" opacity=".45"/><circle cx="168" cy="150" r=".8" opacity=".4"/></g>
<ellipse cx="480" cy="220" rx="440" ry="160" fill="url(#glow)"/>
<g filter="url(#soft)" fill="none" stroke-linecap="round">
<path d="M-20 190 C 140 70, 300 230, 470 120 S 760 150, 990 60" stroke="url(#g1)" stroke-width="46" opacity=".8"/>
<path d="M-20 250 C 180 150, 360 270, 560 170 S 820 190, 990 120" stroke="url(#g2)" stroke-width="34" opacity=".7"/>
<path d="M60 120 C 220 40, 380 170, 560 70 S 800 80, 960 10" stroke="url(#g3)" stroke-width="20" opacity=".55"/>
</g>
<g filter="url(#line)" fill="none" stroke-linecap="round">
<path d="M-20 184 C 140 66, 300 226, 470 116 S 760 146, 990 56" stroke="url(#g1)" stroke-width="6" opacity=".9"/>
<path d="M120 140 C 260 70, 420 190, 600 100 S 820 110, 960 40" stroke="url(#g3)" stroke-width="4" opacity=".8"/>
</g>
<path d="M0 320 L90 268 L150 296 L232 236 L310 300 L392 262 L460 304 L548 246 L632 300 L710 266 L790 312 L872 256 L960 310 L960 430 L0 430 Z" fill="url(#hill)"/>
<path d="M0 356 L120 318 L210 342 L300 306 L390 346 L500 318 L600 350 L690 324 L800 352 L900 322 L960 344 L960 430 L0 430 Z" fill="url(#hill2)"/>
<rect y="360" width="960" height="70" fill="url(#lake)"/>
<g filter="url(#line)" fill="none" stroke-linecap="round" opacity=".55">
<path d="M180 384 C 300 376, 420 392, 540 384" stroke="#7de0c0" stroke-width="4"/>
<path d="M420 402 C 540 396, 660 410, 780 402" stroke="#8b96ff" stroke-width="4"/>
<path d="M250 414 C 350 410, 450 420, 560 414" stroke="#7de0c0" stroke-width="3" opacity=".8"/>
</g>
<g fill="#060913"><polygon points="84,362 98,322 112,362"/><polygon points="82,388 98,342 114,388"/><polygon points="130,372 142,340 154,372"/><polygon points="128,394 142,356 156,394"/><polygon points="846,364 860,326 874,364"/><polygon points="844,390 860,344 876,390"/><polygon points="800,376 812,346 824,376"/><polygon points="798,396 812,360 826,396"/></g>
<g fill="#04060d"><rect x="96" y="386" width="4" height="44"/><rect x="140" y="392" width="4" height="38"/><rect x="858" y="388" width="4" height="42"/><rect x="810" y="394" width="4" height="36"/></g>
</svg>
'@

$pages = @{ "/journal" = $journalHtml; "/essay" = $essayHtml; "/photo" = $photoHtml }
$images = @{ "/art/aurora.svg" = $auroraSvg }
$files = @{
    "/files/field-notes.pdf" = @{ Name = "field-notes.pdf"; Type = "application/pdf"; Body = [System.Text.Encoding]::ASCII.GetBytes("%PDF-1.4`n% Alice field notes preview`n") }
    "/files/aurora-theme.json" = @{ Name = "aurora-theme.json"; Type = "application/json"; Body = [System.Text.Encoding]::UTF8.GetBytes("{`"name`":`"Aurora`",`"accent`":`"#8b96ff`"}`n") }
    "/files/session-notes.txt" = @{ Name = "session-notes.txt"; Type = "text/plain"; Body = [System.Text.Encoding]::UTF8.GetBytes("Alice preview notes`n") }
}

$server = $null
try { $server = Start-AliceHttpServer -Port 80 } catch { $server = $null }
if ($null -eq $server) { $server = Start-AliceHttpServer }
$port = $server.Port
$base = if ($port -eq 80) { "http://localhost" } else { "http://localhost:$port" }
$script:hits = @{}
$handler = {
    param($request)
    $path = $request.Path
    $script:hits[$path] = [int]$script:hits[$path] + 1
    if ($pages.ContainsKey($path)) {
        Send-AliceHttpResponse -Request $request -ContentType "text/html; charset=utf-8" -Body $pages[$path]
    } elseif ($images.ContainsKey($path)) {
        Send-AliceHttpResponse -Request $request -ContentType "image/svg+xml" -Body $images[$path]
    } elseif ($files.ContainsKey($path)) {
        $entry = $files[$path]
        $body = $entry.Body
        $head = "HTTP/1.1 200 OK`r`nContent-Type: $($entry.Type)`r`nContent-Disposition: attachment; filename=`"$($entry.Name)`"`r`nContent-Length: $($body.Length)`r`nCache-Control: no-store`r`nConnection: close`r`n`r`n"
        $bytes = [System.Text.Encoding]::ASCII.GetBytes($head)
        $stream = $request.Stream
        try {
            $stream.Write($bytes, 0, $bytes.Length)
            $stream.Write($body, 0, $body.Length)
            $stream.Flush()
        } catch { }
    } else {
        Send-AliceHttpResponse -Request $request -Status "404 Not Found"
    }
}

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

function Pump([int]$Milliseconds) {
    $until = [DateTime]::UtcNow.AddMilliseconds($Milliseconds)
    while ([DateTime]::UtcNow -lt $until) {
        if ($server.Listener.Pending()) { Receive-AliceHttpRequest -Server $server -Handler $handler }
        Start-Sleep -Milliseconds 15
    }
}

function Wait-Log([string]$Path, [string]$Pattern, [int]$Count = 1, [int]$Milliseconds = 12000) {
    $until = [DateTime]::UtcNow.AddMilliseconds($Milliseconds)
    while ([DateTime]::UtcNow -lt $until) {
        if ($server.Listener.Pending()) { Receive-AliceHttpRequest -Server $server -Handler $handler }
        $text = Read-Log $Path
        if ($text -and [regex]::Matches($text, $Pattern).Count -ge $Count) { return $true }
        Start-Sleep -Milliseconds 20
    }
    return $false
}

function Wait-Hit([string]$Path, [int]$Count = 1, [int]$Milliseconds = 12000) {
    $until = [DateTime]::UtcNow.AddMilliseconds($Milliseconds)
    while ([DateTime]::UtcNow -lt $until) {
        if ($server.Listener.Pending()) { Receive-AliceHttpRequest -Server $server -Handler $handler }
        if ([int]$script:hits[$Path] -ge $Count) { return $true }
        Start-Sleep -Milliseconds 20
    }
    return $false
}

function Wait-Window([string]$Class, [int]$ProcessId, [int]$Milliseconds = 4000) {
    $until = [DateTime]::UtcNow.AddMilliseconds($Milliseconds)
    while ([DateTime]::UtcNow -lt $until) {
        $found = [PreviewNative]::FindForProcess($Class, $ProcessId)
        if ($found -ne [IntPtr]::Zero) { return $found }
        Start-Sleep -Milliseconds 25
    }
    return [IntPtr]::Zero
}

function Focus-Main([IntPtr]$Main) {
    $null = [PreviewNative]::ShowWindowAsync($Main, 9)
    Start-Sleep -Milliseconds 60
    for ($i = 0; $i -lt 80; $i++) {
        if ([PreviewNative]::GetForegroundWindow() -eq $Main) { return $true }
        $fg = [PreviewNative]::GetForegroundWindow()
        $fgPid = [uint32]0
        $fgThread = [PreviewNative]::GetWindowThreadProcessId($fg, [ref]$fgPid)
        $cur = [PreviewNative]::GetCurrentThreadId()
        $attached = $false
        if ($fgThread -ne 0 -and $fgThread -ne $cur) {
            $attached = [PreviewNative]::AttachThreadInput($cur, $fgThread, $true)
        }
        $null = [PreviewNative]::BringWindowToTop($Main)
        $null = [PreviewNative]::SetForegroundWindow($Main)
        if ($attached) { $null = [PreviewNative]::AttachThreadInput($cur, $fgThread, $false) }
        Start-Sleep -Milliseconds 40
    }
    return ([PreviewNative]::GetForegroundWindow() -eq $Main)
}

function Test-OurForeground([int]$ProcessId) {
    $fg = [PreviewNative]::GetForegroundWindow()
    if ($fg -eq [IntPtr]::Zero) { return $false }
    $fgPid = [uint32]0
    $null = [PreviewNative]::GetWindowThreadProcessId($fg, [ref]$fgPid)
    return ([int]$fgPid -eq $ProcessId)
}

function Set-ClientArea([IntPtr]$Main, [int]$W, [int]$H) {
    $null = [PreviewNative]::ShowWindow($Main, 9)
    Start-Sleep -Milliseconds 120
    $style = [PreviewNative]::GetWindowLongPtr($Main, -16).ToInt64()
    $r = New-Object PreviewNative+RECT
    $r.Left = 0; $r.Top = 0; $r.Right = $W; $r.Bottom = $H
    $null = [PreviewNative]::AdjustWindowRectEx([ref]$r, [uint32]$style, $false, 0)
    $ow = $r.Right - $r.Left
    $oh = $r.Bottom - $r.Top
    $null = [PreviewNative]::SetWindowPos($Main, [IntPtr]::Zero, 0, 0, $ow, $oh, 0x0044)
    Start-Sleep -Milliseconds 350
    $c = New-Object PreviewNative+RECT
    $null = [PreviewNative]::GetClientRect($Main, [ref]$c)
    $cw = $c.Right - $c.Left
    $ch = $c.Bottom - $c.Top
    if ($cw -ne $W -or $ch -ne $H) {
        $null = [PreviewNative]::SetWindowPos($Main, [IntPtr]::Zero, 0, 0, $ow + ($W - $cw), $oh + ($H - $ch), 0x0044)
        Start-Sleep -Milliseconds 300
    }
    $null = [PreviewNative]::GetClientRect($Main, [ref]$c)
    return (($c.Right - $c.Left) -eq $W -and ($c.Bottom - $c.Top) -eq $H)
}

function Save-ClientShot([IntPtr]$Main, [string]$Name) {
    $path = Join-Path $outDir $Name
    $r = New-Object PreviewNative+RECT
    if (-not [PreviewNative]::GetClientRect($Main, [ref]$r)) { throw "GetClientRect failed" }
    $p = New-Object PreviewNative+POINT
    $p.X = 0; $p.Y = 0
    if (-not [PreviewNative]::ClientToScreen($Main, [ref]$p)) { throw "ClientToScreen failed" }
    $w = $r.Right - $r.Left
    $h = $r.Bottom - $r.Top
    $bmp = New-Object System.Drawing.Bitmap($w, $h, [System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $g.CopyFromScreen($p.X, $p.Y, 0, 0, (New-Object System.Drawing.Size($w, $h)), [System.Drawing.CopyPixelOperation]::SourceCopy)
    $g.Dispose()
    $bmp.Save($path, [System.Drawing.Imaging.ImageFormat]::Png)
    $bmp.Dispose()
    Write-Output ("saved {0} ({1}x{2}, {3} bytes)" -f $Name, $w, $h, (Get-Item -LiteralPath $path).Length)
}

function Click-Client([IntPtr]$Main, [int]$X, [int]$Y, [switch]$Right) {
    $p = New-Object PreviewNative+POINT
    $p.X = $X; $p.Y = $Y
    $null = [PreviewNative]::ClientToScreen($Main, [ref]$p)
    $null = [PreviewNative]::SetCursorPos($p.X, $p.Y)
    Start-Sleep -Milliseconds 90
    if ($Right) {
        [PreviewNative]::mouse_event(0x0008, 0, 0, 0, [UIntPtr]::Zero)
        Start-Sleep -Milliseconds 45
        [PreviewNative]::mouse_event(0x0010, 0, 0, 0, [UIntPtr]::Zero)
    } else {
        [PreviewNative]::mouse_event(0x0002, 0, 0, 0, [UIntPtr]::Zero)
        Start-Sleep -Milliseconds 45
        [PreviewNative]::mouse_event(0x0004, 0, 0, 0, [UIntPtr]::Zero)
    }
    Start-Sleep -Milliseconds 120
}

function Park-Cursor {
    # Keep the pointer off the window so hover fills do not show.
    $null = [PreviewNative]::SetCursorPos(1880, 980)
    Start-Sleep -Milliseconds 120
}

function Tap-Escape {
    [PreviewNative]::keybd_event(0x1B, 0, 0, [UIntPtr]::Zero)
    Start-Sleep -Milliseconds 35
    [PreviewNative]::keybd_event(0x1B, 0, 2, [UIntPtr]::Zero)
    Start-Sleep -Milliseconds 180
}

function Set-Address([IntPtr]$Main, [string]$Text) {
    # Click the address field like a user does, so the edit really owns the
    # keyboard focus before the URL is set and Enter is pressed.
    Click-Client $Main 150 18
    Start-Sleep -Milliseconds 80
    $edit = [PreviewNative]::GetDlgItem($Main, 4)
    if ($edit -eq [IntPtr]::Zero) { throw "address edit not found" }
    $null = [PreviewNative]::SendMessage($edit, 0x000C, [IntPtr]::Zero, $Text)
    Start-Sleep -Milliseconds 70
    # Post Enter straight to the address edit (WM_KEYDOWN, VK_RETURN): the
    # click gives it focus for a person, and the posted key reaches the same
    # navigate_from_edit path even when another window takes the foreground
    # during a long capture.
    $null = [PreviewNative]::PostMessage($edit, 0x0100, [IntPtr]0x0D, [IntPtr]::Zero)
    Start-Sleep -Milliseconds 90
}

function Ensure-Client([IntPtr]$Main) {
    # A person on the desktop can maximize or snap the capture window between
    # steps; put the client area back to the preview size before every click
    # and shot so coordinates and the saved 1280 x 800 frames stay valid.
    $r = New-Object PreviewNative+RECT
    if ([PreviewNative]::GetClientRect($Main, [ref]$r) -and (($r.Right - $r.Left) -ne $width -or ($r.Bottom - $r.Top) -ne $height)) {
        $null = Set-ClientArea $Main $width $height
        Pump 250
    }
}

function Test-ClientSize([IntPtr]$Main) {
    $r = New-Object PreviewNative+RECT
    return ([PreviewNative]::GetClientRect($Main, [ref]$r) -and (($r.Right - $r.Left) -eq $width) -and (($r.Bottom - $r.Top) -eq $height))
}

function Take([IntPtr]$Main, [int]$ProcessId, [string]$Name) {
    for ($attempt = 0; $attempt -lt 8; $attempt++) {
        Ensure-Client $Main
        Park-Cursor
        if (-not (Focus-Main $Main)) { Start-Sleep -Milliseconds 200; continue }
        Pump 350
        if ((Test-ClientSize $Main) -and (Test-OurForeground $ProcessId)) {
            Save-ClientShot $Main $Name
            return
        }
    }
    throw "another window took the foreground before $Name"
}

# Open one owned popup with a real click and save the frame. A person on the
# desktop can resize or activate the capture window at any moment, so every
# attempt re-checks the client size and foreground right before saving and
# retries from a clean click when something moved.
function Capture-Popup([IntPtr]$Main, [int]$ProcessId, [int]$X, [int]$Y, [string]$Class, [string]$Name, [string]$Label, [switch]$Right, [string]$LogPattern = "") {
    for ($attempt = 0; $attempt -lt 8; $attempt++) {
        Ensure-Client $Main
        if (-not (Focus-Main $Main)) { Start-Sleep -Milliseconds 200; continue }
        Ensure-Client $Main
        if (-not (Test-ClientSize $Main)) { continue }
        Park-Cursor
        Start-Sleep -Milliseconds 150
        if (-not (Test-ClientSize $Main) -or [PreviewNative]::GetForegroundWindow() -ne $Main) { continue }
        Click-Client $Main $X $Y -Right:$Right
        $popup = Wait-Window $Class $ProcessId 2000
        if ($popup -eq [IntPtr]::Zero) { continue }
        Pump 250
        if ($LogPattern -ne "") {
            if (-not (Wait-Log $logPath $LogPattern 1 1500)) {
                Tap-Escape
                Start-Sleep -Milliseconds 200
                continue
            }
        }
        Park-Cursor
        if ((Test-ClientSize $Main) -and (Test-OurForeground $ProcessId)) {
            Save-ClientShot $Main $Name
            return
        }
        Tap-Escape
        Start-Sleep -Milliseconds 250
    }
    throw "$Label did not capture at ${width}x${height}"
}

$data = Join-Path $env:TEMP ("alice-preview-data-" + [guid]::NewGuid().ToString("N"))
$downloads = Join-Path $env:TEMP ("alice-preview-out-" + [guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Path $data, $downloads | Out-Null
$bookmarksPath = Join-Path $data "bookmarks.tsv"
$bookmarkText = "https://github.com/fuvji/alice`tGitHub`nhttps://duckduckgo.com/`tDuckDuckGo`nhttps://en.wikipedia.org/`tWikipedia`n"
[System.IO.File]::WriteAllText($bookmarksPath, $bookmarkText, (New-Object System.Text.UTF8Encoding($false)))
$logPath = Join-Path $data "app.log"

$saved = @("ALICE_DATA_DIR", "ALICE_DOWNLOAD_DIR", "ALICE_TRACE", "ALICE_NO_UPDATE", "ALICE_NO_REST")
$oldEnv = @{}
foreach ($name in $saved) { $oldEnv[$name] = [Environment]::GetEnvironmentVariable($name) }
$env:ALICE_DATA_DIR = $data
$env:ALICE_DOWNLOAD_DIR = $downloads
$env:ALICE_TRACE = "1"
$env:ALICE_NO_UPDATE = "1"
$env:ALICE_NO_REST = "1"

$app = $null
$main = [IntPtr]::Zero
$completed = $false
try {
    $app = Start-Process -FilePath $exe -ArgumentList @("--menu-check") -PassThru
    $until = [DateTime]::UtcNow.AddSeconds(25)
    while ([DateTime]::UtcNow -lt $until) {
        if ($server.Listener.Pending()) { Receive-AliceHttpRequest -Server $server -Handler $handler }
        $main = [PreviewNative]::FindForProcess("AliceNativeWindow", $app.Id)
        if ($main -ne [IntPtr]::Zero) { break }
        Start-Sleep -Milliseconds 30
    }
    if ($main -eq [IntPtr]::Zero) { throw "the isolated Alice window did not appear" }
    Write-Output ("isolated Alice pid {0}, dpi {1}" -f $app.Id, [PreviewNative]::GetDpiForWindow($main))

    if (-not (Set-ClientArea $main $width $height)) { throw "could not size the client area to ${width}x${height}" }
    $null = Wait-Log $logPath "tab 1 ready" 1 8000
    Pump 3600
    if (-not (Focus-Main $main)) { throw "Alice did not come to the foreground" }
    Park-Cursor
    Pump 300
    Save-ClientShot $main "newtab.png"

    Set-Address $main "alice:settings"
    if (-not (Wait-Log $logPath "ready . alice:settings" 1 9000)) { throw "the settings page did not load" }
    Pump 900
    Take $main $app.Id "settings.png"

    Set-Address $main "alice:bookmarks"
    if (-not (Wait-Log $logPath "ready . alice:bookmarks" 1 9000)) { throw "the bookmarks page did not load" }
    Pump 900
    Take $main $app.Id "bookmarks.png"

    $journalUrl = "$base/journal"
    Set-Address $main $journalUrl
    if (-not (Wait-Hit "/journal" 1 12000)) { throw "the journal fixture did not load" }
    Pump 1000
    # The CTA pill spans client x 188..328, y 376..418; right-click its right
    # half to open the rounded link menu at the pointer.
    Capture-Popup $main $app.Id 306 398 "AliceContextWindow" "browsing.png" "the link context menu" -Right
    Tap-Escape
    Start-Sleep -Milliseconds 250

    # Aurora Study: a plain <img> with no link, so the rounded menu shows the
    # four image rows (Open image, Save image, Set as desktop wallpaper, Copy
    # image address; 233 px at 96 DPI). At the 90% page zoom the picture fills
    # client x 203..1078, y 112..504; right-click at (500, 330) is inside it.
    Set-Address $main "$base/photo"
    if (-not (Wait-Hit "/photo" 1 12000)) { throw "the photo fixture did not load" }
    $null = Wait-Hit "/art/aurora.svg" 1 8000
    Pump 1000
    Capture-Popup $main $app.Id 500 330 "AliceContextWindow" "picture.png" "the image context menu" -Right -LogPattern "context menu . shown . \d+x233"
    Tap-Escape
    Start-Sleep -Milliseconds 250

    foreach ($path in @("/files/field-notes.pdf", "/files/aurora-theme.json", "/files/session-notes.txt")) {
        $name = $files[$path].Name
        Set-Address $main ($base + $path)
        $target = Join-Path $downloads $name
        $until = [DateTime]::UtcNow.AddSeconds(15)
        while ([DateTime]::UtcNow -lt $until) {
            if ($server.Listener.Pending()) { Receive-AliceHttpRequest -Server $server -Handler $handler }
            if (Test-Path -LiteralPath $target) { break }
            Start-Sleep -Milliseconds 25
        }
        if (-not (Test-Path -LiteralPath $target)) { throw "the download $name did not save" }
        $null = Wait-Log $logPath ("download complete . " + [regex]::Escape($name)) 1 6000
        Pump 250
    }
    Set-Address $main $journalUrl
    if (-not (Wait-Hit "/journal" 2 12000)) { throw "the journal fixture did not reload" }
    Pump 1000
    # Each download opens the panel by itself, so it is normally already open
    # with the three finished files. Keep it (and its focus) when it is; on a
    # busy desktop another window can steal the foreground, so retry the
    # toolbar click (only while Alice itself owns the foreground).
    # Three finished downloads are already listed; the download button sits
    # directly left of Menu at 96 DPI (width - 51) and opens the panel.
    Capture-Popup $main $app.Id ($width - 51) 18 "AliceDownloadsWindow" "downloads.png" "the downloads panel"
    Tap-Escape
    Start-Sleep -Milliseconds 300

    # Menu sits at the right end of the bar: right padding + half a button.
    Capture-Popup $main $app.Id ($width - 20) 18 "AliceMenuWindow" "menu.png" "the main menu"
    Tap-Escape
    Start-Sleep -Milliseconds 250
    $completed = $true
    Write-Output "preview capture complete"
} finally {
    if ($null -ne $app) {
        try {
            if (-not $app.HasExited) {
                $null = [PreviewNative]::PostMessage($main, 0x0010, [IntPtr]::Zero, [IntPtr]::Zero)
                if (-not $app.WaitForExit(4000)) { Stop-Process -Id $app.Id -Force -ErrorAction SilentlyContinue }
            }
        } catch { }
    }
    Stop-AliceHttpServer $server
    foreach ($name in $saved) {
        if ($null -eq $oldEnv[$name]) { Remove-Item ("Env:" + $name) -ErrorAction SilentlyContinue }
        else { Set-Item ("Env:" + $name) $oldEnv[$name] }
    }
    $null = [PreviewNative]::SetCursorPos(960, 540)
    if ($completed) {
        Remove-Item -LiteralPath $data, $downloads -Recurse -Force -ErrorAction SilentlyContinue
    } else {
        Write-Output "kept the debug profile: $data"
        $tail = Read-Log $logPath
        if ($tail.Length -gt 1800) { $tail = $tail.Substring($tail.Length - 1800) }
        Write-Output $tail
    }
}
