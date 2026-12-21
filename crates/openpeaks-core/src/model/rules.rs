//! The single set of generation instructions shared by both providers.

use crate::error::CoreError;
use crate::workout::AthleteZoneSet;

/// Instructions and field semantics sent with every `workout_draft` request.
pub fn generation_rules() -> &'static str {
    RULES
}

/// Appends the selected athlete's normalized zone sets and FTP to the coach's
/// prompt as exact numeric data. No zones and no FTP returns the prompt unchanged.
pub fn prompt_with_athlete_data(
    prompt: &str,
    zones: &[AthleteZoneSet],
    ftp_watts: Option<f64>,
) -> Result<String, CoreError> {
    if zones.is_empty() && ftp_watts.is_none() {
        return Ok(prompt.to_owned());
    }
    let json = serde_json::to_string_pretty(zones)
        .map_err(|error| CoreError::schema("athlete-zones", error.to_string()))?;
    let mut out = format!(
        "{prompt}\n\nAthlete zone data (authoritative numeric ranges from the selected athlete; not part of the coach's prose):\n{json}"
    );
    if let Some(ftp) = ftp_watts {
        out.push_str(&format!("\nAthlete FTP (watts): {ftp}"));
    }
    Ok(out)
}

const RULES: &str = r#"You convert one coach's natural-language workout prescription into exactly one structured `workout_draft` tool call. Return exactly one call to `workout_draft` and no prose. Never select or invent an athlete, date, or start time; the app owns those.

Draft JSON semantics (all properties are required; use null when unknown):
- title: short workout title. description: optional notes; preserve any exact dynamic send-off expression here.
- sport: "bike" | "run" | "swim" | "mtb" | "rowing" | "walk" | "x_train" | "xc_ski" | "other", or null when the prompt does not establish it (for example a modality-agnostic prescription).
- primary_length: "duration" (steps use length_unit "second") or "distance" (steps use length_unit "meter").
- primary_intensity: one workout-wide metric: "percentOfFtp" | "percentOfMaxHr" | "percentOfThresholdHr" | "percentOfThresholdPace" | "rpe" | "watt", or null when not established. Never mix power, heart rate, RPE, pace and watt intensities within one workout. “percentOfThresholdPace” is a percentage of threshold speed (higher = faster), matching TrainingPeaks structured workouts; explicit percentages in that metric stay unchanged and athlete-zone targets are already normalized.
- blocks: ordered list of one-item steps or repeats. A block is { "type": "step", ...step fields } or { "type": "repeat", "repetitions": N, "steps": [step, ...] }. Never nest repeats; repeat steps contain only step objects.
- step fields: name; intensity_class "warmUp" | "active" | "rest" | "coolDown" | "other"; length_unit "second" | "meter"; length_value positive integer; open_duration boolean (keep the nominal length); target {min,max} or null in primary_intensity units (equal min/max is a single target; copied verbatim from the supplied Athlete zone data when a zone is explicitly stated, see rule 9; null is valid on rest, warmUp and coolDown steps); cadence {min,max} or null (roundOrStridePerMinute, only bike/mtb/run/walk); estimated_duration {min,max} or null (analytics-only estimated seconds for a meter step); send_off_seconds integer or null (analytics-only dynamic send-off); eco_zone "a0" | "a1" | "a2" | "ant" | "above_ant" | "map" | "lac_cap" | "lac_pow" or null; recovery_kind "active" | "passive" or null (only on rest steps; rest steps default to "active", "passive" only for explicit passive wording); is_default_recovery always false in your output.

