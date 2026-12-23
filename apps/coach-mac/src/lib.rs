use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use chrono::NaiveDate;
use openpeaks_core::error::CoreError;
use openpeaks_core::model::prompt_with_athlete_data;
use openpeaks_core::model::{
    ModelAccountStatus, ModelEndpoints, ModelProvider, ModelService, OAuthManager, WorkoutModel,
};
use openpeaks_core::secret::{KeychainSecretStore, SecretAccounts, SecretStore, SecretString};
use openpeaks_core::trainingpeaks::login::{
    CookieCandidate, CookieRejection, CookieRule, Harvest, LoginRefusal, harvest,
};
use openpeaks_core::trainingpeaks::{
    self, Athlete, AthleteContext, CalendarSession, CalendarSummary, Discipline, TpOrigin,
    TrainingPeaksClient, UploadReceipt,
};
use openpeaks_core::workout::{AthleteZoneSet, DraftAnalysis, WorkoutDraft};
use tauri::webview::NewWindowResponse;
use tauri::{
    AppHandle, Manager, State, WebviewUrl, WebviewWindow, WebviewWindowBuilder, WindowEvent,
};
use tauri_plugin_opener::OpenerExt;

pub mod speech;

use speech::{DictationResult, SpeechError, SpeechManager, WhisperStatus};

/// How often the open TrainingPeaks login window is checked for its session cookie.
const LOGIN_POLL_INTERVAL: Duration = Duration::from_secs(1);

struct StartupConfig {
    tp_origin: TpOrigin,
    tp_store: Arc<dyn SecretStore>,
    oauth_store: Arc<dyn SecretStore>,
    accounts: SecretAccounts,
    endpoints: ModelEndpoints,
}

/// Production pins every endpoint and uses the release Keychain accounts.
/// This function never reads or references any origin override.
#[cfg(not(debug_assertions))]
fn startup_config() -> Result<StartupConfig, CoreError> {
    let store: Arc<dyn SecretStore> = Arc::new(KeychainSecretStore::new());
    Ok(StartupConfig {
        tp_origin: TpOrigin::Production,
        tp_store: store.clone(),
        oauth_store: store,
        accounts: SecretAccounts::release(),
        endpoints: ModelEndpoints::production(),
    })
}

/// Debug builds may point TrainingPeaks and/or the model providers at a local
/// mock origin. A mock origin selects an empty in-memory secret store for that
/// subsystem, so a live credential can never be read or sent to loopback.
#[cfg(debug_assertions)]
fn startup_config() -> Result<StartupConfig, CoreError> {
    use openpeaks_core::model::CallbackPorts;
    use openpeaks_core::secret::InMemorySecretStore;
    use openpeaks_core::trainingpeaks::parse_loopback_origin;

    let accounts = SecretAccounts::debug_live();
    let tp_env = std::env::var("OPENPEAKS_TP_ORIGIN").ok();
    let model_env = std::env::var("OPENPEAKS_MODEL_ORIGIN").ok();

    let tp_origin = TpOrigin::from_debug_env(tp_env.as_deref())?;
    let endpoints = match model_env.as_deref() {
        Some(value) => {
            let origin = parse_loopback_origin(value)?;
            ModelEndpoints::mock(&origin, CallbackPorts::PRODUCTION)
        }
        None => ModelEndpoints::production(),
    };

    let keychain: Arc<dyn SecretStore> = Arc::new(KeychainSecretStore::new());
    let tp_store: Arc<dyn SecretStore> = if tp_env.is_some() {
        Arc::new(InMemorySecretStore::new())
    } else {
        keychain.clone()
    };
    let oauth_store: Arc<dyn SecretStore> = if model_env.is_some() {
        Arc::new(InMemorySecretStore::new())
    } else {
        keychain
    };

    Ok(StartupConfig {
        tp_origin,
        tp_store,
        oauth_store,
        accounts,
        endpoints,
    })
}

struct AppState {
    tp: Arc<TrainingPeaksClient>,
    oauth: Arc<OAuthManager>,
    model: ModelService,
    speech: SpeechManager,
    tp_origin: TpOrigin,
    /// Serializes TrainingPeaks login attempts so only one login window exists.
    tp_login_lock: tokio::sync::Mutex<()>,
    login_counter: AtomicU64,
}

