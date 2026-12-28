use super::{
    Back, Cell, Collection, Context, EDIT, Form, NEW, Phone, Poll, RefCell, Scope, Stop, Value,
    Waker, form, json, run,
};
use std::future::poll_fn;

#[derive(Default)]
pub(super) struct Storage {
    pub progress: RefCell<Vec<u8>>,
    report_after: RefCell<Vec<usize>>,
    calls: RefCell<Vec<String>>,
    tickets: Cell<usize>,
    mode: Cell<&'static str>,
    released: Cell<bool>,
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

    pub async fn put(
        &self,
        store: &RefCell<Collection>,
        url: &str,
        mime: &str,
        bytes: Vec<u8>,
    ) -> Result<u16, ()> {
        let n = url.strip_prefix("https://upload.example.invalid/").unwrap();
        assert_eq!(mime, "application/pdf");
        assert!(bytes.iter().all(|&b| b == if n == "0" { 5 } else { 6 }));
        self.calls
            .borrow_mut()
            .push(format!("put {n} {}", bytes.len()));
        if self.mode.get() == "delayed" && n == "0" {
            poll_fn(|_| {
                if self.released.get() {
                    Poll::Ready(())
                } else {
                    Poll::Pending
                }
            })
            .await;
        }
        match self.mode.get() {
            "offline" => Err(()),
            "redirect" => Ok(307),
            "rejected" => Ok(400),
            "partial" if n == "1" => Ok(503),
            "switch put" => {
                store.borrow_mut().reset();
                Ok(200)
            }
            _ => Ok(204),
        }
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
