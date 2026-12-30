# Code signing (SignPath Foundation)

## Status

Releases are **unsigned**. `micswitchlite.exe` and `micswitchlite-arm64.exe`
ship with SHA-256 checksums only, so Windows SmartScreen shows "Unknown
publisher" until reputation builds up. No certificate has been obtained yet;
the SignPath Foundation application was **submitted** via
https://signpath.org/apply (confirmation: "Form submitted — Thank you, we'll
be in touch soon.") and is awaiting review.

SignPath.io organization (free trial tenant) has been created:

- Organization name: `cattabit`
- Organization ID: `5ee0c8f5-88fe-4616-85e5-cf8dd6a5ab80`
- Owner: `kshutov@gmail.com` (global administrator)
- Application status: submitted, awaiting SignPath Foundation response (email
  to `kshutov@gmail.com`). While pending, releases remain unsigned and use
  SHA-256 checksums.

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
## Foundation application form — prepared answers

| Field | Value |
|---|---|
| Project Name | `MicSwitchLite` |
| Repository URL | `https://github.com/cattabit/micswitchlite-rs` |
| Homepage URL | `https://github.com/cattabit/micswitchlite-rs` |
| Download URL | `https://github.com/cattabit/micswitchlite-rs/releases/latest` (README + release notes now state "Free code signing provided by SignPath.io, certificate by SignPath Foundation.") |
| Privacy Policy URL | leave empty — the app collects and transmits no user data |
| Wikipedia URL | leave empty |
| Tagline | `A lightweight Windows utility to mute and unmute the microphone with global hotkeys and an on-screen overlay.` |
| Category | closest audio/system-utility option offered (e.g. Audio, System Utilities, Desktop Application) |
| Description | MicSwitchLite is a lightweight Windows tray utility that mutes or unmutes the microphone with global hotkeys and shows the current state in a tray icon, an always-on-top overlay, and an optional on-screen toast. It also offers output-device control, notification sounds, and a portable mode. Written in Rust against the Win32 API, it ships as a single self-contained executable for x64 and ARM64 with no runtime dependencies, and stores configuration locally. It is an independent reimplementation of the archived MicSwitch project. |
| Reputation | Early-stage project (public since December 2026) with 11 tagged releases, CI-built binaries and SHA-256 checksums, 102 unit tests and a 71-check desktop integration suite run in GitHub Actions, plus full user documentation. It is a clean-room reimplementation of the archived MicSwitch (github.com/iXab3r/MicSwitch, ~370 stars, archived 2023). No third-party media coverage yet. |
| Maintainer Type | Individual |
| Build System | GitHub Actions |
| First Name / Last Name | maintainer's real name (Latin script) |
| Email | `kshutov@gmail.com` |
| Company Name | leave empty (individual project) |
| Primary Discovery Channel | web/search-engine result; exact source: web search for free Windows code signing for open-source projects (signpath.org pages and OSS project READMEs) |