/// Shared outcome state of one TrainingPeaks login window.
struct LoginSignals {
    refusal: StdMutex<Option<LoginRefusal>>,
    cancelled: AtomicBool,
    /// Set when this app closes the window itself, so the close event is not
    /// mistaken for the user cancelling.
    closing: AtomicBool,
    notify: tokio::sync::Notify,
}

impl LoginSignals {
    fn new() -> Self {
        Self {
            refusal: StdMutex::new(None),
            cancelled: AtomicBool::new(false),
            closing: AtomicBool::new(false),
            notify: tokio::sync::Notify::new(),
        }
    }

    fn record_refusal(&self, refusal: LoginRefusal) {
        let mut slot = self
            .refusal
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if slot.is_none() {
            *slot = Some(refusal);
        }
    }

    fn refusal(&self) -> Option<LoginRefusal> {
        self.refusal
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }
}

/// Stop loading, clear the attempt's browsing data, mark the close as ours
/// and close the window. Errors are ignored: the attempt is ending anyway.
fn close_and_clear(window: &WebviewWindow, signals: &LoginSignals) {
    signals.closing.store(true, Ordering::SeqCst);
    let _ = window.clear_all_browsing_data();
    let _ = window.close();
}

fn cookie_rule_host(rule: &CookieRule) -> String {
    match rule {
        CookieRule::TrainingPeaks => "trainingpeaks.com".to_owned(),
        CookieRule::Exact(host) => host.clone(),
    }
}

fn cookie_rejection_reason(rejection: CookieRejection) -> &'static str {
    match rejection {
        CookieRejection::Domain => "invalid cookie domain",
        CookieRejection::EmptyValue => "empty cookie value",
        CookieRejection::TooLong => "cookie value too long",
        CookieRejection::NotCookieOctets => "cookie value has invalid characters",
        CookieRejection::PrefixedValue => "cookie value carries a name prefix",
        _ => "cookie rejected by validation rules",
    }
}

#[tauri::command]
async fn trainingpeaks_status(
    state: State<'_, AppState>,
) -> Result<Option<Vec<Athlete>>, CoreError> {
    state.tp.status().await
}

