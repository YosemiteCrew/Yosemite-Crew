use serde_json::{Value, json};
use yc_shared::form_response::{Answers, InvalidResponse, answer_items, submission};

fn draft() -> Value {
    json!({"_id":"","formId":"form","formVersion":9,"appointmentId":"visit",
           "submittedAt":"2024-02-29T23:59:59.999Z","answers":{}})
}

#[test]
fn outbound_versions_and_field_order() {
    let mut d = draft();
    d["companionId"] = json!("pet");
    d["parentId"] = json!("owner");
    d["submittedBy"] = json!("actor");
    d["answers"] = json!({"label":"Example","code":["y","x"],"enabled":false,"n":"0x10","d":"2024-03-01T04:30:00+05:30"});
    let schema = json!([{"id":"label","label":"Text","type":"input"},{"id":"enabled","label":"Enabled","type":"boolean"},{"id":"code","options":[{"label":"X","value":"x"},{"label":"Y","value":"y"}],"type":"checkbox"},{"fields":[{"id":"n","type":"number"},{"id":"d","type":"date"}],"id":"group","type":"group"}]);
    for version in [9, 5] {
        d["formVersion"] = json!(version);
        let wire = submission(&d, schema.as_array().unwrap()).unwrap();
        assert_eq!(wire["resourceType"], "QuestionnaireResponse");
        assert_eq!(wire["questionnaire"], "Questionnaire/form");
        assert_eq!(wire["id"], "");
        assert_eq!(wire["status"], "completed");
        let extensions = wire["extension"].as_array().unwrap();
        assert_eq!(extensions.len(), 6);
        for (x, name) in extensions.iter().zip([
            "version",
            "appointment",
            "companion",
            "parent",
            "submitted-by",
            "submitted-at",
        ]) {
            assert_eq!(
                x["url"],
                format!("https://yosemitecrew.com/fhir/StructureDefinition/form-response-{name}")
            );
        }
        assert_eq!(extensions[0]["valueInteger"], version);
        for (i, key) in ["appointmentId", "companionId", "parentId", "submittedBy"]
            .iter()
            .enumerate()
        {
            assert_eq!(extensions[i + 1]["valueString"], d[*key]);
        }
        assert_eq!(extensions[5]["valueDateTime"], d["submittedAt"]);
        let items = &wire["item"];
        assert_eq!(items[0]["answer"][0]["valueString"], "Example");
        assert_eq!(items[1]["answer"][0]["valueBoolean"], false);
        assert_eq!(items[2]["answer"][0]["valueCoding"]["display"], "Y");
        assert_eq!(items[2]["answer"][1]["valueCoding"]["display"], "X");
        let group = &items[3]["item"];
        assert_eq!(group[0]["answer"][0]["valueDecimal"], 16.0);
        assert_eq!(group[1]["answer"][0]["valueDate"], "2024-02-29");
    }
}

#[test]
fn optional_metadata_and_utc() {
    let mut d = draft();
    d["submittedAt"] = json!("2024-03-01T04:30:00+05:30");
    d["answers"] = json!({"extra":"unselected"});
    let wire = submission(&d, &[]).unwrap();
    assert_eq!(wire["authored"], "2024-02-29T23:00:00.000Z");
    assert_eq!(wire["extension"][2]["valueDateTime"], wire["authored"]);
    assert_eq!(wire["extension"].as_array().unwrap().len(), 3);
    assert_eq!(wire["item"], json!([]));
    d["parentId"] = json!("");
    assert_eq!(submission(&d, &[]).unwrap(), wire);
}

#[test]
fn reject_result_fields_and_malformed_drafts() {
    for (key, value) in [
        ("signing", json!({})),
        ("status", json!("completed")),
        ("resourceType", json!("QuestionnaireResponse")),
        ("extension", json!([])),
        ("_id", json!("saved")),
        ("formId", json!("\u{feff}")),
        ("appointmentId", json!("")),
        ("answers", json!([])),
        ("formVersion", json!("9")),
        ("submittedAt", json!("2024")),
        ("submittedAt", json!("Tinvalid")),
    ] {
        let mut d = draft();
        d[key] = value;
        assert_eq!(submission(&d, &[]), Err(InvalidResponse), "{key}");
    }
    assert_eq!(
        submission(&draft(), &[json!({"type":"group"})]),
        Err(InvalidResponse)
    );
}

