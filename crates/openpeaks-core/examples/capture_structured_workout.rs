//! Captures one structured workout readback from the production TrainingPeaks
//! API using an OpenPeaks Coach Keychain cookie, redacts identity/secrets and
//! writes pretty JSON. Prints only the output path and top-level keys.
//!
//! WARNING: maintainer-only live TrainingPeaks access. Roster and list output
//! can contain real athlete names and titles. Never commit output or paste it
//! publicly.
//!
//! `OPENPEAKS_CAPTURE_ACCOUNTS=release` reads the release app's cookie item;
//! the default is the debug-live item. `list <athlete_id> <start> <end>` prints
//! calendar rows (workoutId, day, type, completed hours, whether a structure is
//! present, title) only.
//! `calendar <athlete_id> <start> <end> <out_dir>` writes the redacted rows and
//! the details of completed swim, bike and run sessions, and prints only key
//! names, JSON types and counts.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;

use serde_json::{Value, json};

use openpeaks_core::CoreError;
use openpeaks_core::secret::{KeychainSecretStore, SecretAccounts};
use openpeaks_core::trainingpeaks::{Discipline, TpOrigin, TrainingPeaksClient};

#[tokio::main]
async fn main() {
    if let Err(err) = run().await {
        eprintln!("capture failed: {err}");
        std::process::exit(1);
    }
}

async fn run() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().collect();
    let account = match std::env::var("OPENPEAKS_CAPTURE_ACCOUNTS").as_deref() {
        Ok("release") => SecretAccounts::release().trainingpeaks_cookie,
        Ok("debug") | Err(std::env::VarError::NotPresent) => {
            SecretAccounts::debug_live().trainingpeaks_cookie
        }
        _ => return Err("OPENPEAKS_CAPTURE_ACCOUNTS must be `debug` or `release`".into()),
    };
    let client = TrainingPeaksClient::new(
        TpOrigin::Production,
        Arc::new(KeychainSecretStore::new()),
        account,
    )?;
    if args.len() == 2 && args[1] == "roster" {
        for athlete in client.roster().await? {
            println!("athleteId={} name={}", athlete.id, athlete.display_name);
        }
        return Ok(());
    }
    if args.len() == 5 && args[1] == "list" {
        let athlete_id: u64 = args[2].parse()?;
        let start: chrono::NaiveDate = args[3].parse()?;
        let end: chrono::NaiveDate = args[4].parse()?;
        let rows = client.calendar(athlete_id, start, end).await?;
        for row in rows.as_array().map(Vec::as_slice).unwrap_or_default() {
            let has_structure = row
                .get("structure")
                .is_some_and(|structure| !structure.is_null());
            println!(
                "workoutId={} day={} type={} hours={} structure={has_structure} title={}",
                row.get("workoutId").unwrap_or(&Value::Null),
                row.get("workoutDay").and_then(Value::as_str).unwrap_or(""),
                row.get("workoutTypeValueId").unwrap_or(&Value::Null),
                row.get("totalTime").unwrap_or(&Value::Null),
                row.get("title").and_then(Value::as_str).unwrap_or(""),
            );
        }
        return Ok(());
    }
    if args.len() == 6 && args[1] == "calendar" {
        let athlete_id: u64 = args[2].parse()?;
        let start: chrono::NaiveDate = args[3].parse()?;
        let end: chrono::NaiveDate = args[4].parse()?;
        return capture_calendar(&client, athlete_id, start, end, Path::new(&args[5])).await;
    }
    if args.len() != 4 {
        eprintln!(
            "usage: cargo run -p openpeaks-core --example capture_structured_workout -- <athlete_id> <workout_id> <out.json>"
        );
        std::process::exit(2);
    }
    let athlete_id: u64 = args[1].parse()?;
    let workout_id: u64 = args[2].parse()?;
    let out_path = &args[3];

    let mut readback = client.read_workout(athlete_id, workout_id).await?;
    redact(&mut readback, athlete_id, workout_id);

    let pretty = serde_json::to_string_pretty(&readback)?;
    std::fs::write(out_path, pretty)?;
    println!("captured to {out_path}");
    match &readback {
        Value::Object(map) => {
            let keys: Vec<&str> = map.keys().map(String::as_str).collect();
            println!("top-level keys: {}", keys.join(", "));
        }
        Value::Array(_) => println!("top-level keys: <array>"),
        _ => println!("top-level keys: <scalar>"),
    }
    Ok(())
}

