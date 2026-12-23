# OpenPeaks Coach

A local-first TrainingPeaks workout builder for endurance coaches.

## Download

- **[Download for macOS (Apple Silicon)](https://github.com/openpeaks-ai/openpeaks/releases/latest/download/OpenPeaks-Coach-aarch64.dmg)**
- [SHA-256 checksum](https://github.com/openpeaks-ai/openpeaks/releases/latest/download/OpenPeaks-Coach-aarch64.dmg.sha256)
- [Release notes](https://github.com/openpeaks-ai/openpeaks/releases/latest)
- [Website](https://openpeaks-ai.github.io/openpeaks/)

Requires macOS 15 or later on Apple Silicon. The DMG is Developer ID signed and Apple-notarized. Updates are installed in the app: it checks automatically, and you restart when a new version is ready.

## What it does

The app has three tabs:

- **Workout Builder**: choose an athlete and day, describe a workout in natural language or dictate it, build an editable structured draft, review the analysis, and upload to TrainingPeaks after explicit confirmation. A strip under the date fields shows the three days before and after the selected date; click a day to select it, or a session to see its details.
- **Plan & Calendar**: view one athlete's Monday-to-Sunday week of planned and completed sessions, split by discipline, with TSS and an estimated ECO load. Click a day or session for its details and to build a workout for that day. ECO is estimated from the position of each training zone (run ×1, swim ×0.75, bike ×0.5).
- **Settings**: sign in to TrainingPeaks and to a model account (Claude or ChatGPT), and manage the local Whisper model.

## Privacy summary

- Audio recorded with **Dictate** is transcribed on this Mac with Whisper. The transcript becomes prompt text if you use Build.
- **Build workout** sends your prompt and the selected athlete's zones and FTP to the model provider you chose (Anthropic or OpenAI/ChatGPT).
- TrainingPeaks receives sign-in, status, athlete, calendar and upload traffic.
- The Whisper Small model is downloaded once from Hugging Face when you ask for it.
- Anonymous usage counts are off unless you turn them on in **Settings**. No crash reporting.

Details: [PRIVACY.md](https://github.com/openpeaks-ai/openpeaks/blob/main/PRIVACY.md).

## Build from source

Prerequisites: Rust stable, Node.js (for `node --check`), Xcode or the Command Line Tools, CMake, and the Tauri CLI:

```bash
brew install cmake
cargo install tauri-cli --version 2.13.1 --locked
```

Development and bundling run from `apps/coach-mac`:

```bash
cd apps/coach-mac
cargo tauri dev
cargo tauri build --bundles app,dmg
```

Tests run **from the repository root**:

```bash
cargo test --workspace --locked
node --check apps/coach-mac/ui/app.js
```

Speech-to-text needs a one-time download of **Whisper Small (multilingual)** (about 466 MiB): open **Settings** and choose **Download Whisper Small**. The download is verified by size and SHA-256.

## Repository layout

- `apps/coach-mac`: Tauri shell and static UI.
- `crates/openpeaks-core`: headless Rust core (structured workouts, TrainingPeaks client, provider OAuth).

See [ROADMAP.md](https://github.com/openpeaks-ai/openpeaks/blob/main/ROADMAP.md) for the milestone sequence.

## Contributing

OpenPeaks AI does not accept external pull requests, patches, or other contributions. See [CONTRIBUTING.md](https://github.com/openpeaks-ai/openpeaks/blob/main/CONTRIBUTING.md). Organization members use branches and pull requests in this repository with required CI.

## Security

Report vulnerabilities privately through GitHub private vulnerability reporting; do not open public issues. See [SECURITY.md](https://github.com/openpeaks-ai/openpeaks/blob/main/SECURITY.md).

## License

AGPL-3.0-or-later. See [LICENSE](https://github.com/openpeaks-ai/openpeaks/blob/main/LICENSE), [NOTICE](https://github.com/openpeaks-ai/openpeaks/blob/main/NOTICE), and the third-party notices in `apps/coach-mac/THIRD_PARTY_NOTICES.html` (also shipped with each release).

OpenPeaks AI owns the copyright in the original OpenPeaks code in this repository and does not accept external contributions, so it may also offer separate commercial hosted services. The AGPL license granted here does not transfer OpenPeaks trademarks or create a proprietary license for forks.