#[test]
fn nested_raw_order_and_choice_coercion() {
    let answers:Answers=serde_json::from_str(r#"{"memo":{"y":2,"x":[{"b":true,"a":null}],"9":0,"1":1,"y":3},"code":[["x"],[1,null,3]],"blank":[]}"#).unwrap();
    let items = answer_items(
        &[
            json!({"id":"memo","type":"input"}),
            json!({"id":"code","type":"radio","options":[{"value":"x","label":"First"}]}),
            json!({"id":"blank","type":"input"}),
        ],
        &answers,
    )
    .unwrap();
    assert_eq!(
        items[0]["answer"][0]["valueString"],
        r#"{"1":1,"9":0,"y":3,"x":[{"b":true,"a":null}]}"#
    );
    assert_eq!(items[1]["answer"][0]["valueCoding"]["display"], "First");
    assert_eq!(items[1]["answer"][1]["valueCoding"]["code"], "1,,3");
    assert!(items[2].get("answer").is_none());
}

#[test]
fn raw_metadata_fails_without_partial_output() {
    use serde_json::value::RawValue;
    use yc_shared::form_response::{pairs, stringify};
    let nested: &RawValue = serde_json::from_str(r#"{"meta":[true,{"weight":1e309}]}"#).unwrap();
    assert_eq!(stringify(nested), Err(InvalidResponse));
    let array: &RawValue = serde_json::from_str("[]").unwrap();
    assert!(matches!(pairs(array), Err(InvalidResponse)));
    let answers: Answers = serde_json::from_str(r#"{"n":1e309}"#).unwrap();
    assert_eq!(
        answer_items(&[json!({"type":"number","id":"n"})], &answers),
        Err(InvalidResponse)
    );
}

#[test]
fn empty_groups_and_incomplete_options() {
    let mut d = draft();
    d["answers"] = json!({"k":"unknown","d":[{},[]],"file":{"title":"Example"}});
    let schema = [
        json!({"id":"g","type":"group","fields":[]}),
        json!({"id":"d","type":"date"}),
        json!({"id":"file","type":"signature"}),
    ];
    let wire = submission(&d, &schema).unwrap();
    assert_eq!(wire["item"][0], json!({"linkId":"g"}));
    assert_eq!(wire["item"][1], json!({"linkId":"d"}));
    assert_eq!(
        wire["item"][2]["answer"][0],
        json!({"valueAttachment":{"title":"Example"}})
    );
    assert_eq!(wire["extension"].as_array().unwrap().len(), 3);
    assert_eq!(
        submission(&d, &[json!({"id":"k","type":"dropdown"})]),
        Err(InvalidResponse)
    );
}

#[test]
fn submission_preserves_nested_input_order() {
    let mut d = draft();
    d["answers"] = serde_json::from_str(
        r#"{"a":[{"y":2,"x":3},{"z":[{"b":1,"a":2},[{"q":3,"p":4}]],"10":"ten","2":"two","01":true,"a":null}]}"#,
    ).unwrap();
    let wire = submission(&d, &[json!({"id":"a","label":"Example","type":"input"})]).unwrap();
    let answers = &wire["item"][0]["answer"];
    assert_eq!(answers[0]["valueString"], r#"{"y":2,"x":3}"#);
    assert_eq!(
        answers[1]["valueString"],
        r#"{"2":"two","10":"ten","z":[{"b":1,"a":2},[{"q":3,"p":4}]],"01":true,"a":null}"#
    );
    let input = d["answers"]["a"][0].as_object().unwrap();
    assert_eq!(input.keys().collect::<Vec<_>>(), ["y", "x"]);
}

#[test]
fn numeric_text_matches_in_metadata_and_answers() {
    use serde_json::value::RawValue;
    use yc_shared::form_response::stringify;

    let raw = r#"{"x":1000000000000000.25,"y":-0.0,"z":1e21}"#;
    let metadata: &RawValue = serde_json::from_str(raw).unwrap();
    assert_eq!(
        stringify(metadata).unwrap(),
        r#"{"x":1000000000000000.2,"y":0,"z":1e+21}"#
    );
    let answers: Answers = serde_json::from_str(raw).unwrap();
    let items = answer_items(&[json!({"id":"x","type":"input"})], &answers).unwrap();
    assert_eq!(items[0]["answer"][0]["valueString"], "1000000000000000.2");
}

#[test]
fn numeric_answers_follow_the_field_type() {
    let answers: Answers = serde_json::from_str(
        r#"{"n":[true,null,1.25,"invalid"],"b":[0,1,{}],"d":-1,"a":{"data":123}}"#,
    )
    .unwrap();
    let fields = [
        json!({"id":"n","type":"number"}),
        json!({"id":"b","type":"boolean"}),
        json!({"id":"d","type":"date"}),
    ];
    let items = answer_items(&fields, &answers).unwrap();
    assert_eq!(
        items[0]["answer"],
        json!([{"valueDecimal":1.0},{"valueDecimal":0.0},{"valueDecimal":1.25},{"valueString":"invalid"}])
    );
    assert_eq!(
        items[1]["answer"],
        json!([{"valueBoolean":false},{"valueBoolean":true},{"valueBoolean":true}])
    );
    assert_eq!(items[2]["answer"][0]["valueDate"], "1969-12-31");

    let attachment = [json!({"id":"a","type":"signature"})];
    assert_eq!(answer_items(&attachment, &answers), Err(InvalidResponse));
    let text = serde_json::from_str(r#"{"a":{"data":"data:,123"}}"#).unwrap();
    let items = answer_items(&attachment, &text).unwrap();
    assert_eq!(items[0]["answer"][0]["valueAttachment"]["data"], "123");
}