async fn capture_calendar(
    client: &TrainingPeaksClient,
    athlete_id: u64,
    start: chrono::NaiveDate,
    end: chrono::NaiveDate,
    out_dir: &Path,
) -> Result<(), Box<dyn std::error::Error>> {
    std::fs::create_dir_all(out_dir)?;
    let mut rows = client.calendar(athlete_id, start, end).await?;
    let entries = rows.as_array().ok_or("calendar root is not an array")?;
    let (mut planned_only, mut completed_only, mut both) = (0, 0, 0);
    let mut detail_ids = Vec::new();
    for row in entries {
        let positive = |key: &str| {
            row.get(key)
                .and_then(Value::as_f64)
                .is_some_and(|v| v > 0.0)
        };
        let completed = row.get("completed").and_then(Value::as_bool) == Some(true)
            || ["totalTime", "distance", "tssActual"]
                .into_iter()
                .any(positive);
        let planned = ["totalTimePlanned", "distancePlanned", "tssPlanned"]
            .into_iter()
            .any(positive)
            || row.get("structure").is_some_and(|s| !s.is_null())
            || !completed;
        match (planned, completed) {
            (true, true) => both += 1,
            (true, false) => planned_only += 1,
            (false, _) => completed_only += 1,
        }
        let endurance = matches!(
            row.get("workoutTypeValueId").and_then(Value::as_u64),
            Some(1 | 2 | 3 | 8)
        );
        if endurance
            && positive("totalTime")
            && let Some(id) = row.get("workoutId").and_then(Value::as_u64)
        {
            detail_ids.push(id);
        }
    }
    println!(
        "rows={} planned-only={planned_only} completed-only={completed_only} both={both}",
        entries.len()
    );

    let mut row_shape = BTreeMap::new();
    let mut detail_shape = BTreeMap::new();
    shape(&rows, "rows", &mut row_shape);
    for id in detail_ids {
        match client.workout_details(athlete_id, id).await {
            Ok(mut details) => {
                shape(&details, "details", &mut detail_shape);
                redact(&mut details, athlete_id, 0);
                std::fs::write(
                    out_dir.join(format!("details-{id}.json")),
                    serde_json::to_string_pretty(&details)?,
                )?;
            }
            Err(CoreError::Request {
                status: status @ (403 | 404),
                ..
            }) => println!("details unavailable: HTTP {status}"),
            Err(err) => return Err(err.into()),
        }
    }
    redact(&mut rows, athlete_id, 0);
    std::fs::write(
        out_dir.join("calendar.json"),
        serde_json::to_string_pretty(&rows)?,
    )?;
    for (path, types) in row_shape.iter().chain(detail_shape.iter()) {
        let types: Vec<&str> = types.iter().copied().collect();
        println!("{path}: {}", types.join("|"));
    }

    let zones = client.athlete_context(athlete_id).await?.zones;
    let sessions = client
        .calendar_sessions(athlete_id, start, end, &zones)
        .await?;
    let (mut planned_eco, mut eco_found, mut endurance) = (0, 0, 0);
    for session in &sessions {
        planned_eco += u32::from(session.planned.as_ref().is_some_and(|p| p.eco.is_some()));
        if session.completed.is_some()
            && matches!(
                session.discipline,
                Discipline::Swim | Discipline::Bike | Discipline::Run
            )
        {
            endurance += 1;
            let eco = client
                .completed_session_eco(athlete_id, session.workout_id, session.discipline)
                .await?;
            eco_found += u32::from(eco.is_some());
        }
    }
    println!(
        "typed sessions={} planned ECO found={planned_eco} completed ECO found={eco_found}/{endurance}",
        sessions.len()
    );
    Ok(())
}

/// Records every key path with the JSON types seen there, never the values.
fn shape(value: &Value, path: &str, out: &mut BTreeMap<String, BTreeSet<&'static str>>) {
    let kind = match value {
        Value::Null => "null",
        Value::Bool(_) => "bool",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(items) => {
            for item in items {
                shape(item, &format!("{path}[]"), out);
            }
            "array"
        }
        Value::Object(map) => {
            for (key, entry) in map {
                shape(entry, &format!("{path}.{key}"), out);
            }
            "object"
        }
    };
    out.entry(path.to_owned()).or_default().insert(kind);
}

fn redact(value: &mut Value, athlete_id: u64, workout_id: u64) {
    match value {
        Value::Object(map) => {
            for (key, entry) in map.iter_mut() {
                let lower = key.to_ascii_lowercase();
                if lower.contains("token")
                    || lower.contains("cookie")
                    || lower.contains("email")
                    || lower.contains("password")
                    // e.g. sharedWorkoutInformationKey: a share capability.
                    || lower.ends_with("key")
                {
                    *entry = Value::String("REDACTED".to_owned());
                    continue;
                }
                let person_key = lower.ends_with("personid")
                    || lower.ends_with("userid")
                    || lower.ends_with("coachid")
                    || lower == "coachedby"
                    || lower.ends_with("ownerid");
                if let Some(number) = entry.as_u64() {
                    if key == "workoutId" && number == workout_id {
                        *entry = json!(2000);
                        continue;
                    }
                    if key.ends_with("Id") && number == athlete_id {
                        *entry = json!(1000);
                        continue;
                    }
                    if key.ends_with("Id") && number == workout_id {
                        *entry = json!(2000);
                        continue;
                    }
                    if person_key {
                        *entry = json!(3000);
                        continue;
                    }
                }
                redact(entry, athlete_id, workout_id);
            }
        }
        Value::Array(items) => {
            for item in items {
                redact(item, athlete_id, workout_id);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::redact;

    #[test]
    fn redacts_secrets_and_identifiers_recursively() {
        let mut value = json!({
            "workoutId": 999,
            "athleteId": 42,
            "userId": 7,
            "coachId": 8,
            "personId": 9,
            "title": "Keep",
            "emailAddress": "a@b.c",
            "nested": {
                "accessToken": "tok",
                "otherWorkoutId": 999,
                "otherAthleteId": 42,
                "coachedBy": 11,
                "items": [{"tokenValue": "x", "distance": 42}]
            }
        });
        redact(&mut value, 42, 999);
        assert_eq!(value["workoutId"], json!(2000));
        assert_eq!(value["athleteId"], json!(1000));
        assert_eq!(value["userId"], json!(3000));
        assert_eq!(value["coachId"], json!(3000));
        assert_eq!(value["personId"], json!(3000));
        assert_eq!(value["title"], json!("Keep"));
        assert_eq!(value["emailAddress"], json!("REDACTED"));
        assert_eq!(value["nested"]["accessToken"], json!("REDACTED"));
        assert_eq!(value["nested"]["otherWorkoutId"], json!(2000));
        assert_eq!(value["nested"]["otherAthleteId"], json!(1000));
        assert_eq!(value["nested"]["coachedBy"], json!(3000));
        assert_eq!(value["nested"]["items"][0]["tokenValue"], json!("REDACTED"));
        assert_eq!(value["nested"]["items"][0]["distance"], json!(42));
    }
}
