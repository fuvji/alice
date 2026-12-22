# Build and stage Alice's Windows downloads under dist/.
#
# Produces:
#   dist\Alice-Setup.exe      per-user Inno Setup installer (needs ISCC.exe)
#   dist\Alice-Portable.exe   single-file native app
#   dist\Alice-Portable.zip   app + CLI + icon + licence + README
#   dist\alice-cli.exe        audit / self-check CLI
#   dist\SHA256SUMS.txt       checksums for the release files
#
# Run after `scripts/build.sh release`, or let the script build unless
# -SkipBuild is passed. On a machine without Inno Setup use -NoInstaller.
param(
    [switch]$SkipBuild,
    [switch]$NoInstaller
)
$ErrorActionPreference = "Stop"

$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

if (-not $SkipBuild) {
    & bash (Join-Path $root "scripts/build.sh") release
    if ($LASTEXITCODE -ne 0) { throw "release build failed" }
}

$appExe = Join-Path $root "target\release\alice-app.exe"
$cliExe = Join-Path $root "target\release\alice.exe"
$icon = Join-Path $root "runtime\alice.ico"
foreach ($file in @($appExe, $cliExe, $icon)) {
    if (-not (Test-Path $file)) {
        throw "missing build output: $file (run scripts/build.sh release first)"
    }
}

# Sign the app and CLI before they are copied, zipped or packed by Inno Setup.
# With no signing secrets configured the script prints a notice and does nothing.
& (Join-Path $root "scripts\sign.ps1") -Files @($appExe, $cliExe)
if ($LASTEXITCODE -ne 0) { throw "code signing failed for app or CLI" }

$dist = Join-Path $root "dist"
New-Item -ItemType Directory -Force -Path $dist | Out-Null

Copy-Item $appExe (Join-Path $dist "Alice-Portable.exe") -Force
Copy-Item $cliExe (Join-Path $dist "alice-cli.exe") -Force

$stage = Join-Path $dist "portable-stage"
if (Test-Path $stage) { Remove-Item -Recurse -Force $stage }
New-Item -ItemType Directory -Force -Path $stage | Out-Null
Copy-Item $appExe (Join-Path $stage "Alice.exe") -Force
Copy-Item $cliExe (Join-Path $stage "alice-cli.exe") -Force
Copy-Item $icon (Join-Path $stage "alice.ico") -Force
Copy-Item (Join-Path $root "LICENSE") (Join-Path $stage "LICENSE") -Force
Copy-Item (Join-Path $root "README.md") (Join-Path $stage "README.md") -Force
$zip = Join-Path $dist "Alice-Portable.zip"
Compress-Archive -Path (Join-Path $stage "*") -DestinationPath $zip -Force
Remove-Item -Recurse -Force $stage

$setup = Join-Path $dist "Alice-Setup.exe"
if ($NoInstaller) {
    # Never leave a stale installer beside checksums that do not cover it.
    if (Test-Path $setup) { Remove-Item -Force $setup }
} else {
    $iscc = $null
    if ($env:ISCC -and (Test-Path $env:ISCC)) {
        $iscc = $env:ISCC
    }
    foreach ($candidate in @(
        "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe",
        "$env:ProgramFiles\Inno Setup 6\ISCC.exe",
        "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe"
    )) {
        if (-not $iscc -and $candidate -and (Test-Path $candidate)) { $iscc = $candidate }
    }
    if (-not $iscc) {
        throw "Inno Setup 6 (ISCC.exe) was not found. Install it or rerun with -NoInstaller."
    }
    $version = $null
    $cargo = Join-Path $root "Cargo.toml"
    if (Test-Path $cargo) {
        $match = Select-String -Path $cargo -Pattern '^version\s*=\s*"([^"]+)"' | Select-Object -First 1
        if ($match) { $version = $match.Matches[0].Groups[1].Value }
    }
    if (-not $version) { throw "could not read the workspace version from Cargo.toml" }
    & $iscc "/DMyAppVersion=$version" (Join-Path $root "installer\alice.iss")
    if ($LASTEXITCODE -ne 0) { throw "Inno Setup failed with exit code $LASTEXITCODE" }
    if (-not (Test-Path $setup)) { throw "installer was not produced: $setup" }
    # Sign the setup after ISCC builds it and before checksums are written.
    & (Join-Path $root "scripts\sign.ps1") -Files @($setup)
    if ($LASTEXITCODE -ne 0) { throw "code signing failed for the setup" }
}

$releaseFiles = @("Alice-Portable.exe", "Alice-Portable.zip", "alice-cli.exe")
if (Test-Path $setup) { $releaseFiles = @("Alice-Setup.exe") + $releaseFiles }
$lines = @()
foreach ($name in $releaseFiles) {
    $path = Join-Path $dist $name
    $hash = (Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash.ToLowerInvariant()
    $lines += "$hash  $name"
}
# Write LF line endings so `sha256sum -c` works on every platform, not only Windows.
[System.IO.File]::WriteAllText(
    (Join-Path $dist "SHA256SUMS.txt"),
    (($lines -join "`n") + "`n"),
    (New-Object System.Text.ASCIIEncoding)
)

Write-Output "packaged downloads in $dist"
Get-ChildItem -LiteralPath $dist -File |
    Where-Object { $_.Name -in ($releaseFiles + "SHA256SUMS.txt") } |
    Sort-Object Name |
    ForEach-Object { Write-Output ("  {0,-22} {1,10:N0} bytes" -f $_.Name, $_.Length) }
