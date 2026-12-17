# OpenPeaks

A focused, local-first TrainingPeaks workout builder for endurance coaches.

## Scope

The macOS app has exactly two tabs:

- **Workout Builder** — choose an athlete and day, describe a workout in natural language or dictate it, build an editable structured draft, review analysis, and upload after explicit confirmation.
- **Settings** — sign in to TrainingPeaks and to a model account (Claude or ChatGPT), and manage the local Whisper model.

Audio recorded with **Dictate** is transcribed on this Mac with Whisper. No audio, transcript, athlete data, OAuth token, or workout content leaves the machine; only the explicit Whisper Small model download uses the network. The headless core lives in `crates/openpeaks-core` and the Tauri app in `apps/coach-mac`.

## Prerequisites

- Rust toolchain (`rustup`) with `cargo-tauri`
- Xcode and the macOS command line tools (`DEVELOPER_DIR` set to an Xcode installation)
- CMake (`brew install cmake`)

## Run

```bash
cd apps/coach-mac
cargo tauri dev
```

## Build

```bash
cd apps/coach-mac
cargo tauri build --bundles app
```

## Whisper model

Speech-to-text requires a one-time download of **Whisper Small (multilingual)** (about 466 MiB). Open **Settings**, choose **Download Whisper Small**, and wait for the download to finish before using **Dictate** in Workout Builder. The download is verified by size and SHA-256 and stored under the app's data directory.

See [ROADMAP.md](ROADMAP.md) for the milestone sequence.
