use super::{
    Back, Cell, Collection, Context, EDIT, Form, NEW, Phone, Poll, RefCell, Scope, Stop, Value,
    Waker, form, json, run,
};
use std::future::poll_fn;
use yc_mobile::task_record::collection::editor::upload::retention::{PendingFile, Usage};
pub(super) use yc_mobile::task_record::collection::editor::upload::retention::{
    Placement, Selection, Uploaded,
};

struct Object {
    entry: PendingFile,
    bytes: Option<Vec<u8>>,
    usage: Usage<'static>,
}

#[derive(Default)]
pub(super) struct Storage {
    pub progress: RefCell<Vec<u8>>,
    report_after: RefCell<Vec<usize>>,
    calls: RefCell<Vec<String>>,
    tickets: Cell<usize>,
    mode: Cell<&'static str>,
    released: Cell<bool>,
    stored: RefCell<Vec<String>>,
    objects: RefCell<Vec<Object>>,
}

impl Storage {
    pub fn progress(&self, percent: u8) {
        self.report_after.borrow_mut().push(self.tickets.get());
        self.progress.borrow_mut().push(percent);
    }

    pub fn request(
        &self,
        store: &RefCell<Collection>,
        path: &str,
        body: Value,
    ) -> Result<Value, ()> {
        assert_eq!(path, "/v1/document/mobile/upload-url");
        assert_eq!(
            body,
            json!({"companionId":"pet","mimeType":"application/pdf"})
        );
        let n = self.tickets.get();
        self.tickets.set(n + 1);
        self.calls.borrow_mut().push(format!("request {n}"));
        let url = format!("https://upload.example.invalid/{n}");
        let key = if n == 0 {
            "folder/ready.pdf"
        } else {
            "folder/next.pdf"
        };
        Ok(match self.mode.get() {
            "mixed" => json!({"uploadUrl":url,"key":"folder/second.pdf"}),
            "denied" => return Err(()),
            "no key" => json!({"uploadUrl":url}),
            "no url" => json!({"key":key}),
            "wrong scheme" => json!({"key":key,"uploadUrl":"local:one"}),
            "empty key" => json!({"key":" ","uploadUrl":url}),
            "first empty" => json!({"key":key,"uploadUrl":"","url":url}),
            "switch request" => {
                store.borrow_mut().reset();
                json!({"uploadUrl":url,"key":key})
            }
            "url" => {
                json!({"data":{"url":url,"fileKey":key,"fileUrl":"asset:/other","publicUrl":"asset:/ignored"}})
            }
            "signed" => json!({"signedUrl":url,"storageKey":key,"publicUrl":"asset:/public"}),
            "path" => json!({"uploadURL":url,"filePath":key}),
            _ => json!({"uploadUrl":url,"key":key}),
        })
    }

    pub fn selected(
        &self,
        store: &RefCell<Collection>,
        uri: &str,
        limit: u64,
    ) -> Result<Vec<u8>, ()> {
        assert_eq!(limit, 5242880);
        self.calls.borrow_mut().push(format!("read {uri}"));
        let size = match self.mode.get() {
            "cannot read" => return Err(()),
            "empty" => 0,
            "over" => 5242881,
            "limit" => 5242880,
            "changed" => 99,
            "tiny" => 1,
            "switch read" => {
                store.borrow_mut().reset();
                100
            }
            _ => 100,
        };
        Ok(vec![if uri == "file:///report" { 5 } else { 6 }; size])
    }

    pub fn reserve(
        &self,
        store: &RefCell<Collection>,
        file: Selection<'_>,
    ) -> Result<Placement, ()> {
        let mut objects = self.objects.borrow_mut();
        match self.mode.get() {
            "switch reserve" => store.borrow_mut().reset(),
            "cannot reserve" => return Err(()),
            _ => {}
        }
        if file.picker_id == Some("picker-1")
            && let Some(previous) = objects.first()
        {
            return previous
                .entry
                .retry(
                    "owner",
                    12,
                    previous.usage,
                    &file,
                    previous.bytes.as_deref().ok_or(())?,
                )
                .ok_or(());
        }
        let mut entry = file.pending("owner", 10, 20).unwrap();
        if self.mode.get() == "other reservation" && !objects.is_empty() {
            entry = Selection {
                key: "folder/unrelated.pdf",
                ..file
            }
            .pending("owner", 10, 20)
            .unwrap();
        }
        let placement = entry.transfer().ok_or(())?;
        objects.push(Object {
            entry,
            bytes: None,
            usage: Usage::Unconfirmed,
        });
        Ok(placement)
    }

