# Code signing (SignPath Foundation)

## Status

Releases are **unsigned**. `micswitchlite.exe` and `micswitchlite-arm64.exe`
ship with SHA-256 checksums only, so Windows SmartScreen shows "Unknown
publisher" until reputation builds up. No certificate has been obtained yet;
no SignPath Foundation application has been submitted yet.

SignPath.io organization (free trial tenant) has been created:

- Organization name: `cattabit`
- Organization ID: `5ee0c8f5-88fe-4616-85e5-cf8dd6a5ab80`
- Owner: `kshutov@gmail.com` (global administrator)

The chosen path is the **SignPath Foundation** free code-signing program for
open-source projects (paid OV/EV certificates were rejected as unnecessary for
a zero-budget project).

## Why the project qualifies

- OSI-approved license: MIT (`LICENSE`).
- Public source repository: https://github.com/cattabit/micswitchlite-rs
- Active, maintained releases (GitHub Releases, changelog, tags).
- Builds run in GitHub Actions (`.github/workflows/release.yml`), which is
  what SignPath integrates with.
- All signing requests would be triggered from CI only, with human approval
  in SignPath for origin verification.

## What is still needed (manual steps, account-bound)

1. Sign in / create an account on https://signpath.io (GitHub login works)
   and organise the project under an organization.
2. Submit the SignPath Foundation application (Projects → request free code
   signing for open source); paste the project URL, license, short
   description (draft below), build system = GitHub Actions, and mention the
   release workflow file `release.yml`.
3. After approval:
   - Install the **SignPath GitHub App** on
     `cattabit/micswitchlite-rs` (or install SignPath's GitHub Action with a
     project slug).
   - Create a project + signing policy (for example `test-signing` and
     `release-signing` with manual approval) and note the organization id,
     project slug and policy slug.
   - Add the repository secret `SIGNPATH_API_TOKEN`.
   - Extend `release.yml` to sign the exe(s) before zipping and to recompute
     the `.sha256` files after signing (the signature changes the bytes).

## Draft application text

> MicSwitchLite is a small MIT-licensed Windows utility (Rust, pure Win32)
> that toggles the microphone with global hotkeys and shows the state in a
> tray icon, an on-screen overlay and an optional OSD toast. It is a clean
> reimplementation of the archived MicSwitch utility, published as open
> source at https://github.com/cattabit/micswitchlite-rs with regular
> GitHub Releases for x64 and ARM64. Builds are produced by GitHub Actions
> (`release.yml`) and distributed as standalone exe and portable ZIP files.
> We request free code signing for the Windows executables to avoid
> SmartScreen "Unknown publisher" warnings and shipping an unverified
> binary to users.

## Workflow sketch (to add after approval)

```yaml
- name: Sign executables
  uses: signpath/github-action-submit-signing-request@v1
  with:
    api-token: ${{ secrets.SIGNPATH_API_TOKEN }}
    organization-id: ${{ vars.SIGNPATH_ORG_ID }}
    project-slug: micswitchlite-rs
    signing-policy-slug: release-signing
    github-artifact-id: ${{ steps.upload-unsigned.outputs.artifact-id }}
    wait-for-completion: true
    output-artifact-directory: signed
```

Then replace the dist exe(s) with the signed ones, regenerate the `.sha256`
files and the portable ZIPs, and upload those assets in the release step.

## Notes

- The SignPath Foundation certificate is a standard OV certificate issued to
  the foundation; it removes "Unknown publisher" immediately after the first
  signed release, but SmartScreen reputation still accumulates over time
  (an EV certificate would skip that, at ~$200–500 per year).
- Until then: verify downloads against the `.sha256` assets published in
  every release.
