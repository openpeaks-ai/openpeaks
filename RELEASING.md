# Releasing

Releases are built, signed, notarized and published by `.github/workflows/release.yml` on macOS 15 (Apple Silicon). The stable asset name `OpenPeaks-Coach-aarch64.dmg` makes `https://github.com/openpeaks-ai/openpeaks/releases/latest/download/OpenPeaks-Coach-aarch64.dmg` resolve to the newest release. Each release also publishes `OpenPeaks-Coach-aarch64.app.tar.gz` and `latest.json`, which the built-in auto-updater uses.

## One-time setup

Create a GitHub Environment named `release` (Settings → Environments) with required reviewers, and add these secrets to it:

| Secret | Value |
| --- | --- |
| `APPLE_CERTIFICATE` | Base64 of the `.p12` exported from Keychain Access with the certificate **and its private key** (select the identity, not the bare certificate): `openssl base64 -A -in cert.p12` |
| `APPLE_CERTIFICATE_PASSWORD` | The `.p12` export password |
| `APPLE_SIGNING_IDENTITY` | The exact identity name from `security find-identity -v -p codesigning`, currently `Developer ID Application: LEOPOLDO CORONA NIEBLAS (5LPS9633J2)` (individual account) |
| `APPLE_ID` | The Apple ID email of the Developer Program account used for notarization |
| `APPLE_PASSWORD` | An app-specific password for that Apple ID (not the account password) |
| `APPLE_TEAM_ID` | The 10-character Team ID, shown in the Developer account Membership details |
| `TAURI_SIGNING_PRIVATE_KEY` | The private key that signs updater archives, with no password. Its matching public key is `plugins.updater.pubkey` in `apps/coach-mac/tauri.conf.json` |

To create the app-specific password: sign in at account.apple.com → Sign-In and Security → App-Specific Passwords → generate one (for example named `openpeaks-notarize`). The Apple ID needs two-factor authentication enabled.

The workflow fails in preflight if any value is empty. Certificate contents and passwords are never printed.

### Updater signing key

Generate the key once with `cargo tauri signer generate` and put the matching public key in `apps/coach-mac/tauri.conf.json` as `plugins.updater.pubkey`. Set the private key without printing it:

```bash
gh secret set TAURI_SIGNING_PRIVATE_KEY --env release < ~/.tauri/openpeaks-coach.key
```

The key needs an offline backup. Installed apps accept only updates signed with this key, so losing it means every user must reinstall by hand; leaking it lets someone else sign updates for your users.

Local builds do not need the key: updater artifacts are enabled only by `tauri.release.conf.json`, which the release workflow passes to `cargo tauri build`.

### Update feed

The app reads `https://github.com/openpeaks-ai/openpeaks/releases/latest/download/latest.json`. GitHub serves `latest` from the newest non-draft, non-prerelease release, so drafts and prereleases are never offered. The repository must be public for users to receive updates. Withdrawing a release stops it from being offered, but installed copies do not downgrade.

### Usage collector (optional)

`infra/telemetry.yml` creates the collector for anonymous usage counts. Deploy it once:

```bash
aws cloudformation deploy --region us-east-1 --stack-name openpeaks-telemetry \
  --template-file infra/telemetry.yml --capabilities CAPABILITY_IAM
aws cloudformation describe-stacks --region us-east-1 --stack-name openpeaks-telemetry \
  --query 'Stacks[0].Outputs' --output table
```

If the account's Lambda concurrency quota is too low to reserve any, add `--parameter-overrides ReservedConcurrency=0`.

Set the function URL from the outputs as the variable `OPENPEAKS_TELEMETRY_URL` in the `release` environment. If the variable is unset, the release hides the setting and sends nothing. The URL is compiled into each release, so replacing the stack stops reports from versions already installed.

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

   The workflow has already unpacked `OpenPeaks-Coach-aarch64.app.tar.gz` and verified its signature, notarization staple and version. Also check that `latest.json` has `version` equal to the configured version, a `darwin-aarch64` entry whose `url` points at the `v`-prefixed tag, and a non-empty `signature`.

   Mount the DMG and confirm `OpenPeaks Coach.app` contains `Contents/Resources/{LICENSE,NOTICE,THIRD_PARTY_NOTICES.html}`, and that it launches without a Gatekeeper block. Do not upload a real workout as a smoke test.
5. Tag and push (the tag must equal `v` plus the `tauri.conf.json` version):

   ```bash
   git tag -a v0.1.0 -m "OpenPeaks Coach v0.1.0" && git push origin v0.1.0
   ```

The tag run publishes a non-draft, non-prerelease release containing the DMG, its SHA-256, `OpenPeaks-Coach-aarch64.app.tar.gz`, `latest.json`, `THIRD_PARTY_NOTICES.html`, `LICENSE` and `NOTICE`.

## Notarization status

The build notarizes the app through Tauri; the workflow then notarizes the DMG itself with `xcrun notarytool submit --wait` and requires the JSON `status` to be `Accepted`. On any other status it prints the notary log and fails. A zero exit code from `notarytool submit` alone is not treated as success. If signing or notarization fails, do not publish; never distribute an ad-hoc-signed or unnotarized DMG.
