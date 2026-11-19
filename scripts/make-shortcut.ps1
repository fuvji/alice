# Create "Alice Browser.lnk" beside the launcher.
$ErrorActionPreference = "Stop"

$root = Split-Path -Parent $PSScriptRoot
$target = Join-Path $root "Alice Browser.vbs"
$icon = Join-Path $root "runtime\alice.ico"
$wscript = Join-Path $env:WINDIR "System32\wscript.exe"

if (-not (Test-Path $target)) {
    throw "launcher not found: $target"
}

$shell = New-Object -ComObject WScript.Shell
$shortcut = $shell.CreateShortcut((Join-Path $root "Alice Browser.lnk"))
if (Test-Path $wscript) {
    $shortcut.TargetPath = $wscript
    $shortcut.Arguments = '"' + $target + '"'
} else {
    $shortcut.TargetPath = $target
}
$shortcut.WorkingDirectory = $root
$shortcut.Description = "Run Alice"
if (Test-Path $icon) { $shortcut.IconLocation = $icon }
$shortcut.Save()

Write-Output "created $root\Alice Browser.lnk"
