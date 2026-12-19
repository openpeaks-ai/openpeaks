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
//! calendar rows (workoutId, day, title, whether a structure is present) only.

use std::sync::Arc;

use serde_json::{Value, json};

use openpeaks_core::secret::{KeychainSecretStore, SecretAccounts};
use openpeaks_core::trainingpeaks::{TpOrigin, TrainingPeaksClient};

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
                "workoutId={} day={} title={} structure={has_structure}",
                row.get("workoutId").unwrap_or(&Value::Null),
                row.get("workoutDay").and_then(Value::as_str).unwrap_or(""),
                row.get("title").and_then(Value::as_str).unwrap_or(""),
            );
        }
        return Ok(());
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
