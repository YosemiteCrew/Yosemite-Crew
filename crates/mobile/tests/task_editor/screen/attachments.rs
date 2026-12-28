use super::{
    Action as Field, Back, Companion, EDIT, PET, Phone, Route, Scope, Screen, Stop, Value, json,
    profile, ready, row,
};
use std::cell::{Cell, RefCell};
use yc_mobile::task_record::collection::editor::screen::attachments::{
    Action, Device, Effect, File, Notice, Permission, Reply, Request, Source,
};

#[derive(Default)]
struct Files {
    seq: Cell<usize>,
    bytes: Option<u64>,
    events: RefCell<Vec<String>>,
}
impl Device for Files {
    fn id(&self) -> String {
        let n = self.seq.get() + 1;
        self.seq.set(n);
        format!("doc-{n}")
    }
    fn notice(&self, n: Notice) {
        self.events.borrow_mut().push(n.message().0.to_owned())
    }
    fn size(&self, path: &str) -> Option<u64> {
        self.events.borrow_mut().push(path.into());
        self.bytes
    }
}

fn picker(s: &mut Screen<'_, '_, Phone>, source: Source) -> Request {
    s.attachment(Action::Enable(true)).unwrap();
    assert!(matches!(
        s.attachment(Action::Add).unwrap().as_slice(),
        [Effect::Open]
    ));
    let mut items = s.attachment(Action::Choose(source)).unwrap();
    assert!(matches!(items.pop(), Some(Effect::Close)));
    take(items)
}
fn take(mut items: Vec<Effect>) -> Request {
    assert_eq!(items.len(), 1);
    let Effect::Request(r) = items.pop().unwrap() else {
        panic!("missing device request")
    };
    r
}
fn alert(items: Vec<Effect>) -> (&'static str, &'static str) {
    let [Effect::Alert(n)] = items.as_slice() else {
        panic!("missing message")
    };
    n.message()
}
fn file(name: &str) -> File {
    File {
        name: name.into(),
        uri: "file:///sample".into(),
        size: Some(100),
        ..File::default()
    }
}
fn attach(s: &mut Screen<'_, '_, Phone>, d: &Files, file: File) -> Vec<Effect> {
    let call = picker(s, Source::Gallery);
    s.received_files(call, Reply::Photo(Some(file)), d).unwrap()
}
fn drive(s: &mut Screen<'_, '_, Phone>, d: &Files, files: Vec<File>) -> Request {
    let call = picker(s, Source::Drive);
    take(s.received_files(call, Reply::Documents(files), d).unwrap())
}
fn files(s: &Screen<'_, '_, Phone>) -> Value {
    s.view().unwrap()["fields"]["attachments"].clone()
}

#[test]
fn camera_requests_permission_only_when_needed_and_never_opens_on_failure() {
    let phone = Phone::seeded(false, false);
    let editor = phone.editor();
    let (mut ui, _) = Screen::mount(&editor, profile(), EDIT).unwrap();
    let device = Files::default();
    for (access, reason) in [
        (Permission::Failed, "permissionError"),
        (Permission::Blocked, "cameraPermissionBlocked"),
        (Permission::Unavailable, "cameraUnavailable"),
        (Permission::Denied, "permissionRequired"),
    ] {
        let call = picker(&mut ui, Source::Camera);
        assert_eq!(call.command().0, "check");
        let mut actions = ui
            .received_files(call, Reply::Permission(access), &device)
            .unwrap();
        if access == Permission::Denied {
            let request = take(actions);
            assert_eq!(request.command().0, "request");
            actions = ui
                .received_files(request, Reply::Permission(Permission::Blocked), &device)
                .unwrap();
        }
        assert_eq!(alert(actions).0, reason);
    }
    assert_eq!(files(&ui), json!([]));
    for permission in [Permission::Limited, Permission::Granted] {
        let call = picker(&mut ui, Source::Camera);
        let start = take(
            ui.received_files(call, Reply::Permission(permission), &device)
                .unwrap(),
        );
        assert_eq!(
            start.command(),
            (
                "camera",
                json!({"quality":0.8,"mediaType":"photo","saveToPhotos":false})
            )
        );
        assert!(
            ui.received_files(start, Reply::Photo(None), &device)
                .unwrap()
                .is_empty()
        )
    }
}