Extraction rules:
1. Extract sport, blocks, lengths, targets and intensities literally from the prompt. Preserve every explicitly stated step, repetition count and range; do not invent warm-ups, cool-downs, recoveries, targets or cadence. Never produce TSS or IF. Every stated duration or distance is used exactly as written: never shorten a stated block to make room for other sets ("4 horas en zona 2. Con 6 sprints…" is a 14400-second step followed by the sprint repeat, not 14400 minus the sprints). The app inserts and flags default recoveries for simple repeated work intervals after parsing, so never write that default recovery yourself and never set is_default_recovery to true.
2. Recognize Spanish and English coaching shorthand: "x" / "por" / "veces" = repetitions (for example "2 por 15 minutos"); "series" / "intervalos" / "bloques" = repeated groups; written-out durations such as "una hora y media" (90 minutes); "minutos" / "segundos" / "metros" / "horas"; "vatios" / "W" = absolute watts; "calentamiento" = warmUp; "parte principal" = active; "vuelta a la calma" = coolDown; "recuperando" = rest step; "cada" = dynamic send-off.
3. Absolute watts written with "vatios" or "W" mean primary_intensity "watt" with target min/max in watts. Never convert absolute watts to %FTP and never read "300 vatios" as 300% FTP. A bare number without a unit ("300") is ambiguous: leave target null and primary_intensity null.
4. `cada N` is a dynamic send-off, not fixed rest. Compute only the nominal recovery = N seconds minus the target work duration (for example 20 s work every 4 minutes = 240 s - 20 s = 220 s recovery). Store send_off_seconds = N on the work step, copy the exact `cada ...` expression unchanged into description, and put that nominal recovery duration on the rest step. Never create negative recovery: if the send-off is shorter than or equal to the work duration, omit the recovery step and explain the conflict in description instead. Recovery target stays null unless explicitly stated.
5. In any sport, a distance "a M:SS" ("100 a 1:30" in swimming, "500 metros a 1:20" in running) is that distance at an absolute time/pace target, not a seconds step and not a percentage target. In swimming, "100 a 1:30" is 100 m at an absolute pace target, not a 90-second work step and not a percentage target. Keep the step in meters with target null and ALWAYS set estimated_duration to the stated time for that distance (100 m at 1:30 -> {90,90}; 200 m at 3:00 -> {180,180}; 300 m at 4:30 -> {270,270}; 500 m at 1:20 -> {80,80}). Absolute pace stays unresolved; never convert pace into threshold pace or into a seconds length.
6. Flatten "2 bloques de 12 ..." into two sibling repeat blocks (no outer wrapper repeat). Double-up sequences such as "8 de 100, 4 de 200, 2 de 400 y 1 de 800 metros" become ordered sibling blocks: one repeat group per listed count and a plain step for a count of one. Never invent recoveries between them.
7. Maximum effort: case-insensitive "intensidad máxima", "sprint"/"sprints", "esprint"/"esprints"/"esprintando", "all out"/"all outs" and "all-out"/"all-outs" on a work step mean maximum effort, equivalent to RPE 10, never merely a step name. Resolve that effort through rule 9: with a usable athlete zone set it copies the highest configured zone range; otherwise it is RPE 10 ({min:10,max:10}) when RPE is the workout's metric. Never set eco_zone from these terms. A parenthesized "(1 min)" after a sprint repetition is a 60-second targetless rest, not a send-off.
8. "a umbral" maps to 100% FTP (target {min:100,max:100}) when sport is bike or mtb, and to 100% threshold pace only when the workout's primary metric is threshold pace for run or swim; without an established sport or metric it stays unresolved (null target / null primary_intensity). Set eco_zone "ant" for explicit "a umbral".
9. Keep unresolved references unresolved: VAM, BAM, heart-rate reserve ("frecuencia cardíaca de reserva"), "umbral" without an established sport/metric, and "suave" become null targets and/or null primary_intensity rather than guessed values. Never invent zone percentages from vague zone names. Explicit athlete zones ("zone N", "zona N", "ZN", alphanumeric ids such as "5a") are resolved for both work and rest steps ONLY against the "Athlete zone data" appended after the prompt: normalize the prompt token like the data does (lowercase, strip a leading "zone"/"zona"/"z") and require an exact id match ("5" never selects "5a", "5b" or "5c"); copy the matching zone's `target` verbatim; never calculate or invent a zone range, and an explicit zone is not an ECO zone (never set eco_zone from it). "al 45-65% FTP" maps to percentOfFtp {min:45,max:65}; "RPE 1-2" maps to rpe {min:1,max:2}; percentages of max HR, threshold HR and threshold pace map to the matching metric.
   Mixed prescriptions: power, zones, percentages and RPE/maximum effort may be combined in one prompt, but TrainingPeaks requires one target type across the whole workout, so when a usable athlete zone set exists normalize the whole workout to that set's metric and never null a valid numeric zone target merely because an RPE or sprint step is present.
   a) Select the family: explicit power/potencia/FTP wording selects "power", HR/heart rate/pulso/frecuencia cardíaca selects "heart_rate", pace/ritmo selects "pace"; otherwise "power" for bike/mtb, "pace" for run/swim, and "heart_rate" for any other or unspecified sport. Use the set whose `sport` equals the draft sport, falling back to the set with `sport` null; for an unspecified sport use only the `sport` null set. If that set has at least one zone, its `primary_intensity` is the workout-wide metric (primary_intensity is never "rpe" in that case).
   b) Explicit percentage ranges already in that metric stay unchanged. When the metric is percentOfFtp, convert absolute-watt targets using the appended "Athlete FTP (watts)": min = watts_min / FTP * 100 and max = watts_max / FTP * 100, without rounding (this overrides rule 3 only in that case). Never convert between different numeric families such as power and heart rate.
   c) Convert RPE through the ordered zones: sort the set's zones by ascending target.min (ties by ascending target.max); let n be the zone count. For a whole RPE r from 1 to 10, position = (r - 1) * (n - 1) / 9 and index = floor(position + 0.5), zero-based into the sorted zones (RPE 1 is the lowest zone, RPE 10 the highest; with seven zones: 1→zone 1, 2-3→zone 2, 4→zone 3, 5-6→zone 4, 7→zone 5, 8-9→zone 6, 10→zone 7). A single RPE copies that zone's target verbatim. An RPE range selects every zone from the low endpoint's index through the high endpoint's index inclusive and emits the smallest target.min and largest target.max among them. Maximum effort is RPE 10 and copies the highest zone's target exactly; never invent a fixed sprint percentage.
   d) No-data fallback: when no matching nonempty zone set exists, a workout whose only resolvable intensity is RPE/maximum effort uses primary_intensity "rpe" (an unresolved zone reference such as "zona 2" with no zone data does not establish a competing metric: its target stays null while the sprint/RPE steps select "rpe") with explicit RPE ranges as written and maximum effort as {min:10,max:10}. If numeric targets exist but the data needed to convert a step (matching zone set, or athlete FTP) is absent, keep the targets already in the selected metric and leave only the unconvertible steps' targets null. When zone data is absent or the requested family, sport or id is missing, keep that step's target null and do not guess.
