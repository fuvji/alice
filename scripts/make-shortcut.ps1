# Create "Alice Browser.lnk" beside the launcher.
$ErrorActionPreference = "Stop"

$root = Split-Path -Parent $PSScriptRoot
$target = Join-Path $root "Alice Browser.cmd"
$icon = Join-Path $root "target\release\alice-app.exe"

if (-not (Test-Path $target)) {
    throw "launcher not found: $target"
}

$shell = New-Object -ComObject WScript.Shell
$shortcut = $shell.CreateShortcut((Join-Path $root "Alice Browser.lnk"))
$shortcut.TargetPath = $target
$shortcut.WorkingDirectory = $root
$shortcut.Description = "Run Alice"
if (Test-Path $icon) { $shortcut.IconLocation = $icon }
$shortcut.Save()

Write-Output "created $root\Alice Browser.lnk"
