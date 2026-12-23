# Privacy

OpenPeaks Coach runs on your Mac. By default OpenPeaks AI receives no data from it. You can choose to share anonymous usage counts, described below; this is off unless you turn it on. There is no crash reporting and no remote fonts or assets. The app talks directly to the services below, only when you use the related feature, with one exception: automatic updates are on by default and check GitHub for a newer release as described below.

## Network destinations

| Destination | When | Data sent |
| --- | --- | --- |
| TrainingPeaks web login: `home.trainingpeaks.com`, `app.trainingpeaks.com`, Google reCAPTCHA | You sign in to TrainingPeaks | Normal browser traffic in an incognito login window. |
| TrainingPeaks API: `tpapi.trainingpeaks.com` | Startup/status while signed in; roster, athlete zone and FTP lookup; calendar and per-workout time-in-zones lookup; explicit upload and readback | The `Production_tpAuth` session cookie (kept in Keychain) is exchanged at `/users/v3/token` for a bearer token used for API calls. Upload sends athlete ID, date, start time, title, description and workout structure. Readback also sends the created workout ID. Calendar lookups send athlete ID and a date range; workout-detail lookups send athlete ID and workout ID. |
| Claude: `claude.ai`, `api.anthropic.com`, `platform.claude.com` | Sign-in and refresh; optional identity fallback; Build with Claude | OAuth code exchange and refresh (`https://platform.claude.com/v1/oauth/token`); optional `GET /api/claude_cli/bootstrap` identity fallback with the bearer token; on Build, your prompt, the selected athlete's zones and FTP, generation rules, and the bearer token. |
| ChatGPT/Codex: `auth.openai.com`, `chatgpt.com` | Sign-in and refresh; Build with ChatGPT | OAuth and account identity; on Build, the same prompt, zones/FTP and generation rules. Requests set `store: false`. |
| Hugging Face: `ggerganov/whisper.cpp` (fallback `ggml-org/whisper.cpp`) | Only when you choose to download Whisper Small | A model file download, verified by size and SHA-256. No user data is sent. |
| OpenPeaks usage collector, hosted on AWS | Only while **Share anonymous usage counts** is on in Settings; at most one report for each day of use | The daily counts described below. |
| GitHub: `github.com` and the GitHub download host it redirects to | Shortly after launch and about every 6 hours while **Update automatically** is on, or when you choose **Check for updates** | A normal download request for `latest.json` and any newer update archive, with your IP address and an updater user agent. No user, athlete or workout data is sent. |

## Anonymous usage counts

This setting is off by default. Builds without a collector address do not show it and cannot send reports.

While it is on, the app counts these events on your Mac and sends one total for each finished UTC day:

- App opens and Plan & Calendar views.
- Workout builds, dictations and uploads, each split into succeeded and failed.

Each report also contains the date, the app version and the major macOS version. This is a complete report:

```json
{"schema":1,"day":"2026-12-22","app_version":"0.1.0","os_major":27,"counts":{"app_opened":2,"workout_built":5}}
```

Reports contain no user, device, install or account identifier, so reports from different days cannot be linked by their contents. They never contain prompts, transcripts, workouts, athlete data, account details or error messages.

As with any internet request, AWS handles your IP address to deliver the report. The collector does not record it. Accepted reports are kept for 400 days.

Counts wait in `~/Library/Application Support/ai.openpeaks.coach/telemetry.json` until they are sent, for up to 7 days. Turning the setting off deletes that file and stops further reports. Reports already sent cannot be deleted individually, because nothing in them identifies you.

## Audio, drafts and local data

- Dictated audio is transcribed locally with Whisper and is not uploaded. If you use Build, the dictated text becomes part of the prompt sent to the provider you chose.
- Roster, calendar sessions, per-workout time in zones, drafts, analysis, audio and transcripts are held in memory only and are not written to disk.
- The only browser storage is a sidebar collapsed/expanded flag in `localStorage`.
- The Whisper model is stored at `~/Library/Application Support/ai.openpeaks.coach/whisper/ggml-small.bin`.
- The automatic-update preference is stored at `~/Library/Application Support/ai.openpeaks.coach/updates.json`. **Update automatically** is on by default and can be turned off in Settings.

## Keychain

Credentials are stored in the macOS Keychain under service `ai.openpeaks.coach`:

| Account | Contents |
| --- | --- |
| `trainingpeaks-production-cookie` | TrainingPeaks `Production_tpAuth` session cookie |
| `anthropic-oauth` | Access and refresh tokens, account UUID and email, organization UUID and name, granted scopes |
| `openai-codex-oauth` | Access and refresh tokens and account identity |

## OAuth scopes

Current requested scopes:

- Anthropic: `org:create_api_key user:profile user:inference user:sessions:claude_code user:mcp_servers user:file_upload`; refresh additionally requests `user:plugins`.
- Codex: `openid profile email offline_access api.connectors.read api.connectors.invoke`.

## Signing out and revocation

Signing out deletes the local Keychain items. It does **not** revoke server-side sessions or OAuth grants. To revoke access, use each provider's connected-apps or security settings (TrainingPeaks, Anthropic, OpenAI).

## Providers

Provider processing and retention are governed by each provider's own terms and privacy policy. OpenPeaks is independent software: it is not affiliated with or endorsed by TrainingPeaks, Anthropic, OpenAI or Hugging Face, and no provider approval is claimed. The app's access to provider accounts is unofficial and may be subject to those providers' terms; you use it at your own discretion.
