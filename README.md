# OpenPeaks Coach

A local-first, chat-first AI assistant for endurance coaches. Ask about your athletes, get charts, dashboards and reports from their TrainingPeaks data, schedule recurring tasks, organize work in projects, and draft structured workouts — uploads only happen when you approve them.

## Download

- **[Download for macOS (Apple Silicon)](https://github.com/openpeaks-ai/openpeaks/releases/latest/download/OpenPeaks-Coach-aarch64.dmg)**
- [SHA-256 checksum](https://github.com/openpeaks-ai/openpeaks/releases/latest/download/OpenPeaks-Coach-aarch64.dmg.sha256)
- [Release notes](https://github.com/openpeaks-ai/openpeaks/releases/latest)
- [Website](https://openpeaks.io)

Requires macOS 15 or later on Apple Silicon. The DMG is Developer ID signed and Apple-notarized. Updates are installed in the app: it checks automatically, and you restart when a new version is ready.

## What it does

The app opens on a chat:

- **Chat**: ask about your athletes — last week's training, completed load, compliance, fitness and fatigue, a specific workout — and get an answer with charts, dashboards and reports built from your TrainingPeaks data. Every number comes from OpenPeaks' own computation over the fetched data; charts are declarative queries drawn by the app, never model-written code. Attach athletes to a message or rely on the current project's roster. Choose the Claude or ChatGPT model you want from the ones turned on in Settings.
- **Projects**: organize chats, artifacts and scheduled tasks with instructions and a linked athlete roster.
- **Scheduled tasks**: recurring prompts (once, daily, weekdays, weekly, monthly, at a wall-clock time in an IANA time zone) that run while the app is open, save their result in an unread chat and notify you. A missed run executes once at the next launch. Scheduled runs can only propose workouts; they never upload.
- **Artifacts**: charts, dashboards and reports kept in a library, linked to their conversation or project. Charts cover calendar metrics (volume, TSS, compliance, fitness) and any workout data (completed workout summary fields, mean-max peaks such as a critical power curve, time in zones, laps, and recorded samples for traces or HR-vs-power scatters) through a declarative query the app computes and draws. Dashboards can be refreshed from fresh TrainingPeaks data; **New dashboard** in the Artifacts library (or the assistant) composes one from saved artifacts and ties it to a selectable athlete, recalculating every chart when you switch athlete — titles name the selected athlete, fixed reference lines are left out because they may belong to one athlete, and visuals pinned to a specific workout or athlete are refused. Export as a self-contained HTML file with the drawn charts and data tables, or as CSV (charts) and Markdown (dashboards and reports).
- **Workout proposals**: ask the assistant to draft a workout; the validated draft appears as an approval card. Nothing reaches TrainingPeaks until you click **Approve upload**, which uploads exactly the proposed workout and reads it back. The notes of every uploaded workout end with "Suggested by OpenPeaks", so the athlete knows where it came from. A failed or uncertain upload is never resent automatically.
- **Workout Builder**: choose an athlete and day, describe a workout in natural language or dictate it, build an editable structured draft, review the analysis, and upload to TrainingPeaks after explicit confirmation.
- **Plan & Calendar**: view one athlete's Monday-to-Sunday week of planned and completed sessions, split by discipline, with TSS and an estimated ECO load. Click a day or session for its details and to build a workout for that day. ECO is estimated from the position of each training zone (run ×1, swim ×0.75, bike ×0.5).
- **Search**: find projects, chats, artifacts and tasks.
- **Settings**: sign in to TrainingPeaks and to a model account (Claude or ChatGPT), turn individual models on or off and refresh each provider's model list, and manage the local dictation model.

Chats, projects, artifacts, scheduled tasks and proposals are stored in a local SQLite database on your Mac. Keyboard shortcuts: ⌘1 Chat, ⌘2 Workout Builder, ⌘3 Plan & Calendar, ⌘4 Settings; ⌘[ and ⌘] change calendar weeks.

## Privacy summary

- Audio recorded with **Dictate** is transcribed on this Mac with TinyASR. The transcript becomes prompt text if you use Build or send it as a chat message.
- **Chat** and **Build workout** send your messages, project instructions, tool results (athlete names, calendar sessions, workout titles/details, zones and FTP) and the selected athlete's zones/FTP to the model provider you chose (Anthropic or OpenAI/ChatGPT). Scheduled tasks send their prompt and the same data when they run. OpenAI or ChatGPT requests set `store: false`.
- Chats, projects, artifacts, scheduled tasks and workout proposals are stored locally in `~/Library/Application Support/ai.openpeaks.coach/openpeaks.db`; OpenPeaks receives no copy.
- TrainingPeaks receives sign-in, status, athlete, calendar, workout-detail and upload traffic. Uploads happen only after you confirm them.
- The dictation model is downloaded once from Hugging Face when you ask for it.
- Anonymous usage counts are off unless you turn them on in **Settings**. No crash reporting.

Details: [PRIVACY.md](https://github.com/openpeaks-ai/openpeaks/blob/main/PRIVACY.md).

## Build from source

Prerequisites: Rust stable, Node.js (for `node --check`), Xcode or the Command Line Tools, and the Tauri CLI:

```bash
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
for f in apps/coach-mac/ui/*.js; do node --check "$f"; done
```

Speech-to-text needs a one-time download of the **TinyASR** model (about 38 MB): open **Settings** and choose **Download dictation model**. It understands English, Spanish, Italian and Portuguese and detects which one you speak. The download is verified by size and SHA-256.

## Repository layout

- `apps/coach-mac`: Tauri shell and static UI (chat, projects, scheduled tasks, artifacts, Workout Builder, Plan & Calendar, Settings).
- `crates/openpeaks-core`: headless Rust core (assistant engine and tools, local SQLite store, metrics and artifacts, scheduling, structured workouts, TrainingPeaks client, provider OAuth).

See [ROADMAP.md](https://github.com/openpeaks-ai/openpeaks/blob/main/ROADMAP.md) for the milestone sequence.

## Contributing

OpenPeaks AI does not accept external pull requests, patches, or other contributions. See [CONTRIBUTING.md](https://github.com/openpeaks-ai/openpeaks/blob/main/CONTRIBUTING.md). Organization members use branches and pull requests in this repository with required CI.

## Security

Report vulnerabilities privately through GitHub private vulnerability reporting; do not open public issues. See [SECURITY.md](https://github.com/openpeaks-ai/openpeaks/blob/main/SECURITY.md).

## License

AGPL-3.0-or-later. See [LICENSE](https://github.com/openpeaks-ai/openpeaks/blob/main/LICENSE), [NOTICE](https://github.com/openpeaks-ai/openpeaks/blob/main/NOTICE), and the third-party notices in `apps/coach-mac/THIRD_PARTY_NOTICES.html` (also shipped with each release).

OpenPeaks AI owns the copyright in the original OpenPeaks code in this repository and does not accept external contributions, so it may also offer separate commercial hosted services. The AGPL license granted here does not transfer OpenPeaks trademarks or create a proprietary license for forks.
