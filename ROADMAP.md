# Roadmap

OpenPeaks grows one fully scoped, implemented, and verified capability at a time rather than recreating a whole platform at once. Each milestone requires its own scoped plan, UI review, tests, and live proof before the next begins; later surfaces are introduced only when their milestone requires them.

Product ideas come from the legacy OpenPeaks archive at [leopoloc0/openpeaks](https://github.com/leopoloc0/openpeaks). Concepts and evidence may be ported from it; its legacy TypeScript/Swift architecture is not.

## M1 — Minimal coach (this change)

Clean Rust architecture; Workout Builder and Settings tabs; TrainingPeaks plus Claude/ChatGPT sign-in; natural-language and local Whisper input; editable structured preview; density/ECO; confirmed upload/readback; approved OpenPeaks identity.

M1 is limited to two tabs.

## M2 — Plan & Calendar

Read the selected athlete's planned and completed training into a focused calendar, reusing the legacy plan/calendar concepts and athlete-local date semantics; give the builder relevant day context without adding a broad dashboard.

## M3 — Reviewed coaching adjustments

Introduce the legacy attention/proposal ideas one workflow at a time, with explainable local candidates and mandatory coach review before any TrainingPeaks write; do not enable autonomous plan changes.

## M4 — Methodology and individualization

Add coach methodology rules and athlete plan context as explicit constraints on generated workouts and adjustments, building on the legacy methodology/plan-context and per-purpose inference-consent concepts.

## M5 — Local history and coaching insights

Add incremental sync, local retention, roster/groups, and load/form or attention insights as separately verified slices, preserving the legacy local-first/privacy boundaries.
