//! Background auto-update state, preference and install lifecycle.

use std::ffi::{CString, OsStr};
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex as StdMutex, MutexGuard};
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter};
use tauri_plugin_updater::{Update, UpdaterExt};
use tokio::sync::Mutex as AsyncMutex;

const CHECK_TIMEOUT: Duration = Duration::from_secs(30);
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(30 * 60);
const CHECK_INTERVAL: Duration = Duration::from_secs(6 * 60 * 60);
const FIRST_CHECK_DELAY: Duration = Duration::from_secs(10);
const HOURLY: Duration = Duration::from_secs(60 * 60);

pub const CHECK_UPDATES_MENU_ID: &str = "check-for-updates";

const CHECK_FAILED: &str = "Couldn't check for updates. Check your connection and try again.";
const DOWNLOAD_FAILED: &str = "Couldn't download the update. Try again.";
const INSTALL_FAILED: &str = "Couldn't install the update. Try again.";
const MOVE_TO_APPLICATIONS: &str =
    "Move OpenPeaks Coach to the Applications folder, open it from there and try again.";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum UpdateState {
    Disabled,
    Idle,
    Checking,
    Downloading,
    Ready,
    Installing,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateStatus {
    pub state: UpdateState,
    pub current_version: String,
    pub version: Option<String>,
    pub progress: Option<u8>,
    pub error: Option<String>,
    pub automatic: bool,
}

/// Serializes as `{ "kind": "update", "detail": "..." }` for Tauri rejections.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct UpdateError {
    kind: &'static str,
    detail: String,
}

impl UpdateError {
    fn new(detail: impl Into<String>) -> Self {
        Self {
            kind: "update",
            detail: detail.into(),
        }
    }
}

impl std::fmt::Display for UpdateError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.detail)
    }
}

impl std::error::Error for UpdateError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
struct UpdatePrefs {
    automatic: bool,
}

fn load_automatic(path: &Path) -> bool {
    std::fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<UpdatePrefs>(&bytes).ok())
        .map(|prefs| prefs.automatic)
        .unwrap_or(true)
}

fn save_automatic(path: &Path, automatic: bool) -> io::Result<()> {
    let dir = path.parent().ok_or_else(|| {
        io::Error::new(io::ErrorKind::InvalidInput, "preference path has no parent")
    })?;
    let file_name = path.file_name().ok_or_else(|| {
        io::Error::new(io::ErrorKind::InvalidInput, "preference path has no name")
    })?;
    std::fs::create_dir_all(dir)?;
    let mut tmp_name = file_name.to_os_string();
    tmp_name.push(".tmp");
    let tmp_path = dir.join(tmp_name);
    let bytes = serde_json::to_vec(&UpdatePrefs { automatic }).map_err(io::Error::other)?;
    if let Err(err) = std::fs::write(&tmp_path, bytes) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(err);
    }
    if let Err(err) = std::fs::rename(&tmp_path, path) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(err);
    }
    Ok(())
}