#[test]
fn picker_errors_are_distinct_from_cancellation_or_an_empty_result() {
    let phone = Phone::seeded(false, false);
    let editor = phone.editor();
    let device = Files::default();
    let (mut ui, _) = Screen::mount(&editor, profile(), EDIT).unwrap();
    for (source, error, key, body) in [
        (
            Source::Gallery,
            Notice::GalleryFailed,
            "unableToOpenGallery",
            "unableToOpenGalleryBody",
        ),
        (
            Source::Camera,
            Notice::CameraFailed,
            "cameraUnavailable",
            "cameraUnavailableBody2",
        ),
        (
            Source::Drive,
            Notice::CannotOpen,
            "unsupportedFile",
            "unsupportedFileBody2",
        ),
        (
            Source::Drive,
            Notice::InProgress,
            "pleaseWait",
            "pleaseWaitBody",
        ),
        (
            Source::Drive,
            Notice::UploadFailed,
            "uploadFailed",
            "uploadFailedBody",
        ),
    ] {
        let mut r = picker(&mut ui, source);
        if source == Source::Camera {
            r = take(
                ui.received_files(r, Reply::Permission(Permission::Granted), &device)
                    .unwrap(),
            )
        }
        assert_eq!(
            alert(ui.received_files(r, Reply::Failed(error), &device).unwrap()),
            (key, body)
        )
    }
    for result in [Reply::Cancelled, Reply::Documents(vec![])] {
        let r = picker(&mut ui, Source::Drive);
        assert_eq!(
            r.command(),
            (
                "drive",
                json!({"allowMultiSelection":true,"presentationStyle":"formSheet","transitionStyle":"coverVertical","type":["images","pdf","doc","docx","xls","xlsx","ppt","pptx","plainText"]})
            )
        );
        assert!(ui.received_files(r, result, &device).unwrap().is_empty());
    }
}

#[test]
fn a_photo_at_the_limit_keeps_its_name_and_the_next_byte_is_rejected() {
    let phone = Phone::seeded(false, false);
    let editor = phone.editor();
    let device = Files::default();
    let (mut ui, _) = Screen::mount(&editor, profile(), EDIT).unwrap();
    let r = picker(&mut ui, Source::Gallery);
    assert_eq!(
        r.command(),
        ("gallery", json!({"mediaType":"photo","selectionLimit":1}))
    );
    let asset = File {
        mime: " IMAGE/JPEG; charset=utf-8".into(),
        size: Some(5242880),
        ..file("  Case.JPG")
    };
    ui.received_files(r, Reply::Photo(Some(asset)), &device)
        .unwrap();
    let large = File {
        size: Some(5242881),
        ..file("Case.HEIC")
    };
    assert_eq!(
        alert(attach(&mut ui, &device, large)),
        ("fileTooLarge", "Each file must be 5 MB or smaller.")
    );
    assert_eq!(
        files(&ui),
        json!([{"id":"doc-1","name":"Case.JPG","size":5242880,"type":"image/jpeg","uri":"file:///sample","status":"ready"}])
    );
    assert!(device.events.borrow().is_empty());
}

#[test]
fn unreadable_or_unsupported_images_do_not_replace_existing_files() {
    let phone = Phone::seeded(false, false);
    let editor = phone.editor();
    let device = Files::default();
    let (mut ui, _) = Screen::mount(&editor, profile(), EDIT).unwrap();
    assert!(attach(&mut ui, &device, file("cat.png")).is_empty());
    for asset in [
        file("report.PDF"),
        File {
            mime: "image/jpeg".into(),
            ..file("photo.tmp")
        },
        File {
            mime: "image/unknown".into(),
            ..file("sample.png")
        },
    ] {
        assert_eq!(alert(attach(&mut ui, &device, asset)).0, "unsupportedFile");
    }
    for asset in [
        File::default(),
        File {
            size: None,
            ..file("x.jpeg")
        },
        File {
            size: None,
            uri: "content://picked".into(),
            ..file("x.webp")
        },
    ] {
        assert_eq!(alert(attach(&mut ui, &device, asset)).0, "unableToReadFile");
    }
    assert_eq!(
        device.events.borrow().as_slice(),
        ["/sample", "/sample", "/sample"]
    );
    assert_eq!(files(&ui).as_array().unwrap().len(), 1)
}

