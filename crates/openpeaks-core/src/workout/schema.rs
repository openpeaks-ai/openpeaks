use serde_json::{Map, Value, json};

const SPORTS: [&str; 9] = [
    "bike", "run", "swim", "mtb", "rowing", "walk", "x_train", "xc_ski", "other",
];
const PRIMARY_LENGTHS: [&str; 2] = ["duration", "distance"];
const INTENSITY_METRICS: [&str; 6] = [
    "percentOfFtp",
    "percentOfMaxHr",
    "percentOfThresholdHr",
    "percentOfThresholdPace",
    "rpe",
    "watt",
];
const LENGTH_UNITS: [&str; 2] = ["second", "meter"];
const INTENSITY_CLASSES: [&str; 5] = ["warmUp", "active", "rest", "coolDown", "other"];
const ECO_ZONES: [&str; 8] = [
    "a0",
    "a1",
    "a2",
    "ant",
    "above_ant",
    "map",
    "lac_cap",
    "lac_pow",
];
const RECOVERY_KINDS: [&str; 2] = ["active", "passive"];

fn nullable(inner: Value) -> Value {
    json!({ "anyOf": [inner, { "type": "null" }] })
}

fn string_enum(values: &[&str]) -> Value {
    json!({ "type": "string", "enum": values })
}

fn nullable_string_enum(values: &[&str]) -> Value {
    nullable(string_enum(values))
}

fn target_range_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "min": { "type": "number" },
            "max": { "type": "number" },
        },
        "required": ["min", "max"],
        "additionalProperties": false,
    })
}

fn step_schema(include_type: bool) -> Value {
    let mut properties = Map::new();
    if include_type {
        properties.insert("type".to_owned(), json!({ "const": "step" }));
    }
    properties.insert("name".to_owned(), json!({ "type": "string" }));
    properties.insert(
        "intensity_class".to_owned(),
        string_enum(&INTENSITY_CLASSES),
    );
    properties.insert("length_unit".to_owned(), string_enum(&LENGTH_UNITS));
    properties.insert("length_value".to_owned(), json!({ "type": "integer" }));
    properties.insert("open_duration".to_owned(), json!({ "type": "boolean" }));
    properties.insert("target".to_owned(), nullable(target_range_schema()));
    properties.insert("cadence".to_owned(), nullable(target_range_schema()));
    properties.insert(
        "estimated_duration".to_owned(),
        nullable(target_range_schema()),
    );
    properties.insert(
        "send_off_seconds".to_owned(),
        nullable(json!({ "type": "integer" })),
    );
    properties.insert("eco_zone".to_owned(), nullable_string_enum(&ECO_ZONES));
    properties.insert(
        "recovery_kind".to_owned(),
        nullable_string_enum(&RECOVERY_KINDS),
    );
    properties.insert(
        "is_default_recovery".to_owned(),
        json!({ "type": "boolean" }),
    );

    let required: Vec<Value> = properties
        .keys()
        .map(|key| Value::String(key.clone()))
        .collect();
    json!({
        "type": "object",
        "properties": properties,
        "required": required,
        "additionalProperties": false,
    })
}

fn block_schema() -> Value {
    let repeat_steps = step_schema(false);
    json!({
        "anyOf": [
            step_schema(true),
            {
                "type": "object",
                "properties": {
                    "type": { "const": "repeat" },
                    "repetitions": { "type": "integer" },
                    "steps": {
                        "type": "array",
                        "items": repeat_steps,
                    },
                },
                "required": ["type", "repetitions", "steps"],
                "additionalProperties": false,
            },
        ]
    })
}

