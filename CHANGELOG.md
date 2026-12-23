# Changelog

## Unreleased

- Optional anonymous usage counts, off by default. Turn them on in Settings; [PRIVACY.md](PRIVACY.md) shows exactly what is sent.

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