fn check_due(now: SystemTime, last_success: Option<SystemTime>) -> bool {
    match last_success {
        None => true,
        Some(last) => match now.duration_since(last) {
            Ok(elapsed) => elapsed >= CHECK_INTERVAL,
            Err(_) => true,
        },
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StagedAction {
    Keep,
    Replace,
    Drop,
}

fn staged_action(announced: Option<&str>, staged: Option<&str>, failed: bool) -> StagedAction {
    if failed {
        return StagedAction::Keep;
    }
    match announced {
        None => {
            if staged.is_some() {
                StagedAction::Drop
            } else {
                StagedAction::Keep
            }
        }
        Some(version) => match staged {
            Some(current) if current == version => StagedAction::Keep,
            _ => StagedAction::Replace,
        },
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Phase {
    Idle,
    Checking,
    Downloading {
        version: String,
        progress: Option<u8>,
    },
    Installing {
        version: String,
    },
}

fn visible_fields(
    phase: &Phase,
    staged_version: Option<&str>,
) -> (UpdateState, Option<String>, Option<u8>) {
    match phase {
        Phase::Idle => match staged_version {
            Some(version) => (UpdateState::Ready, Some(version.to_owned()), None),
            None => (UpdateState::Idle, None, None),
        },
        Phase::Checking => match staged_version {
            Some(version) => (UpdateState::Ready, Some(version.to_owned()), None),
            None => (UpdateState::Checking, None, None),
        },
        Phase::Downloading { version, progress } => match staged_version {
            Some(current) => (UpdateState::Ready, Some(current.to_owned()), None),
            None => (UpdateState::Downloading, Some(version.clone()), *progress),
        },
        Phase::Installing { version } => (UpdateState::Installing, Some(version.clone()), None),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Location {
    Writable,
    NeedsAdmin,
    ReadOnly,
}

fn access_errno(path: &Path) -> i32 {
    let Ok(c_path) = CString::new(path.as_os_str().as_bytes()) else {
        return libc::EINVAL;
    };
    // SAFETY: `c_path` is a valid NUL-terminated string for the duration of the call.
    let result = unsafe { libc::access(c_path.as_ptr(), libc::W_OK) };
    if result == 0 {
        0
    } else {
        io::Error::last_os_error()
            .raw_os_error()
            .unwrap_or(libc::EACCES)
    }
}

fn classify_bundle(bundle: &Path) -> Location {
    if bundle.to_string_lossy().contains("/AppTranslocation/") {
        return Location::ReadOnly;
    }
    let bundle_errno = access_errno(bundle);
    let parent_errno = bundle.parent().map(access_errno).unwrap_or(libc::ENOENT);
    if bundle_errno == libc::EROFS || parent_errno == libc::EROFS {
        return Location::ReadOnly;
    }
    if bundle_errno == 0 && parent_errno == 0 {
        return Location::Writable;
    }
    if matches!(bundle_errno, libc::EACCES | libc::EPERM)
        || matches!(parent_errno, libc::EACCES | libc::EPERM)
    {
        return Location::NeedsAdmin;
    }
    Location::ReadOnly
}

fn bundle_from_executable(exe: &Path) -> Option<&Path> {
    exe.ancestors()
        .find(|path| path.extension().is_some_and(|ext| ext == OsStr::new("app")))
}

fn executable_location() -> Location {
    std::env::current_exe()
        .ok()
        .and_then(|exe| bundle_from_executable(&exe).map(classify_bundle))
        .unwrap_or(Location::ReadOnly)
}

struct Staged {
    update: Update,
    bytes: Vec<u8>,
}

struct Inner {
    automatic: bool,
    phase: Phase,
    staged: Option<Staged>,
    last_success: Option<SystemTime>,
    error: Option<String>,
}

pub struct UpdateManager {
    app: AppHandle,
    pref_path: PathBuf,
    enabled: bool,
    inner: StdMutex<Inner>,
    gate: AsyncMutex<()>,
}

impl UpdateManager {
    pub fn new(app: AppHandle, pref_path: PathBuf) -> Self {
        let automatic = load_automatic(&pref_path);
        Self {
            app,
            pref_path,
            enabled: !cfg!(debug_assertions),
            inner: StdMutex::new(Inner {
                automatic,
                phase: Phase::Idle,
                staged: None,
                last_success: None,
                error: None,
            }),
            gate: AsyncMutex::new(()),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn build_status(&self, inner: &Inner) -> UpdateStatus {
        let current_version = self.app.package_info().version.to_string();
        if !self.enabled {
            return UpdateStatus {
                state: UpdateState::Disabled,
                current_version,
                version: None,
                progress: None,
                error: None,
                automatic: inner.automatic,
            };
        }
        let staged_version = inner
            .staged
            .as_ref()
            .map(|staged| staged.update.version.as_str());
        let (state, version, progress) = visible_fields(&inner.phase, staged_version);
        UpdateStatus {
            state,
            current_version,
            version,
            progress,
            error: inner.error.clone(),
            automatic: inner.automatic,
        }
    }

    pub fn status(&self) -> UpdateStatus {
        let inner = self.lock();
        self.build_status(&inner)
    }

    fn emit_status(&self) {
        let status = self.status();
        let _ = self.app.emit_to("main", "update-status", status);
    }

    pub fn set_automatic(&self, automatic: bool) -> Result<UpdateStatus, UpdateError> {
        if let Err(err) = save_automatic(&self.pref_path, automatic) {
            eprintln!("OpenPeaks Coach could not save the update preference: {err}");
            return Err(UpdateError::new(
                "Couldn't save the update setting. Try again.",
            ));
        }
        {
            let mut inner = self.lock();
            inner.automatic = automatic;
        }
        self.emit_status();
        Ok(self.status())
    }

    pub fn start_background(self: &Arc<Self>) {
        if !self.enabled {
            return;
        }
        let manager = Arc::clone(self);
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(FIRST_CHECK_DELAY).await;
            let mut ticker = tokio::time::interval(HOURLY);
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            ticker.tick().await;
            loop {
                manager.background_tick().await;
                ticker.tick().await;
            }
        });
    }

    async fn background_tick(&self) {
        let due = {
            let inner = self.lock();
            inner.automatic && check_due(SystemTime::now(), inner.last_success)
        };
        if !due {
            return;
        }
        if let Err(err) = self.run_check(false).await {
            eprintln!("OpenPeaks Coach background update check failed: {err}");
        }
    }

    pub async fn check(&self) -> Result<UpdateStatus, UpdateError> {
        if !self.enabled {
            return Ok(self.status());
        }
        self.run_check(true).await
    }

    async fn run_check(&self, manual: bool) -> Result<UpdateStatus, UpdateError> {
        let _gate = self.gate.lock().await;
        {
            let mut inner = self.lock();
            inner.phase = Phase::Checking;
            if manual {
                inner.error = None;
            }
        }
        self.emit_status();

        let checked = match self.app.updater_builder().timeout(CHECK_TIMEOUT).build() {
            Ok(updater) => updater.check().await.map_err(|err| err.to_string()),
            Err(err) => Err(err.to_string()),
        };
        let update = match checked {
            Ok(update) => update,
            Err(detail) => return Err(self.finish_failure(manual, &detail, CHECK_FAILED)),
        };

        let action = {
            let inner = self.lock();
            let staged_version = inner
                .staged
                .as_ref()
                .map(|staged| staged.update.version.as_str());
            match &update {
                Some(announced) => staged_action(Some(&announced.version), staged_version, false),
                None => staged_action(None, staged_version, false),
            }
        };

        let Some(mut update) = update else {
            {
                let mut inner = self.lock();
                if action == StagedAction::Drop {
                    inner.staged = None;
                }
                inner.phase = Phase::Idle;
                inner.last_success = Some(SystemTime::now());
                if manual {
                    inner.error = None;
                }
            }
            self.emit_status();
            return Ok(self.status());
        };

        if action == StagedAction::Keep {
            {
                let mut inner = self.lock();
                inner.phase = Phase::Idle;
                inner.last_success = Some(SystemTime::now());
                if manual {
                    inner.error = None;
                }
            }
            self.emit_status();
            return Ok(self.status());
        }

        update.timeout = Some(DOWNLOAD_TIMEOUT);
        {
            let mut inner = self.lock();
            inner.phase = Phase::Downloading {
                version: update.version.clone(),
                progress: None,
            };
        }
        self.emit_status();

        let mut downloaded: u64 = 0;
        let download_result = update
            .download(
                |chunk: usize, content_length: Option<u64>| {
                    downloaded = downloaded.saturating_add(chunk as u64);
                    let percent = content_length
                        .filter(|total| *total > 0)
                        .map(|total| ((downloaded.min(total) * 100) / total) as u8);
                    let changed = {
                        let mut inner = self.lock();
                        match &mut inner.phase {
                            Phase::Downloading { progress, .. } => {
                                let changed = *progress != percent;
                                *progress = percent;
                                changed
                            }
                            _ => false,
                        }
                    };
                    if changed {
                        self.emit_status();
                    }
                },
                || {},
            )
            .await
            .map_err(|err| err.to_string());
        let bytes = match download_result {
            Ok(bytes) => bytes,
            Err(detail) => return Err(self.finish_failure(manual, &detail, DOWNLOAD_FAILED)),
        };

        {
            let mut inner = self.lock();
            inner.staged = Some(Staged { update, bytes });
            inner.phase = Phase::Idle;
            inner.last_success = Some(SystemTime::now());
            if manual {
                inner.error = None;
            }
        }
        self.emit_status();
        Ok(self.status())
    }

    fn finish_failure(&self, manual: bool, detail: &str, message: &'static str) -> UpdateError {
        {
            let mut inner = self.lock();
            inner.phase = Phase::Idle;
            if manual {
                inner.error = Some(message.to_owned());
            } else {
                eprintln!("OpenPeaks Coach background update failure: {detail}");
            }
        }
        self.emit_status();
        UpdateError::new(message)
    }

    pub async fn install(&self) -> Result<UpdateStatus, UpdateError> {
        if !self.enabled {
            return Ok(self.status());
        }
        let _gate = self.gate.lock().await;
        if executable_location() == Location::ReadOnly {
            {
                let mut inner = self.lock();
                inner.error = Some(MOVE_TO_APPLICATIONS.to_owned());
            }
            self.emit_status();
            return Err(UpdateError::new(MOVE_TO_APPLICATIONS));
        }

        let staged = {
            let mut inner = self.lock();
            inner.error = None;
            let Some(staged) = inner.staged.take() else {
                drop(inner);
                self.emit_status();
                return Err(UpdateError::new(INSTALL_FAILED));
            };
            inner.phase = Phase::Installing {
                version: staged.update.version.clone(),
            };
            staged
        };
        self.emit_status();

        let handle = tauri::async_runtime::spawn_blocking(move || {
            let outcome = staged
                .update
                .install(&staged.bytes)
                .map_err(|err| err.to_string());
            (outcome, staged)
        });
        let (outcome, staged) = match handle.await {
            Ok(pair) => pair,
            Err(err) => {
                {
                    let mut inner = self.lock();
                    inner.phase = Phase::Idle;
                    inner.error = Some(INSTALL_FAILED.to_owned());
                }
                self.emit_status();
                eprintln!("OpenPeaks Coach update install task failed: {err}");
                return Err(UpdateError::new(INSTALL_FAILED));
            }
        };
        match outcome {
            Ok(()) => {
                drop(staged);
                self.app.request_restart();
                Ok(self.status())
            }
            Err(detail) => {
                {
                    let mut inner = self.lock();
                    inner.staged = Some(staged);
                    inner.phase = Phase::Idle;
                    inner.error = Some(INSTALL_FAILED.to_owned());
                }
                self.emit_status();
                eprintln!("OpenPeaks Coach update install failed: {detail}");
                Err(UpdateError::new(INSTALL_FAILED))
            }
        }
    }

    pub fn install_on_quit(&self) {
        if !self.enabled {
            return;
        }
        let should_install = {
            let inner = self.lock();
            inner.automatic && inner.staged.is_some()
        };
        if !should_install || executable_location() != Location::Writable {
            return;
        }
        let staged = self.lock().staged.take();
        let Some(staged) = staged else {
            return;
        };
        if let Err(err) = staged.update.install(&staged.bytes) {
            eprintln!("OpenPeaks Coach update install on quit failed: {err}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn check_is_due_after_six_hours() {
        let last = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000);
        assert!(check_due(last, None));
        assert!(!check_due(
            last + Duration::from_secs(6 * 60 * 60 - 1),
            Some(last)
        ));
        assert!(check_due(
            last + Duration::from_secs(6 * 60 * 60),
            Some(last)
        ));
    }

    #[test]
    fn backwards_clock_is_due() {
        let last = SystemTime::UNIX_EPOCH + Duration::from_secs(10_000);
        let now = SystemTime::UNIX_EPOCH + Duration::from_secs(5_000);
        assert!(check_due(now, Some(last)));
    }

    #[test]
    fn staged_follows_the_feed() {
        assert_eq!(
            staged_action(Some("0.2.0"), Some("0.2.0"), false),
            StagedAction::Keep
        );
        assert_eq!(
            staged_action(Some("0.3.0"), Some("0.2.0"), false),
            StagedAction::Replace
        );
        assert_eq!(
            staged_action(None, Some("0.2.0"), false),
            StagedAction::Drop
        );
        assert_eq!(
            staged_action(Some("0.3.0"), Some("0.2.0"), true),
            StagedAction::Keep
        );
        assert_eq!(staged_action(None, None, false), StagedAction::Keep);
        assert_eq!(staged_action(None, Some("0.2.0"), true), StagedAction::Keep);
    }

    #[test]
    fn staged_recheck_and_replacement_stay_ready() {
        assert_eq!(
            visible_fields(&Phase::Checking, Some("0.2.0")),
            (UpdateState::Ready, Some("0.2.0".to_owned()), None)
        );
        assert_eq!(
            visible_fields(
                &Phase::Downloading {
                    version: "0.3.0".to_owned(),
                    progress: Some(40),
                },
                Some("0.2.0"),
            ),
            (UpdateState::Ready, Some("0.2.0".to_owned()), None)
        );
        assert_eq!(
            visible_fields(
                &Phase::Downloading {
                    version: "0.3.0".to_owned(),
                    progress: Some(40),
                },
                None,
            ),
            (UpdateState::Downloading, Some("0.3.0".to_owned()), Some(40))
        );
    }

    #[test]
    fn preference_defaults_corrupt_and_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("updates.json");
        assert!(load_automatic(&path));
        fs::write(&path, b"not json").unwrap();
        assert!(load_automatic(&path));
        fs::write(&path, br#"{"automatic":"not a bool"}"#).unwrap();
        assert!(load_automatic(&path));

        save_automatic(&path, false).unwrap();
        assert!(!load_automatic(&path));
        save_automatic(&path, true).unwrap();
        assert!(load_automatic(&path));

        let nested = dir.path().join("missing/updates.json");
        save_automatic(&nested, false).unwrap();
        assert!(!load_automatic(&nested));
    }

    #[test]
    fn location_classification_writable_and_restricted_parent() {
        let dir = tempfile::tempdir().unwrap();
        let bundle = dir.path().join("OpenPeaks Coach.app");
        fs::create_dir_all(&bundle).unwrap();
        assert_eq!(classify_bundle(&bundle), Location::Writable);

        let parent = dir.path().join("locked");
        let locked_bundle = parent.join("OpenPeaks Coach.app");
        fs::create_dir_all(&locked_bundle).unwrap();
        fs::set_permissions(&parent, fs::Permissions::from_mode(0o555)).unwrap();
        assert_eq!(classify_bundle(&locked_bundle), Location::NeedsAdmin);
        fs::set_permissions(&parent, fs::Permissions::from_mode(0o755)).unwrap();

        assert_eq!(
            classify_bundle(Path::new(
                "/private/var/folders/xx/AppTranslocation/abc/d/OpenPeaks Coach.app"
            )),
            Location::ReadOnly
        );
    }
}