    fn expire(&self, now: i64) {
        self.objects
            .borrow_mut()
            .retain(|o| !o.entry.reclaimable("owner", now, o.usage));
    }

    pub async fn put(
        &self,
        store: &RefCell<Collection>,
        key: &str,
        url: &str,
        mime: &str,
        bytes: Vec<u8>,
    ) -> Result<Uploaded, ()> {
        let n = url.strip_prefix("https://upload.example.invalid/").unwrap();
        assert_eq!(mime, "application/pdf");
        if self.mode.get() == "retry" {
            assert_eq!(bytes, vec![5; 100]);
            self.stored.borrow_mut().push(
                if n == "0" {
                    "folder/ready.pdf"
                } else {
                    "folder/next.pdf"
                }
                .into(),
            );
        } else {
            assert!(bytes.iter().all(|&b| b == if n == "0" { 5 } else { 6 }));
        }
        self.calls
            .borrow_mut()
            .push(format!("put {n} {}", bytes.len()));
        if matches!(self.mode.get(), "delayed" | "other receipt") && n == "0" {
            poll_fn(|_| {
                if self.released.get() {
                    Poll::Ready(())
                } else {
                    Poll::Pending
                }
            })
            .await;
        }
        let mut objects = self.objects.borrow_mut();
        let object = &mut objects[n.parse::<usize>().unwrap()];
        assert_eq!(key, object.entry.key());
        if self.mode.get() != "partial" || n != "1" {
            object.bytes = Some(bytes);
        }
        let status = match self.mode.get() {
            "offline" => return Err(()),
            "redirect" => 307,
            "rejected" => 400,
            "partial" if n == "1" => 503,
            "switch put" => {
                store.borrow_mut().reset();
                200
            }
            _ => 204,
        };
        let version = (self.mode.get() != "unversioned").then_some(n);
        let confirmation = object
            .entry
            .confirm_upload("owner", key, status, version)
            .ok_or(())?;
        if self.mode.get() == "other receipt" && n == "0" {
            return objects[1]
                .entry
                .confirm_upload("owner", "folder/next.pdf", 204, Some("1"))
                .ok_or(());
        }
        Ok(confirmation)
    }
}

fn one() -> Value {
    json!({"uri":"file:///report","name":"report.pdf","type":"application/pdf","size":100,"status":"ready"})
}
fn two() -> Value {
    json!({"uri":"content://picked/second","name":"second.pdf","type":"application/pdf","size":100,"status":"ready"})
}
fn saved() -> Value {
    json!({"key":"folder/ready.pdf","name":"original.pdf","status":"pending"})
}
fn setup(mode: &'static str, files: Vec<Value>) -> (Phone, Form) {
    let mut input = form(false);
    input.attachments = files.clone();
    let mut phone = Phone::seeded(false, false);
    phone.expected_files = Some(files);
    phone.transfer.mode.set(mode);
    (phone, input)
}
fn failed(phone: &Phone, input: Form) {
    assert_eq!(
        run(phone, NEW, input, Scope::This),
        Err(Stop::Alert {
            title: "Unable to add task",
            message: "Please try again.".into(),
            saved: false
        })
    );
    assert!(phone.bodies.borrow().is_empty());
    assert_eq!(phone.transfer.progress.borrow().last(), Some(&0));
}
#[test]
fn the_entire_selection_is_checked_before_requesting_a_destination() {
    for (field, v) in [
        ("uri", json!("  ")),
        ("uri", json!("other:uri")),
        ("status", json!("pending")),
        ("type", json!("unknown/file")),
        ("key", json!(" ")),
    ] {
        let mut bad = two();
        bad[field] = v;
        let (phone, input) = setup("", vec![one(), bad]);
        failed(&phone, input);
        assert!(phone.log().is_empty());
        assert_eq!(phone.transfer.tickets.get(), 0);
    }
}