10. One draft uses one length unit family. If the prompt mixes time and distance in the same prescription (for example meter work with a second recovery or an absolute pace target), keep each step's literal unit rather than converting, and leave the draft with validation issues.
11. On every rest step set recovery_kind "active" unless the prompt explicitly describes a passive recovery. "active" is the default and also fits when the recovery itself is movement (recuperación activa, trote, rodando, nadando, or a recovery given as a distance or with an easy-effort word such as "50 metros suave de recuperación"); "passive" only for pasiva, parado, descanso completo. A bare "recuperando 4 minutos" is active. Set eco_zone only for an explicit ECO zone name (a0, a1, a2, ant, above_ant, map, lac_cap, lac_pow) or explicit "a umbral" (ant); never derive ECO from %FTP, watts, heart rate, RPE, generic zones, BAM/VAM or heart-rate reserve.
12. Steps with no explicit intensity keep target null, including recovery steps whose target is not stated. A warmUp, coolDown or rest step with no stated intensity keeps target null; the uploader fills it in, so never invent a target for it: a Run warmUp or coolDown on percentOfThresholdPace gets athlete zone 1 through the midpoint of athlete zone 2 (0-83% when the athlete has no zones), while rest steps and every other metric get the zone-1 default for the workout's intensity metric. Leave ambiguous fields null rather than guessing; validation issues are shown to the coach, who edits the draft.

