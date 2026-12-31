use serde_json::{Value, from_value, json, to_value};
use yc_shared::parent::*;

fn parent(v: Value) -> Parent {
    from_value(v).unwrap()
}
fn resource(v: Value) -> RelatedPerson {
    from_value(v).unwrap()
}
fn address(v: Value) -> Address {
    from_value(v).unwrap()
}

#[test]
fn full_profile_and_ordered_extensions() {
    let input: Parent = serde_json::from_str(r#"{
  "id": "例",
  "firstName": "\ufeff  Zoë ",
  "lastName": " 猫　",
  "email": "a@example.invalid",
  "phoneNumber": "000",
  "address": {"addressLine": "道 🌲", "city": "Montréal", "state": "", "country": "CA", "postalCode": "X", "latitude": 0, "longitude": -73.625},
  "timezone": "UTC",
  "profileImageUrl": "urn:photo",
  "currency": "CAD",
  "createdFrom": "mobile",
  "linkedUserId": null,
  "isProfileComplete": false,
  "alerts": [
    {"title": "⚠ critical", "severity": "critical"},
    {"title": "⚠ high", "severity": "high"},
    {"title": "⚠ medium", "severity": "medium"},
    {"title": "⚠ low", "severity": "low"}
  ],
  "birthDate": "2000-03-01T01:00:00+02:00",
  "createdAt": "2020",
  "updatedAt": "2021"
}"#).unwrap();
    assert_eq!(input.linked_user_id, Field::Null);
    let expected: Value = serde_json::from_str(r#"{
  "resourceType": "RelatedPerson",
  "id": "例",
  "name": [
    {
      "use": "official",
      "text": "Zoë   猫",
      "given": [
        "\ufeff  Zoë "
      ],
      "family": " 猫　"
    }
  ],
  "telecom": [
    {"system": "phone", "value": "000"},
    {"system": "email", "value": "a@example.invalid"}
  ],
  "address": [
    {
      "line": [
        "道 🌲"
      ],
      "country": "CA",
      "city": "Montréal",
      "state": "",
      "postalCode": "X",
      "extension": [
        {
          "url": "http://hl7.org/fhir/StructureDefinition/geolocation",
          "extension": [
            {"url": "latitude", "valueDecimal": 0},
            {"url": "longitude", "valueDecimal": -73.625}
          ]
        }
      ]
    }
  ],
  "photo": [
    {"url": "urn:photo"}
  ],
  "birthDate": "2000-02-29",
  "extension": [
    {"url": "https://yosemitecrew.com/fhir/StructureDefinition/parent-profile-completed", "valueBoolean": false},
    {"url": "https://yosemitecrew.com/fhir/StructureDefinition/parent-timezone", "valueString": "UTC"},
    {
      "url": "https://yosemitecrew.com/fhir/StructureDefinition/parent-alerts",
      "extension": [
        {
          "url": "alert",
          "extension": [
            {"url": "title", "valueString": "⚠ critical"},
            {"url": "severity", "valueString": "critical"}
          ]
        },
        {
          "url": "alert",
          "extension": [
            {"url": "title", "valueString": "⚠ high"},
            {"url": "severity", "valueString": "high"}
          ]
        },
        {
          "url": "alert",
          "extension": [
            {"url": "title", "valueString": "⚠ medium"},
            {"url": "severity", "valueString": "medium"}
          ]
        },
        {
          "url": "alert",
          "extension": [
            {"url": "title", "valueString": "⚠ low"},
            {"url": "severity", "valueString": "low"}
          ]
        }
      ]
    }
  ]
}"#).unwrap();
    assert_eq!(
        to_value(to_parent_response_dto(&input).unwrap()).unwrap(),
        expected
    );
    let normalized: Value = serde_json::from_str(r#"{
  "id": "例",
  "firstName": "\ufeff  Zoë ",
  "lastName": " 猫　",
  "email": "a@example.invalid",
  "phoneNumber": "000",
  "birthDate": "2000-02-29T00:00:00.000Z",
  "address": {"addressLine": "道 🌲", "country": "CA", "city": "Montréal", "state": "", "postalCode": "X", "latitude": 0, "longitude": -73.625},
  "profileImageUrl": "urn:photo",
  "timezone": "UTC",
  "alerts": [
    {"title": "⚠ critical", "severity": "critical"},
    {"title": "⚠ high", "severity": "high"},
    {"title": "⚠ medium", "severity": "medium"},
    {"title": "⚠ low", "severity": "low"}
  ],
  "createdFrom": "pms"
}"#).unwrap();
    assert_eq!(
        to_value(from_parent_request_dto(Some(&resource(expected))).unwrap()).unwrap(),
        normalized
    );
}

