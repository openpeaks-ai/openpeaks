# Roadmap

OpenPeaks grows one fully scoped, implemented, and verified capability at a time. Each milestone requires its own scoped plan, UI review, tests, and live proof before the next begins.

OpenPeaks builds on earlier prototypes with a clean Rust architecture; legacy TypeScript/Swift implementation details are not reused.

## Now — Chat-first assistant

OpenPeaks Coach is a chat-first assistant for coaches, with the earlier workout builder and calendar kept as first-class views:

- Chat over the coach's TrainingPeaks athletes: answers, charts, dashboards and reports computed by OpenPeaks; no model-written code runs in the app.
- Projects grouping chats, artifacts and scheduled tasks with instructions and linked athletes.
- Scheduled tasks (once, daily, weekdays, weekly, monthly) that run while the app is open, leave an unread chat with their result and notify; a missed run executes once at the next launch.
- Artifacts: declarative charts, dashboards (refreshable) and dated reports, exportable as CSV or Markdown.
- Workout proposals: the assistant drafts a validated structured workout; upload happens only when the coach clicks **Approve upload**, with readback and no automatic resend.
- Local SQLite storage for chats, projects, artifacts, tasks, proposals and approvals.

## Foundation (0.1)

- Structured workout model, validation and TrainingPeaks upload/readback.
- TrainingPeaks sign-in and calendar; Claude and ChatGPT sign-in for structured workout drafts.
- Local Whisper dictation; automatic updates; optional anonymous usage counts.

## Next — Reviewed coaching adjustments

Introduce explainable local candidates (attention, load changes, plan adjustments) with mandatory coach review before any TrainingPeaks write; never enable autonomous plan changes.

## Later — Methodology, individualization and insights

- Coach methodology rules and athlete plan context as explicit constraints on generated workouts and adjustments.
- Incremental local sync, roster/groups and richer load/form insights as separately verified slices, preserving the local-first and privacy boundaries.