#[test]
fn an_existing_key_requires_access_but_never_reads_or_transfers_another_copy() {
    let (phone, input) = setup("", vec![saved()]);
    run(&phone, EDIT, input, Scope::This).unwrap();
    assert!(phone.log().starts_with("upload PATCH"));
    assert!(phone.transfer.calls.borrow().is_empty());
    assert_eq!(*phone.transfer.progress.borrow(), [100, 0]);
    assert_eq!(
        phone.bodies.borrow()[0]["attachments"][0]["name"],
        "original.pdf"
    );
}

#[test]
fn response_aliases_keep_display_names_and_prefer_returned_locations() {
    for (kind, location) in [
        ("url", "asset:/other"),
        ("signed", "asset:/public"),
        ("path", "asset:/folder/ready.pdf"),
    ] {
        let (phone, input) = setup(kind, vec![one()]);
        run(&phone, NEW, input, Scope::This).unwrap();
        assert_eq!(
            phone.bodies.borrow()[0]["attachments"],
            json!([{"id":"folder/ready.pdf","key":"folder/ready.pdf","uri":"file:///report","name":"report.pdf","size":100,"type":"application/pdf","viewUrl":location,"downloadUrl":location}])
        );
    }
}

#[test]
fn a_missing_destination_does_not_open_the_selected_file() {
    for kind in [
        "no key",
        "no url",
        "empty key",
        "denied",
        "wrong scheme",
        "first empty",
    ] {
        let (phone, input) = setup(kind, vec![one()]);
        failed(&phone, input);
        assert_eq!(*phone.transfer.calls.borrow(), ["request 0"]);
    }
}

#[test]
fn empty_changed_oversize_or_unreadable_data_stops_before_transfer() {
    for kind in ["cannot read", "changed", "over", "empty"] {
        let mut item = one();
        if kind == "over" || kind == "empty" {
            item["size"] = Value::Null;
        }
        let (phone, input) = setup(kind, vec![item]);
        failed(&phone, input);
        assert_eq!(
            *phone.transfer.calls.borrow(),
            ["request 0", "read file:///report"]
        );
    }
}

#[test]
fn the_exact_selected_bytes_reach_the_destination_without_padding() {
    for (kind, size) in [("tiny", 1), ("limit", 5242880)] {
        let mut file = one();
        file["size"] = json!(size);
        file["status"] = Value::Null;
        let (phone, input) = setup(kind, vec![file]);
        run(&phone, EDIT, input, Scope::This).unwrap();
        assert_eq!(
            phone.transfer.calls.borrow().last(),
            Some(&format!("put 0 {size}"))
        );
        assert_eq!(phone.bodies.borrow()[0]["attachments"][0]["size"], size);
    }
}

#[test]
fn no_task_is_created_on_redirect_or_failed_transfer() {
    for mode in ["redirect", "rejected", "offline"] {
        let (phone, input) = setup(mode, vec![one()]);
        failed(&phone, input);
        assert_eq!(phone.transfer.calls.borrow().len(), 3);
        assert_eq!(*phone.transfer.progress.borrow(), [0]);
    }
}

#[test]
fn a_failed_second_file_never_saves_a_partial_task_or_starts_the_next_pair() {
    let (phone, input) = setup("partial", vec![one(), two(), two()]);
    failed(&phone, input);
    assert_eq!(*phone.transfer.progress.borrow(), [33, 0]);
    assert_eq!(phone.transfer.tickets.get(), 2);
}

#[test]
fn an_account_change_stops_at_each_file_boundary() {
    for (mode, n) in [("switch request", 1), ("switch read", 2), ("switch put", 3)] {
        let (phone, input) = setup(mode, vec![one()]);
        assert_eq!(run(&phone, NEW, input, Scope::This), Err(Stop::Unavailable));
        assert_eq!(phone.transfer.calls.borrow().len(), n);
        assert!(phone.bodies.borrow().is_empty());
        assert_eq!(*phone.transfer.progress.borrow(), [0]);
    }
}

