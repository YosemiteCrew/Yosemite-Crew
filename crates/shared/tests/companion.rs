use serde_json::{Value, from_value, json, to_value};
use yc_shared::companion::*;

fn patient(value: Value) -> Patient {
    from_value(value).unwrap()
}
fn profile(value: Value) -> Companion {
    from_value(value).unwrap()
}

#[test]
fn complete_wire_format() {
    let input: Companion = serde_json::from_str(r#"{
  "id": "例",
  "name": "🌲 Zoë",
  "type": "horse",
  "breed": "馬",
  "dateOfBirth": "2020-03-01T01:00:00+02:00",
  "gender": "female",
  "speciesCode": "S",
  "breedCode": "B",
  "photoUrl": "urn:photo",
  "currentWeight": 0.0,
  "colour": "金",
  "allergy": "  pollen  ",
  "bloodGroup": "A",
  "isneutered": false,
  "ageWhenNeutered": "0",
  "microchipNumber": "µ",
  "passportNumber": "π",
  "isInsured": false,
  "insurance": {"isInsured": true, "companyName": "雪", "policyNumber": "42"},
  "countryOfOrigin": "日本",
  "source": "friends_family",
  "status": "archived",
  "physicalAttribute": {"coatType": "1", "coatColour": "2", "eyeColour": "3", "height": "4", "weight": "5", "markings": "6", "build": "7"},
  "breedingInfo": {
    "sire": {"name": "父", "registrationNumber": "A", "breed": "B", "microchipNumber": "C", "ownerBreederName": "D", "dateOfBirth": "2001-02-03"},
    "dam": {"name": "母"}
  },
  "medicalRecords": [
    {"fileUrl": "urn:1", "fileName": "🩺", "uploadedAt": "2024-12-31T23:59:59.98765-01:30"},
    {"fileUrl": "urn:2", "fileName": "二", "uploadedAt": "2022"}
  ],
  "alerts": [
    {"title": "⚠ critical", "severity": "critical"},
    {"title": "⚠ high", "severity": "high"},
    {"title": "⚠ medium", "severity": "medium"},
    {"title": "⚠ low", "severity": "low"}
  ],
  "isProfileComplete": false,
  "createdAt": "2010",
  "updatedAt": "2023-02-28T24:00Z"
}"#).unwrap();
    let expected: Value = serde_json::from_str(r#"{
  "resourceType": "Patient",
  "id": "例",
  "active": false,
  "name": [
    {"text": "🌲 Zoë"}
  ],
  "gender": "female",
  "birthDate": "2020-02-29",
  "photo": [
    {"url": "urn:photo"}
  ],
  "identifier": [
    {"system": "http://example.org/fhir/Identifier/microchip", "value": "µ"},
    {"system": "http://example.org/fhir/Identifier/passport", "value": "π"}
  ],
  "extension": [
    {"url": "https://yosemitecrew.com/fhir/StructureDefinition/companion-species-code", "valueString": "S"},
    {"url": "https://yosemitecrew.com/fhir/StructureDefinition/companion-breed-code", "valueString": "B"},
    {"url": "https://yosemitecrew.com/fhir/StructureDefinition/companion-weight", "valueDecimal": 0},
    {"url": "https://yosemitecrew.com/fhir/StructureDefinition/companion-colour", "valueString": "金"},
    {"url": "https://yosemitecrew.com/fhir/StructureDefinition/companion-allergy", "valueString": "  pollen  "},
    {"url": "https://yosemitecrew.com/fhir/StructureDefinition/companion-blood-group", "valueString": "A"},
    {"url": "https://yosemitecrew.com/fhir/StructureDefinition/companion-age-when-neutered", "valueString": "0"},
    {"url": "https://yosemitecrew.com/fhir/StructureDefinition/companion-country-of-origin", "valueString": "日本"},
    {"url": "https://yosemitecrew.com/fhir/StructureDefinition/companion-source", "valueString": "friends_family"},
    {"url": "https://yosemitecrew.com/fhir/StructureDefinition/companion-species-code", "valueString": "S"},
    {"url": "https://yosemitecrew.com/fhir/StructureDefinition/companion-breed-code", "valueString": "B"},
    {
      "url": "https://yosemitecrew.com/fhir/StructureDefinition/companion-physical-attributes",
      "extension": [
        {"url": "coatType", "valueString": "1"},
        {"url": "coatColour", "valueString": "2"},
        {"url": "eyeColour", "valueString": "3"},
        {"url": "height", "valueString": "4"},
        {"url": "weight", "valueString": "5"},
        {"url": "markings", "valueString": "6"},
        {"url": "build", "valueString": "7"}
      ]
    },
    {
      "url": "https://yosemitecrew.com/fhir/StructureDefinition/companion-breeding-info",
      "extension": [
        {
          "url": "sire",
          "extension": [
            {"url": "name", "valueString": "父"},
            {"url": "registrationNumber", "valueString": "A"},
            {"url": "breed", "valueString": "B"},
            {"url": "microchipNumber", "valueString": "C"},
            {"url": "ownerBreederName", "valueString": "D"},
            {"url": "dateOfBirth", "valueDate": "2001-02-03"}
          ]
        },
        {
          "url": "dam",
          "extension": [
            {"url": "name", "valueString": "母"}
          ]
        }
      ]
    },
    {
      "url": "https://yosemitecrew.com/fhir/StructureDefinition/companion-medical-record",
      "extension": [
        {"url": "fileUrl", "valueUrl": "urn:1"},
        {"url": "fileName", "valueString": "🩺"},
        {"url": "uploadedAt", "valueDateTime": "2025-01-01T01:29:59.987Z"}
      ]
    },
    {
      "url": "https://yosemitecrew.com/fhir/StructureDefinition/companion-medical-record",
      "extension": [
        {"url": "fileUrl", "valueUrl": "urn:2"},
        {"url": "fileName", "valueString": "二"},
        {"url": "uploadedAt", "valueDateTime": "2022-01-01T00:00:00.000Z"}
      ]
    },
    {
      "url": "https://yosemitecrew.com/fhir/StructureDefinition/companion-insurance",
      "extension": [
        {"url": "isInsured", "valueBoolean": false},
        {"url": "companyName", "valueString": "雪"},
        {"url": "policyNumber", "valueString": "42"}
      ]
    },
    {"url": "https://yosemitecrew.com/fhir/StructureDefinition/companion-profile-complete", "valueBoolean": false},
    {
      "url": "https://yosemitecrew.com/fhir/StructureDefinition/companion-alerts",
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
  "animal": {
    "species": {
      "coding": [
        {"system": "http://hl7.org/fhir/animal-species", "code": "equuscab", "display": "Horse"}
      ],
      "text": "Horse"
    },
    "breed": {"text": "馬"},
    "genderStatus": {
      "coding": [
        {"system": "http://hl7.org/fhir/animal-genderstatus", "code": "intact", "display": "Intact"}
      ],
      "text": "Intact"
    }
  },
  "meta": {"lastUpdated": "2023-03-01T00:00:00.000Z"}
}"#).unwrap();
    let output = to_companion_response_dto(&input);
    assert_eq!(to_value(&output).unwrap(), expected);
    let parsed = from_companion_request_dto(Some(&patient(expected))).unwrap();
    let normalized: Value = serde_json::from_str(r#"{
  "id": "例",
  "name": "🌲 Zoë",
  "type": "horse",
  "breed": "馬",
  "speciesCode": "S",
  "breedCode": "B",
  "dateOfBirth": "2020-02-29T00:00:00.000Z",
  "gender": "female",
  "photoUrl": "urn:photo",
  "currentWeight": 0,
  "colour": "金",
  "allergy": "pollen",
  "bloodGroup": "A",
  "isneutered": false,
  "ageWhenNeutered": "0",
  "microchipNumber": "µ",
  "passportNumber": "π",
  "isInsured": false,
  "insurance": {"isInsured": false, "companyName": "雪", "policyNumber": "42"},
  "countryOfOrigin": "日本",
  "source": "friends_family",
  "physicalAttribute": {"coatType": "1", "coatColour": "2", "eyeColour": "3", "height": "4", "weight": "5", "markings": "6", "build": "7"},
  "breedingInfo": {
    "sire": {"name": "父", "registrationNumber": "A", "breed": "B", "microchipNumber": "C", "dateOfBirth": "2001-02-03T00:00:00.000Z", "ownerBreederName": "D"},
    "dam": {"name": "母"}
  },
  "medicalRecords": [
    {"fileUrl": "urn:1", "fileName": "🩺", "uploadedAt": "2025-01-01T01:29:59.987Z"},
    {"fileUrl": "urn:2", "fileName": "二", "uploadedAt": "2022-01-01T00:00:00.000Z"}
  ],
  "alerts": [
    {"title": "⚠ critical", "severity": "critical"},
    {"title": "⚠ high", "severity": "high"},
    {"title": "⚠ medium", "severity": "medium"},
    {"title": "⚠ low", "severity": "low"}
  ],
  "status": "archived",
  "updatedAt": "2023-03-01T00:00:00.000Z"
}"#).unwrap();
    assert_eq!(to_value(parsed).unwrap(), normalized);
}

#[test]
fn weight_numbers_preserve_the_patient_and_companion_wire_format() {
    for (weight, number) in [
        (-0.0, "0"),
        (12.0, "12"),
        (2.625, "2.625"),
        (0.000001, "0.000001"),
        (0.0000001, "1e-7"),
        (9_007_199_254_740_992.0, "9007199254740992"),
        (1e21, "1e+21"),
        (f64::INFINITY, "null"),
    ] {
        let value = Extension {
            value_decimal: Some(weight),
            ..Default::default()
        };
        assert_eq!(
            serde_json::to_string(&value).unwrap(),
            format!(r#"{{"valueDecimal":{number}}}"#)
        );
        let mut c = profile(
            json!({"name":"A","breed":"B","type":"dog","gender":"unknown","dateOfBirth":"2024","isInsured":false}),
        );
        c.current_weight = Some(weight);
        let encoded = serde_json::to_string(&c).unwrap();
        let fields: std::collections::BTreeMap<&str, &serde_json::value::RawValue> =
            serde_json::from_str(&encoded).unwrap();
        assert_eq!(fields["currentWeight"].get(), number);
    }
}

#[test]
fn legacy_and_duplicate_fields() {
    let input: Patient = serde_json::from_str(r#"{
  "resourceType": "Patient",
  "name": [
    {
      "text": "\ufeff ",
      "given": [
        "",
        " 猫 "
      ],
      "family": "fallback"
    },
    {"text": "skip"}
  ],
  "animal": {
    "species": {
      "coding": [
        {"system": "wrong", "code": "canislf"}
      ],
      "text": " cAt "
    },
    "breed": {
      "coding": [
        {"display": ""},
        {"display": "skip"}
      ],
      "text": "  混合  "
    },
    "genderStatus": {"text": " iNtAcT "}
  },
  "birthDate": "2021-02",
  "gender": "other",
  "identifier": [
    {"system": "http://example.org/fhir/Identifier/microchip", "value": ""},
    {"system": "http://example.org/fhir/Identifier/microchip", "value": "µ"}
  ],
  "photo": [
    {},
    {"url": ""},
    {"url": "skip"}
  ],
  "meta": {"lastUpdated": "bad"},
  "extension": [
    {"url": "https://yosemitecrew.com/fhir/StructureDefinition/companion-colour"},
    {"url": "https://yosemitecrew.com/fhir/StructureDefinition/companion-colour", "valueString": ""},
    {"url": "https://yosemitecrew.com/fhir/StructureDefinition/companion-colour", "valueString": "skip"},
    {"url": "https://yosemitecrew.com/fhir/StructureDefinition/companion-source", "valueString": "SHOP"},
    {"url": "https://yosemitecrew.com/fhir/StructureDefinition/companion-allergy", "valueString": "　"},
    {
      "url": "https://yosemitecrew.com/fhir/StructureDefinition/companion-physical-attributes",
      "extension": [
        {"url": "weight", "valueString": ""}
      ]
    },
    {
      "url": "https://yosemitecrew.com/fhir/StructureDefinition/companion-breeding-info",
      "extension": [
        {
          "url": "dam",
          "extension": [
            {"url": "dateOfBirth", "valueDate": "invalid"}
          ]
        }
      ]
    },
    {
      "url": "https://yosemitecrew.com/fhir/StructureDefinition/companion-medical-record",
      "extension": [
        {"url": "fileUrl", "valueUri": "urn:legacy", "valueUrl": ""},
        {"url": "fileName", "valueString": "a"},
        {"url": "uploadedAt", "valueDateTime": "2021"}
      ]
    },
    {
      "url": "https://yosemitecrew.com/fhir/StructureDefinition/companion-medical-record",
      "extension": [
        {"url": "fileUrl", "valueUri": "urn:legacy"},
        {"url": "fileName", "valueString": "a"},
        {"url": "uploadedAt", "valueDateTime": "invalid"}
      ]
    },
    {
      "url": "https://yosemitecrew.com/fhir/StructureDefinition/companion-medical-record",
      "extension": [
        {"url": "fileUrl", "valueUri": "urn:legacy"},
        {"url": "fileName", "valueString": "a"},
        {"url": "uploadedAt", "valueDateTime": "2021-01-01T00:01+0100"}
      ]
    },
    {
      "url": "https://yosemitecrew.com/fhir/StructureDefinition/companion-alerts",
      "extension": [
        {"url": "other"},
        {
          "url": "alert",
          "extension": [
            {"url": "title", "valueString": "☃"},
            {"url": "severity", "valueString": "bad"}
          ]
        },
        {
          "url": "alert",
          "extension": [
            {"url": "title", "valueString": "☃"},
            {"url": "severity", "valueString": "low"}
          ]
        }
      ]
    }
  ]
}"#).unwrap();
    let expected: Value = serde_json::from_str(
        r#"{
  "name": " 猫 ",
  "type": "cat",
  "breed": "混合",
  "dateOfBirth": "2021-02-01T00:00:00.000Z",
  "gender": "unknown",
  "photoUrl": "",
  "colour": "",
  "isneutered": false,
  "isInsured": false,
  "physicalAttribute": {"weight": ""},
  "medicalRecords": [
    {"fileUrl": "urn:legacy", "fileName": "a", "uploadedAt": "2020-12-31T23:01:00.000Z"}
  ],
  "alerts": [
    {"title": "☃", "severity": "low"}
  ]
}"#,
    )
    .unwrap();
    assert_eq!(
        to_value(from_fhir_companion(&input).unwrap()).unwrap(),
        expected
    );
}

#[test]
fn empty_values_are_omitted() {
    let c = profile(
        json!({"name":"","breed":"","type":"other","gender":"unknown","dateOfBirth":"2000",
        "status":"inactive","isInsured":false,"passportNumber":"","photoUrl":"","speciesCode":"",
        "physicalAttribute":{"height":""},"breedingInfo":{"sire":{}},"alerts":[],
        "medicalRecords":[{"fileUrl":"","fileName":"n","uploadedAt":"2000"},{"fileUrl":"u","fileName":"","uploadedAt":"2000"}]}),
    );
    assert_eq!(
        to_value(to_fhir_companion(&c)).unwrap(),
        json!({"resourceType":"Patient","gender":"unknown",
        "birthDate":"2000-01-01","animal":{"species":{"text":"Other"}}})
    );
}

#[test]
fn coded_species_and_sources() {
    for (kind, code, display) in [
        ("dog", "canislf", "Dog"),
        ("cat", "feliscat", "Cat"),
        ("horse", "equuscab", "Horse"),
    ] {
        for source in [
            "shop",
            "breeder",
            "foster_shelter",
            "friends_family",
            "stray",
            "unknown",
        ] {
            let c = profile(
                json!({"name":"A","breed":"B","type":kind,"gender":"male","dateOfBirth":"2024",
                "status":"active","isInsured":true,"isneutered":true,"source":source}),
            );
            let mut wire = to_value(to_fhir_companion(&c)).unwrap();
            assert_eq!(
                wire["animal"]["species"],
                json!({"coding":[{"system":"http://hl7.org/fhir/animal-species","code":code,"display":display}],"text":display})
            );
            assert_eq!(wire["active"], true);
            assert_eq!(wire["extension"][0]["valueString"], source);
            wire["animal"]["species"]["text"] = json!("Other");
            wire["animal"]["breed"]["coding"] = json!([{},{"display":"B"}]);
            wire["animal"]["breed"]["text"] = json!("wrong");
            assert_eq!(from_fhir_companion(&patient(wire)).unwrap(), c);
        }
    }
}

#[test]
fn request_validation_order() {
    let invalid = "Invalid payload. Expected FHIR Patient resource.";
    assert_eq!(from_companion_request_dto(None), Err(invalid));
    for payload in [json!({}), json!({"resourceType":"Observation"})] {
        assert_eq!(
            from_companion_request_dto(Some(&patient(payload))),
            Err(invalid)
        );
    }
    for (input, field) in [
        (
            json!({"animal":{"breed":{"text":" "}}}),
            "animal.breed.text",
        ),
        (
            json!({"animal":{"breed":{"text":"A"}},"birthDate":"bad"}),
            "birthDate",
        ),
        (
            json!({"animal":{"breed":{"text":"A"}},"birthDate":"2024","name":[{},{"text":"ignored"}]}),
            "name",
        ),
    ] {
        assert_eq!(
            from_fhir_companion(&patient(input)).unwrap_err(),
            format!("Cannot convert FHIR Patient to Companion: missing {field}")
        );
    }
}

#[test]
fn fallbacks_and_unknown_codes() {
    for (text, kind) in [
        (" dog ", CompanionType::Dog),
        ("HORSE", CompanionType::Horse),
        ("fox", CompanionType::Other),
    ] {
        let input = patient(
            json!({"animal":{"breed":{"text":" B "},"species":{"text":text,"coding":[{"system":"http://hl7.org/fhir/animal-species","code":"?"}]},
        "genderStatus":{"coding":[{"system":"http://hl7.org/fhir/animal-genderstatus","code":"unknown"}],"text":"intact"}},
        "name":[{"given":[],"family":"\u{feff} Ë "}],"birthDate":"2000"}),
        );
        let c = from_fhir_companion(&input).unwrap();
        assert_eq!(c.name, "Ë");
        assert_eq!(c.r#type, kind);
        assert_eq!(c.isneutered, None);
        assert_eq!(c.status, None);
        assert_eq!(c.medical_records, None);
        assert_eq!(c.alerts, None);
    }
}

#[test]
fn calendar_and_offsets() {
    for (value, expected) in [
        ("2023-02-29", "2023-03-01T00:00:00.000Z"),
        ("2000-03-01T00:00+00:30", "2000-02-29T23:30:00.000Z"),
        ("1900-03-01T00:00+00:30", "1900-02-28T23:30:00.000Z"),
        ("2024-04-31", "2024-05-01T00:00:00.000Z"),
        ("2024-01-01T01:00+02:00", "2023-12-31T23:00:00.000Z"),
        ("2024-12-31T24:00", "2025-01-01T00:00:00.000Z"),
        ("2024-03-01T12:23:34.5Z", "2024-03-01T12:23:34.500Z"),
        ("+010000-01-01", "+010000-01-01T00:00:00.000Z"),
        ("-000001-01-01", "-000001-01-01T00:00:00.000Z"),
    ] {
        assert_eq!(value.parse::<Date>().unwrap().as_iso(), expected);
    }
    for value in [
        "",
        "猫",
        "2000-xx",
        "2000-02-xx",
        "2000T01",
        "2000Txx:00",
        "2000T00:xx",
        "2000T00:00:xx",
        "2000T00:00:xx.0",
        "2000T01:00+1",
        "2000T01:00-xx:00",
        "2000T01:00+01:xx",
        "2023-00",
        "2023-13",
        "2020-01-32",
        "2020-01-00",
        "2020-01-01-01",
        "-000000",
        "2020T24:01",
        "2020T25:00",
        "2020T01:60",
        "2020T01:00:60",
        "2020T00:00:00.",
        "2020T00:00:00.2x",
        "2020T12:00+24:00",
        "2020T12:00+00:60",
        "+275760-09-14",
        "-271821-04-19",
    ] {
        assert_eq!(value.parse::<Date>(), Err("Invalid time value"), "{value}");
    }
}

#[test]
fn incomplete_nested_items_and_mistyped_primitives() {
    let prefix = "https://yosemitecrew.com/fhir/StructureDefinition/companion-";
    let record = format!("{prefix}medical-record");
    let url = json!({"url":"fileUrl","valueUrl":"urn:test"});
    let input = patient(json!({
        "name":[{"text":"Example"}],"birthDate":"2001","active":"false",
        "animal":{"species":{},"breed":{"coding":[{"display":false},{"display":"Valid"}]},"genderStatus":{}},
        "identifier":[{"system":"http://example.org/fhir/Identifier/passport"}],
        "photo":[{"url":42},{"url":"urn:ok"}],
        "extension":[
            {"url":format!("{prefix}weight"),"valueDecimal":"1"},
            {"url":format!("{prefix}weight"),"valueDecimal":2.5},
            {"url":format!("{prefix}breed-code"),"valueString":true},
            {"url":format!("{prefix}breed-code"),"valueString":"ok"},
            {"url":record},{"url":record,"extension":[]},{"url":record,"extension":[{"url":"fileUrl"}]},
            {"url":record,"extension":[url]},
            {"url":record,"extension":[url,{"url":"fileName","valueString":""}]},
            {"url":record,"extension":[url,{"url":"fileName","valueString":"x"}]},
            {"url":format!("{prefix}alerts"),"extension":[
                {"url":"alert"},{"url":"alert","extension":[]},
                {"url":"alert","extension":[{"url":"title","valueString":""}]},
                {"url":"alert","extension":[{"url":"title","valueString":"x"}]}
            ]},
            {"url":format!("{prefix}insurance"),"extension":[{"url":"policyNumber","valueString":"only"}]}
        ]
    }));
    assert_eq!(
        to_value(from_fhir_companion(&input).unwrap()).unwrap(),
        json!({
            "name":"Example","dateOfBirth":"2001-01-01T00:00:00.000Z","type":"other","gender":"unknown",
            "breed":"Valid","breedCode":"ok","currentWeight":2.5,"photoUrl":"urn:ok",
            "isInsured":false,"insurance":{"isInsured":false,"policyNumber":"only"}
        })
    );
}

#[test]
fn device_time_applies_only_to_unzoned_timestamps() {
    // Synthetic device results for two different offsets, including a date rollover.
    let resolve = |value: &str| match value {
        "2024-01-01T00:15" => "2024-01-01T00:15+05:45".parse().ok(),
        "2024-07-01T23:59:30.111" => "2024-07-01T23:59:30.111-03:30".parse().ok(),
        "2020-03-01T01:00" => "2020-03-01T01:00+02:00".parse().ok(),
        "2021-01-01T12:00" => None,
        _ => panic!("unexpected local timestamp {value}"),
    };
    let mut p = patient(json!({
        "resourceType":"Patient", "name":[{"text":"Luna"}], "animal":{"breed":{"text":"Mix"}},
        "birthDate":"2024-01-01T00:15", "meta":{"lastUpdated":"2024-07-01T23:59:30.111"},
        "extension":[
            {"url":"https://yosemitecrew.com/fhir/StructureDefinition/companion-breeding-info",
                "extension":[
                    {"url":"sire","extension":[{"url":"dateOfBirth","valueDate":"2020-03-01T01:00"}]},
                    {"url":"dam","extension":[{"url":"dateOfBirth","valueDate":"2019-01-01"}]}
                ]},
            {"url":"https://yosemitecrew.com/fhir/StructureDefinition/companion-medical-record",
                "extension":[{"url":"fileName","valueString":"X"},{"url":"fileUrl","valueUri":"urn:x"},
                    {"url":"uploadedAt","valueDateTime":"2024-01-01T00:15"}]}
        ]
    }));
    let c = from_companion_request_dto_with_local(Some(&p), &resolve).unwrap();
    assert_eq!(c.date_of_birth.as_iso(), "2023-12-31T18:30:00.000Z");
    assert_eq!(c.updated_at.unwrap().as_iso(), "2024-07-02T03:29:30.111Z");
    let parents = c.breeding_info.unwrap();
    assert_eq!(
        parents.sire.unwrap().date_of_birth.unwrap().as_iso(),
        "2020-02-29T23:00:00.000Z"
    );
    assert_eq!(
        parents.dam.unwrap().date_of_birth.unwrap().as_iso(),
        "2019-01-01T00:00:00.000Z"
    );
    assert_eq!(c.medical_records.unwrap()[0].uploaded_at, c.date_of_birth);
    assert_eq!(
        from_fhir_companion(&p).unwrap().date_of_birth.as_iso(),
        "2024-01-01T00:15:00.000Z"
    );
    for input in [
        "2024-01-01T00:00Z",
        "2024-01-01T01:00+01:00",
        "2023-12-31T21:00-03:00",
        "2024-01-01",
    ] {
        assert_eq!(
            Date::parse_with_local(input, &resolve).unwrap().as_iso(),
            "2024-01-01T00:00:00.000Z"
        );
    }
    p.birth_date = Some("2021-01-01T12:00".into());
    assert_eq!(
        from_fhir_companion_with_local(&p, &resolve).unwrap_err(),
        "Cannot convert FHIR Patient to Companion: missing birthDate"
    );
}
