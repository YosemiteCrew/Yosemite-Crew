use rmcp::model::{JsonObject, Tool};
use serde_json::Value;

fn kind(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

fn page_size(value: &Value, rule: &Value) -> Option<String> {
    let Some(n) = value.as_f64() else {
        return Some(format!(
            "Invalid input: expected number, received {}",
            kind(value)
        ));
    };
    if n.fract() != 0.0 {
        return Some("Invalid input: expected int, received number".into());
    }
    if let Some(min) = rule["minimum"].as_f64()
        && n < min
    {
        return Some(format!("Too small: expected number to be >={min}"));
    }
    if let Some(max) = rule["maximum"].as_f64()
        && n > max
    {
        return Some(format!("Too big: expected number to be <={max}"));
    }
    None
}

fn check_field(name: &str, value: &Value, rule: &Value, errors: &mut Vec<String>) {
    if let Some(choices) = rule["enum"].as_array() {
        if !choices.contains(value) {
            let options = choices
                .iter()
                .map(Value::to_string)
                .collect::<Vec<_>>()
                .join("|");
            errors.push(format!(
                "Invalid option: expected one of {options} at {name}"
            ));
        }
    } else if rule["type"] == "integer" {
        if let Some(error) = page_size(value, rule) {
            errors.push(format!("{error} at {name}"));
        }
    } else {
        if !value.is_string() {
            errors.push(format!(
                "Invalid input: expected string, received {} at {name}",
                kind(value)
            ));
        }
        if rule["minLength"] == 1 {
            if value == "" {
                errors.push(format!(
                    "Too small: expected string to have >=1 characters at {name}"
                ));
            }
            if value.as_array().is_some_and(Vec::is_empty) {
                errors.push(format!(
                    "Too small: expected array to have >=1 items at {name}"
                ));
            }
        }
    }
}

pub fn validate(tool: &Tool, args: &JsonObject) -> Result<(), String> {
    let schema = &tool.input_schema;
    let required = schema.get("required").and_then(Value::as_array);
    let mut errors = Vec::new();
    let properties = schema["properties"]
        .as_object()
        .ok_or("Missing tool properties.")?;
    for (name, rule) in properties {
        if let Some(value) = args.get(name) {
            check_field(name, value, rule, &mut errors);
        } else if required.is_some_and(|fields| fields.iter().any(|field| field == name)) {
            errors.push(format!(
                "Invalid input: expected string, received undefined at {name}"
            ));
        }
    }
    if errors.is_empty() {
        return Ok(());
    }
    Err(format!(
        "MCP error -32602: Input validation error: Invalid arguments for tool {}: {}",
        tool.name,
        errors.join("\n")
    ))
}