#[test]
fn official_name_contacts_and_duplicate_extensions() {
    let input: RelatedPerson = serde_json::from_str(r#"{
  "resourceType": "RelatedPerson",
  "id": null,
  "name": [
    {
      "given": [
        "skip"
      ]
    },
    {
      "use": "official",
      "given": [
        "",
        "skip"
      ],
      "family": null
    },
    {
      "use": "official",
      "given": [
        "skip"
      ]
    }
  ],
  "photo": [
    {"url": null},
    {"url": "skip"}
  ],
  "address": [
    {
      "line": [
        null,
        "skip"
      ],
      "country": null,
      "city": "",
      "state": "州",
      "postalCode": "00",
      "extension": [
        {
          "url": "http://hl7.org/fhir/StructureDefinition/geolocation",
          "extension": [
            {"url": "latitude", "valueDecimal": 1}
          ]
        },
        {
          "url": "http://hl7.org/fhir/StructureDefinition/geolocation",
          "extension": [
            {"url": "latitude", "valueDecimal": "x"},
            {"url": "latitude", "valueDecimal": 2},
            {"url": "longitude", "valueDecimal": 3}
          ]
        },
        {
          "url": "http://hl7.org/fhir/StructureDefinition/geolocation",
          "extension": [
            {"url": "latitude", "valueDecimal": 0},
            {"url": "longitude", "valueDecimal": 4.5}
          ]
        },
        {
          "url": "http://hl7.org/fhir/StructureDefinition/geolocation",
          "extension": [
            {"url": "latitude", "valueDecimal": 2},
            {"url": "longitude", "valueDecimal": 9}
          ]
        }
      ]
    },
    {}
  ],
  "telecom": [
    {"system": "email", "value": "first"},
    {"system": "email", "value": "last"},
    {"system": "email", "value": ""},
    {"system": "phone", "value": "first"},
    {"system": "phone", "value": "last"},
    {"system": "phone", "value": ""}
  ],
  "extension": [
    {"url": "https://yosemitecrew.com/fhir/StructureDefinition/parent-profile-completed", "valueBoolean": false},
    {"url": "https://yosemitecrew.com/fhir/StructureDefinition/parent-timezone", "valueString": "UTC"},
    {"url": "https://yosemitecrew.com/fhir/StructureDefinition/parent-timezone", "valueString": ""},
    {"url": "https://yosemitecrew.com/fhir/StructureDefinition/parent-timezone", "valueString": 42},
    {
      "url": "https://yosemitecrew.com/fhir/StructureDefinition/parent-alerts",
      "extension": [
        {"url": "other"},
        {"url": "alert"},
        {
          "url": "alert",
          "extension": [
            {"url": "title", "valueString": ""},
            {"url": "title", "valueString": "skip"},
            {"url": "severity", "valueString": "high"}
          ]
        },
        {
          "url": "alert",
          "extension": [
            {"url": "title", "valueString": "skip"},
            {"url": "severity", "valueString": "bad"}
          ]
        },
        {
          "url": "alert",
          "extension": [
            {"url": "title", "valueString": "⚠ low"},
            {"url": "severity", "valueString": "low"}
          ]
        }
      ]
    },
    {
      "url": "https://yosemitecrew.com/fhir/StructureDefinition/parent-alerts",
      "extension": [
        {
          "url": "alert",
          "extension": [
            {"url": "title", "valueString": "⚠ critical"},
            {"url": "severity", "valueString": "critical"}
          ]
        },
        {
          "url": "alert",
          "extension": [
            {"url": "title", "valueString": "⚠ high"},
            {"url": "severity", "valueString": "high"}
          ]
        },
        {
          "url": "alert",
          "extension": [
            {"url": "title", "valueString": "⚠ medium"},
            {"url": "severity", "valueString": "medium"}
          ]
        },
        {
          "url": "alert",
          "extension": [
            {"url": "title", "valueString": "⚠ low"},
            {"url": "severity", "valueString": "low"}
          ]
        }
      ]
    }
  ],
  "birthDate": "invalid"
}"#).unwrap();
    let expected: Value = serde_json::from_str(r#"{
  "id": null,
  "firstName": "",
  "lastName": null,
  "email": "last",
  "phoneNumber": "last",
  "birthDate": null,
  "address": {"addressLine": null, "country": null, "city": "", "state": "州", "postalCode": "00", "latitude": 0, "longitude": 4.5},
  "profileImageUrl": null,
  "timezone": "",
  "alerts": [
    {"title": "⚠ low", "severity": "low"}
  ],
  "createdFrom": "pms"
}"#).unwrap();
    let p = from_fhir_related_person(&input);
    assert_eq!(to_value(&p).unwrap(), expected);
    assert_eq!(
        to_fhir_related_person(&p).unwrap_err(),
        "Invalid time value"
    );
    let a = input.address.unwrap().remove(0).unwrap();
    assert_eq!(
        to_value(from_fhir_address(Some(&a))).unwrap(),
        json!({"addressLine":null,"country":null,"city":"","state":"州","postalCode":"00","latitude":1})
    );
}

