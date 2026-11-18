# Run the engine benchmark N times at high priority.
# Usage: powershell -NoProfile -ExecutionPolicy Bypass -File scripts/bench.ps1 -Runs 3
param([int]$Runs = 3, [string]$Exe = "")

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
$exe = if ($Exe) { $Exe } else { Join-Path $root "target\release\alice-bench.exe" }

if (-not (Test-Path $exe)) {
    throw "benchmark not built: cargo build --release -p alice-core --bin alice-bench"
}

for ($i = 1; $i -le $Runs; $i++) {
    Write-Output "=== run $i ==="
    $process = Start-Process -FilePath $exe -NoNewWindow -PassThru
    try {
        $process.PriorityClass = "High"
    } catch {
        Write-Output "note: could not raise priority: $_"
    }
    $process.WaitForExit()
}
