use super::*;
use yc_mobile::forms::screen::{Action::*, Details, DisplayHost, Preview, Selection};

impl DisplayHost for App {
    fn details(&self, _: &Account, id: &str) -> Option<Details> {
        (id == "visit").then(|| Details {
            organisation: "Studio".into(),
            date: "1970-01-01".into(),
            companion: "Example".into(),
            companion_id: Some("c".into()),
            first: "A".into(),
            last: "B".into(),
            service: Some("svc".into()),
            species: Some("dog".into()),
            ..Details::default()
        })
    }
    fn display_date(&self, s: &str) -> String {
        if s.starts_with("1970") {
            "Jan 1, 1970".into()
        } else {
            String::new()
        }
    }
    fn message(&self, key: &str) -> String {
        key.into()
    }
}
fn ext(k: &str, s: &str) -> V {
    json!({"url":format!("https://yosemitecrew.com/fhir/StructureDefinition/form-{k}"),"valueString":s})
}
fn item() -> V {
    json!({"questionnaire":{"resourceType":"Questionnaire","id":"a","title":"Sample","description":"Example","item":[
 {"linkId":"g","type":"group","item":[
 {"linkId":"owner"},{"linkId":"pet","text":"PET name"},{"linkId":"day","type":"date"},
 {"linkId":"r","required":true,"extension":[ext("field-type","richtext"),ext("field-placeholder","Pet text")]},
 {"linkId":"b","type":"boolean","required":true},
 {"linkId":"x","type":"choice","answerOption":[{"valueString":"One"},{"valueString":"Two"}]},
 {"linkId":"y","type":"choice","repeats":true,"required":true,"answerOption":[{"valueCoding":{"display":"Alpha","code":"a"}},{"valueString":"B"}]},
 {"linkId":"n","type":"integer","extension":[ext("field-meta",r#"{"defaultValue":"4"}"#)]},
 {"linkId":"sig","type":"attachment","required":true}]}]}})
}
fn start(i: V) -> (App, Forms, Selection) {
    let h = App::new(json!({"items":[i]}));
    let mut f = Forms::new(account());
    let k = f.open_screen(&h, "visit", "a", true).unwrap();
    let p = f.focus_screen(&h, &k, true).unwrap().unwrap();
    f.fetch_appointment_forms(&h, p).unwrap();
    f.screen(&h, &k, Render).unwrap();
    (h, f, k)
}
#[test]
fn lifecycle() {
    let h = App::new(json!({"items":[item()]}));
    let mut f = Forms::new(account());
    let old = f.open_screen(&h, "other", "a", false).unwrap();
    assert!(f.focus_screen(&h, &old, true).unwrap().is_none());
    assert_eq!(
        f.screen(&h, &old, Render).unwrap()["message"],
        "Form is not available right now."
    );
    assert!(f.screen(&h, &old, Choose("x", 0)).is_err());
    let k = f.open_screen(&h, "visit", "a", false).unwrap();
    assert!(f.screen(&h, &old, Render).is_err());
    assert!(f.focus_screen(&h, &k, false).unwrap().is_none());
    let p = f.focus_screen(&h, &k, true).unwrap().unwrap();
    assert!(f.focus_screen(&h, &k, true).unwrap().is_none());
    assert_eq!(f.screen(&h, &k, Render).unwrap()["loading"], true);
    f.fetch_appointment_forms(&h, p).unwrap();
    assert_eq!(
        h.calls.borrow()[0][2],
        json!({"isPMS":false,"species":"dog","serviceId":"svc"})
    );
    assert!(f.screen(&h, &k, Text("r", "late")).is_err());
    let v = f.screen(&h, &k, Render).unwrap();
    assert_eq!(v["subtitle"], "Studio · for Jan 1, 1970, Example");
    assert_eq!(v["controls"][2]["label"], "Companion name");
    assert_eq!(v["controls"][4]["placeholder"], "companion text");
    assert_eq!(v["progress"], 50);
    assert_eq!(
        f.screen(&h, &k, DismissKeyboard).unwrap()["action"],
        "dismissKeyboard"
    );
    assert!(f.screen(&h, &k, Discard).is_err());
    f.screen(&h, &k, Text("n", "0")).unwrap();
    let v = f.screen(&h, &k, Back).unwrap();
    assert_eq!(
        v["alert"],
        json!([
            "alerts.forms.discardChanges",
            "alerts.forms.discardChangesBody",
            "Keep Editing",
            "Discard"
        ])
    );
    assert!(f.screen(&h, &k, Text("n", "1")).is_err());
    f.screen(&h, &k, KeepEditing).unwrap();
    assert_eq!(f.screen(&h, &k, Back).unwrap()["dirty"], true);
    assert_eq!(f.screen(&h, &k, Discard).unwrap()["action"], "back");
    assert!(f.screen(&h, &k, Render).is_err());
    let k = f.open_screen(&h, "visit", "a", false).unwrap();
    assert!(f.focus_screen(&h, &k, true).unwrap().is_none());
    f.reset();
    assert!(f.screen(&h, &k, Render).is_err());
}
#[test]
fn edits() {
    let (h, mut f, k) = start(item());
    let mut p = Preview::default();
    let v = f.screen(&h, &k, Submit(&mut p)).unwrap();
    assert_eq!(v["controls"][4]["error"], "Required");
    assert!(v["controls"][5]["error"].is_null());
    assert!(f.screen(&h, &k, Text("day", "")).is_err());
    assert!(f.screen(&h, &k, Choose("x", 8)).is_err());
    for s in [" \n", "\u{feff}"] {
        f.screen(&h, &k, Text("r", s)).unwrap();
        assert_eq!(
            f.screen(&h, &k, Submit(&mut p)).unwrap()["controls"][4]["error"],
            "Required"
        );
    }
    let v = f.screen(&h, &k, Text("r", "<&>\n")).unwrap();
    assert_eq!(v["controls"][4]["value"], "<&>\n");
    assert_eq!(
        f.screen(&h, &k, Submit(&mut p)).unwrap()["controls"][5]["error"],
        "Required"
    );
    f.screen(&h, &k, Check("b", false)).unwrap();
    let v = f.screen(&h, &k, Choose("x", 1)).unwrap();
    assert_eq!(
        v["controls"][6]["options"][1],
        json!({"role":"radio","label":"Two","selected":true,"disabled":false})
    );
    for i in [0, 1, 0] {
        f.screen(&h, &k, Choose("y", i)).unwrap();
    }
    f.screen(&h, &k, Text("n", "0")).unwrap();
    let v = f.screen(&h, &k, Render).unwrap();
    assert_eq!(v["progress"], 100);
    assert_eq!(v["primary"]["label"], "Submit & Continue");
    assert_eq!(
        f.screen(&h, &k, Submit(&mut p)).unwrap()["action"],
        "preview"
    );
    let intent = p.take(&mut f, &h).unwrap();
    assert_eq!(
        intent.answers,
        json!({"owner":"A B","pet":"Example","day":"1970-01-01T00:00:00.000Z","n":"0","r":"<p>&lt;&amp;&gt;</p><p></p>","x":"Two","y":["B"],"b":false})
    );
    assert_eq!(intent.appointment, "visit");
    assert_eq!(intent.companion.as_deref(), Some("c"));
    assert_eq!(intent.epoch, 1);
    f.screen(&h, &k, Submit(&mut p)).unwrap();
    f.open_screen(&h, "visit", "a", false).unwrap();
    assert!(p.take(&mut f, &h).is_none());
    assert_eq!(h.calls.borrow().len(), 1);
}
#[test]
fn consent() {
    let mut i = item();
    i["questionnaire"]["code"] = json!([{"code":"CONSENT"}]);
    let (h, mut f, k) = start(i);
    let mut p = Preview::default();
    for action in [Text("r", "x"), Choose("x", 0)] {
        assert!(f.screen(&h, &k, action).is_err())
    }
    let v = f.screen(&h, &k, Submit(&mut p)).unwrap();
    assert_eq!(v["controls"][4]["value"], "companion text");
    let v = f.screen(&h, &k, Check("b", true)).unwrap();
    assert_eq!(v["controls"][5]["selected"], true);
    assert_eq!(v["controls"][5]["disabled"], false);
    assert_eq!(v["controls"][7]["error"], "Required");
    assert_eq!(v["controls"][6]["options"][0]["disabled"], true);
    f.screen(&h, &k, Choose("y", 0)).unwrap();
    f.screen(&h, &k, Submit(&mut p)).unwrap();
    assert_eq!(p.take(&mut f, &h).unwrap().answers["y"], json!(["a"]));
    h.mode.set("expired");
    assert!(f.screen(&h, &k, Render).is_err());
    h.mode.set("");
    assert!(f.screen(&h, &k, Render).is_err());
}
fn response(html: &str) -> V {
    json!({"resourceType":"QuestionnaireResponse","id":"s","authored":"1970-01-01","item":[{"linkId":"r","answer":[{"valueString":html}]},{"linkId":"b","answer":[{"valueBoolean":false}]},{"linkId":"x","answer":[{"valueString":"One"},{"valueString":"Two"}]}]})
}
#[test]
fn refresh() {
    let (mut h, mut f, k) = start(item());
    f.screen(&h, &k, Text("r", "draft")).unwrap();
    let mut i = item();
    i["questionnaire"]["title"] = json!("Changed");
    let reload = |f: &mut Forms, h: &App| {
        let p = f.begin(h, query()).unwrap();
        f.fetch_appointment_forms(h, p).unwrap();
        f.screen(h, &k, Render).unwrap()
    };
    h.data = json!({"items":[i]});
    assert_eq!(reload(&mut f, &h)["controls"][4]["value"], "draft");
    i["questionnaireResponse"] = response("<p>A&amp;B<br/>C</p><div>&lt;x&gt;</div>");
    i["canSign"] = json!(true);
    h.data = json!({"items":[i]});
    let v = reload(&mut f, &h);
    assert_eq!(v["dirty"], false);
    assert_eq!(v["controls"][4]["value"], "A&B\nC\n<x>");
    assert_eq!(v["controls"][5]["value"], "No");
    assert_eq!(v["controls"][6]["value"], "One, Two");
    assert_eq!(
        v["note"],
        "Submitted on Jan 1, 1970. Waiting for your signature."
    );
    assert_eq!(v["primary"]["label"], "View & Sign");
    assert!(f.screen(&h, &k, Text("r", "x")).is_err());
    i["canSign"] = json!(false);
    i["signingRequired"] = json!(true);
    h.data = json!({"items":[i]});
    assert_eq!(
        reload(&mut f, &h)["note"],
        "Submitted on Jan 1, 1970. Waiting for a signature."
    );
    i["assignmentStatus"] = json!("signed");
    i["questionnaireResponse"]["extension"] = json!([{"url":"https://yosemitecrew.com/fhir/StructureDefinition/form-response-signing","extension":[ext("response-signing-pdf-url","synthetic")]}]);
    h.data = json!({"items":[i]});
    let v = reload(&mut f, &h);
    assert_eq!(v["note"], "Signed on Jan 1, 1970");
    assert_eq!(v["primary"]["label"], "View & Download");
    assert_eq!(v["controls"].as_array().unwrap().len(), 9);
    assert_eq!(v["controls"][7]["selected"], true);
    assert_eq!(f.screen(&h, &k, Back).unwrap()["action"], "back");
}
#[test]
fn saved_numbers_keep_their_display_values() {
    for (values, expected) in [
        (vec![1.0], "1"),
        (vec![1e-6], "0.000001"),
        (vec![1e21, -0.0, 1e-7], "1e+21, 0, 1e-7"),
        (vec![1e15 + 0.25], "1000000000000000.2"),
    ] {
        let answers: Vec<_> = values.iter().map(|n| json!({"valueDecimal":n})).collect();
        let mut row = item();
        row["questionnaire"]["item"][0]["item"][7]["type"] = json!("decimal");
        row["questionnaireResponse"] = json!({
            "resourceType":"QuestionnaireResponse","id":"s","authored":"1970-01-01",
            "item":[{"linkId":"n","answer":answers}]
        });
        let (host, mut forms, selection) = start(row);
        let view = forms.screen(&host, &selection, Render).unwrap();
        let field = &view["controls"][8];
        assert_eq!(field["id"], "n");
        assert_eq!(field["disabled"], true);
        assert_eq!(field["value"], expected);
    }
}
#[test]
fn markup() {
    for (input, expected) in [
        ("<<x>y>ok".into(), "ok".into()),
        ("a\n\n\n\nb".into(), "a\n\nb".into()),
        ("<p>&nbsp;</p>".into(), "companion text".into()),
        (
            "<".repeat(25) + "z" + &">".repeat(25),
            "companion text".into(),
        ),
        ("a".repeat(20001), "a".repeat(20000)),
    ] {
        let mut i = item();
        i["questionnaireResponse"] = response(&input);
        i["signingRequired"] = json!(false);
        let (h, mut f, k) = start(i);
        let v = f.screen(&h, &k, Render).unwrap();
        assert_eq!(v["controls"][4]["value"], expected);
        assert_eq!(v["note"], "Submitted on Jan 1, 1970");
    }
}
#[test]
fn assignments() {
    let mut i = item();
    i["assignmentStatus"] = json!("submitted");
    i["questionnaire"]["extension"] = json!([ext("required-signer", "VET")]);
    let (h, mut f, k) = start(i.clone());
    let v = f.screen(&h, &k, Render).unwrap();
    assert_eq!(v["note"], "Submitted. Waiting for a signature.");
    assert!(v["primary"].is_null());
    assert_eq!(v["controls"][7]["selected"], false);
    i["assignmentStatus"] = json!("signed");
    i["questionnaire"]["item"][0]["item"][2]["text"] = json!("Date");
    let (h, mut f, k) = start(i);
    let v = f.screen(&h, &k, Render).unwrap();
    assert_eq!(v["note"], "");
    assert_eq!(v["controls"].as_array().unwrap().len(), 8);
    let (h, mut f, k) = start(json!({"questionnaire":q("a")}));
    let v = f.screen(&h, &k, Render).unwrap();
    assert_eq!(v["progress"], 0);
    assert_eq!(v["primary"]["label"], "Submit");
    let mut p = Preview::default();
    f.screen(&h, &k, Submit(&mut p)).unwrap();
    f.reset();
    assert!(p.take(&mut f, &h).is_none());
}