#[test]
fn mixed_drive_results_keep_the_original_order_and_show_copy_errors_before_sizing() {
    let phone = Phone::seeded(false, false);
    let editor = phone.editor();
    let device = Files {
        bytes: Some(9),
        ..Files::default()
    };
    let (mut ui, _) = Screen::mount(&editor, profile(), EDIT).unwrap();
    let call = drive(
        &mut ui,
        &device,
        vec![
            file("missing.pdf"),
            File {
                size: None,
                mime: "application/octet-stream".into(),
                ..file("notes.DOCX")
            },
            file("large.txt"),
        ],
    );
    assert_eq!(files(&ui)[1]["status"], "pending");
    assert!(matches!(ui.prepare(false), Err(Stop::Busy)));
    assert!(ui.attachment(Action::Add).is_err());
    assert_eq!(call.command().1["destination"], "documentDirectory");
    ui.received_files(
        call,
        Reply::Copied(vec![
            None,
            Some("/copy".into()),
            Some("file:///three".into()),
        ]),
        &device,
    )
    .unwrap();
    assert_eq!(
        device.events.borrow().as_slice(),
        ["unableToReadFile", "/copy"]
    );
    let rows = files(&ui);
    assert_eq!(
        rows[0],
        json!({"id":"doc-2","uri":"file:///copy","type":"application/vnd.openxmlformats-officedocument.wordprocessingml.document","size":9,"status":"ready","name":"notes.DOCX"})
    );
    assert_eq!(rows[1]["id"], "doc-3");
}

#[test]
fn a_virtual_document_requests_the_first_supported_export_and_keeps_its_pending_id() {
    let phone = Phone::seeded(false, false);
    let editor = phone.editor();
    let device = Files::default();
    let (mut ui, _) = Screen::mount(&editor, profile(), EDIT).unwrap();
    let call = drive(
        &mut ui,
        &device,
        vec![File {
            exports: vec![
                "other/x".into(),
                " APPLICATION/PDF ".into(),
                "image/png".into(),
            ],
            ..file("")
        }],
    );
    let name = format!(
        "document-{}.pdf",
        yc_mobile::task_record::Host::now(&phone).unix_ms()
    );
    assert_eq!(
        call.command().1["files"][0],
        json!({"fileName":name,"uri":"file:///sample","convertVirtualFileToType":"application/pdf"})
    );
    assert_eq!(files(&ui)[0]["name"], name);
    ui.received_files(
        call,
        Reply::Copied(vec![Some("content://chosen".into())]),
        &device,
    )
    .unwrap();
    assert_eq!(
        files(&ui)[0],
        json!({"id":"doc-1","name":name,"type":"application/pdf","uri":"content://chosen","size":100,"status":"ready"})
    )
}

#[test]
fn an_unreadable_or_oversize_copy_is_removed_without_touching_a_saved_document() {
    let phone = Phone::default();
    let mut item = row();
    item["attachments"] = json!([{"key":"existing.pdf"}]);
    phone.fetch(json!([item]));
    let editor = phone.editor();
    let device = Files::default();
    let (mut ui, _) = Screen::mount(&editor, profile(), EDIT).unwrap();
    let before = files(&ui);
    let call = drive(
        &mut ui,
        &device,
        vec![
            File {
                size: Some(5242881),
                ..file("huge.pdf")
            },
            file("unknown"),
            file("broken.pdf"),
            File {
                size: None,
                ..file("empty.pdf")
            },
        ],
    );
    ui.received_files(
        call,
        Reply::Copied(vec![
            Some("/big".into()),
            Some("/raw".into()),
            None,
            Some("/empty".into()),
        ]),
        &device,
    )
    .unwrap();
    assert_eq!(files(&ui), before);
    assert_eq!(
        device.events.borrow().as_slice(),
        [
            "fileTooLarge",
            "unsupportedFile",
            "unableToReadFile",
            "/empty",
            "/empty",
            "/empty",
            "unableToReadFile"
        ]
    );
}

