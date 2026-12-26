use rmcp::model::{CallToolResponse, CallToolResult, ContentBlock};
use serde_json::Value;

pub fn success(text: String) -> CallToolResponse {
    let mut result = CallToolResult::success(vec![ContentBlock::text(text)]);
    result.is_error = None;
    result.into()
}

pub fn error(text: String) -> CallToolResponse {
    CallToolResult::error(vec![ContentBlock::text(text)]).into()
}

pub fn failure(status: u16, body: &Value, appointment: bool) -> String {
    let message = body["message"]
        .as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| format!("Request failed with HTTP {status}."));
    let guidance = match status {
        401 => {
            "The API key was rejected. Check YC_API_KEY, and that the key has not been revoked or expired in the developer portal."
        }
        403 => {
            "The key or the account lacks access. A 403 here means either the key is missing the scope this tool needs, or the key owner is not an active member of the organisation with permission to read it."
        }
        404 => {
            "Not found. The record does not exist, or it belongs to an organisation this key cannot read - the API does not distinguish the two."
        }
        429 => {
            "Rate limited or out of monthly quota. Wait for the window to reset, or upgrade the developer plan."
        }
        _ => return message,
    };
    let scope = if status == 403 && appointment {
        " This tool needs the \"appointments:read\" scope."
    } else {
        ""
    };
    format!("{message} {guidance}{scope}")
}

fn append_json(value: &Value, depth: usize, output: &mut String) {
    let indent = "  ".repeat(depth);
    match value {
        Value::Number(number) => {
            output.push_str(ryu_js::Buffer::new().format(number.as_f64().unwrap()))
        }
        Value::Array(values) if !values.is_empty() => {
            output.push('[');
            for (index, item) in values.iter().enumerate() {
                if index > 0 {
                    output.push(',');
                }
                output.push_str(&format!("\n{indent}  "));
                append_json(item, depth + 1, output);
            }
            output.push_str(&format!("\n{indent}]"));
        }
        Value::Object(object) if !object.is_empty() => {
            let mut fields: Vec<_> = object.iter().collect();
            fields.sort_by_key(|(name, _)| {
                name.parse::<u32>()
                    .ok()
                    .filter(|n| n.to_string() == **name)
                    .unwrap_or(u32::MAX)
            });
            output.push('{');
            for (index, (key, item)) in fields.into_iter().enumerate() {
                if index > 0 {
                    output.push(',');
                }
                output.push_str(&format!("\n{indent}  {}: ", Value::from(key.as_str())));
                append_json(item, depth + 1, output);
            }
            output.push_str(&format!("\n{indent}}}"));
        }
        other => output.push_str(&other.to_string()),
    }
}

pub fn pretty(value: &Value) -> String {
    let mut text = String::new();
    append_json(value, 0, &mut text);
    text
}
