# Releasing

Releases are built and published by GitHub Actions on the public mirror
`github.com/cattabit/micswitchlite-rs`. The private Forgejo repository remains
the development origin.

## Versioning

- The version lives in `Cargo.toml` (`version = "x.y.z"`) and is embedded in
  the binary (`micswitchlite --version`, VERSIONINFO resource).
- Release tags are `vX.Y.Z` and **must equal** the `Cargo.toml` version —
  `release.yml` fails if they differ, so bump the version and push it before
  tagging.
- `version.txt` in the release assets is generated from `Cargo.toml` by
  `scripts/package.ps1`.

## How to publish a release

### Option A — manual button (recommended)

1. GitHub → **Actions** → **Release** → **Run workflow**.
2. Leave the *tag* input empty to release `v<Cargo version>`, or type a tag
   (e.g. `v0.2.0`, must match `Cargo.toml`).
3. The workflow builds, packages, creates the release (or updates an existing
   one) and uploads every file from `dist/`.

### Option B — tag push

```bash
# bump version in Cargo.toml first, commit
git tag v0.2.0
git push origin v0.2.0
```

Push the tag to both remotes (Forgejo origin and the GitHub mirror) — the
workflow runs on GitHub.

## Release assets

`scripts/package.ps1` produces everything in `dist/` (git-ignored):

| Asset | Contents | Consumed by |
|---|---|---|
| `micswitchlite.exe` | Release binary (icon + version info embedded). | Users; `update --install` downloads `<base>/micswitchlite.exe`. |
| `micswitchlite.exe.sha256` | `sha256sum`-format checksum (`<hash>  micswitchlite.exe`). | Updater verifies the download; users verifying manually. |
| `version.txt` | `<version>` followed by a newline. | Updater compares it with its own version. |
| `MicSwitchLite-<version>-portable.zip` | `MicSwitchLite-<version>-portable/` containing `micswitchlite.exe`, `portable.txt`, `README.txt`. | Portable users. |
| `MicSwitchLite-<version>-arm64-portable.zip`, `MicSwitchLite-arm64-portable.zip` | ARM64 portable build (same layout, stable-named copy for direct downloads). | Windows on ARM users. |
| `micswitchlite-arm64.exe`, `micswitchlite-arm64.exe.sha256` | Native `aarch64-pc-windows-msvc` release binary + checksum. | Windows on ARM users. |
| `MicSwitchLite-portable.zip` | Stable-named copy of the x64 portable ZIP for `releases/latest/download/MicSwitchLite-portable.zip`. | Direct download links. |
| `MicSwitchLite-<version>-portable.zip.sha256` | `sha256sum`-format checksum of the ZIP. | Users verifying the portable download. |

The updater contract is fixed: it always reads exactly
`<base>/version.txt`, `<base>/micswitchlite.exe.sha256` and
`<base>/micswitchlite.exe` (plus optional `--force`/`--restart`). Extra assets
(like the portable ZIP) do not affect it.

### Portable ZIP details

- `portable.txt` enables portable mode: the app stores `config.json` next to
  the exe instead of `%APPDATA%\MicSwitchLite\config.json`.
- `README.txt` inside the ZIP lists the three-step quick start and the update
  / autostart notes.
- Updating a portable install replaces only `micswitchlite.exe` in place; the
  config and the marker stay untouched.

## Local dry run (before pushing)

```powershell
# on a Windows machine with Rust
scripts\package.ps1        # release build, dist/ assets (incl. portable zip), 3 MiB size gate
scripts\metrics.ps1        # size, start time, idle memory (record in README)
scripts\integration-tests.ps1   # 50 end-to-end checks on a real desktop
cargo test && cargo clippy --all-targets -- -D warnings && cargo fmt --check
```

Testing the updater against a local feed without releasing:

```powershell
# create a feed directory with a newer version.txt, a modified exe copy and its sha256
python -m http.server 8795 --bind 127.0.0.1 --directory <feed-dir>
$env:MICSWITCHLITE_UPDATE_BASE = "http://127.0.0.1:8795"
.\dist\micswitchlite.exe update --check
.\dist\micswitchlite.exe update --install        # run on a copy, swaps the exe in place
```

`scripts/integration-tests.ps1` automates exactly this (it starts its own
`python -m http.server` and verifies the swap).

## Update feed

- Default base URL:
  `https://github.com/cattabit/micswitchlite-rs/releases/latest/download`
  (compiled into `src/update/mod.rs`).
- Override for testing: `--base <url>` or `MICSWITCHLITE_UPDATE_BASE`.
- GitHub's `latest/download` redirects to the newest non-draft,
  non-prerelease release, so publishing a new release is enough for the
  in-app **Check for updates...** to pick it up.

## Post-release checklist

1. GitHub release page shows all five assets and the checksum in the notes.
2. On a machine running the previous version:
   tray menu → *Check for updates...* → *Yes* → the app restarts on the new
   version (`micswitchlite --version`).
3. Download the portable ZIP, extract, verify `portable.txt` logic: first
   launch creates `config.json` next to the exe, window title shows
   `MicSwitchLite (portable)`.
4. Optionally verify `Get-FileHash micswitchlite.exe -Algorithm SHA256`
   against the `.sha256` asset.

## Signing

The binary is currently unsigned; Windows SmartScreen may show "Run anyway".
The free signing path is [SignPath Foundation](https://signpath.org/) — it
requires a public, released, OSI-licensed project, so it is applied for after
the first public GitHub release. Until then releases carry SHA-256 checksums.

## CI workflow (push / PR)

`.github/workflows/ci.yml` runs on every push, PR and manual dispatch:

1. `cargo fmt --all -- --check`
2. `cargo clippy --all-targets -- -D warnings`
3. `cargo test`
4. `scripts/package.ps1` (release build, `dist/` assets, 3 MiB size gate)
5. `scripts/metrics.ps1` (prints size / start / idle memory to the log)
6. uploads `dist/` as the `micswitchlite-dist` artifact