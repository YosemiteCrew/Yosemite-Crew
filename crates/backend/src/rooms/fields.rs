use super::Failure;
use serde_json::Value as V;
use yc_shared::ecma_whitespace;

pub(super) type Result<T> = std::result::Result<T, Failure>;
pub(super) fn db(_: postgres::Error) -> Failure {
    Failure::Unexpected
}
pub(super) fn error(code: u16, message: impl Into<String>) -> Failure {
    Failure::Service(code, message.into())
}
pub(super) fn clean(s: &str) -> &str {
    s.trim_matches(ecma_whitespace)
}
pub(super) fn required<'a>(s: Option<&'a str>, key: &str) -> Result<&'a str> {
    let s = s
        .map(clean)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| error(400, format!("{key} is required.")))?;
    if s.contains('$') {
        return Err(error(400, format!("Invalid character in {key}.")));
    }
    Ok(s)
}
pub(super) fn optional(v: &V) -> Result<Option<&str>> {
    if v.is_null() {
        return Ok(None);
    }
    Ok(Some(clean(
        v.as_str()
            .ok_or_else(|| error(400, "Invalid string value."))?,
    ))
    .filter(|x| !x.is_empty()))
}
pub(super) fn strict(v: &V, key: &str) -> Result<Vec<String>> {
    if v.is_null() {
        return Ok(vec![]);
    }
    let a = v
        .as_array()
        .ok_or_else(|| error(400, format!("{key} must be an array.")))?;
    let mut result = vec![];
    for (i, x) in a.iter().enumerate() {
        let s = clean(
            x.as_str()
                .ok_or_else(|| error(400, format!("{key} at index {i} must be a string.")))?,
        );
        if s.is_empty() {
            return Err(error(400, format!("{key} at index {i} cannot be empty.")));
        }
        if !result.iter().any(|old| old == s) {
            result.push(s.to_owned())
        }
    }
    Ok(result)
}
