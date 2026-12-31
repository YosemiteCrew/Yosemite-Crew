use serde_json::{Value as V, json};
use yc_shared::{companion::Date, questionnaire::*};
struct Time;
impl Clock for Time {
    fn now(&self) -> Date {
        Date::from_unix_ms(0).unwrap()
    }
    fn resolve_local(&self, s: &str) -> Option<Date> {
        format!("{s}+05:30").parse().ok()
    }
}
fn ext(k: &str, s: &str) -> V {
    json!({"url":format!("https://yosemitecrew.com/fhir/StructureDefinition/form-{k}"),"valueString":s})
}
#[test]
fn schema_order() {
    let mut order = ext("field-order", "");
    order["valueInteger"] = json!(0);
    let q = json!({"resourceType":"Questionnaire","identifier":[{"system":"https://yosemitecrew.com/fhir/NamingSystem/form-organisation","value":"org"}],"title":"Title","status":"active","extension":[ext("service","one"),ext("service","two"),ext("species-filter","cat"),ext("category","Consent")],"item":[
 {"linkId":"g","type":"group","item":[{"linkId":"a","type":"choice","repeats":true,"text":"A","extension":[order,ext("field-meta","{\"x\":1}")],"answerOption":[{"valueCoding":{"display":"D","code":"d"}},{"valueString":"S"},{}]}]},
 {"type":"text"},{"type":"integer"},{"type":"choice"},{"type":"boolean"},{"type":"date"},{"type":"attachment"},{"type":"string"},{"extension":[ext("field-type","radio")]}]});
    let v = from_questionnaire(&q, &Time).unwrap();
    assert_eq!(v["orgId"], "org");
    assert_eq!(v["serviceId"], json!(["one", "two"]));
    assert_eq!(v["speciesFilter"], json!(["cat"]));
    assert_eq!(v["status"], "published");
    let fields = &v["schema"];
    let nested = &fields[0]["fields"][0];
    assert_eq!(nested["type"], "checkbox");
    assert_eq!(nested["meta"]["x"], 1);
    assert_eq!(nested["order"], 0);
    assert_eq!(
        nested["options"],
        json!([{"label":"D","value":"d"},{"label":"S","value":"S"}])
    );
    for (i, k) in [
        "group",
        "textarea",
        "number",
        "dropdown",
        "boolean",
        "date",
        "signature",
        "input",
        "radio",
    ]
    .iter()
    .enumerate()
    {
        assert_eq!(fields[i]["type"], *k)
    }
}
#[test]
fn dates_and_defaults() {
    assert!(from_questionnaire(&V::Null, &Time).is_err());
    for bad in [json!([null]), json!({})] {
        assert!(
            from_questionnaire(&json!({"resourceType":"Questionnaire","item":bad}), &Time).is_err()
        );
    }
    let mut q = json!({"resourceType":"Questionnaire","status":"retired","meta":{"lastUpdated":"2024-03-01T01:00:00"},"extension":[ext("service","s")]});
    let v = from_questionnaire(&q, &Time).unwrap();
    assert_eq!(v["updatedAt"], "2024-02-29T19:30:00.000Z");
    assert_eq!(v["status"], "archived");
    assert_eq!(v["serviceId"], "s");
    q["extension"][0] = json!({"url":"https://yosemitecrew.com/fhir/StructureDefinition/form-updated-at","valueDateTime":"bad"});
    q["status"] = V::Null;
    let v = from_questionnaire(&q, &Time).unwrap();
    assert_eq!(v["updatedAt"], "1970-01-01T00:00:00.000Z");
    assert_eq!(v["status"], "draft");
}
#[test]
fn answer_shapes() {
    let schema = json!([{"type":"group","fields":[{"id":"c","type":"checkbox"}]}]);
    let r = json!({"resourceType":"QuestionnaireResponse","questionnaire":"Questionnaire/f|2","item":[{"item":[
 {"linkId":"c","answer":[{"valueCoding":{"code":"x"}}]},
 {"linkId":"http://x/y#i","answer":[{"valueBoolean":false},{"valueDecimal":0.1},{"valueInteger":0},{"valueDate":"bad"},{"valueDateTime":"2024-01-01T00:01:00+01:00"},{"valueString":"a"},{}]},
 {"linkId":"file","answer":[{"valueAttachment":{"data":"data:x;base64,QQ==","title":"A"}}]},
 {"linkId":"empty","answer":[{}]}]}]});
    let v = from_questionnaire_response(&r, &schema, &Time).unwrap();
    assert_eq!(v["formVersion"], 2);
    assert_eq!(v["formId"], "f");
    assert_eq!(
        v["answers"],
        json!({"c":["x"],"http://x/y#i":[false,0.1,0,"bad","2023-12-31T23:01:00.000Z","a"],"file":{"data":"QQ==","title":"A"}})
    );
}
#[test]
fn link_ids() {
    let items: Vec<_> = [
        "__proto__",
        "constructor",
        "prototype",
        "a b",
        "_x",
        "x!",
        "",
        "ok",
        "ok",
    ]
    .iter()
    .enumerate()
    .map(|(i, k)| json!({"linkId":k,"answer":[{"valueInteger":i}]}))
    .collect();
    let r = json!({"resourceType":"QuestionnaireResponse","item":items});
    assert_eq!(
        from_questionnaire_response(&r, &V::Null, &Time).unwrap()["answers"],
        json!({"ok":8})
    );
}
#[test]
fn response_metadata() {
    assert!(from_questionnaire_response(&V::Null, &V::Null, &Time).is_err());
    let mut version = ext("response-version", "");
    version["valueInteger"] = json!(0);
    let mut signing = ext("response-signing", "");
    signing["extension"] = json!([ext("response-signing-provider","example"),ext("response-signing-pdf-hash","hash"),{"url":"https://yosemitecrew.com/fhir/StructureDefinition/form-response-signing-signed-at","valueDateTime":"2024-01-01"}]);
    let mut r = json!({"resourceType":"QuestionnaireResponse","authored":"2024-01-02","questionnaire":"q|2.5","extension":[version,signing,ext("response-companion","p")]});
    let v = from_questionnaire_response(&r, &V::Null, &Time).unwrap();
    assert_eq!(v["formVersion"], 0);
    assert_eq!(v["patientId"], "p");
    assert_eq!(v["signing"]["pdf"]["sha256"], "hash");
    assert_eq!(v["signing"]["signedAt"], "2024-01-01T00:00:00.000Z");
    r["extension"] = V::Null;
    assert_eq!(
        from_questionnaire_response(&r, &V::Null, &Time).unwrap()["formVersion"],
        2.5
    );
}