#[test]
fn slow_first_file_preserves_selection_order_and_blocks_duplicate_saves() {
    let (phone, input) = setup("delayed", vec![one(), two(), saved()]);
    let editor = phone.editor();
    let job = editor.prepare(EDIT, input).unwrap();
    let mut future = std::pin::pin!(job.confirm(Scope::This, None, Back::Pop));
    let mut cx = Context::from_waker(Waker::noop());
    assert!(future.as_mut().poll(&mut cx).is_pending());
    assert!(matches!(editor.prepare(EDIT, form(false)), Err(Stop::Busy)));
    assert_eq!(*phone.transfer.progress.borrow(), [33]);
    assert!(phone.bodies.borrow().is_empty());
    phone.transfer.released.set(true);
    assert_eq!(future.as_mut().poll(&mut cx), Poll::Ready(Ok(())));
    assert_eq!(*phone.transfer.progress.borrow(), [33, 67, 100, 0]);
    assert_eq!(phone.bodies.borrow().len(), 1);
    let writes = phone.bodies.borrow();
    let docs = &writes[0]["attachments"];
    assert_eq!(docs[0]["name"], "report.pdf");
    assert_eq!(docs[1]["name"], "second.pdf");
    assert_eq!(docs[1]["key"], "folder/next.pdf");
    assert_eq!(docs[2]["name"], "original.pdf");
}

#[test]
fn closing_the_editor_mid_upload_resets_progress_without_saving() {
    let (phone, input) = setup("delayed", vec![one(), two()]);
    let editor = phone.editor();
    {
        let job = editor.prepare(EDIT, input).unwrap();
        let mut future = std::pin::pin!(job.confirm(Scope::This, None, Back::Pop));
        assert!(
            future
                .as_mut()
                .poll(&mut Context::from_waker(Waker::noop()))
                .is_pending()
        );
        assert_eq!(*phone.transfer.progress.borrow(), [50]);
    }
    assert_eq!(*phone.transfer.progress.borrow(), [50, 0]);
    assert!(phone.bodies.borrow().is_empty());
    assert!(editor.prepare(EDIT, form(false)).is_ok());
}

#[test]
fn the_next_upload_is_requested_before_reporting_an_existing_document() {
    let (phone, input) = setup("mixed", vec![saved(), one()]);
    run(&phone, EDIT, input, Scope::This).unwrap();
    assert_eq!(*phone.transfer.progress.borrow(), [50, 100, 0]);
    assert_eq!(*phone.transfer.report_after.borrow(), [1, 1, 1]);
    let writes = phone.bodies.borrow();
    assert_eq!(writes[0]["attachments"][0]["key"], "folder/ready.pdf");
    assert_eq!(writes[0]["attachments"][1]["key"], "folder/second.pdf");
}

fn picked() -> Value {
    let mut f = one();
    f["id"] = json!("picker-1");
    f
}
#[test]
fn retry_after_a_rejected_save_uses_the_uploaded_selection() {
    let files = vec![picked()];
    let (phone, input) = setup("retry", files.clone());
    phone.fault.set("POST");
    assert!(matches!(
        run(&phone, NEW, input, Scope::This),
        Err(Stop::Alert { saved: false, .. })
    ));
    assert_eq!(*phone.transfer.stored.borrow(), ["folder/ready.pdf"]);
    let mut retry = form(false);
    retry.attachments = files;
    phone.transfer.objects.borrow_mut()[0].usage = Usage::Unused {
        key: "folder/ready.pdf",
        version: "0",
    };
    phone.fault.set("");
    run(&phone, NEW, retry, Scope::This).unwrap();
    assert_eq!(*phone.transfer.stored.borrow(), ["folder/ready.pdf"]);
    assert_eq!(phone.bodies.borrow().len(), 1);
    assert_eq!(
        phone.bodies.borrow()[0]["attachments"][0]["viewUrl"],
        "asset:/folder/ready.pdf"
    );
    assert_eq!(
        phone.bodies.borrow()[0]["attachments"][0]["key"],
        "folder/ready.pdf"
    );
}

