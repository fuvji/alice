# Working agreement (all projects, Alice included)

These rules are standing instructions from the owner. Follow them on every
project, not only Alice.

## After any code change

1. Run the smallest useful check and make it pass (tests, typecheck, build).
2. Spawn the auditor agent once, alone, and wait for its report. Fix the
   worthwhile findings and re-run the checks. Do not spawn it again for the
   same change.
3. Bump the version everywhere it is written: manifest/lock file, installer,
   README, site copy, docs, and the size/count references that changed.
4. Add a CHANGELOG entry. The release workflow extracts the `## <version>`
   section, so write the notes for users there.
5. Commit with a message that says why, then tag `v<version>` and push the
   branch and the tag.
6. Verify the release workflow and its artifacts on GitHub.
7. Dispatch the source backup (`fuvji/alice-source`, `backup.yml`) so every
   branch, tag and commit is mirrored. Verify the run. Source must never be
   lost, even after a PC reset.
8. Verify the live site (GitHub Pages) shows the new version and numbers.
9. Clean temporary files, test profiles and hooks from the tree.

## Quality rules (Alice)

- Keep Alice light, fast, low-power and sharp. Remove bloat, dead copy and
  extra spacing instead of adding it.
- Visual style: dark surfaces (`#0b0c10` / `#0f1014`), accent `#7c8cff` /
  `#8b96ff`, thin weight-100 type only, pill or generously rounded corners
  (no squared corners), anti-aliased sharp rendering.
- Ad blocking is a hard requirement: no ads, pop-ups, slide-show ads, 18+
  ads, trackers, fingerprinting scripts or anti-adblock walls on any site,
  including inside cross-origin player iframes. A new ad trick means a new
  rule, test and live proof.
- Auto-update stays automatic and silent; no manual "check for updates" UI.
- Site (`site/`): local assets only, one inline script, no `url(`, no external
  fonts/CSS, no `type="range"`, `prefers-reduced-motion` honored, credit
  `Built by <a href="https://github.com/fuvji">@epufk</a>`, page <= 60,000
  bytes and site <= 1,600,000 bytes (`scripts/check-site.sh`). epufk is the
  only developer name.
- Do not kill processes that are not Alice or a test; test in an isolated
  `--menu-check` profile with temp `ALICE_DATA_DIR` / `ALICE_DOWNLOAD_DIR`;
  restore the user's foreground window after any foreground test.

## Memory

- This file is the in-repo copy of the agreement.
- The same rules are saved as the account skill "workflow-release-backup"
  (cloud memory) so they load in every project.
- Keep `docs/ARCHITECTURE.md`, `docs/PRIVACY.md` and `CHANGELOG.md` current;
  they are the long-term memory of design decisions and live proofs.

## Alice quick reference

- Workspace: `C:\Users\Admin\Desktop\alice` (Git Bash on Windows; Rust in
  `$HOME/.cargo/bin`, so `export PATH="$HOME/.cargo/bin:$PATH"`).
- Checks: `cargo test --workspace`, `cargo build --release --workspace`,
  `./target/release/alice.exe --self-check`, `bash scripts/check-site.sh`,
  `"$FREEBUFF_BUN" scripts/test-youtube-js.mjs`,
  `"$FREEBUFF_BUN" scripts/test-aniworld-cinema.mjs`,
  `"$FREEBUFF_BUN" scripts/test-icon-resource.mjs`.
- Public repo `fuvji/alice` (branch `main`, tags `v*` trigger
  `.github/workflows/release.yml`, `pages.yml` publishes `site/`).
- Private backup repo `fuvji/alice-source` (`.github/workflows/backup.yml`,
  every 6 h and manual dispatch).
- Installed app data: `%LOCALAPPDATA%\Alice`; project overrides:
  `ALICE_DATA_DIR`, `ALICE_DOWNLOAD_DIR`, `ALICE_TRACE=1`, `ALICE_NO_UPDATE=1`.
