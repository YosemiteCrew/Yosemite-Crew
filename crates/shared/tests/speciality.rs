use serde_json::{Value as V, json};
use yc_shared::speciality::{bundle, from_request, to_response};
#[test]
fn original_dto() {
    let cases: V = serde_json::from_str(include_str!("speciality.json")).unwrap();
    let mut attrs = vec![];
    for c in cases[0].as_array().unwrap() {
        assert_eq!(to_response(&c[0]), c[1]);
        assert_eq!(from_request(&c[1]).unwrap(), c[2]);
        attrs.push(c[0].clone());
    }
    for i in [1, 2] {
        assert_eq!(from_request(&cases[i][0]).unwrap(), cases[i][1]);
    }
    assert_eq!(bundle(&attrs, "path/", Some("include")), cases[3]);
    assert_eq!(bundle(&attrs[1..2], "", None), cases[4]);
}
#[test]
fn nested_values() {
    let mut dto = to_response(&json!({"organisationId":"a","name":"Desk","services":["test"]}));
    dto["extension"][0]["extension"][0]["valueString"] = json!(3);
    assert!(from_request(&dto).is_err());
    dto["extension"][0]["extension"][0] = V::Null;
    assert!(from_request(&dto).is_err());
    assert!(from_request(&json!({"partOf":{"reference":false}})).is_err());
    assert!(from_request(&json!({"identifier":[null]})).is_err());
    assert!(from_request(&json!({"extension":{}})).is_err());
    assert_eq!(
        from_request(&json!({"partOf":{"reference":"\u{feff}Organization/x "}})).unwrap(),
        json!({"organisationId":"x","name":"","isActive":true})
    );
}
