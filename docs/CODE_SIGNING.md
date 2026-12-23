# Code signing

## Current status

Alice Browser 1.2.0 Windows builds are **not code-signed**. Windows SmartScreen shows
"Unknown publisher" and may show a first-run warning. Alice does not hide this:
the site and the download notes say so, auto-update verifies the release
SHA-256 and the checksum is published with every release.

A trusted Authenticode certificate cannot be created locally. A self-signed
certificate does not remove the warning for other people, because Windows does
not trust its root. Signing needs a certificate from a CA that chains to a
Windows trusted root.

## Options

| Option | Cost | Who can get it | Notes |
| --- | --- | --- | --- |
| SignPath Foundation | Free for open source | Projects with an OSI-approved license | The repository currently uses `LicenseRef-Proprietary`, so it does not qualify. If the project moves to an OSI license, apply at <https://signpath.org/apply> and add the signing policy URL to the README. |
| Azure Artifact Signing (formerly Trusted Signing) | About $9.99/month | Paid Azure subscription; organizations in listed countries, individuals in the US and Canada | Uses a Microsoft-operated HSM certificate. Set up an account and certificate profile, then sign in CI with the Artifact Signing dlib. |
| Certum Open Source / OV | Paid yearly | Individuals and companies, worldwide | Requires identity validation. Certum Open Source is limited to OSI-licensed projects. |
| OV or EV certificate from a CA | Paid yearly | Companies and individuals, worldwide | EV no longer bypasses SmartScreen at once. Reputation builds over time. |

Sources: Microsoft "Code signing options for Windows app developers" and
SignPath Foundation terms. Prices change; check the vendor before you buy.

## Enable signing in this repository

`scripts/sign.ps1` signs with `signtool.exe` when one of these is configured:

- `ALICE_SIGN_PFX_BASE64` and `ALICE_SIGN_PFX_PASSWORD`: base64 of a CA-issued
  PFX certificate. Use this in GitHub Actions.
- `ALICE_SIGN_PFX` and `ALICE_SIGN_PFX_PASSWORD`: path to a PFX on a local
  machine.
- `ALICE_SIGN_SHA1`: thumbprint of a certificate in `CurrentUser\My`.

`scripts/package.ps1` calls the signing script for `Alice.exe`,
`alice-cli.exe` and `Alice-Setup.exe` **before** it writes `SHA256SUMS.txt`.
The release workflow passes the three PFX secrets to the packaging step. Add
them under **Settings → Secrets and variables → Actions** and the next tag
release is signed with no code change. Without secrets the step prints
`signing skipped` and the release stays unsigned.

Local check after signing:

```powershell
Get-AuthenticodeSignature dist\Alice-Setup.exe | Format-List Status, StatusMessage, SignerCertificate
Get-AuthenticodeSignature dist\Alice-Portable.exe | Format-List Status, SignerCertificate
```

Every signature must report `Valid`. Signs with timestamp stay valid after the
certificate expires.

## What signing fixes and what it does not

- Signing removes "Unknown publisher" only when the certificate chains to a
  trusted root and has a valid timestamp.
- SmartScreen reputation is separate from the signature. New certificates and
  new binaries can still show "Windows protected your PC" until enough clean
  downloads exist. An EV certificate no longer skips this step.
- Auto-update checks the SHA-256 of `Alice-Setup.exe` from the release before
  it runs the installer. Signing adds publisher identity on top of the hash.
- The Azure Artifact Signing dlib flow and SignPath's GitHub action can be
  added later; this repository's script covers standard PFX and thumbprint
  signing now.
