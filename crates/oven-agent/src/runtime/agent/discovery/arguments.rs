//! Basic guard for tool_invoke. Supports single primitive types, required,
//! properties, additionalProperties, items, enum, const and false schemas.
//! No coercion, reference resolution, combinators, patterns or range checks.
//! The original tool still validates and executes through the ordinary gates.
use serde_json::Value;

pub(super) fn validate(schema: &Value, input: &Value) -> Result<(), String> {
    let kind = schema["type"].as_str();
    let valid = match kind {
        Some("integer") => input.is_i64() || input.is_u64(),
        Some("number") => input.is_number(),
        Some("object") => input.is_object(),
        Some("array") => input.is_array(),
        Some("string") => input.is_string(),
        Some("boolean") => input.is_boolean(),
        Some("null") => input.is_null(),
        _ => true,
    };
    if !valid
        || schema == false
        || schema.get("const").is_some_and(|v| v != input)
        || schema["enum"]
            .as_array()
            .is_some_and(|values| !values.contains(input))
    {
        return Err(format!("expected {}", kind.unwrap_or("allowed value")));
    }
    if let Some(object) = input.as_object() {
        for field in schema["required"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            if !object.contains_key(field) {
                return Err(format!("missing argument {field}"));
            }
        }
        for (key, value) in object {
            let property = schema["properties"]
                .get(key)
                .unwrap_or(&schema["additionalProperties"]);
            validate(property, value).map_err(|e| format!("{key}: {e}"))?;
        }
    }
    if let Some(list) = input.as_array() {
        for item in list {
            validate(&schema["items"], item)?;
        }
    }
    Ok(())
}