#[test]
fn omissions_and_phone_gating() {
    for input in [
        json!({}),
        json!({"id":"","firstName":"　","lastName":"\u{feff}","phoneNumber":"","email":"x@example.invalid",
        "profileImageUrl":"","timezone":"","address":{"addressLine":"","city":"","latitude":0},"alerts":[],"isProfileComplete":null}),
        json!({"firstName":null,"email":"x","address":null,"phoneNumber":null,"birthDate":null}),
    ] {
        assert_eq!(
            to_value(to_fhir_related_person(&parent(input)).unwrap()).unwrap(),
            json!({"resourceType":"RelatedPerson"})
        );
    }
    let p = parent(json!({"id":42,"phoneNumber":"x"}));
    assert_eq!(
        to_value(to_fhir_related_person(&p).unwrap()).unwrap(),
        json!({"resourceType":"RelatedPerson","id":"42","telecom":[{"system":"phone","value":"x"},{"system":"email"}]})
    );
    let p = parent(
        json!({"id":0,"phoneNumber":"x","email":null,"lastName":" É ","address":{"city":"Q","state":null}}),
    );
    assert_eq!(
        to_value(to_fhir_related_person(&p).unwrap()).unwrap(),
        json!({"resourceType":"RelatedPerson",
        "name":[{"use":"official","family":" É ","text":"É"}],
        "telecom":[{"system":"phone","value":"x"},{"system":"email","value":null}],"address":[{"city":"Q","state":null}]})
    );
}

#[test]
fn request_validation_and_defaults() {
    let absent = parent(json!({"id":null}));
    assert_eq!(absent.id, Field::Null);
    assert_eq!(to_fhir_related_person(&absent).unwrap().id, Field::Missing);
    assert!(from_value::<Parent>(json!({"id":{}})).is_err());
    assert!(from_value::<Parent>(json!({"birthDate":[]})).is_err());
    let invalid = "Invalid payload. Expected FHIR RelatedPerson resource.";
    assert_eq!(from_parent_request_dto(None), Err(invalid));
    for v in [
        json!({}),
        json!({"resourceType":null}),
        json!({"resourceType":42}),
        json!({"resourceType":"Patient"}),
    ] {
        assert_eq!(from_parent_request_dto(Some(&resource(v))), Err(invalid));
    }
    for v in [
        json!({}),
        json!({"birthDate":"","name":[],"address":[null,{"city":"skip"}],"photo":[null],"telecom":[{"system":"fax","value":"x"}]}),
    ] {
        assert_eq!(
            to_value(from_fhir_related_person(&resource(v))).unwrap(),
            json!({"firstName":"","email":"","address":{},"createdFrom":"pms"})
        );
    }
    let r = resource(
        json!({"name":[{"text":"ignore","given":[" 名 ","skip"],"family":""},{}],"photo":[{"url":""}],"birthDate":"2024-02"}),
    );
    assert_eq!(
        to_value(from_fhir_related_person(&r)).unwrap(),
        json!({"firstName":" 名 ","lastName":"","profileImageUrl":"","email":"","address":{},"birthDate":"2024-02-01T00:00:00.000Z","createdFrom":"pms"})
    );
}

