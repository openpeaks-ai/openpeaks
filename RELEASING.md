# Releasing

Releases are built, signed, notarized and published by `.github/workflows/release.yml` on macOS 15 (Apple Silicon). The stable asset name `OpenPeaks-Coach-aarch64.dmg` makes `https://github.com/openpeaks-ai/openpeaks/releases/latest/download/OpenPeaks-Coach-aarch64.dmg` resolve to the newest release. There is no auto-updater, so no updater keys are needed.

## One-time setup

Create a GitHub Environment named `release` (Settings → Environments) with required reviewers, and add these secrets to it:

| Secret | Value |
| --- | --- |
| `APPLE_CERTIFICATE` | Base64 of the Developer ID Application `.p12`: `openssl base64 -A -in cert.p12` |
| `APPLE_CERTIFICATE_PASSWORD` | The `.p12` export password |
| `APPLE_SIGNING_IDENTITY` | The exact identity, e.g. `Developer ID Application: OpenPeaks AI (TEAMID)` |
| `APPLE_API_KEY` | App Store Connect API key ID |
| `APPLE_API_ISSUER` | App Store Connect issuer UUID |
| `APPLE_API_KEY_P8` | Full contents of the `AuthKey_<KEYID>.p8` file |

To create the API key: App Store Connect → Users and Access → Integrations → App Store Connect API → generate a key with the Developer role, and download the `.p8` (it can be downloaded once). The issuer UUID is shown on the same page.

The workflow fails in preflight if any value is empty. Certificate and key contents are never printed.

## Release procedure

1. Set the same version in `crates/openpeaks-core/Cargo.toml`, `apps/coach-mac/Cargo.toml` and `apps/coach-mac/tauri.conf.json`, refresh `Cargo.lock`, and add a `CHANGELOG.md` entry.
2. Regenerate third-party notices from the repository root on Apple Silicon:

   ```bash
   cargo about generate --workspace --locked --fail about.hbs --output-file apps/coach-mac/THIRD_PARTY_NOTICES.html
   ```

   If `cargo about` reports a license outside `about.toml`, review it before accepting it.
3. Merge through a pull request with passing `test` and `notices` checks.
4. Dry run: run the **Release** workflow manually (`workflow_dispatch`) on `main`. It builds the configured version and uploads `dist/*` as a 7-day artifact without creating a release. Download the artifact and verify:

   ```bash
   shasum -a 256 -c OpenPeaks-Coach-aarch64.dmg.sha256
   xcrun stapler validate OpenPeaks-Coach-aarch64.dmg
   spctl --assess --type open --context context:primary-signature --verbose=4 OpenPeaks-Coach-aarch64.dmg
   hdiutil verify OpenPeaks-Coach-aarch64.dmg
   ```

   Mount the DMG and confirm `OpenPeaks Coach.app` contains `Contents/Resources/{LICENSE,NOTICE,THIRD_PARTY_NOTICES.html}`, and that it launches without a Gatekeeper block. Do not upload a real workout as a smoke test.
5. Tag and push (the tag must equal `v` plus the `tauri.conf.json` version):

   ```bash
   git tag -a v0.1.0 -m "OpenPeaks Coach v0.1.0" && git push origin v0.1.0
   ```

The tag run publishes a non-draft, non-prerelease release containing the DMG, its SHA-256, `THIRD_PARTY_NOTICES.html`, `LICENSE` and `NOTICE`.

## Notarization status

The build notarizes the app through Tauri; the workflow then notarizes the DMG itself with `xcrun notarytool submit --wait` and requires the JSON `status` to be `Accepted`. On any other status it prints the notary log and fails. A zero exit code from `notarytool submit` alone is not treated as success. If signing or notarization fails, do not publish; never distribute an ad-hoc-signed or unnotarized DMG.