#[test]
fn removing_a_pending_file_does_not_restore_it_after_the_copy_finishes() {
    let phone = Phone::seeded(false, false);
    let editor = phone.editor();
    let device = Files::default();
    let (mut ui, _) = Screen::mount(&editor, profile(), EDIT).unwrap();
    let call = drive(&mut ui, &device, vec![file("one.pdf"), file("second.doc")]);
    assert!(matches!(
        ui.attachment(Action::Remove("doc-1")).unwrap().as_slice(),
        [Effect::Delete]
    ));
    assert_eq!(ui.attachment_view().unwrap()["confirm"], "one.pdf");
    assert!(matches!(
        ui.attachment(Action::Confirm).unwrap().as_slice(),
        [Effect::Close]
    ));
    assert!(ui.attachment(Action::Confirm).is_err());
    ui.received_files(
        call,
        Reply::Copied(vec![Some("/first".into()), Some("/last".into())]),
        &device,
    )
    .unwrap();
    assert_eq!(files(&ui).as_array().unwrap().len(), 1);
    assert_eq!(files(&ui)[0]["uri"], "file:///last");
    assert_eq!(
        ui.attachment_view().unwrap()["buttons"],
        json!([
            ["button", "Remove second.doc"],
            ["button", "Add more documents"]
        ])
    );
}

#[test]
fn cancelled_and_failed_copy_batches_release_only_their_own_slots() {
    let phone = Phone::seeded(false, false);
    let editor = phone.editor();
    let device = Files::default();
    let (mut ui, _) = Screen::mount(&editor, profile(), EDIT).unwrap();
    attach(&mut ui, &device, file("cat.jpg"));
    let kept = files(&ui);
    let call = drive(&mut ui, &device, vec![file("report.pdf")]);
    ui.attachment(Action::Remove("doc-2")).unwrap();
    let failure = ui
        .received_files(call, Reply::Failed(Notice::UploadFailed), &device)
        .unwrap();
    assert_eq!(alert(failure).0, "uploadFailed");
    assert_eq!(files(&ui), kept);
    let retry = drive(&mut ui, &device, vec![file("fresh.pdf")]);
    assert!(
        ui.received_files(retry, Reply::Cancelled, &device)
            .unwrap()
            .is_empty()
    );
    assert_eq!(files(&ui), kept);
    let call = drive(&mut ui, &device, vec![file("gone.pdf")]);
    ui.attachment(Action::Remove("doc-4")).unwrap();
    ui.received_files(call, Reply::Copied(vec![]), &device)
        .unwrap();
    assert!(ui.attachment(Action::Confirm).is_err());
    assert_eq!(ui.attachment_view().unwrap()["confirm"], "this file");
}

#[test]
fn old_picker_callbacks_cannot_fill_a_reset_form_or_another_account() {
    let phone = Phone::seeded(false, false);
    let editor = phone.editor();
    let device = Files::default();
    let (mut ui, _) = Screen::mount(&editor, profile(), EDIT).unwrap();
    let old = picker(&mut ui, Source::Camera);
    ui.apply(Field::Reset).unwrap();
    let active = picker(&mut ui, Source::Camera);
    assert!(matches!(
        ui.received_files(old, Reply::Permission(Permission::Granted), &device),
        Err(Stop::Unavailable)
    ));
    let call = take(
        ui.received_files(active, Reply::Permission(Permission::Granted), &device)
            .unwrap(),
    );
    phone.store.borrow_mut().reset();
    assert!(matches!(
        ui.received_files(call, Reply::Photo(Some(file("hidden.jpg"))), &device),
        Err(Stop::Unavailable)
    ));
    assert_eq!(ui.attachment_view(), Err(Stop::Unavailable));
    assert_eq!(device.seq.get(), 0);
}