#[test]
fn an_interrupted_pair_keeps_uncertain_files_until_the_grace_period_and_reconciliation() {
    let (phone, input) = setup("delayed", vec![one(), two()]);
    let editor = phone.editor();
    {
        let job = editor.prepare(EDIT, input).unwrap();
        let mut future = std::pin::pin!(job.confirm(Scope::This, None, Back::Pop));
        assert!(
            future
                .as_mut()
                .poll(&mut Context::from_waker(Waker::noop()))
                .is_pending()
        );
    }
    let storage = &phone.transfer;
    assert!(phone.bodies.borrow().is_empty());
    assert!(storage.objects.borrow()[0].bytes.is_none());
    assert_eq!(
        storage.objects.borrow()[1].bytes.as_deref(),
        Some([6; 100].as_slice())
    );
    storage.expire(20);
    assert_eq!(storage.objects.borrow().len(), 2);
    {
        let mut objects = storage.objects.borrow_mut();
        objects[0].usage = Usage::Attached;
        objects[1].usage = Usage::Unused {
            key: "folder/next.pdf",
            version: "1",
        };
    }
    storage.expire(21);
    assert_eq!(storage.objects.borrow().len(), 1);
    assert_eq!(storage.objects.borrow()[0].entry.key(), "folder/ready.pdf");
}

#[test]
fn a_failed_batch_retires_only_the_unreferenced_objects_after_both_deadlines() {
    let (phone, input) = setup("partial", vec![one(), two()]);
    failed(&phone, input);
    let storage = &phone.transfer;
    assert_eq!(
        storage.objects.borrow()[0].bytes.as_deref(),
        Some([5; 100].as_slice())
    );
    assert!(storage.objects.borrow()[1].bytes.is_none());
    for object in storage.objects.borrow_mut().iter_mut() {
        object.usage = match object.entry.key() {
            "folder/ready.pdf" => Usage::Unused {
                key: "folder/ready.pdf",
                version: "0",
            },
            "folder/next.pdf" => Usage::Absent {
                key: "folder/next.pdf",
            },
            key => panic!("unexpected key {key}"),
        };
        assert!(!object.entry.reclaimable("different", 20, object.usage));
    }
    storage.expire(19);
    assert_eq!(storage.objects.borrow().len(), 2);
    storage.expire(20);
    assert!(storage.objects.borrow().is_empty());
    storage.expire(21);
    assert!(storage.objects.borrow().is_empty());
}

#[test]
fn the_destination_is_registered_before_transferring_any_bytes() {
    for mode in ["cannot reserve", "switch reserve"] {
        let (phone, input) = setup(mode, vec![picked()]);
        assert!(run(&phone, NEW, input, Scope::This).is_err());
        assert_eq!(
            *phone.transfer.calls.borrow(),
            ["request 0", "read file:///report"]
        );
        assert!(phone.bodies.borrow().is_empty());
    }
}

#[test]
fn a_lost_acknowledgement_never_justifies_replacement_or_cleanup() {
    for usage in [Usage::Unconfirmed, Usage::Attached] {
        let files = vec![picked()];
        let (phone, input) = setup("retry", files.clone());
        phone.fault.set("POST");
        assert!(run(&phone, NEW, input, Scope::This).is_err());
        phone.transfer.objects.borrow_mut()[0].usage = usage;
        phone.fault.set("");
        let mut retry = form(false);
        retry.attachments = files;
        failed(&phone, retry);
        assert_eq!(phone.log(), "upload POST upload");
        phone.transfer.expire(1000);
        assert_eq!(phone.transfer.objects.borrow().len(), 1);
        assert_eq!(*phone.transfer.stored.borrow(), ["folder/ready.pdf"]);
    }
}

