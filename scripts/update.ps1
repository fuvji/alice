# Update a source checkout of Alice and reinstall the per-user build.
#
# Builds from the repository rather than downloading an opaque binary, so the
# update is exactly the commit you can inspect. Run from the repository root or
# from any shortcut that calls this file.
$ErrorActionPreference = "Stop"

$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

if (-not (Test-Path (Join-Path $root ".git"))) {
    throw "not a git checkout: $root"
}

git pull --ff-only
if ($LASTEXITCODE -ne 0) { throw "git pull failed" }

# The GNU toolchain keeps dlltool off PATH; scripts/build.sh handles it.
& bash (Join-Path $root "scripts/build.sh") release
if ($LASTEXITCODE -ne 0) { throw "build failed" }

& (Join-Path $PSScriptRoot "install.ps1")
if ($LASTEXITCODE -ne 0) { throw "install failed" }

Write-Output "Alice is up to date."
