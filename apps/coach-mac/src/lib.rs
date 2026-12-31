use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use chrono::NaiveDate;
use openpeaks_core::assistant::{AssistantEngine, Emit};
use openpeaks_core::error::CoreError;
use openpeaks_core::events::AssistantEvent;
use openpeaks_core::model::chat::ChatModel;
use openpeaks_core::model::prompt_with_athlete_data;
use openpeaks_core::model::{
    ModelAccountStatus, ModelEndpoints, ModelProvider, ModelService, OAuthManager, WorkoutModel,
};
use openpeaks_core::secret::{KeychainSecretStore, SecretAccounts, SecretStore, SecretString};
use openpeaks_core::store::{ModelOption, Store};
use openpeaks_core::telemetry::{Telemetry, TelemetryStatus, UsageEvent};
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
    AppHandle, Emitter, Manager, State, WebviewUrl, WebviewWindow, WebviewWindowBuilder,
    WindowEvent,
};
use tauri_plugin_opener::OpenerExt;
use url::Url;

pub mod assistant;
mod scheduler;
pub mod speech;
pub mod update;

use speech::{DictationResult, SpeechError, SpeechManager, SpeechStatus};
use update::{UpdateError, UpdateManager, UpdateStatus};

/// How often the open TrainingPeaks login window is checked for its session cookie.
const LOGIN_POLL_INTERVAL: Duration = Duration::from_secs(1);

struct StartupConfig {
    tp_origin: TpOrigin,
    tp_store: Arc<dyn SecretStore>,
    oauth_store: Arc<dyn SecretStore>,
    accounts: SecretAccounts,
    endpoints: ModelEndpoints,
    telemetry_endpoint: Option<Url>,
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
        telemetry_endpoint: option_env!("OPENPEAKS_TELEMETRY_URL")
            .and_then(parse_telemetry_endpoint),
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
    let telemetry_env = std::env::var("OPENPEAKS_TELEMETRY_URL").ok();
    let telemetry_endpoint = telemetry_env.as_deref().and_then(parse_telemetry_endpoint);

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
        telemetry_endpoint,
    })
}

/// Release telemetry endpoint: compiled in, https only, else unavailable.
#[cfg(not(debug_assertions))]
fn parse_telemetry_endpoint(value: &str) -> Option<Url> {
    let value = value.trim();
    if value.is_empty() {
        return None;
    }
    let url = Url::parse(value).ok()?;
    if url.scheme() != "https" || url.host_str().is_none() {
        return None;
    }
    if !url.username().is_empty() || url.password().is_some() {
        return None;
    }
    if url.query().is_some() || url.fragment().is_some() {
        return None;
    }
    Some(url)
}

/// Debug telemetry endpoint: runtime env, loopback http only, else unavailable.
#[cfg(debug_assertions)]
fn parse_telemetry_endpoint(value: &str) -> Option<Url> {
    use url::Host;

    let value = value.trim();
    if value.is_empty() {
        return None;
    }
    let url = Url::parse(value).ok()?;
    if url.scheme() != "http" {
        return None;
    }
    if !url.username().is_empty() || url.password().is_some() {
        return None;
    }
    if url.query().is_some() || url.fragment().is_some() {
        return None;
    }
    let loopback = match url.host()? {
        Host::Domain(domain) => domain.eq_ignore_ascii_case("localhost"),
        Host::Ipv4(ip) => ip == std::net::Ipv4Addr::new(127, 0, 0, 1),
        Host::Ipv6(ip) => ip == std::net::Ipv6Addr::LOCALHOST,
    };
    if !loopback {
        return None;
    }
    Some(url)
}

pub(crate) struct AppState {
    tp: Arc<TrainingPeaksClient>,
    oauth: Arc<OAuthManager>,
    model: Arc<ModelService>,
    speech: SpeechManager,
    telemetry: Arc<Telemetry>,
    tp_origin: TpOrigin,
    /// Serializes TrainingPeaks login attempts so only one login window exists.
    tp_login_lock: tokio::sync::Mutex<()>,
    login_counter: AtomicU64,
    store: Arc<Store>,
    engine: Arc<AssistantEngine>,
    emit: Emit,
}

/// Database file name for the build: release and debug use separate files so
/// a debug run never touches the release database unless overridden.
fn db_path(base: &Path, debug: bool) -> PathBuf {
    if debug {
        base.join("openpeaks-debug.db")
    } else {
        base.join("openpeaks.db")
    }
}

/// Debug-only data directory override. Release builds never read it.
#[cfg(debug_assertions)]
fn debug_data_dir() -> Option<PathBuf> {
    std::env::var_os("OPENPEAKS_DATA_DIR")
        .map(PathBuf::from)
        .filter(|path| !path.as_os_str().is_empty())
}