#[test]
fn controls_reject_ambiguous_ids_and_unexpected_sheet_callbacks() {
    let phone = Phone::seeded(false, false);
    let editor = phone.editor();
    let device = Files::default();
    let (mut ui, _) = Screen::mount(&editor, profile(), EDIT).unwrap();
    assert!(ui.attachment(Action::Add).is_err());
    assert!(ui.apply(Field::Field("attachments", json!([]))).is_err());
    assert!(ui.apply(Field::Field("attachDocuments", json!(0))).is_err());
    ui.apply(Field::Field("attachDocuments", json!(true)))
        .unwrap();
    assert_eq!(
        ui.attachment_view().unwrap()["buttons"],
        json!([["button", "Upload documents"]])
    );
    ui.attachment(Action::Add).unwrap();
    ui.attachment(Action::Dismiss).unwrap();
    assert!(ui.attachment(Action::Choose(Source::Camera)).is_err());
    assert!(ui.attachment(Action::Remove("missing")).is_err());
    let call = picker(&mut ui, Source::Gallery);
    assert!(matches!(
        ui.received_files(call, Reply::Permission(Permission::Granted), &device),
        Err(Stop::InvalidChoice)
    ));
    assert!(attach(&mut ui, &device, file("saved.jpg")).is_empty());
    device.seq.set(0);
    let call = picker(&mut ui, Source::Drive);
    assert!(matches!(
        ui.received_files(call, Reply::Documents(vec![file("other.pdf")]), &device),
        Err(Stop::InvalidChoice)
    ));
    let mut item = row();
    item["attachments"] = json!([{"key":"repeated"},{"key":"repeated"}]);
    phone.fetch(json!([item]));
    ui.refresh().unwrap();
    assert!(matches!(
        ui.attachment(Action::Remove("repeated")),
        Err(Stop::InvalidChoice)
    ));
    assert_eq!(files(&ui).as_array().unwrap().len(), 2);
}

#[test]
fn companion_switches_cannot_move_a_pending_or_hidden_document() {
    let phone = Phone::default();
    let editor = phone.editor();
    let device = Files::default();
    let mut p = profile();
    p.companions = &[PET, Companion { id: "two", ..PET }];
    let (mut ui, _) = Screen::mount(&editor, p, Route::Add { date: None }).unwrap();
    let call = picker(&mut ui, Source::Gallery);
    assert_eq!(ui.apply(Field::Select(Some("two"))), Err(Stop::Busy));
    ui.received_files(call, Reply::Photo(Some(file("photo.webp"))), &device)
        .unwrap();
    ui.attachment(Action::Enable(false)).unwrap();
    assert_eq!(ui.attachment_view().unwrap()["buttons"], json!([]));
    assert!(matches!(
        ui.apply(Field::Select(Some("two"))),
        Err(Stop::Alert { saved: false, .. })
    ));
    assert_eq!(ui.view().unwrap()["selected"], "pet");
    ui.attachment(Action::Enable(true)).unwrap();
    ui.attachment(Action::Remove("doc-1")).unwrap();
    ui.attachment(Action::Confirm).unwrap();
    ui.apply(Field::Select(Some("two"))).unwrap();
    assert_eq!(ui.view().unwrap()["selected"], "two");
}

#[test]
fn a_confirmed_file_reaches_the_upload_and_then_the_task_write_once() {
    let phone = Phone {
        expected_files: Some(vec![
            json!({"id":"doc-1","name":"report.pdf","uri":"file:///report","type":"application/pdf","size":100,"status":"ready"}),
        ]),
        ..Phone::seeded(false, false)
    };
    let editor = phone.editor();
    let device = Files::default();
    let (mut ui, _) = Screen::mount(&editor, profile(), EDIT).unwrap();
    let call = drive(&mut ui, &device, vec![file("report.pdf")]);
    ui.received_files(call, Reply::Copied(vec![Some("/report".into())]), &device)
        .unwrap();
    let job = ui.prepare(false).unwrap();
    ready(job.confirm(Scope::This, None, Back::Tasks)).unwrap();
    assert_eq!(
        phone.log().split_whitespace().take(2).collect::<Vec<_>>(),
        ["upload", "PATCH"]
    );
    assert_eq!(phone.bodies.borrow().len(), 1);
    assert_eq!(
        phone.bodies.borrow()[0]["attachments"][0]["key"],
        "folder/ready.pdf"
    )
}

