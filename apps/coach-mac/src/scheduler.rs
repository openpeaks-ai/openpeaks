//! Background scheduler: claims due task runs every 15 seconds and runs them
//! through the assistant engine while the app is open.

use std::sync::Arc;
use std::time::Duration;

use chrono::Utc;
use openpeaks_core::assistant::{AssistantEngine, Emit};
use openpeaks_core::events::AssistantEvent;
use openpeaks_core::store::{RunStatus, Store};
use tauri::AppHandle;
use tauri_plugin_notification::NotificationExt;

const TICK_INTERVAL: Duration = Duration::from_secs(15);

/// Starts the scheduler loop. `emit` is the app's normal event sink; scheduled
/// runs get a wrapper that also posts a native notification when a run ends.
pub(crate) fn spawn(app: AppHandle, store: Arc<Store>, engine: Arc<AssistantEngine>, emit: Emit) {
    let notify_emit: Emit = {
        let app = app.clone();
        let emit = emit.clone();
        Arc::new(move |event: AssistantEvent| {
            if let AssistantEvent::TaskRun { task, run } = &event
                && run.status != RunStatus::Running
            {
                let _ = app
                    .notification()
                    .builder()
                    .title("OpenPeaks Coach")
                    .body(format!("{} finished", task.input.title))
                    .show();
            }
            emit(event);
        })
    };

    tauri::async_runtime::spawn(async move {
        let mut ticker = tokio::time::interval(TICK_INTERVAL);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            ticker.tick().await;
            let due = match store.start_due_runs(Utc::now()) {
                Ok(due) => due,
                Err(err) => {
                    eprintln!("OpenPeaks Coach scheduler: {err}");
                    continue;
                }
            };
            for (task, run) in due {
                emit(AssistantEvent::TaskRun {
                    task: task.clone(),
                    run: run.clone(),
                });
                engine.run_scheduled(task, run, notify_emit.clone());
            }
        }
    });
}