fn version(suffix: &str) -> V {
    let r = json!({
        "resourceType":"QuestionnaireResponse",
        "questionnaire":format!("Questionnaire/f|{suffix}")
    });
    from_questionnaire_response(&r, &V::Null, &Time).unwrap()["formVersion"].clone()
}

#[test]
fn version_syntax() {
    for (suffix, expected) in [
        ("", 1),
        (" \u{a0}", 0),
        ("\u{feff}3\u{feff}", 3),
        ("\u{85}3\u{85}", 1),
        ("-0", 0),
        ("-1", -1),
        ("+2.", 2),
        ("1e2", 100),
        ("4|9", 4),
        ("0b101", 5),
        ("0O10", 8),
        ("0X10", 16),
        ("0x", 1),
        ("0x10G", 1),
        ("-0xA", 1),
        ("+0b10", 1),
        ("12_3", 1),
        ("NaN", 1),
        ("inf", 1),
    ] {
        assert_eq!(version(suffix), expected, "{suffix:?}");
    }
    assert_eq!(version(".25"), 0.25);
    for suffix in ["1e309", "+Infinity", "Infinity", "-Infinity"] {
        assert_eq!(version(suffix), V::Null);
    }
}

#[test]
fn radix_rounds_once() {
    for (suffix, expected) in [
        ("0x20000000000001", 9007199254740992.0),
        ("0x20000000000003", 9007199254740996.0),
        ("0x10000000000001", 4503599627370497.0),
        ("0x10000000000000001", 18446744073709551616.0),
    ] {
        assert_eq!(version(suffix).as_f64(), Some(expected));
    }
    let half = format!("0b1{}1{}", "0".repeat(52), "0".repeat(969));
    assert_eq!(version(&half).as_f64(), Some(2.0_f64.powi(1022)));
    let above = format!("{half}1");
    assert_eq!(
        version(&above).as_f64(),
        Some((1.0 + f64::EPSILON) * 2.0_f64.powi(1023))
    );
    let huge = format!("0x{}", "f".repeat(10000));
    assert!(version(&huge).is_null());
    assert_eq!(version(&format!("{huge}G")), 1);
}