#[test]
fn local_clock_and_utc_dates() {
    let input =
        resource(json!({"resourceType":"RelatedPerson","birthDate":"2024-12-31T23:59:59.999"}));
    let utc = from_parent_request_dto(Some(&input)).unwrap();
    assert_eq!(utc, from_fhir_related_person(&input));
    assert_eq!(
        to_value(utc).unwrap()["birthDate"],
        "2024-12-31T23:59:59.999Z"
    );
    let resolve = |s: &str| {
        assert_eq!(s, "2020-03-01T00:30");
        "2020-03-01T00:30+05:45".parse().ok()
    };
    for (input, expected) in [
        ("2020-03-01T00:30", "2020-02-29T18:45:00.000Z"),
        ("2020-03-01", "2020-03-01T00:00:00.000Z"),
        ("2020-03-01T00:30+01:00", "2020-02-29T23:30:00.000Z"),
    ] {
        let r = resource(json!({"resourceType":"RelatedPerson","birthDate":input}));
        let p = from_parent_request_dto_with_local(Some(&r), &resolve).unwrap();
        assert_eq!(to_value(p).unwrap()["birthDate"], expected);
    }
    assert_eq!(
        to_parent_response_dto(&parent(json!({"birthDate":"bad"}))).unwrap_err(),
        "Invalid time value"
    );
}

const GEO: &str = "http://hl7.org/fhir/StructureDefinition/geolocation";

#[test]
fn address_response_includes_independent_numbers() {
    assert_eq!(from_fhir_address(None), Address::default());
    let mut a = address(json!({"latitude":0,"addressLine":"","country":null,"city":""}));
    assert_eq!(
        to_value(to_fhir_address(&a)).unwrap(),
        json!({"country":null,"city":""})
    );
    assert_eq!(
        to_value(to_address_response_dto(&a)).unwrap(),
        json!({"country":null,"city":"","extension":[{"url":GEO,"extension":[{"url":"latitude","valueDecimal":0}]}]})
    );
    a.latitude = Field::Value(Coordinate::Number(f64::NAN));
    a.longitude = Field::Value(Coordinate::Number(f64::INFINITY));
    assert_eq!(
        to_value(to_address_response_dto(&a)).unwrap()["extension"][0]["extension"],
        json!([{"url":"longitude","valueDecimal":null}])
    );
    let a = address(json!({"latitude":null,"longitude":"1"}));
    assert_eq!(to_value(to_address_response_dto(&a)).unwrap(), json!({}));
    assert_eq!(
        to_value(to_fhir_address(&a)).unwrap(),
        json!({"extension":[{"url":GEO,"extension":[{"url":"latitude","valueDecimal":null},{"url":"longitude","valueDecimal":"1"}]}]})
    );
}

#[test]
fn geolocation_selection_and_number_format() {
    let input: FhirAddress = from_value(json!({"line":["","ignored"],"extension":[
        {"url":"other"},{"url":GEO,"extension":false},{"url":GEO,"extension":[{"url":"latitude","valueDecimal":null},{"url":"longitude","valueDecimal":1}]},
        {"url":GEO,"extension":[{"url":"latitude","valueDecimal":0},{"url":"longitude","valueDecimal":"bad"}]}]})).unwrap();
    assert_eq!(
        to_value(from_address_request_dto(&input)).unwrap(),
        json!({"addressLine":""})
    );
    for (n, expected) in [
        (-0.0, "0"),
        (1e-6, "0.000001"),
        (1e-7, "1e-7"),
        (1e21, "1e+21"),
    ] {
        let a = address(json!({"latitude":n,"longitude":2.5}));
        let wire = to_address_response_dto(&a);
        assert_eq!(from_address_request_dto(&wire), a);
        assert_eq!(to_fhir_address(&a), wire);
        let encoded = serde_json::to_string(&wire).unwrap();
        assert!(
            encoded.contains(&format!(r#""valueDecimal":{expected}}}"#)),
            "{encoded}"
        );
    }
}

#[test]
fn malformed_alerts_and_missing_fields() {
    let r = resource(json!({"name":[{"given":[null]}],"extension":[
        {"url":PARENT_ALERTS_EXTENSION_URL,"extension":[
            {"url":"alert","extension":[{"url":"title","valueString":"x"}]},
            {"url":"alert","extension":[{"url":"title","valueString":"y"},{"url":"severity","valueString":42}]},
            {"url":"alert","extension":[{"url":"title","valueString":null}]}
        ]},
        {"url":PARENT_ALERTS_EXTENSION_URL,"extension":[{"url":"alert","extension":[{"url":"title","valueString":"ignored"},{"url":"severity","valueString":"high"}]}]}
    ]}));
    assert_eq!(from_fhir_related_person(&r).alerts, None);
    assert_eq!(
        from_fhir_related_person(&r).first_name,
        Field::Value(String::new())
    );
}
