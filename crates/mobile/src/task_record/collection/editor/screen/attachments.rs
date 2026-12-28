//! Document controls shared by add, reuse and edit.

pub(in crate::task_record::collection::editor) mod media;
use super::{Effects, Screen, Stop, Value, json};
pub use media::File;
use std::rc::Rc;

/// Supply a fresh identifier and sizes measured on the device for this selection.
pub trait Device {
    fn id(&self) -> String;
    fn size(&self, path: &str) -> Option<u64>;
    /// Copy failures are delivered before sizing the next selection.
    fn notice(&self, notice: Notice);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Permission {
    Granted,
    Limited,
    Denied,
    Blocked,
    Unavailable,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Notice {
    PermissionBlocked,
    PermissionRequired,
    PermissionError,
    CameraUnavailable,
    CameraFailed,
    GalleryFailed,
    Unsupported,
    Unreadable,
    TooLarge,
    CannotOpen,
    InProgress,
    UploadFailed,
}

impl Notice {
    /// Shared alert labels. The size message is displayed verbatim.
    pub fn message(self) -> (&'static str, &'static str) {
        match self {
            Self::PermissionBlocked => ("cameraPermissionBlocked", "cameraPermissionBlockedBody"),
            Self::PermissionRequired => ("permissionRequired", "permissionRequiredBody"),
            Self::PermissionError => ("permissionError", "permissionErrorBody"),
            Self::CameraUnavailable => ("cameraUnavailable", "cameraUnavailableBody"),
            Self::CameraFailed => ("cameraUnavailable", "cameraUnavailableBody2"),
            Self::GalleryFailed => ("unableToOpenGallery", "unableToOpenGalleryBody"),
            Self::Unsupported => ("unsupportedFile", "unsupportedFileBody"),
            Self::Unreadable => ("unableToReadFile", "unableToReadFileBody"),
            Self::TooLarge => ("fileTooLarge", "Each file must be 5 MB or smaller."),
            Self::CannotOpen => ("unsupportedFile", "unsupportedFileBody2"),
            Self::InProgress => ("pleaseWait", "pleaseWaitBody"),
            Self::UploadFailed => ("uploadFailed", "uploadFailedBody"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Camera,
    Gallery,
    Drive,
}

pub enum Action<'a> {
    Enable(bool),
    Add,
    Choose(Source),
    Remove(&'a str),
    Confirm,
    Dismiss,
}

pub enum Reply {
    Permission(Permission),
    Photo(Option<File>),
    Documents(Vec<File>),
    Copied(Vec<Option<String>>),
    Cancelled,
    Failed(Notice),
}

pub enum Effect {
    Open,
    Delete,
    Close,
    Request(Request),
    Alert(Notice),
}

enum Step {
    Check,
    Request,
    Camera,
    Gallery,
    Drive,
    Copy { ids: Vec<String>, files: Vec<Value> },
}

/// Return the request with its result. Each operation belongs to one mounted form.
pub struct Request {
    identity: Rc<()>,
    step: Step,
}

impl Request {
    pub fn command(&self) -> (&'static str, Value) {
        match &self.step {
            Step::Check => ("check", Value::Null),
            Step::Request => ("request", Value::Null),
            Step::Camera => (
                "camera",
                json!({"mediaType":"photo","quality":0.8,"saveToPhotos":false}),
            ),
            Step::Gallery => ("gallery", json!({"mediaType":"photo","selectionLimit":1})),
            Step::Drive => (
                "drive",
                json!({"allowMultiSelection":true,"presentationStyle":"formSheet","transitionStyle":"coverVertical","type":["images","pdf","doc","docx","xls","xlsx","ppt","pptx","plainText"]}),
            ),
            Step::Copy { files, .. } => (
                "copy",
                json!({"files":files,"destination":"documentDirectory"}),
            ),
        }
    }
}

#[derive(Default)]
pub(super) struct Controls {
    active: Option<Rc<()>>,
    adding: bool,
    deleting: Option<String>,
}

impl Controls {
    pub(super) fn busy(&self) -> bool {
        self.active.is_some()
    }
    fn request(&mut self, step: Step) -> Effect {
        let identity = Rc::new(());
        self.active = Some(Rc::clone(&identity));
        Effect::Request(Request { identity, step })
    }
    fn permission(&mut self, state: Permission, asked: bool) -> Effect {
        use Permission::{Blocked, Denied, Failed, Granted, Limited, Unavailable};
        match state {
            Granted | Limited => self.request(Step::Camera),
            Failed => Effect::Alert(Notice::PermissionError),
            _ if asked => Effect::Alert(Notice::PermissionRequired),
            Blocked => Effect::Alert(Notice::PermissionBlocked),
            Unavailable => Effect::Alert(Notice::CameraUnavailable),
            Denied => self.request(Step::Request),
        }
    }
}

fn index(files: &[Value], id: &str) -> Result<usize, Stop> {
    let mut matching = files
        .iter()
        .enumerate()
        .filter(|(_, file)| file["id"] == id);
    let (ix, _) = matching.next().ok_or(Stop::InvalidChoice)?;
    if id.is_empty() || matching.next().is_some() {
        return Err(Stop::InvalidChoice);
    }
    Ok(ix)
}

fn next_id(files: &[Value], device: &impl Device) -> Result<String, Stop> {
    let id = device.id();
    if id.trim().is_empty() || files.iter().any(|f| f["id"] == id) {
        return Err(Stop::InvalidChoice);
    }
    Ok(id)
}

impl<E: Effects> Screen<'_, '_, E> {
    fn files(&self) -> Result<&[Value], Stop> {
        self.values["attachments"]
            .as_array()
            .map(Vec::as_slice)
            .ok_or(Stop::InvalidChoice)
    }

    pub fn attachment_view(&self) -> Result<Value, Stop> {
        self.current()?;
        let enabled = self.values["attachDocuments"] == true;
        let files = self.files()?;
        let mut buttons = Vec::new();
        if enabled {
            for f in files {
                buttons.push((
                    "button",
                    format!("Remove {}", f["name"].as_str().unwrap_or_default()),
                ))
            }
            buttons.push((
                "button",
                if files.is_empty() {
                    "Upload documents"
                } else {
                    "Add more documents"
                }
                .into(),
            ));
        }
        let name = self
            .documents
            .deleting
            .as_ref()
            .and_then(|id| files.iter().find(|f| f["id"] == *id))
            .and_then(|f| f["name"].as_str())
            .unwrap_or("this file");
        Ok(
            json!({"label":"Attach document","enabled":enabled,"buttons":buttons,"confirm":name,
 "emptySubtitle":"Only DOC, PDF, PNG, JPEG formats with max size 5 MB","error":self.errors.get("attachments")}),
        )
    }

    pub fn attachment(&mut self, action: Action<'_>) -> Result<Vec<Effect>, Stop> {
        self.current()?;
        if let Action::Enable(on) = action {
            if !on {
                self.documents.adding = false;
                self.documents.deleting = None;
            }
            self.change("attachDocuments", Value::Bool(on))?;
            return Ok(vec![]);
        }
        if self.values["attachDocuments"] != true {
            return Err(Stop::InvalidChoice);
        }
        let effects = match action {
            Action::Add
                if !self.documents.busy()
                    && self.documents.deleting.is_none()
                    && !self.documents.adding =>
            {
                self.documents.adding = true;
                vec![Effect::Open]
            }
            Action::Choose(source) if self.documents.adding => {
                self.documents.adding = false;
                let step = match source {
                    Source::Camera => Step::Check,
                    Source::Gallery => Step::Gallery,
                    Source::Drive => Step::Drive,
                };
                vec![self.documents.request(step), Effect::Close]
            }
            Action::Remove(id) if !self.documents.adding && self.documents.deleting.is_none() => {
                index(self.files()?, id)?;
                self.documents.deleting = Some(id.into());
                vec![Effect::Delete]
            }
            Action::Confirm => {
                let id = self.documents.deleting.take().ok_or(Stop::InvalidChoice)?;
                let mut files = self.files()?.to_vec();
                files.remove(index(&files, &id)?);
                self.write("attachments", Value::Array(files));
                vec![Effect::Close]
            }
            Action::Dismiss => {
                self.documents.adding = false;
                self.documents.deleting = None;
                vec![]
            }
            _ => return Err(Stop::InvalidChoice),
        };
        Ok(effects)
    }

    fn pending_files(
        &mut self,
        device: &impl Device,
        items: Vec<File>,
    ) -> Result<Vec<Effect>, Stop> {
        if items.is_empty() {
            return Ok(vec![]);
        }
        let mut rows = self.files()?.to_vec();
        let mut ids = Vec::new();
        let mut files = Vec::new();
        for file in items {
            let id = next_id(&rows, device)?;
            let (entry, copy) = file.pending(self.editor.effects.now().unix_ms(), &id);
            ids.push(id);
            files.push(copy);
            rows.push(entry);
        }
        self.current()?;
        self.write("attachments", Value::Array(rows));
        Ok(vec![self.documents.request(Step::Copy { ids, files })])
    }

    fn finish_copies(
        &mut self,
        ids: &[String],
        results: &[Option<String>],
        device: &impl Device,
    ) -> Result<Vec<Effect>, Stop> {
        let mut rows = self.files()?.to_vec();
        for (i, id) in ids.iter().enumerate() {
            let Some(pos) = rows
                .iter()
                .position(|f| f["id"] == *id && f["status"] == "pending")
            else {
                continue;
            };
            let copied = media::copied(
                &mut rows[pos],
                results.get(i).and_then(Option::as_deref),
                device,
            );
            self.current()?;
            if let Err(message) = copied {
                rows.remove(pos);
                device.notice(message);
                self.current()?;
            }
        }
        if self
            .documents
            .deleting
            .as_ref()
            .is_some_and(|id| index(&rows, id).is_err())
        {
            self.documents.deleting = None;
        }
        self.write("attachments", Value::Array(rows));
        Ok(vec![])
    }

    pub fn received_files(
        &mut self,
        request: Request,
        reply: Reply,
        device: &impl Device,
    ) -> Result<Vec<Effect>, Stop> {
        self.current()?;
        if !self
            .documents
            .active
            .as_ref()
            .is_some_and(|key| Rc::ptr_eq(key, &request.identity))
        {
            return Err(Stop::Unavailable);
        }
        self.documents.active = None;
        let result = match (request.step, reply) {
            (Step::Check, Reply::Permission(p)) => self.documents.permission(p, false),
            (Step::Request, Reply::Permission(p)) => self.documents.permission(p, true),
            (Step::Camera | Step::Gallery, Reply::Photo(Some(asset))) => {
                match asset.image(device, self.editor.effects.now().unix_ms()) {
                    Ok(mut file) => {
                        let mut files = self.files()?.to_vec();
                        file["id"] = next_id(&files, device)?.into();
                        self.current()?;
                        files.push(file);
                        self.write("attachments", Value::Array(files));
                        return Ok(vec![]);
                    }
                    Err(n) => Effect::Alert(n),
                }
            }
            (Step::Camera | Step::Gallery, Reply::Photo(None)) => return Ok(vec![]),
            (Step::Drive, Reply::Documents(items)) => return self.pending_files(device, items),
            (Step::Copy { ids, .. }, Reply::Copied(results)) => {
                return self.finish_copies(&ids, &results, device);
            }
            (Step::Copy { ids, .. }, other) => {
                let mut files = self.files()?.to_vec();
                if self
                    .documents
                    .deleting
                    .as_ref()
                    .is_some_and(|id| ids.contains(id))
                {
                    self.documents.deleting = None;
                }
                files.retain(|f| !ids.iter().any(|id| f["id"] == *id));
                self.write("attachments", Value::Array(files));
                if matches!(other, Reply::Cancelled) {
                    return Ok(vec![]);
                }
                Effect::Alert(Notice::UploadFailed)
            }
            (_, Reply::Cancelled) => return Ok(vec![]),
            (_, Reply::Failed(error)) => Effect::Alert(error),
            _ => return Err(Stop::InvalidChoice),
        };
        Ok(vec![result])
    }
}