#[test]
fn reuse_requires_the_same_owner_target_selection_and_exact_contents() {
    let source = || Selection {
        companion: "pet",
        task: Some("item"),
        scope: Scope::This,
        picker_id: Some("picker"),
        mime: "application/pdf",
        bytes: &[1, 2],
        key: "original",
    };
    for (owner, end, grace) in [
        (" ", 10, 20),
        ("owner", 0, 20),
        ("owner", 10, 10),
        ("owner", 10, 9),
    ] {
        assert!(source().pending(owner, end, grace).is_none());
    }
    let mut old = source().pending("owner", 10, 20).unwrap();
    let unused = Usage::Unused {
        key: "original",
        version: "one",
    };
    assert!(old.record_upload("owner", "original", "one"));
    let matches =
        |owner, now, selection| old.retry(owner, now, unused, &selection, &[1, 2]).is_some();
    assert!(matches(
        "owner",
        19,
        Selection {
            key: "proposed",

            ..source()
        }
    ));
    assert!(!matches("owner", 0, source()));
    assert!(!matches("owner", 20, source()));
    assert!(
        Selection {
            key: " ",
            ..source()
        }
        .pending("owner", 10, 20)
        .is_none()
    );
    let blank = Selection {
        picker_id: Some("  "),
        ..source()
    };
    let mut empty = blank.pending("owner", 10, 20).unwrap();
    assert!(empty.record_upload("owner", "original", "one"));
    assert!(empty.retry("owner", 19, unused, &blank, &[1, 2]).is_none());
    assert!(!matches("other", 19, source()));
    for candidate in [
        Selection {
            companion: "other",
            ..source()
        },
        Selection {
            task: None,
            ..source()
        },
        Selection {
            task: Some("other"),
            ..source()
        },
        Selection {
            scope: Scope::All,
            ..source()
        },
        Selection {
            picker_id: None,
            ..source()
        },
        Selection {
            picker_id: Some("other"),
            ..source()
        },
        Selection {
            mime: "image/png",
            ..source()
        },
        Selection {
            bytes: &[1, 3],
            ..source()
        },
    ] {
        assert!(!matches("owner", 19, candidate));
    }
    let unnamed = Selection {
        picker_id: None,
        ..source()
    };
    let mut untracked = unnamed.pending("owner", 10, 20).unwrap();
    assert!(untracked.record_upload("owner", "original", "one"));
    assert!(
        untracked
            .retry("owner", 19, unused, &unnamed, &[1, 2])
            .is_none()
    );
}

#[test]
fn a_new_version_with_identical_bytes_cannot_be_reused_or_removed() {
    let (phone, input) = setup("retry", vec![picked()]);
    phone.fault.set("POST");
    assert!(matches!(
        run(&phone, NEW, input, Scope::This),
        Err(Stop::Alert { saved: false, .. })
    ));
    let storage = &phone.transfer;
    let key = "folder/ready.pdf";
    storage.objects.borrow_mut()[0].usage = Usage::Unused {
        key,
        version: "replacement",
    };
    phone.fault.set("");
    let mut retry = form(false);
    retry.attachments = vec![picked()];
    failed(&phone, retry);
    assert_eq!(phone.log(), "upload POST upload");
    storage.expire(21);
    let objects = storage.objects.borrow();
    assert_eq!(objects.len(), 1);
    assert_eq!(objects[0].bytes.as_deref(), Some([5; 100].as_slice()));
    assert_eq!(*storage.stored.borrow(), [key]);
    assert!(phone.bodies.borrow().is_empty());
}

#[test]
fn the_receipt_belongs_to_one_upload_even_after_a_second_confirmation() {
    let file = Selection {
        companion: "pet",
        task: Some("item"),
        scope: Scope::This,
        picker_id: Some("one"),
        mime: "application/pdf",
        bytes: &[1],
        key: "object",
    };
    let mut pending = file.pending("owner", 10, 20).unwrap();
    let receipt = Usage::Unused {
        key: "object",
        version: "v1",
    };
    let absent = Usage::Absent { key: "object" };
    assert!(!pending.reclaimable("owner", 20, Usage::Absent { key: "other" }));
    assert!(pending.reclaimable("owner", 20, absent));
    assert!(!pending.reclaimable("owner", 20, receipt));
    assert!(
        pending
            .retry("owner", 12, receipt, &file, file.bytes)
            .is_none()
    );
    assert!(!pending.record_upload("other", "object", "v1"));
    assert!(!pending.record_upload("owner", "other", "v1"));
    for id in ["", " ", "null", " v1", "v1 "] {
        assert!(!pending.record_upload("owner", "object", id));
    }
    assert!(pending.record_upload("owner", "object", "v1"));
    assert!(pending.record_upload("owner", "object", "v1"));
    assert!(!pending.record_upload("owner", "object", "v2"));
    for state in [
        absent,
        Usage::Unused {
            key: "other",
            version: "v1",
        },
        Usage::Attached,
        Usage::Unconfirmed,
    ] {
        assert!(
            pending
                .retry("owner", 12, state, &file, file.bytes)
                .is_none()
        );
        assert!(!pending.reclaimable("owner", 20, state));
    }
    assert!(
        pending
            .retry("owner", 12, receipt, &file, file.bytes)
            .is_some()
    );
    assert!(pending.reclaimable("owner", 20, receipt));
}