/// Resolves the database file. Debug builds honor a non-empty data-directory
/// override (creating it) and otherwise use `openpeaks-debug.db`; release
/// builds always use `app_data_dir/openpeaks.db`.
fn resolve_db_path(
    app_data_dir: &Path,
    data_dir_override: Option<&Path>,
    debug: bool,
) -> Result<PathBuf, CoreError> {
    if debug {
        if let Some(dir) = data_dir_override {
            std::fs::create_dir_all(dir).map_err(|err| {
                CoreError::Config(format!("could not create the data directory: {err}"))
            })?;
            return Ok(dir.join("openpeaks.db"));
        }
        return Ok(db_path(app_data_dir, true));
    }
    Ok(db_path(app_data_dir, false))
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
async fn model_list(state: State<'_, AppState>) -> Result<Vec<ModelOption>, CoreError> {
    state.store.list_models()
}

#[tauri::command]
async fn model_refresh(
    provider: ModelProvider,
    state: State<'_, AppState>,
) -> Result<Vec<ModelOption>, CoreError> {
    let models = state.model.list_models(provider).await?;
    state.store.save_model_list(provider, &models)?;
    state.store.list_models()
}

#[tauri::command]
async fn model_set_enabled(
    provider: ModelProvider,
    model: String,
    enabled: bool,
    state: State<'_, AppState>,
) -> Result<Vec<ModelOption>, CoreError> {
    state.store.set_model_enabled(provider, &model, enabled)?;
    state.store.list_models()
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
    model: String,
    prompt: String,
    athlete_zones: Vec<AthleteZoneSet>,
    athlete_ftp_watts: Option<f64>,
    state: State<'_, AppState>,
) -> Result<openpeaks_core::model::DraftResult, CoreError> {
    let result = match state.store.require_model_enabled(provider, &model) {
        Ok(()) => match prompt_with_athlete_data(&prompt, &athlete_zones, athlete_ftp_watts) {
            Ok(prompt) => {
                state
                    .model
                    .complete_workout(provider, &model, &prompt)
                    .await
            }
            Err(err) => Err(err),
        },
        Err(err) => Err(err),
    };
    let event = if result.is_ok() {
        UsageEvent::WorkoutBuilt
    } else {
        UsageEvent::WorkoutBuildFailed
    };
    state
        .telemetry
        .record(event, chrono::Utc::now().date_naive());
    result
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
    approval_id: Option<String>,
    state: State<'_, AppState>,
) -> Result<UploadReceipt, CoreError> {
    let result = match approval_id.as_deref() {
        Some(approval_id) => {
            state
                .engine
                .upload_for_approval(approval_id, athlete_id, day, start_time, &draft)
                .await
        }
        None => {
            state
                .tp
                .upload_workout(athlete_id, day, start_time, &draft)
                .await
        }
    };
    if let Some(approval_id) = approval_id.as_deref()
        && let Ok(approval) = state.store.get_approval(approval_id)
    {
        (state.emit)(AssistantEvent::Approval {
            conversation_id: approval.conversation_id.clone(),
            run_id: String::new(),
            approval,
        });
    }
    let event = match &result {
        Ok(_) => UsageEvent::WorkoutUploaded,
        Err(CoreError::ReadbackMismatch { .. } | CoreError::CreatedUnverified { .. }) => {
            UsageEvent::WorkoutUploaded
        }
        Err(_) => UsageEvent::WorkoutUploadFailed,
    };
    state
        .telemetry
        .record(event, chrono::Utc::now().date_naive());
    result
}

#[tauri::command]
fn speech_model_status(state: State<'_, AppState>) -> SpeechStatus {
    state.speech.status()
}

#[tauri::command]
async fn speech_model_download(state: State<'_, AppState>) -> Result<SpeechStatus, SpeechError> {
    state.speech.download().await
}

#[tauri::command]
async fn speech_model_cancel_download(
    state: State<'_, AppState>,
) -> Result<SpeechStatus, SpeechError> {
    state.speech.cancel_download().await
}

#[tauri::command]
async fn dictation_start(state: State<'_, AppState>) -> Result<SpeechStatus, SpeechError> {
    state.speech.dictation_start().await
}

#[tauri::command]
async fn dictation_stop(state: State<'_, AppState>) -> Result<DictationResult, SpeechError> {
    let result = state.speech.dictation_stop().await;
    let event = if result.is_ok() {
        UsageEvent::DictationUsed
    } else {
        UsageEvent::DictationFailed
    };
    state
        .telemetry
        .record(event, chrono::Utc::now().date_naive());
    result
}

#[tauri::command]
async fn dictation_cancel(state: State<'_, AppState>) -> Result<SpeechStatus, SpeechError> {
    state.speech.dictation_cancel().await
}

#[tauri::command]
fn telemetry_status(state: State<'_, AppState>) -> TelemetryStatus {
    state.telemetry.status()
}

#[tauri::command]
fn set_telemetry_enabled(
    enabled: bool,
    state: State<'_, AppState>,
) -> Result<TelemetryStatus, CoreError> {
    state.telemetry.set_enabled(enabled)
}

#[tauri::command]
fn record_usage(event: UsageEvent, state: State<'_, AppState>) -> Result<(), CoreError> {
    state
        .telemetry
        .record(event, chrono::Utc::now().date_naive());
    Ok(())
}

#[tauri::command]
fn update_status(updates: State<'_, Arc<UpdateManager>>) -> UpdateStatus {
    updates.status()
}

#[tauri::command]
async fn check_for_updates(
    updates: State<'_, Arc<UpdateManager>>,
) -> Result<UpdateStatus, UpdateError> {
    updates.check().await
}

#[tauri::command]
async fn install_update(
    updates: State<'_, Arc<UpdateManager>>,
) -> Result<UpdateStatus, UpdateError> {
    updates.install().await
}

#[tauri::command]
fn set_automatic_updates(
    enabled: bool,
    updates: State<'_, Arc<UpdateManager>>,
) -> Result<UpdateStatus, UpdateError> {
    updates.set_automatic(enabled)
}

fn macos_major_version() -> u32 {
    std::process::Command::new("sw_vers")
        .arg("-productVersion")
        .output()
        .ok()
        .filter(|output| output.status.success())
        .and_then(|output| String::from_utf8(output.stdout).ok())
        .and_then(|version| version.trim().split('.').next()?.parse().ok())
        .unwrap_or(0)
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
    let model = Arc::new(ModelService::new(oauth.clone()));
    let tp_origin = config.tp_origin;
    let telemetry_endpoint = config.telemetry_endpoint;

    tauri::Builder::default()
        .plugin(
            tauri_plugin_opener::Builder::new()
                .open_js_links_on_click(false)
                .build(),
        )
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .setup(move |app| {
            let app_data_dir = app.path().app_data_dir().map_err(|err| {
                std::io::Error::other(format!("could not resolve the app data directory: {err}"))
            })?;
            #[cfg(debug_assertions)]
            let data_dir_override = debug_data_dir();
            #[cfg(not(debug_assertions))]
            let data_dir_override: Option<PathBuf> = None;
            let db_file = resolve_db_path(
                &app_data_dir,
                data_dir_override.as_deref(),
                cfg!(debug_assertions),
            )
            .map_err(|err| std::io::Error::other(err.to_string()))?;
            let store = Arc::new(Store::open(&db_file).map_err(|err| {
                std::io::Error::other(format!("could not open the local database: {err}"))
            })?);
            let chat_model: Arc<dyn ChatModel> = model.clone();
            let workout_model: Arc<dyn WorkoutModel> = model.clone();
            let engine = Arc::new(AssistantEngine::new(
                store.clone(),
                chat_model,
                workout_model,
                tp.clone(),
            ));
            let app_handle = app.handle().clone();
            let emit: Emit = {
                let app_handle = app_handle.clone();
                Arc::new(move |event: AssistantEvent| {
                    let _ = app_handle.emit_to("main", "assistant-event", &event);
                })
            };
            if let Err(err) = store.interrupt_running_runs(chrono::Utc::now()) {
                eprintln!("OpenPeaks Coach scheduler: {err}");
            }
            if let Err(err) = store.interrupt_uploading_approvals(chrono::Utc::now()) {
                eprintln!("OpenPeaks Coach approvals: {err}");
            }
            scheduler::spawn(app_handle, store.clone(), engine.clone(), emit.clone());
            #[cfg(not(debug_assertions))]
            {
                let menu = tauri::menu::Menu::default(app.handle())?;
                if let Some(tauri::menu::MenuItemKind::Submenu(app_menu)) =
                    menu.items()?.into_iter().next()
                {
                    let item = tauri::menu::MenuItem::with_id(
                        app.handle(),
                        update::CHECK_UPDATES_MENU_ID,
                        "Check for Updates…",
                        true,
                        None::<&str>,
                    )?;
                    app_menu.insert(&item, 1)?;
                }
                let _ = app.set_menu(menu)?;
            }
            // Debug builds share this directory with the installed app, which may
            // be an older release that still uses the model.
            if !cfg!(debug_assertions) {
                speech::model::remove_legacy_model(&app_data_dir);
            }
            let speech = SpeechManager::new(app_data_dir.join("speech"));
            let state_file = if cfg!(debug_assertions) {
                "telemetry-debug.json"
            } else {
                "telemetry.json"
            };
            let telemetry = Arc::new(Telemetry::new(
                telemetry_endpoint,
                app_data_dir.join(state_file),
                env!("CARGO_PKG_VERSION").to_owned(),
                macos_major_version(),
            ));
            telemetry.record(UsageEvent::AppOpened, chrono::Utc::now().date_naive());
            let updates = Arc::new(UpdateManager::new(
                app.handle().clone(),
                app_data_dir.join("updates.json"),
            ));
            updates.start_background();
            let flush_telemetry = telemetry.clone();
            tauri::async_runtime::spawn(async move {
                let mut ticker = tokio::time::interval(Duration::from_secs(60 * 60));
                ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
                loop {
                    ticker.tick().await;
                    flush_telemetry.flush(chrono::Utc::now().date_naive()).await;
                }
            });
            app.manage(updates);
            app.manage(AppState {
                tp,
                oauth,
                model,
                speech,
                telemetry,
                tp_origin,
                tp_login_lock: tokio::sync::Mutex::new(()),
                login_counter: AtomicU64::new(0),
                store,
                engine,
                emit,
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
            model_list,
            model_refresh,
            model_set_enabled,
            model_sign_in,
            model_sign_out,
            cancel_model_sign_in,
            build_draft,
            analyze_draft,
            upload_workout,
            speech_model_status,
            speech_model_download,
            speech_model_cancel_download,
            dictation_start,
            dictation_stop,
            dictation_cancel,
            telemetry_status,
            set_telemetry_enabled,
            record_usage,
            update_status,
            check_for_updates,
            install_update,
            set_automatic_updates,
            assistant::conversation_list,
            assistant::conversation_detail,
            assistant::conversation_rename,
            assistant::conversation_move,
            assistant::conversation_delete,
            assistant::conversation_mark_read,
            assistant::chat_send,
            assistant::chat_cancel,
            assistant::project_list,
            assistant::project_save,
            assistant::project_delete,
            assistant::artifact_list,
            assistant::artifact_refresh,
            assistant::artifact_compose_dashboard,
            assistant::artifact_compose_blockers,
            assistant::artifact_set_athlete,
            assistant::artifact_delete,
            assistant::artifact_export,
            assistant::artifact_export_html,
            assistant::reveal_path,
            assistant::schedule_preview,
            assistant::task_list,
            assistant::task_save,
            assistant::task_delete,
            assistant::task_set_enabled,
            assistant::task_run_now,
            assistant::task_runs,
            assistant::approval_targets,
            assistant::approval_decide,
            assistant::search,
            assistant::open_external
        ])
        .on_menu_event(|app, event| {
            if event.id() == update::CHECK_UPDATES_MENU_ID {
                let _ = app.emit_to("main", "update-check-requested", ());
            }
        })
        .build(tauri::generate_context!())
        .expect("failed to build OpenPeaks Coach")
        .run(|app_handle, event| {
            if matches!(event, tauri::RunEvent::Exit) {
                if let Some(state) = app_handle.try_state::<AppState>() {
                    state.speech.clear_model_cache();
                }
                if let Some(updates) = app_handle.try_state::<Arc<UpdateManager>>() {
                    updates.install_on_quit();
                }
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn db_path_separates_debug_and_release_files() {
        let base = Path::new("/tmp/openpeaks");
        assert_eq!(db_path(base, false), base.join("openpeaks.db"));
        assert_eq!(db_path(base, true), base.join("openpeaks-debug.db"));
    }

    #[test]
    fn resolve_db_path_honors_debug_override_and_creates_it() {
        let app_data = tempfile::tempdir().unwrap();
        let override_dir = tempfile::tempdir().unwrap();
        let override_path = override_dir.path().join("nested");
        let resolved = resolve_db_path(app_data.path(), Some(&override_path), true).unwrap();
        assert_eq!(resolved, override_path.join("openpeaks.db"));
        assert!(override_path.is_dir());

        let debug_path = resolve_db_path(app_data.path(), None, true).unwrap();
        assert_eq!(debug_path, app_data.path().join("openpeaks-debug.db"));

        let release_path = resolve_db_path(app_data.path(), None, false).unwrap();
        assert_eq!(release_path, app_data.path().join("openpeaks.db"));
    }

    #[test]
    fn resolve_db_path_release_ignores_override() {
        let app_data = tempfile::tempdir().unwrap();
        let override_dir = tempfile::tempdir().unwrap();
        let override_path = override_dir.path().join("ignored");
        let resolved = resolve_db_path(app_data.path(), Some(&override_path), false).unwrap();
        assert_eq!(resolved, app_data.path().join("openpeaks.db"));
        assert!(!override_path.exists());
    }
}
