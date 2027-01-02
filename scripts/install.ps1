# Install Alice for the current Windows user.
#
# Copies the release build to %LOCALAPPDATA%\Alice\App, adds a Start Menu
# shortcut (so Alice appears in Start and Windows search) and registers the
# executable under App Paths (so Win+R "Alice" works). Everything is per-user;
# no administrator rights are needed.
param([switch]$NoDesktop)
$ErrorActionPreference = "Stop"

$root = Split-Path -Parent $PSScriptRoot
$exe = Join-Path $root "target\release\alice-app.exe"
$icon = Join-Path $root "runtime\alice.ico"

if (-not (Test-Path $exe)) {
    throw "build first: cargo build --release -p alice-app"
}

$appDir = Join-Path $env:LOCALAPPDATA "Alice\App"
New-Item -ItemType Directory -Force -Path $appDir | Out-Null
$installed = Join-Path $appDir "Alice.exe"
Copy-Item $exe $installed -Force
$cli = Join-Path $root "target\release\alice.exe"
if (Test-Path $cli) {
    Copy-Item $cli (Join-Path $appDir "alice-cli.exe") -Force
}
if (Test-Path $icon) {
    Copy-Item $icon (Join-Path $appDir "alice.ico") -Force
}
foreach ($doc in @("LICENSE", "README.md")) {
    $source = Join-Path $root $doc
    if (Test-Path $source) { Copy-Item $source (Join-Path $appDir $doc) -Force }
}

$programs = Join-Path $env:APPDATA "Microsoft\Windows\Start Menu\Programs"
New-Item -ItemType Directory -Force -Path $programs | Out-Null
$shortcutPath = Join-Path $programs "Alice.lnk"

$shell = New-Object -ComObject WScript.Shell
$shortcut = $shell.CreateShortcut($shortcutPath)
$shortcut.TargetPath = $installed
$shortcut.WorkingDirectory = $appDir
$shortcut.Description = "Alice - fast, quiet, private"
# Icon 0 is the icon embedded in Alice.exe, so Start, search and Explorer
# read one source and do not depend on the loose alice.ico file.
$shortcut.IconLocation = $installed + ",0"
$shortcut.Save()

# Uninstaller: same full cleanup the Inno package installs.
$uninstaller = Join-Path $root "target\release\alice-uninstall.exe"
if (Test-Path $uninstaller) {
    $installedUninstall = Join-Path $appDir "Uninstall Alice.exe"
    Copy-Item $uninstaller $installedUninstall -Force
    $uninstallLink = $shell.CreateShortcut((Join-Path $programs "Uninstall Alice.lnk"))
    $uninstallLink.TargetPath = $installedUninstall
    $uninstallLink.WorkingDirectory = $appDir
    $uninstallLink.Description = "Remove Alice and its profile data"
    $uninstallLink.IconLocation = $installed + ",0"
    $uninstallLink.Save()
}

# Desktop shortcut, so Alice starts from the desktop without a terminal.
$desktopShortcut = $null
if (-not $NoDesktop) {
    $desktop = [Environment]::GetFolderPath("Desktop")
    if ($desktop) {
        New-Item -ItemType Directory -Force -Path $desktop | Out-Null
        $desktopShortcut = Join-Path $desktop "Alice.lnk"
        $link = $shell.CreateShortcut($desktopShortcut)
        $link.TargetPath = $installed
        $link.WorkingDirectory = $appDir
        $link.Description = "Alice - fast, quiet, private"
        $link.IconLocation = $installed + ",0"
        $link.Save()
    }
}

# Remove older shortcut names so only Alice remains in Start, search and Desktop.
$oldShortcuts = @((Join-Path $programs "Alice Browser.lnk"))
$oldDesktop = [Environment]::GetFolderPath("Desktop")
if ($oldDesktop) { $oldShortcuts += Join-Path $oldDesktop "Alice Browser.lnk" }
$oldShortcuts += Join-Path $programs "Alice\Alice Browser.lnk"
$oldShortcuts += Join-Path $programs "Alice\Uninstall Alice Browser.lnk"
$oldShortcuts += Join-Path $programs "Alice Browser\Alice Browser.lnk"
$oldShortcuts += Join-Path $programs "Alice Browser\Uninstall Alice Browser.lnk"
foreach ($old in $oldShortcuts) {
    if (Test-Path -LiteralPath $old) { Remove-Item -LiteralPath $old -Force -ErrorAction SilentlyContinue }
}
foreach ($dir in @((Join-Path $programs "Alice Browser"))) {
    if (Test-Path -LiteralPath $dir) { Remove-Item -LiteralPath $dir -Force -Recurse -ErrorAction SilentlyContinue }
}

# App Paths makes the executable discoverable by Win+R, Explorer and search.
$appPaths = "HKCU:\Software\Microsoft\Windows\CurrentVersion\App Paths\Alice.exe"
New-Item -Path $appPaths -Force | Out-Null
Set-Item -Path $appPaths -Value $installed
Set-ItemProperty -Path $appPaths -Name "Path" -Value $appDir

# Warm the shell's shortcut index so Start search sees Alice immediately.
Add-Type -Namespace AliceInstall -Name ShellNotify -MemberDefinition @"
[System.Runtime.InteropServices.DllImport("shell32.dll")]
public static extern void SHChangeNotify(int eventId, int flags, System.IntPtr item1, System.IntPtr item2);
"@
[AliceInstall.ShellNotify]::SHChangeNotify(0x08000000, 0x0000, [System.IntPtr]::Zero, [System.IntPtr]::Zero)

Write-Output "installed  $installed"
Write-Output "shortcut   $shortcutPath"
if ($desktopShortcut) { Write-Output "desktop    $desktopShortcut" }
Write-Output "search     Start -> type Alice, or Win+R -> Alice"