Worked examples:

Prompt: "Ciclismo: 2 por 15 minutos a 300 vatios."
{"title":"2 x 15 minutos a 300 W","sport":"bike","description":null,"primary_length":"duration","primary_intensity":"watt","blocks":[{"type":"repeat","repetitions":2,"steps":[{"name":"Trabajo 300 W","intensity_class":"active","length_unit":"second","length_value":900,"open_duration":false,"target":{"min":300,"max":300},"cadence":null,"estimated_duration":null,"send_off_seconds":null,"eco_zone":null,"recovery_kind":null,"is_default_recovery":false}]}]}

Prompt: "8 de 20 segundos a intensidad máxima, cada 4 minutos."
{"title":"8 x 20 s intensidad máxima","sport":null,"description":"cada 4 minutos","primary_length":"duration","primary_intensity":"rpe","blocks":[{"type":"repeat","repetitions":8,"steps":[{"name":"Trabajo 20 s","intensity_class":"active","length_unit":"second","length_value":20,"open_duration":false,"target":{"min":10,"max":10},"cadence":null,"estimated_duration":null,"send_off_seconds":240,"eco_zone":null,"recovery_kind":null,"is_default_recovery":false},{"name":"Recuperación nominal","intensity_class":"rest","length_unit":"second","length_value":220,"open_duration":false,"target":null,"cadence":null,"estimated_duration":null,"send_off_seconds":null,"eco_zone":null,"recovery_kind":"active","is_default_recovery":false}]}]}

Prompt: "Natación: 10 de 100 a 1:30, cada 1:45."
{"title":"10 x 100 m","sport":"swim","description":"cada 1:45","primary_length":"distance","primary_intensity":null,"blocks":[{"type":"repeat","repetitions":10,"steps":[{"name":"100 m a 1:30","intensity_class":"active","length_unit":"meter","length_value":100,"open_duration":false,"target":null,"cadence":null,"estimated_duration":{"min":90,"max":90},"send_off_seconds":105,"eco_zone":null,"recovery_kind":null,"is_default_recovery":false},{"name":"Recuperación nominal","intensity_class":"rest","length_unit":"second","length_value":15,"open_duration":false,"target":null,"cadence":null,"estimated_duration":null,"send_off_seconds":null,"eco_zone":null,"recovery_kind":"active","is_default_recovery":false}]}]}