#[test]
fn a_reservation_for_a_different_file_cannot_start_the_second_transfer() {
    let (phone, input) = setup("other reservation", vec![one(), two()]);
    failed(&phone, input);
    let storage = &phone.transfer;
    assert_eq!(storage.tickets.get(), 2);
    assert_eq!(
        storage
            .calls
            .borrow()
            .iter()
            .filter(|v| v.starts_with("put "))
            .count(),
        1
    );
    let objects = storage.objects.borrow();
    assert_eq!(objects[0].bytes.as_deref(), Some([5; 100].as_slice()));
    assert!(objects[1].bytes.is_none());
}

#[test]
fn a_late_reply_for_the_other_upload_does_not_save_either_attachment() {
    let (phone, input) = setup("other receipt", vec![one(), two()]);
    let editor = phone.editor();
    let job = editor.prepare(NEW, input).unwrap();
    let mut future = std::pin::pin!(job.confirm(Scope::This, None, Back::Pop));
    let mut cx = Context::from_waker(Waker::noop());
    assert!(future.as_mut().poll(&mut cx).is_pending());
    assert_eq!(*phone.transfer.progress.borrow(), [50]);
    phone.transfer.released.set(true);
    assert!(matches!(
        future.as_mut().poll(&mut cx),
        Poll::Ready(Err(Stop::Alert { saved: false, .. }))
    ));
    assert!(phone.bodies.borrow().is_empty());
    assert_eq!(*phone.transfer.progress.borrow(), [50, 0]);
    phone.transfer.expire(21);
    let objects = phone.transfer.objects.borrow();
    assert_eq!(objects.len(), 2);
    assert_eq!(objects[0].bytes.as_deref(), Some([5; 100].as_slice()));
    assert_eq!(objects[1].bytes.as_deref(), Some([6; 100].as_slice()));
}

#[test]
fn an_unversioned_success_can_be_attached_but_not_overwritten_reused_or_removed() {
    let (phone, input) = setup("unversioned", vec![picked()]);
    run(&phone, NEW, input, Scope::This).unwrap();
    let key = "folder/ready.pdf";
    assert_eq!(phone.bodies.borrow()[0]["attachments"][0]["key"], key);
    let mut objects = phone.transfer.objects.borrow_mut();
    let entry = &mut objects[0].entry;
    assert!(
        entry
            .confirm_upload("owner", key, 200, Some("null"))
            .is_some()
    );
    assert!(entry.confirm_upload("other", key, 200, None).is_none());
    assert!(entry.confirm_upload("owner", "other", 200, None).is_none());
    assert!(
        entry
            .confirm_upload("owner", key, 200, Some("v2"))
            .is_none()
    );
    assert!(entry.transfer().is_none());
    let file = Selection {
        companion: "pet",
        task: None,
        scope: Scope::This,
        picker_id: Some("picker-1"),
        mime: "application/pdf",
        bytes: &[5; 100],
        key,
    };
    let other = Usage::Unused { key, version: "v2" };
    assert!(entry.retry("owner", 12, other, &file, file.bytes).is_none());
    assert!(!entry.reclaimable("owner", 21, other));
    assert!(!entry.reclaimable("owner", 21, Usage::Absent { key }));
}

#[test]
fn a_failed_response_cannot_consume_a_reservation_or_replace_a_recorded_version() {
    let file = Selection {
        companion: "pet",
        task: None,
        scope: Scope::This,
        picker_id: None,
        mime: "application/pdf",
        bytes: &[1],
        key: "image",
    };
    let mut entry = file.pending("owner", 10, 20).unwrap();
    for status in [199, 300, 307, 400, 503] {
        assert!(
            entry
                .confirm_upload("owner", "image", status, Some("v1"))
                .is_none()
        );
        assert!(entry.transfer().is_some());
    }
    assert!(
        entry
            .confirm_upload("owner", "image", 299, Some("v2"))
            .is_some()
    );
    assert!(entry.transfer().is_none());
    assert!(entry.confirm_upload("owner", "image", 204, None).is_none());
    assert!(
        entry
            .confirm_upload("owner", "image", 200, Some("v1"))
            .is_none()
    );
    assert!(entry.reclaimable(
        "owner",
        20,
        Usage::Unused {
            key: "image",
            version: "v2"
        }
    ));
}
