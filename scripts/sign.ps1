# Optional Authenticode signing for Alice release files.
#
# Configure ONE of these before packaging:
#   ALICE_SIGN_PFX_BASE64 + ALICE_SIGN_PFX_PASSWORD  base64 PFX (CA-issued cert)
#   ALICE_SIGN_PFX + ALICE_SIGN_PFX_PASSWORD         path to a PFX file
#   ALICE_SIGN_SHA1                                  thumbprint in CurrentUser\My
#
# With no configuration this script does nothing and exits 0, so unsigned
# builds still work. With a certificate it signs every file with SHA-256 and
# an RFC 3161 timestamp, then checks each signature.
param(
    [Parameter(Mandatory = $true)][string[]]$Files
)
$ErrorActionPreference = "Stop"

$pfxB64 = $env:ALICE_SIGN_PFX_BASE64
$pfxPath = $env:ALICE_SIGN_PFX
$pfxPass = $env:ALICE_SIGN_PFX_PASSWORD
$thumb = $env:ALICE_SIGN_SHA1
if (-not $pfxB64 -and -not $pfxPath -and -not $thumb) {
    Write-Output "signing skipped: no signing certificate configured"
    exit 0
}

$signtool = $null
$cmd = Get-Command signtool.exe -ErrorAction SilentlyContinue
if ($cmd) { $signtool = $cmd.Source }
if (-not $signtool) {
    $kits = @(
        "${env:ProgramFiles(x86)}\Windows Kits\10\bin",
        "$env:ProgramFiles\Windows Kits\10\bin"
    )
    foreach ($root in $kits) {
        if (-not $root -or -not (Test-Path -LiteralPath $root)) { continue }
        $candidate = Get-ChildItem -LiteralPath $root -Recurse -Filter signtool.exe -ErrorAction SilentlyContinue |
            Where-Object { $_.FullName -match '\\x64\\' } |
            Sort-Object FullName -Descending |
            Select-Object -First 1
        if ($candidate) { $signtool = $candidate.FullName; break }
    }
}
if (-not $signtool) {
    throw "signtool.exe was not found. Install the Windows SDK or add signtool to PATH."
}

$tempPfx = $null
try {
    if ($thumb) {
        $certArgs = @("/sha1", $thumb)
    } else {
        if ($pfxB64) {
            $tempPfx = Join-Path $env:TEMP ("alice-sign-" + [guid]::NewGuid().ToString("N") + ".pfx")
            [IO.File]::WriteAllBytes($tempPfx, [Convert]::FromBase64String($pfxB64))
            $pfxPath = $tempPfx
        }
        if (-not $pfxPath -or -not (Test-Path -LiteralPath $pfxPath)) {
            throw "ALICE_SIGN_PFX or ALICE_SIGN_PFX_BASE64 does not point to a PFX file."
        }
        $certArgs = @("/f", $pfxPath)
        if ($pfxPass) { $certArgs += @("/p", $pfxPass) }
    }

    $common = @("sign", "/fd", "sha256", "/tr", "http://timestamp.digicert.com", "/td", "sha256")
    foreach ($file in $Files) {
        if (-not (Test-Path -LiteralPath $file)) { throw "sign target missing: $file" }
        & $signtool @common @certArgs $file
        if ($LASTEXITCODE -ne 0) { throw "signtool failed for $file (exit $LASTEXITCODE)" }
        $check = Get-AuthenticodeSignature -LiteralPath $file
        if ($check.Status -ne "Valid") {
            throw "signature for $file is not valid: $($check.Status) $($check.StatusMessage)"
        }
        Write-Output ("signed {0} · {1}" -f (Split-Path -Leaf $file), $check.SignerCertificate.Subject)
    }
}
finally {
    if ($tempPfx) { Remove-Item -LiteralPath $tempPfx -Force -ErrorAction SilentlyContinue }
}
