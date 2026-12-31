//! Prepare the selected files before sending a task. Keep the form's file order.

pub mod retention;
use super::{
    Effects, Pending, Scope, Value, first, json,
    screen::attachments::media::{LIMIT, allowed},
};
use retention::{Placement, Selection, Uploaded};
use std::{future::poll_fn, task::Poll};
use yc_shared::ecma_whitespace;

const FAILED: &str = "Please try again.";

/// Bind all operations to the same mounted account and the selected files.
/// Cancellation drops outstanding futures. Progress belongs to this editor.
pub trait Transport {
    /// Confirm access to the pet and every saved document. Return display text only.
    fn authorize(
        &self,
        companion: &str,
        files: &[Value],
    ) -> impl Future<Output = Result<(), &'static str>>;
    fn request(&self, path: &str, body: Value) -> impl Future<Output = Result<Value, ()>>;
    /// Resolve only a granted picker selection. Respect the limit while reading.
    fn selected(&self, uri: &str, limit: u64) -> impl Future<Output = Result<Vec<u8>, ()>>;
    /// Persist the pending destination before allowing transfer. Reuse an
    /// earlier selection only after reconciling its exact stored version.
    /// Keep a reservation through task settlement, including after app exit.
    fn reserve(&self, file: Selection<'_>) -> impl Future<Output = Result<Placement, ()>>;
    /// Check the destination against the configured storage service. Send these
    /// exact bytes with their actual length and type. Do not follow redirects.
    /// Persist the provider's confirmation on the original reservation before
    /// returning it, even if the editor is no longer active.
    fn put(
        &self,
        key: &str,
        url: &str,
        mime: &str,
        bytes: Vec<u8>,
    ) -> impl Future<Output = Result<Uploaded, ()>>;
    fn progress(&self, percent: u8);
}

fn present(value: &Value) -> Option<&str> {
    value
        .as_str()
        .filter(|s| !s.trim_matches(ecma_whitespace).is_empty())
}

fn ready(file: &Value) -> bool {
    if !file["key"].is_null() {
        return present(&file["key"]).is_some();
    }
    (file["status"].is_null() || file["status"] == "ready")
        && present(&file["uri"])
            .is_some_and(|s| s.starts_with("file://") || s.starts_with("content://"))
        && file["type"].as_str().is_some_and(allowed)
}

/// Progress ends on failure, cancellation and successful delivery alike.
struct Progress<'a, T: Transport>(&'a T);
impl<T: Transport> Drop for Progress<'_, T> {
    fn drop(&mut self) {
        self.0.progress(0)
    }
}

impl<E: Effects> Pending<'_, '_, E> {
    fn active_upload(&self) -> Result<(), ()> {
        self.current().map_err(|_| ())
    }

    async fn transfer(&self, file: &mut Value, scope: Scope) -> Result<(), ()> {
        self.active_upload()?;
        if file["key"].is_null() {
            let host = self.editor.effects;
            let mime = file["type"].as_str().ok_or(())?;
            let reply = host
                .request(
                    "/v1/document/mobile/upload-url",
                    json!({"mimeType":mime,"companionId":self.companion}),
                )
                .await?;
            self.active_upload()?;
            let data = first(&reply, &["data"]).unwrap_or(&reply);
            let url = first(data, &["uploadUrl", "url", "signedUrl", "uploadURL"])
                .and_then(present)
                .filter(|s| s.starts_with("https://"))
                .ok_or(())?;
            let key = first(data, &["key", "fileKey", "storageKey", "filePath"])
                .and_then(present)
                .ok_or(())?;
            let uri = file["uri"].as_str().ok_or(())?;
            let bytes = host.selected(uri, LIMIT).await?;
            self.active_upload()?;
            if bytes.is_empty()
                || bytes.len() as u64 > LIMIT
                || file["size"]
                    .as_u64()
                    .is_some_and(|size| size != 0 && size != bytes.len() as u64)
            {
                return Err(());
            }
            let selection = Selection {
                companion: &self.companion,
                task: self.existing.as_ref().map(|t| t.task.as_str()),
                scope,
                picker_id: present(&file["id"]),
                mime,
                bytes: &bytes,
                key,
            };
            let placement = host.reserve(selection).await?;
            self.active_upload()?;
            if placement.issued != key {
                return Err(());
            }
            let (key, returned) = if let Some(previous) = placement.reuse {
                (previous, None)
            } else {
                let uploaded = host.put(key, url, mime, bytes).await?;
                self.active_upload()?;
                if uploaded.0 != key {
                    return Err(());
                }
                (
                    key.to_owned(),
                    first(data, &["fileUrl", "publicUrl"]).and_then(Value::as_str),
                )
            };
            let location = returned.map(str::to_owned).unwrap_or_else(|| {
                let root = host.attachment_base();
                let root = root.strip_suffix('/').unwrap_or(root);
                format!("{root}/{}", key.trim_matches('/'))
            });
            file["key"] = json!(key);
            for name in ["s3Url", "downloadUrl", "viewUrl"] {
                file[name] = json!(location)
            }
        }
        file["status"] = json!("ready");
        Ok(())
    }

    pub(super) async fn upload_files(
        &self,
        mut files: Vec<Value>,
        scope: Scope,
    ) -> Result<Vec<Value>, String> {
        let host = self.editor.effects;
        let _progress = Progress(host);
        if !files.iter().all(ready) {
            return Err(FAILED.into());
        }
        host.authorize(&self.companion, &files).await?;
        let total = files.len();
        let mut done = 0;
        // Bound memory to two selected files at a time, including slow uploads.
        for pair in files.chunks_mut(2) {
            let mut active: Vec<_> = pair
                .iter_mut()
                .map(|file| Box::pin(self.transfer(file, scope)))
                .collect();
            poll_fn(|cx| {
                let before = done;
                let mut failed = false;
                let mut i = 0;
                while i < active.len() {
                    match active[i].as_mut().poll(cx) {
                        Poll::Pending => i += 1,
                        Poll::Ready(Err(())) => {
                            failed = true;
                            break;
                        }
                        Poll::Ready(Ok(())) => {
                            drop(active.remove(i));
                            done += 1;
                        }
                    }
                }
                // Start both transfers before publishing progress for an existing document.
                for completed in before + 1..=done {
                    host.progress(((100 * completed + total / 2) / total) as u8);
                }
                if failed {
                    Poll::Ready(Err(FAILED))
                } else if active.is_empty() {
                    Poll::Ready(Ok(()))
                } else {
                    Poll::Pending
                }
            })
            .await?;
        }
        Ok(files)
    }
}