#[tauri::command]
async fn trainingpeaks_sign_in(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<Vec<Athlete>, CoreError> {
    let _guard = state.tp_login_lock.lock().await;

    let origin = state.tp_origin.clone();
    let policy = origin.navigation_policy();
    let cookie_rule = origin.cookie_rule();
    let signals = Arc::new(LoginSignals::new());
    let label = format!(
        "tp-login-{}",
        state.login_counter.fetch_add(1, Ordering::SeqCst)
    );

    let nav_policy = policy.clone();
    let load_policy = policy;
    let load_signals = signals.clone();

    let window = WebviewWindowBuilder::new(
        &app,
        label.clone(),
        WebviewUrl::External(origin.login_url()),
    )
    .title("TrainingPeaks Sign in")
    .inner_size(1000.0, 760.0)
    .incognito(true)
    .devtools(false)
    // `on_navigation` also sees sub-frames (no frame info), so a refusal only
    // cancels that navigation; the attempt ends only on a refused main-frame commit.
    .on_navigation(move |url| nav_policy.decide_navigation(url).is_ok())
    // `Started` fires on main-frame commit, `Finished` when it loads.
    .on_page_load(move |_window, payload| {
        match load_policy.decide_page_load(payload.url()) {
            Ok(()) => {}
            Err(refusal) => load_signals.record_refusal(refusal),
        }
        load_signals.notify.notify_one();
    })
    .on_new_window(|_url, _features| NewWindowResponse::Deny)
    .on_download(|_webview, _event| false)
    .build()
    .map_err(|_| CoreError::Config("could not open the TrainingPeaks login window".to_owned()))?;

    // No pre-load clear: `incognito(true)` gives every login window a new
    // non-persistent WKWebsiteDataStore, and clearing after build would race
    // the login page's own cookies. Data is cleared when the attempt ends.

    let event_signals = signals.clone();
    window.on_window_event(move |event| {
        if matches!(
            event,
            WindowEvent::CloseRequested { .. } | WindowEvent::Destroyed
        ) && !event_signals.closing.load(Ordering::SeqCst)
        {
            event_signals.cancelled.store(true, Ordering::SeqCst);
            event_signals.notify.notify_one();
        }
    });

    let mut ticker = tokio::time::interval(LOGIN_POLL_INTERVAL);
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

    loop {
        tokio::select! {
            _ = ticker.tick() => {}
            _ = signals.notify.notified() => {}
        }

        if let Some(refusal) = signals.refusal() {
            close_and_clear(&window, &signals);
            return Err(refusal.into_error());
        }
        if signals.cancelled.load(Ordering::SeqCst) || app.get_webview_window(&label).is_none() {
            close_and_clear(&window, &signals);
            return Err(CoreError::LoginCancelled);
        }

        let Ok(cookies) = window.cookies() else {
            continue;
        };
        if cookies.is_empty() {
            continue;
        }
        let candidates: Vec<CookieCandidate> = cookies
            .iter()
            .map(|cookie| CookieCandidate {
                name: cookie.name().to_owned(),
                value: SecretString::new(cookie.value()),
                domain: cookie.domain().map(str::to_owned),
                http_only: cookie.http_only().unwrap_or(false),
            })
            .collect();

        match harvest(&candidates, &cookie_rule) {
            Harvest::Found(secret) => {
                close_and_clear(&window, &signals);
                state.tp.store_cookie(&secret)?;
                return state.tp.roster().await;
            }
            Harvest::Rejected(reason) => {
                close_and_clear(&window, &signals);
                return Err(CoreError::LoginRefused {
                    scheme: "cookie".to_owned(),
                    host: cookie_rule_host(&cookie_rule),
                    reason: cookie_rejection_reason(reason).to_owned(),
                });
            }
            Harvest::None => {}
        }
    }
}

#[tauri::command]
async fn trainingpeaks_sign_out(state: State<'_, AppState>) -> Result<(), CoreError> {
    state.tp.sign_out().await
}

#[tauri::command]
async fn athlete_context(
    athlete_id: u64,
    state: State<'_, AppState>,
) -> Result<AthleteContext, CoreError> {
    state.tp.athlete_context(athlete_id).await
}

#[tauri::command]
async fn athlete_calendar(
    athlete_id: u64,
    start: NaiveDate,
    end: NaiveDate,
    athlete_zones: Vec<AthleteZoneSet>,
    state: State<'_, AppState>,
) -> Result<Vec<CalendarSession>, CoreError> {
    state
        .tp
        .calendar_sessions(athlete_id, start, end, &athlete_zones)
        .await
}

#[tauri::command]
async fn completed_session_eco(
    athlete_id: u64,
    workout_id: u64,
    discipline: Discipline,
    state: State<'_, AppState>,
) -> Result<Option<f64>, CoreError> {
    state
        .tp
        .completed_session_eco(athlete_id, workout_id, discipline)
        .await
}

#[tauri::command]
async fn summarize_calendar(sessions: Vec<CalendarSession>) -> Result<CalendarSummary, CoreError> {
    Ok(trainingpeaks::summarize(&sessions))
}

#[tauri::command]
async fn model_status(state: State<'_, AppState>) -> Result<Vec<ModelAccountStatus>, CoreError> {
    ModelProvider::ALL
        .iter()
        .map(|provider| state.oauth.status(*provider))
        .collect()
}

#[tauri::command]
async fn model_sign_in(
    provider: ModelProvider,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<ModelAccountStatus, CoreError> {
    let oauth = state.oauth.clone();
    oauth
        .sign_in(provider, move |url| {
            // The opener's error text embeds the full authorization URL; never surface it.
            app.opener()
                .open_url(url.as_str(), None::<&str>)
                .map_err(|_| "could not open the system browser".to_owned())
        })
        .await
}

#[tauri::command]
async fn model_sign_out(
    provider: ModelProvider,
    state: State<'_, AppState>,
) -> Result<(), CoreError> {
    state.oauth.sign_out(provider).await
}

#[tauri::command]
async fn cancel_model_sign_in(state: State<'_, AppState>) -> Result<(), CoreError> {
    state.oauth.cancel_sign_in();
    Ok(())
}

#[tauri::command]
async fn build_draft(
    provider: ModelProvider,
    prompt: String,
    athlete_zones: Vec<AthleteZoneSet>,
    athlete_ftp_watts: Option<f64>,
    state: State<'_, AppState>,
) -> Result<openpeaks_core::model::DraftResult, CoreError> {
    let prompt = prompt_with_athlete_data(&prompt, &athlete_zones, athlete_ftp_watts)?;
    state.model.complete_workout(provider, &prompt).await
}

#[tauri::command]
async fn analyze_draft(draft: WorkoutDraft) -> Result<DraftAnalysis, CoreError> {
    Ok(draft.analyze())
}

#[tauri::command]
async fn upload_workout(
    athlete_id: u64,
    day: NaiveDate,
    start_time: Option<String>,
    draft: WorkoutDraft,
    state: State<'_, AppState>,
) -> Result<UploadReceipt, CoreError> {
    state
        .tp
        .upload_workout(athlete_id, day, start_time, &draft)
        .await
}

#[tauri::command]
fn whisper_status(state: State<'_, AppState>) -> WhisperStatus {
    state.speech.status()
}

#[tauri::command]
async fn whisper_download(state: State<'_, AppState>) -> Result<WhisperStatus, SpeechError> {
    state.speech.download().await
}

#[tauri::command]
async fn whisper_cancel_download(state: State<'_, AppState>) -> Result<WhisperStatus, SpeechError> {
    state.speech.cancel_download().await
}

#[tauri::command]
async fn dictation_start(state: State<'_, AppState>) -> Result<WhisperStatus, SpeechError> {
    state.speech.dictation_start().await
}

#[tauri::command]
async fn dictation_stop(state: State<'_, AppState>) -> Result<DictationResult, SpeechError> {
    state.speech.dictation_stop().await
}

#[tauri::command]
async fn dictation_cancel(state: State<'_, AppState>) -> Result<WhisperStatus, SpeechError> {
    state.speech.dictation_cancel().await
}

pub fn run() {
    let config = match startup_config() {
        Ok(config) => config,
        Err(err) => {
            eprintln!("OpenPeaks Coach configuration error: {err}");
            std::process::exit(2);
        }
    };

    let tp = match TrainingPeaksClient::new(
        config.tp_origin.clone(),
        config.tp_store,
        config.accounts.trainingpeaks_cookie.clone(),
    ) {
        Ok(tp) => Arc::new(tp),
        Err(err) => {
            eprintln!("OpenPeaks Coach configuration error: {err}");
            std::process::exit(2);
        }
    };
    let oauth = Arc::new(OAuthManager::new(
        config.endpoints,
        config.oauth_store,
        config.accounts,
    ));
    let model = ModelService::new(oauth.clone());
    let tp_origin = config.tp_origin;

    tauri::Builder::default()
        .plugin(
            tauri_plugin_opener::Builder::new()
                .open_js_links_on_click(false)
                .build(),
        )
        .setup(move |app| {
            let app_data_dir = app.path().app_data_dir().map_err(|err| {
                std::io::Error::other(format!("could not resolve the app data directory: {err}"))
            })?;
            let speech = SpeechManager::new(app_data_dir.join("whisper"));
            app.manage(AppState {
                tp,
                oauth,
                model,
                speech,
                tp_origin,
                tp_login_lock: tokio::sync::Mutex::new(()),
                login_counter: AtomicU64::new(0),
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            trainingpeaks_status,
            trainingpeaks_sign_in,
            trainingpeaks_sign_out,
            athlete_context,
            athlete_calendar,
            completed_session_eco,
            summarize_calendar,
            model_status,
            model_sign_in,
            model_sign_out,
            cancel_model_sign_in,
            build_draft,
            analyze_draft,
            upload_workout,
            whisper_status,
            whisper_download,
            whisper_cancel_download,
            dictation_start,
            dictation_stop,
            dictation_cancel
        ])
        .build(tauri::generate_context!())
        .expect("failed to build OpenPeaks Coach")
        .run(|app_handle, event| {
            if matches!(event, tauri::RunEvent::Exit)
                && let Some(state) = app_handle.try_state::<AppState>()
            {
                state.speech.clear_model_cache();
            }
        });
}
