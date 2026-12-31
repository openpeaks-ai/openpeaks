# Changelog

## Unreleased

- A banner now tells you when a new version is available, with a button to restart and update. Settings shows a yellow dot until the update is installed, even if you dismiss the banner.
- Every workout uploaded to TrainingPeaks, from chat or Workout Builder, now ends its notes with "Suggested by OpenPeaks" so the athlete knows where it came from. The approval card and the upload confirmation say so before you upload.
- Settings now lists the models each signed-in AI provider offers, with a switch per model and a **Refresh models** button. Turned-off models disappear from the chat, Build workout and scheduled-task pickers; a chat or task that used one asks you to choose another before it runs again, while an existing scheduled task keeps its saved model until you pick a different one. The two models the app used before start turned on and new models start turned off.
- Athlete dashboards: **New dashboard** in the Artifacts library, or the assistant's `create_dashboard` with `artifact_ids` and `athlete_id`, composes a dashboard from saved charts, dashboards and reports with one selectable athlete. Switching the athlete in the dashboard pane recalculates every chart for that athlete and stores the choice with the dashboard; a failed switch keeps the previous athlete and data. Source athlete names in chart titles become the selected athlete's name, fixed reference lines are dropped because they may belong to one athlete, and visuals tied to specific workouts or athletes are refused with the artifact named.
- Dictation now uses TinyASR instead of Whisper Small: the download is about 38 MB instead of 488 MB. Audio is still transcribed on the Mac. Open **Settings** and choose **Download dictation model** once after updating; the old Whisper model is deleted automatically.
- Dictation understands English, Spanish, Italian and Portuguese and detects which one is spoken. Other languages that Whisper accepted are no longer supported.

## 0.2.0 — 2026-12-29

- The app is now chat-first: opens on a new chat where coaches ask about their athletes and get answers with charts, dashboards and reports built from TrainingPeaks data. Workout Builder, Plan & Calendar and Settings remain as views in the sidebar.
- Projects group chats, artifacts and scheduled tasks with instructions and a linked athlete roster.
- Scheduled tasks (once, daily, weekdays, weekly, monthly, at a time in an IANA time zone) run while the app is open, save their result in an unread chat, notify via macOS notifications, and run once at the next launch for a missed occurrence.
- Artifacts: declarative charts (line, bar, stacked bar, area, scatter, stat, table), refreshable dashboards and reports with `{{visual:N}}` placeholders; numbers are computed locally from TrainingPeaks data and charts are drawn by the app from queries, never model-written code.
- Workout data charts: a second visual kind (`data` + `encoding`) queries the athletes' completed workouts, mean-max peaks, time in zones, laps and recorded samples with filter/derive/aggregate/rolling/histogram/fit/sort/limit steps (including linear and critical-power fits) and draws them with log or category axes, multi-series splits and reference lines. New assistant tools `describe_data` and `query_data`; CSV and Markdown exports cover data tables.
- Export: a format chooser offers a self-contained HTML file (drawn charts and data tables, light print layout) plus CSV for charts and Markdown for dashboards/reports; CSV and Markdown list every metric with `<Metric> · <athlete or discipline>` column names, units in CSV headings, and one-decimal values.
- Workout proposals from chat: the assistant calls the workout draft pipeline, validates the draft and shows an approval card. Nothing uploads until **Approve upload** is clicked; uploads are read back and uncertain failures are never resent automatically.
- Crash recovery on startup: a scheduled run left running is marked interrupted; an upload left in progress is marked unknown (never resent automatically); and a transcript interrupted between a saved tool call and its result is repaired with an interrupted tool result before the next message so the provider request stays valid.
- Local SQLite store (`openpeaks.db` in the app data directory) for projects, chats and messages, artifacts and versions, scheduled tasks and runs, proposals and approval receipts.
- Chat streaming with tool calls for Claude and ChatGPT (Anthropic Messages and Codex Responses streaming), including cancellation that keeps the transcript valid.
- Skills-style tools over TrainingPeaks: roster, athlete zones/FTP, calendar range, workout details, metric queries, artifact creation/update, task creation, workout proposals. Read tools only; the only TrainingPeaks write is the approved upload.
- Data-table CSV and Markdown exports keep whole numbers exact (ids no longer end in `.0`) and other values up to seven decimals with trailing zeros removed, so GPS coordinates and timings survive the export.
- Recorded samples now read TrainingPeaks' channel list as the plain strings it sends, so power, heart rate, cadence, speed, elevation and GPS from every workout trace reach charts and queries (previously every channel read as missing). Trace notes now separate what the athlete's file does not record from what could not be read, and flag power and heart rate that were recorded but never on the same sample row.
- Cross-discipline safety preserved: duration and distance are never summed across disciplines; missing data stays a gap, never zero.
- Search across projects, chats, artifacts and tasks.
- Keyboard shortcuts: ⌘1 Chat, ⌘2 Workout Builder, ⌘3 Plan & Calendar, ⌘4 Settings; ⌘[ and ⌘] still change calendar weeks.
- Tests cover streaming chat for both providers, the store, metrics, schedules (DST gaps/repeats, short months), artifact resolution/export, and the assistant engine (prompt injection, approval/upload once, cancel/resume, scheduled runs).
- Optional anonymous usage counts, off by default; the setting appears only in builds configured with a usage collector, and this release is not. [PRIVACY.md](PRIVACY.md) shows exactly what would be sent.

## 0.1.0 — 2026-12-23

Initial public release.

- macOS app with three tabs: Workout Builder, Plan & Calendar and Settings.
- Local Whisper Small dictation; audio is transcribed on the Mac.
- Claude and ChatGPT sign-in for structured workout draft generation.
- TrainingPeaks sign-in, athlete lookup, confirmed upload and readback.
- Developer ID signed and Apple-notarized Apple Silicon DMG (macOS 15+).
- Public documentation, privacy policy, third-party notices, CI, and release automation.
- Plan & Calendar tab: one athlete's week of planned and completed sessions, split by discipline, with TSS and estimated ECO load.
- Builder shows the three days before and after the selected date; click a day to select it.
- Click a session, or a day in Plan & Calendar, to see its details and build a workout for that day.
- Picking a date in the builder shows that week in Plan & Calendar, and the upload receipt links to it.
- Keyboard shortcuts: ⌘1–3 switch tabs, ⌘[ and ⌘] change week.
- Athlete and date are locked while a draft builds or an upload is confirmed, and a draft built with another athlete's zones is flagged before upload.
- ECO is estimated from training-zone position (run ×1, swim ×0.75, bike ×0.5); completed ECO reads time in zones from workout details.
- Automatic updates: OpenPeaks Coach checks for a newer release in the background, and a **Restart to update** control appears when one is ready. Automatic checks can be turned off in Settings.
