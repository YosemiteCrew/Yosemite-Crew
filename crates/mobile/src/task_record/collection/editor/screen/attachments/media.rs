//! File metadata shared by the photo and document pickers.

use super::{Device, Notice, Value, json};
use yc_shared::ecma_whitespace;

pub(in crate::task_record::collection::editor) const LIMIT: u64 = 5 * 1024 * 1024;
const BINARY: &str = "application/octet-stream";
const FORMATS: [(&str, &str); 15] = [
    ("jpg", "image/jpeg"),
    ("jpeg", "image/jpeg"),
    ("png", "image/png"),
    ("heic", "image/heic"),
    ("heif", "image/heif"),
    ("webp", "image/webp"),
    ("pdf", "application/pdf"),
    ("doc", "application/msword"),
    (
        "docx",
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
    ),
    ("xls", "application/vnd.ms-excel"),
    (
        "xlsx",
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
    ),
    ("ppt", "application/vnd.ms-powerpoint"),
    (
        "pptx",
        "application/vnd.openxmlformats-officedocument.presentationml.presentation",
    ),
    ("txt", "text/plain"),
    ("jpg", "image/jpg"),
];

#[derive(Default)]
pub struct File {
    pub uri: String,
    pub name: String,
    pub mime: String,
    pub size: Option<u64>,
    /// Available export types for a virtual document, in provider order.
    pub exports: Vec<String>,
}

fn normalized(mime: &str) -> String {
    mime.split(';')
        .next()
        .unwrap_or_default()
        .trim_matches(ecma_whitespace)
        .to_ascii_lowercase()
}

fn extension(name: &str) -> Option<&str> {
    name.rsplit_once('.')
        .map(|(_, ext)| ext)
        .filter(|e| !e.is_empty() && !e.contains('/'))
}

fn from_extension(name: &str) -> Option<&'static str> {
    let ext = extension(name)?;
    FORMATS
        .iter()
        .find(|f| f.0.eq_ignore_ascii_case(ext))
        .map(|f| f.1)
}

pub(in crate::task_record::collection::editor) fn allowed(mime: &str) -> bool {
    FORMATS.iter().any(|f| f.1 == mime)
}

fn local(uri: &str) -> String {
    if uri.starts_with("file://") || uri.starts_with("content://") {
        uri.into()
    } else {
        format!("file://{uri}")
    }
}

fn size(uri: &str, known: Option<u64>, device: &impl Device) -> Result<u64, Notice> {
    let measured = known
        .filter(|v| *v != 0)
        .or_else(|| {
            let path = uri.strip_prefix("file://").unwrap_or(uri);
            [uri, &local(uri), path].into_iter().find_map(|s| {
                device
                    .size(s.strip_prefix("file://").unwrap_or(s))
                    .filter(|n| *n > 0)
            })
        })
        .ok_or(Notice::Unreadable)?;
    if measured > LIMIT {
        Err(Notice::TooLarge)
    } else {
        Ok(measured)
    }
}

fn name(raw: &str, ext: &str, now: i64) -> String {
    let trimmed = raw.trim_matches(ecma_whitespace);
    if trimmed.is_empty() {
        format!("document-{now}.{ext}")
    } else {
        trimmed.to_owned()
    }
}

impl File {
    fn mime(&self) -> String {
        let given = normalized(&self.mime);
        if given.is_empty() {
            from_extension(&self.name).unwrap_or(BINARY).into()
        } else {
            given
        }
    }

    pub(super) fn image(&self, device: &impl Device, now: i64) -> Result<Value, Notice> {
        if self.uri.is_empty() {
            return Err(Notice::Unreadable);
        }
        let kind = self.mime();
        if !kind.starts_with("image/")
            || !allowed(&kind)
            || (extension(&self.name).is_some() && from_extension(&self.name).is_none())
        {
            return Err(Notice::Unsupported);
        }
        if self.size.is_none() && !self.uri.starts_with("file://") {
            return Err(Notice::Unreadable);
        }
        let len = size(&self.uri, self.size, device)?;
        Ok(
            json!({"uri":local(&self.uri),"name":name(&self.name,"jpg",now),"type":kind,"size":len,"status":"ready"}),
        )
    }

    pub(super) fn pending(&self, now: i64, id: &str) -> (Value, Value) {
        let mut exports = self.exports.iter().map(|s| normalized(s));
        let export = exports.find(|s| allowed(s)).or_else(|| {
            self.exports
                .first()
                .map(|s| normalized(s))
                .filter(|s| !s.is_empty())
        });
        let mime = export.clone().unwrap_or_else(|| self.mime());
        let ext = FORMATS.iter().find(|f| f.1 == mime).map_or(
            if mime.starts_with("image/") {
                "jpg"
            } else {
                "bin"
            },
            |f| f.0,
        );
        let mut copy = json!({"uri":self.uri,"fileName":name(&self.name,if export.as_deref().is_some_and(|s|s.starts_with("image/")){"jpg"}else{"pdf"},now)});
        if let Some(format) = export {
            copy["convertVirtualFileToType"] = format.into();
        }
        (
            json!({"id":id,"uri":"","name":name(&self.name,ext,now),"type":mime,"size":self.size.unwrap_or_default(),"status":"pending"}),
            copy,
        )
    }
}

pub(super) fn copied(
    file: &mut Value,
    uri: Option<&str>,
    device: &impl Device,
) -> Result<(), Notice> {
    let uri = uri.filter(|u| !u.is_empty()).ok_or(Notice::Unreadable)?;
    let mime = file["type"].as_str().unwrap_or_default();
    let kind = if mime == BINARY {
        from_extension(file["name"].as_str().unwrap_or_default()).unwrap_or(BINARY)
    } else {
        mime
    };
    if !allowed(kind) {
        return Err(Notice::Unsupported);
    }
    let measured = size(uri, file["size"].as_u64(), device)?;
    file["type"] = json!(kind);
    file["uri"] = local(uri).into();
    file["size"] = measured.into();
    file["status"] = "ready".into();
    Ok(())
}