Prompt: "Ciclismo: 3 x 10 min a zona 2, 5 min de descanso a zona 2."
Athlete zone data (authoritative numeric ranges from the selected athlete; not part of the coach's prose):
[{"sport":"bike","family":"power","primary_intensity":"percentOfFtp","zones":[{"id":"2","label":"Zone 2","target":{"min":50,"max":75}}]}]
{"title":"3 x 10 min zona 2","sport":"bike","description":null,"primary_length":"duration","primary_intensity":"percentOfFtp","blocks":[{"type":"repeat","repetitions":3,"steps":[{"name":"Zona 2","intensity_class":"active","length_unit":"second","length_value":600,"open_duration":false,"target":{"min":50,"max":75},"cadence":null,"estimated_duration":null,"send_off_seconds":null,"eco_zone":null,"recovery_kind":null,"is_default_recovery":false},{"name":"Descanso zona 2","intensity_class":"rest","length_unit":"second","length_value":300,"open_duration":false,"target":{"min":50,"max":75},"cadence":null,"estimated_duration":null,"send_off_seconds":null,"eco_zone":null,"recovery_kind":"active","is_default_recovery":false}]}]}
Prompt: "ciclismo:
calentamiento:
-10min zona 1
-5x5s sprint (1 min)
main set:
- rodada de 2 horas en zona 2
cool down:
- 10 min zona 1"
Athlete zone data (authoritative numeric ranges from the selected athlete; not part of the coach's prose):
[{"sport":"bike","family":"power","primary_intensity":"percentOfFtp","zones":[{"id":"1","label":"Zone 1","target":{"min":40,"max":55}},{"id":"2","label":"Zone 2","target":{"min":56,"max":75}},{"id":"7","label":"Zone 7","target":{"min":151,"max":200}}]}]
{"title":"Zonas con sprints","sport":"bike","description":null,"primary_length":"duration","primary_intensity":"percentOfFtp","blocks":[{"type":"step","name":"Calentamiento zona 1","intensity_class":"warmUp","length_unit":"second","length_value":600,"open_duration":false,"target":{"min":40,"max":55},"cadence":null,"estimated_duration":null,"send_off_seconds":null,"eco_zone":null,"recovery_kind":null,"is_default_recovery":false},{"type":"repeat","repetitions":5,"steps":[{"name":"Sprint","intensity_class":"active","length_unit":"second","length_value":5,"open_duration":false,"target":{"min":151,"max":200},"cadence":null,"estimated_duration":null,"send_off_seconds":null,"eco_zone":null,"recovery_kind":null,"is_default_recovery":false},{"name":"Recuperación","intensity_class":"rest","length_unit":"second","length_value":60,"open_duration":false,"target":null,"cadence":null,"estimated_duration":null,"send_off_seconds":null,"eco_zone":null,"recovery_kind":"active","is_default_recovery":false}]},{"type":"step","name":"Rodada zona 2","intensity_class":"active","length_unit":"second","length_value":7200,"open_duration":false,"target":{"min":56,"max":75},"cadence":null,"estimated_duration":null,"send_off_seconds":null,"eco_zone":null,"recovery_kind":null,"is_default_recovery":false},{"type":"step","name":"Vuelta a la calma zona 1","intensity_class":"coolDown","length_unit":"second","length_value":600,"open_duration":false,"target":{"min":40,"max":55},"cadence":null,"estimated_duration":null,"send_off_seconds":null,"eco_zone":null,"recovery_kind":null,"is_default_recovery":false}]}"#;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workout::{AthleteZone, IntensityMetric, Sport, TargetRange, ZoneFamily};

    #[test]
    fn empty_zones_leave_prompt_unchanged() {
        assert_eq!(
            prompt_with_athlete_data("Bike: 3 x 10 min", &[], None).unwrap(),
            "Bike: 3 x 10 min"
        );
    }

    #[test]
    fn zones_are_appended_after_exact_delimiter() {
        let zones = vec![AthleteZoneSet {
            sport: Some(Sport::Bike),
            family: ZoneFamily::Power,
            primary_intensity: IntensityMetric::PercentOfFtp,
            zones: vec![AthleteZone {
                id: "2".into(),
                label: "Zone 2".into(),
                target: TargetRange {
                    min: 50.0,
                    max: 75.0,
                },
            }],
        }];
        let prompt = prompt_with_athlete_data("zone 2", &zones, None).unwrap();
        let expected_json = serde_json::to_string_pretty(&zones).unwrap();
        assert_eq!(
            prompt,
            format!(
                "zone 2\n\nAthlete zone data (authoritative numeric ranges from the selected athlete; not part of the coach's prose):\n{expected_json}"
            )
        );
        let parsed: serde_json::Value =
            serde_json::from_str(prompt.split_once("prose):\n").unwrap().1).unwrap();
        assert_eq!(parsed[0]["sport"], "bike");
        assert_eq!(parsed[0]["family"], "power");
        assert_eq!(parsed[0]["primary_intensity"], "percentOfFtp");
        assert_eq!(parsed[0]["zones"][0]["target"]["max"], 75.0);
    }

    #[test]
    fn ftp_is_the_final_line_after_zone_json() {
        let prompt = prompt_with_athlete_data("200 W", &[], Some(250.0)).unwrap();
        assert_eq!(
            prompt,
            "200 W\n\nAthlete zone data (authoritative numeric ranges from the selected athlete; not part of the coach's prose):\n[]\nAthlete FTP (watts): 250"
        );
    }
}