pub fn workout_draft_schema() -> Value {
    let mut properties = Map::new();
    properties.insert("title".to_owned(), json!({ "type": "string" }));
    properties.insert("sport".to_owned(), nullable_string_enum(&SPORTS));
    properties.insert(
        "description".to_owned(),
        nullable(json!({ "type": "string" })),
    );
    properties.insert("primary_length".to_owned(), string_enum(&PRIMARY_LENGTHS));
    properties.insert(
        "primary_intensity".to_owned(),
        nullable_string_enum(&INTENSITY_METRICS),
    );
    properties.insert(
        "blocks".to_owned(),
        json!({
            "type": "array",
            "items": block_schema(),
        }),
    );

    let required: Vec<Value> = properties
        .keys()
        .map(|key| Value::String(key.clone()))
        .collect();
    json!({
        "type": "object",
        "properties": properties,
        "required": required,
        "additionalProperties": false,
    })
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;

    const ALLOWED: [&str; 8] = [
        "type",
        "enum",
        "const",
        "properties",
        "required",
        "additionalProperties",
        "items",
        "anyOf",
    ];

    fn check(value: &Value, path: &str) {
        let Some(object) = value.as_object() else {
            panic!("schema node {path} is not an object");
        };
        for key in object.keys() {
            assert!(
                ALLOWED.contains(&key.as_str()),
                "disallowed keyword {key} at {path}"
            );
        }
        if object.get("type").and_then(Value::as_str) == Some("object") {
            let properties = object
                .get("properties")
                .and_then(Value::as_object)
                .unwrap_or_else(|| panic!("object at {path} has no properties"));
            assert_eq!(
                object.get("additionalProperties"),
                Some(&Value::Bool(false)),
                "object at {path} must forbid additional properties"
            );
            let required: BTreeSet<&str> = object
                .get("required")
                .and_then(Value::as_array)
                .unwrap_or_else(|| panic!("object at {path} has no required"))
                .iter()
                .map(|v| v.as_str().expect("required entries are strings"))
                .collect();
            let keys: BTreeSet<&str> = properties.keys().map(String::as_str).collect();
            assert_eq!(
                required, keys,
                "required must list every property at {path}"
            );
            for (key, child) in properties {
                check(child, &format!("{path}.properties.{key}"));
            }
        }
        if let Some(items) = object.get("items") {
            check(items, &format!("{path}.items"));
        }
        if let Some(any_of) = object.get("anyOf").and_then(Value::as_array) {
            for (index, branch) in any_of.iter().enumerate() {
                check(branch, &format!("{path}.anyOf[{index}]"));
            }
        }
    }

    #[test]
    fn schema_is_strict_and_uses_only_allowed_keywords() {
        let schema = workout_draft_schema();
        check(&schema, "$");
        assert_eq!(schema["type"], json!("object"));
        assert_eq!(
            schema["properties"]["blocks"]["items"]["anyOf"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
        // Repeat steps schema has no `type` property (nested repeats unrepresentable).
        let repeat_branch = &schema["properties"]["blocks"]["items"]["anyOf"][1];
        let repeat_step = &repeat_branch["properties"]["steps"]["items"];
        assert!(repeat_step["properties"].get("type").is_none());
        assert!(repeat_step["properties"].get("repetitions").is_none());
        let step_branch = &schema["properties"]["blocks"]["items"]["anyOf"][0];
        assert_eq!(step_branch["properties"]["type"]["const"], json!("step"));

        // The schema compiles and accepts a complete draft, rejecting extra keys.
        let validator = jsonschema::validator_for(&schema).unwrap();
        let valid = json!({
            "title": "Workout",
            "sport": "bike",
            "description": null,
            "primary_length": "duration",
            "primary_intensity": "percentOfFtp",
            "blocks": [
                {
                    "type": "step",
                    "name": "Main",
                    "intensity_class": "active",
                    "length_unit": "second",
                    "length_value": 600,
                    "open_duration": false,
                    "target": { "min": 80, "max": 90 },
                    "cadence": null,
                    "estimated_duration": null,
                    "send_off_seconds": null,
                    "eco_zone": null,
                    "recovery_kind": null,
                    "is_default_recovery": false
                },
                {
                    "type": "repeat",
                    "repetitions": 3,
                    "steps": [{
                        "name": "Effort",
                        "intensity_class": "active",
                        "length_unit": "second",
                        "length_value": 60,
                        "open_duration": false,
                        "target": { "min": 110, "max": 120 },
                        "cadence": null,
                        "estimated_duration": null,
                        "send_off_seconds": 120,
                        "eco_zone": "ant",
                        "recovery_kind": null,
                        "is_default_recovery": false
                    }]
                }
            ]
        });
        assert!(
            validator.is_valid(&valid),
            "{:?}",
            validator.iter_errors(&valid).collect::<Vec<_>>()
        );
        let mut extra = valid.clone();
        extra["unexpected"] = json!(true);
        assert!(!validator.is_valid(&extra));
        let mut missing = valid.clone();
        missing.as_object_mut().unwrap().remove("description");
        assert!(!validator.is_valid(&missing));
    }
}