#[test]
fn export_without_an_allowed_conversion_cannot_be_submitted() {
    let phone = Phone::seeded(false, false);
    let editor = phone.editor();
    let device = Files::default();
    let (mut ui, _) = Screen::mount(&editor, profile(), EDIT).unwrap();
    let call = drive(
        &mut ui,
        &device,
        vec![
            File {
                exports: vec![" IMAGE/OTHER; q=1".into(), "other".into()],
                ..file("")
            },
            File {
                exports: vec![String::new()],
                ..file("second.txt")
            },
        ],
    );
    let options = call.command().1;
    assert_eq!(
        options["files"][0]["convertVirtualFileToType"],
        "image/other"
    );
    assert!(
        options["files"][0]["fileName"]
            .as_str()
            .unwrap()
            .ends_with(".jpg")
    );
    assert!(
        options["files"][1]
            .get("convertVirtualFileToType")
            .is_none()
    );
    ui.received_files(
        call,
        Reply::Copied(vec![Some("/converted".into()), Some("/accepted".into())]),
        &device,
    )
    .unwrap();
    assert_eq!(device.events.borrow().as_slice(), ["unsupportedFile"]);
    assert_eq!(files(&ui)[0]["type"], "text/plain");
    assert_eq!(files(&ui).as_array().unwrap().len(), 1);
}

#[test]
fn duplicate_picker_ids_and_revoked_sessions_cannot_append_photos() {
    let phone = Phone::seeded(false, false);
    let editor = phone.editor();
    let device = Files::default();
    let (mut ui, _) = Screen::mount(&editor, profile(), EDIT).unwrap();
    attach(&mut ui, &device, file("cat.jpg"));
    let before = files(&ui);
    let call = picker(&mut ui, Source::Camera);
    let start = take(
        ui.received_files(call, Reply::Permission(Permission::Denied), &device)
            .unwrap(),
    );
    let call = take(
        ui.received_files(start, Reply::Permission(Permission::Limited), &device)
            .unwrap(),
    );
    device.seq.set(0);
    assert!(matches!(
        ui.received_files(call, Reply::Photo(Some(file("new.jpg"))), &device),
        Err(Stop::InvalidChoice)
    ));
    assert_eq!(files(&ui), before);
    phone.store.borrow_mut().reset();
    assert!(matches!(
        ui.attachment(Action::Remove("doc-1")),
        Err(Stop::Unavailable)
    ));
}

struct Switched<'a>(&'a Phone);
impl Device for Switched<'_> {
    fn id(&self) -> String {
        self.0.store.borrow_mut().reset();
        "only".into()
    }
    fn size(&self, _: &str) -> Option<u64> {
        self.0.store.borrow_mut().reset();
        Some(1)
    }
    fn notice(&self, _: Notice) {
        self.0.store.borrow_mut().reset()
    }
}

#[test]
fn account_changes_during_device_callbacks_abort_before_the_next_effect() {
    for source in [Source::Gallery, Source::Drive] {
        let phone = Phone::seeded(false, false);
        let editor = phone.editor();
        let (mut ui, _) = Screen::mount(&editor, profile(), EDIT).unwrap();
        let call = picker(&mut ui, source);
        let reply = if source == Source::Gallery {
            Reply::Photo(Some(file("photo.jpg")))
        } else {
            Reply::Documents(vec![file("visit.txt")])
        };
        assert!(matches!(
            ui.received_files(call, reply, &Switched(&phone)),
            Err(Stop::Unavailable)
        ));
    }
    for result in [Some("/saved".into()), None] {
        let phone = Phone::seeded(false, false);
        let editor = phone.editor();
        let (mut ui, _) = Screen::mount(&editor, profile(), EDIT).unwrap();
        let call = drive(
            &mut ui,
            &Files::default(),
            vec![File {
                size: None,
                ..file("report.pdf")
            }],
        );
        assert!(matches!(
            ui.received_files(call, Reply::Copied(vec![result]), &Switched(&phone)),
            Err(Stop::Unavailable)
        ));
    }
}
