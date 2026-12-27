use serde_json::{Value, from_value, json, to_value};
use yc_shared::appointment::*;
use yc_shared::companion::Date;

fn now() -> Date {
    "2030-01-02T03:04:05.006Z".parse().unwrap()
}

fn encode(v: Value) -> Value {
    let a: Appointment = from_value(v).unwrap();
    to_value(to_appointment_response_dto(&a, &AppointmentClock::utc(&now)).unwrap()).unwrap()
}
fn decode(v: Value) -> Value {
    let r: FhirAppointment = from_value(v).unwrap();
    to_value(from_appointment_request_dto(Some(&r), &AppointmentClock::utc(&now)).unwrap()).unwrap()
}
fn fixture(s: &str) -> Value {
    serde_json::from_str(s).unwrap()
}

#[test]
fn full_booking_preserves_participant_and_extension_order() {
    let input = fixture(
        r#"{
  "id": "例",
  "caseId": "case",
  "encounterId": "enc",
  "patient": {"id":"p","name":"猫","species":"Cat","breed":"混合","parent":{"id":"o","name":"Zoë"}},
  "companion": {"id":"ignored"},
  "lead": {"id":"\ufeff 医者　","name":"Dr ☃","profileUrl":"urn:profile"},
  "supportStaff": [{"id":"s1","name":"A"},{"id":"s2","name":null}],
  "room": {"id":"r","name":"Room","unit":{"id":" u ","name":"Ward","displayName":" ICU ","code":"skip"}},
  "appointmentType": {"id":"t","name":"Exam","speciality":{"id":"x","name":"Care"}},
  "appointmentKind": "INPATIENT",
  "organisationId": "org",
  "appointmentDate": "2015-01-01",
  "startTime": "2024-03-01T00:15:00+05:45",
  "timeSlot": "ignored",
  "durationMinutes": 0,
  "endTime": "2024-03-01T00:45:00.7777+05:45",
  "status": "CHECKED_IN",
  "checkedInAt": "2024",
  "seriesIndex": 1,
  "seriesTotal": 4,
  "seriesCompletedCount": 0,
  "seriesNote": "skip",
  "recurrenceSeriesId": "R",
  "recurrenceSeriesIndex": 1,
  "recurrenceSeriesTotal": 3,
  "recurrenceTimeZone": "Asia/Kathmandu",
  "paymentStatus": "PAID",
  "bookingPaymentStatus": "UNPAID",
  "isEmergency": false,
  "concern": "痛み",
  "createdAt": "2020",
  "updatedAt": "2021",
  "attachments": [{"key":"f","name":"文","contentType":"text/plain"},{"name":null}],
  "formIds": ["A","",null,"A","B"],
  "templateDefaults": [
    {"templateKind":"SOAP_NOTE","templateId":"abc","templateVersion":0,"source":"CATALOG_BINDING"},
    {"templateKind":"FORM","source":"LIBRARY_DEFAULT"}
  ]
}"#,
    );
    let wire = fixture(
        r#"{
  "resourceType": "Appointment",
  "id": "例",
  "status": "CHECKED_IN",
  "participant": [
    {"actor":{"reference":"Patient/p","display":"猫"},"status":"accepted"},
    {"actor":{"reference":"RelatedPerson/o","display":"Zoë"},"status":"accepted"},
    {"actor":{"reference":"Organization/org"},"status":"accepted"},
    {
      "actor": {"reference":"Practitioner/医者","display":"Dr ☃"},
      "status": "accepted",
      "type": [
        {
          "coding": [
            {
              "code": "PPRF",
              "system": "http://terminology.hl7.org/CodeSystem/v3-ParticipationType",
              "display": "appointment lead"
            }
          ]
        }
      ],
      "extension": [{"url":"https://yosemitecrew.com/fhir/StructureDefinition/lead-profile-url","valueString":"urn:profile"}]
    },
    {
      "actor": {"reference":"Practitioner/s1","display":"A"},
      "status": "accepted",
      "type": [
        {
          "coding": [
            {
              "code": "SPRF",
              "system": "http://terminology.hl7.org/CodeSystem/v3-ParticipationType",
              "display": "support performer"
            }
          ]
        }
      ]
    },
    {
      "actor": {"reference":"Practitioner/s2","display":null},
      "status": "accepted",
      "type": [
        {
          "coding": [
            {
              "code": "SPRF",
              "system": "http://terminology.hl7.org/CodeSystem/v3-ParticipationType",
              "display": "support performer"
            }
          ]
        }
      ]
    },
    {
      "actor": {"reference":"Location/r","display":"Room"},
      "status": "accepted",
      "type": [
        {
          "coding": [{"code":"LOC","system":"http://terminology.hl7.org/CodeSystem/v3-ParticipationType","display":"location"}]
        }
      ],
      "extension": [
        {"url":"https://yosemitecrew.com/fhir/StructureDefinition/room-unit-id","valueString":" u "},
        {"url":"https://yosemitecrew.com/fhir/StructureDefinition/room-unit-name","valueString":" ICU "}
      ]
    }
  ],
  "serviceType": [{"coding":[{"code":"t","display":"Exam","system":"http://example.org/appointment-types"}],"text":"Exam"}],
  "specialty": [{"coding":[{"system":"http://yosemitecrew.com/fhir/specialty","code":"x","display":"Care"}]}],
  "start": "2024-02-29T18:30:00.000Z",
  "end": "2024-02-29T19:00:00.777Z",
  "minutesDuration": 0,
  "description": "痛み",
  "extension": [
    {"id":"species","url":"http://hl7.org/fhir/animal-species","valueString":"Cat"},
    {"id":"breed","url":"http://hl7.org/fhir/animal-breed","valueString":"混合"},
    {"url":"https://yosemitecrew.com/fhir/StructureDefinition/appointment-is-emergency","valueBoolean":false},
    {
      "url": "https://yosemitecrew.com/fhir/StructureDefinition/appointment-attachments",
      "extension": [
        {"url":"key","valueString":"f"},
        {"url":"name","valueString":"文"},
        {"url":"contentType","valueString":"text/plain"}
      ]
    },
    {
      "url": "https://yosemitecrew.com/fhir/StructureDefinition/appointment-attachments",
      "extension": [{"url":"key"},{"url":"name","valueString":null},{"url":"contentType"}]
    },
    {"url":"https://yosemitecrew.com/fhir/StructureDefinition/appointment-form-id","valueString":"A"},
    {"url":"https://yosemitecrew.com/fhir/StructureDefinition/appointment-form-id","valueString":"A"},
    {"url":"https://yosemitecrew.com/fhir/StructureDefinition/appointment-form-id","valueString":"B"},
    {"url":"https://yosemitecrew.com/fhir/StructureDefinition/appointment-payment-status","valueString":"PAID"},
    {
      "url": "https://yosemitecrew.com/fhir/StructureDefinition/appointment-booking-payment-status",
      "valueString": "UNPAID"
    },
    {"url":"https://yosemitecrew.com/fhir/StructureDefinition/appointment-kind","valueString":"INPATIENT"},
    {"url":"https://yosemitecrew.com/fhir/StructureDefinition/appointment-case-id","valueString":"case"},
    {"url":"https://yosemitecrew.com/fhir/StructureDefinition/appointment-encounter-id","valueString":"enc"},
    {"url":"https://yosemitecrew.com/fhir/StructureDefinition/appointment-recurrence-series-id","valueString":"R"},
    {"url":"https://yosemitecrew.com/fhir/StructureDefinition/appointment-recurrence-series-index","valueInteger":1},
    {"url":"https://yosemitecrew.com/fhir/StructureDefinition/appointment-recurrence-series-total","valueInteger":3},
    {
      "url": "https://yosemitecrew.com/fhir/StructureDefinition/appointment-recurrence-time-zone",
      "valueString": "Asia/Kathmandu"
    },
    {
      "url": "https://yosemitecrew.com/fhir/StructureDefinition/appointment-template-defaults",
      "extension": [
        {"url":"templateKind","valueString":"SOAP_NOTE"},
        {"url":"templateId","valueString":"abc"},
        {"url":"templateVersion","valueInteger":0},
        {"url":"source","valueString":"CATALOG_BINDING"}
      ]
    },
    {
      "url": "https://yosemitecrew.com/fhir/StructureDefinition/appointment-template-defaults",
      "extension": [{"url":"templateKind","valueString":"FORM"},{"url":"source","valueString":"LIBRARY_DEFAULT"}]
    }
  ]
}"#,
    );
    let normalized = fixture(
        r#"{
  "id": "例",
  "caseId": "case",
  "encounterId": "enc",
  "recurrenceSeriesId": "R",
  "recurrenceSeriesIndex": 1,
  "recurrenceSeriesTotal": 3,
  "recurrenceTimeZone": "Asia/Kathmandu",
  "organisationId": "org",
  "patient": {"id":"p","name":"猫","species":"Cat","breed":"混合","parent":{"id":"o","name":"Zoë"}},
  "lead": {"id":"医者","name":"Dr ☃","profileUrl":"urn:profile"},
  "supportStaff": [{"id":"s1","name":"A"},{"id":"s2","name":""}],
  "room": {"id":"r","name":"Room","unitId":"u","unitName":"ICU","unit":{"id":"u","name":"ICU","displayName":"ICU"}},
  "appointmentDate": "2024-02-29T18:30:00.000Z",
  "timeSlot": "18:30",
  "durationMinutes": 0,
  "startTime": "2024-02-29T18:30:00.000Z",
  "endTime": "2024-02-29T19:00:00.777Z",
  "status": "CHECKED_IN",
  "paymentStatus": "PAID",
  "bookingPaymentStatus": "UNPAID",
  "concern": "痛み",
  "createdAt": "2030-01-02T03:04:05.006Z",
  "updatedAt": "2030-01-02T03:04:05.006Z",
  "appointmentType": {"id":"t","name":"Exam","speciality":{"id":"x","name":"Care"}},
  "appointmentKind": "INPATIENT",
  "isEmergency": false,
  "attachments": [{"key":"f","name":"文","contentType":"text/plain"},{"key":"","name":null}],
  "formIds": ["A","A","B"],
  "templateDefaults": [
    {"templateKind":"SOAP_NOTE","templateId":"abc","templateVersion":0,"source":"CATALOG_BINDING"},
    {"templateKind":"FORM","source":"LIBRARY_DEFAULT"}
  ]
}"#,
    );
    assert_eq!(encode(input), wire);
    assert_eq!(decode(wire), normalized);
}

#[test]
fn legacy_codes_raw_ids_and_nulls() {
    let resource = fixture(
        r#"{
  "resourceType": "Appointment",
  "id": null,
  "status": "NO_PAYMENT",
  "participant": [
    {"actor":{"reference":"Patient/p/extra","display":"一"},"type":[{},{"coding":[{"code":"x"},{"code":"none"}]}]},
    {"actor":{"reference":"Patient/skip"},"type":[{},{"coding":[{"code":"x"},{"code":"PPRF"}]}]},
    {"actor":{"reference":"Practitioner/ NuLL "},"type":[{},{"coding":[{"code":"x"},{"code":"PPRF"}]}]},
    {"actor":{"reference":"Practitioner/   "},"type":[{},{"coding":[{"code":"x"},{"code":"PPRF"}]}]},
    {"actor":{"reference":"Practitioner/UNDEFINED"},"type":[{},{"coding":[{"code":"x"},{"code":"PPRF"}]}]},
    {
      "actor": {"reference":"Practitioner/ A /x","display":"Lead"},
      "type": [{},{"coding":[{"code":"x"},{"code":"PPRF"}]}]
    },
    {"actor":{"reference":"Other/7/x"},"type":[{},{"coding":[{"code":"x"},{"code":"SPRF"}]}]},
    {"actor":{},"type":[{},{"coding":[{"code":"x"},{"code":"SPRF"}]}]},
    {"actor":{"reference":"Location/"},"type":[{},{"coding":[{"code":"x"},{"code":"LOC"}]}]},
    {"actor":{"reference":"Organization/"},"type":[{},{"coding":[{"code":"x"},{"code":"none"}]}]}
  ],
  "serviceType": [{"coding":[{"code":"","display":null}]}],
  "specialty": [{}],
  "speciality": [{"coding":[{"code":"Z","display":"Legacy"}]}],
  "start": null,
  "end": "invalid",
  "created": "2022-01-02T00:00:00Z",
  "description": null,
  "minutesDuration": null,
  "extension": [
    {"id":"custom-species-2","valueString":"🐈"},
    {"id":"species","valueString":"skip"},
    {"id":"breed","valueString":null},
    {"url":"https://yosemitecrew.com/fhir/StructureDefinition/appointment-case-id","valueString":""},
    {"url":"https://yosemitecrew.com/fhir/StructureDefinition/appointment-encounter-id","valueString":null},
    {"url":"https://yosemitecrew.com/fhir/StructureDefinition/appointment-payment-status","valueString":null},
    {"url":"https://yosemitecrew.com/fhir/StructureDefinition/appointment-payment-status","valueString":"skip"},
    {
      "url": "https://yosemitecrew.com/fhir/StructureDefinition/appointment-booking-payment-status",
      "valueString": "pending"
    },
    {"url":"https://yosemitecrew.com/fhir/StructureDefinition/appointment-kind","valueString":""},
    {"url":"https://yosemitecrew.com/fhir/StructureDefinition/appointment-recurrence-series-id","valueString":null},
    {"url":"https://yosemitecrew.com/fhir/StructureDefinition/appointment-recurrence-series-index","valueInteger":0},
    {
      "url": "https://yosemitecrew.com/fhir/StructureDefinition/appointment-recurrence-series-total",
      "valueInteger": null
    },
    {"url":"https://yosemitecrew.com/fhir/StructureDefinition/appointment-recurrence-time-zone","valueString":""},
    {"url":"https://yosemitecrew.com/fhir/StructureDefinition/appointment-is-emergency","valueBoolean":null},
    {
      "url": "https://yosemitecrew.com/fhir/StructureDefinition/appointment-template-defaults",
      "extension": [
        {"url":"templateKind","valueString":"TASK_TEMPLATE"},
        {"url":"source","valueString":"CATALOG_KIND"},
        {"url":"templateId","valueString":null},
        {"url":"templateVersion","valueInteger":null}
      ]
    },
    {
      "url": "https://yosemitecrew.com/fhir/StructureDefinition/appointment-template-defaults",
      "extension": [
        {"url":"templateKind","valueString":"CARE_PATHWAY"},
        {"url":"source","valueString":"ORGANISATION_DEFAULT"},
        {"url":"templateId","valueString":null},
        {"url":"templateVersion","valueInteger":null}
      ]
    },
    {
      "url": "https://yosemitecrew.com/fhir/StructureDefinition/appointment-template-defaults",
      "extension": [
        {"url":"templateKind","valueString":"X"},
        {"url":"source","valueString":"Y"},
        {"url":"templateId","valueString":null},
        {"url":"templateVersion","valueInteger":null}
      ]
    },
    {
      "url": "https://yosemitecrew.com/fhir/StructureDefinition/appointment-template-defaults",
      "extension": [
        {"url":"templateKind","valueString":""},
        {"url":"source","valueString":"skip"},
        {"url":"templateId","valueString":null},
        {"url":"templateVersion","valueInteger":null}
      ]
    },
    {
      "url": "https://yosemitecrew.com/fhir/StructureDefinition/appointment-template-defaults",
      "extension": [
        {"url":"templateKind","valueString":"FORM"},
        {"url":"source","valueString":null},
        {"url":"templateId","valueString":null},
        {"url":"templateVersion","valueInteger":null}
      ]
    }
  ]
}"#,
    );
    let expected = fixture(
        r#"{
  "id": "",
  "recurrenceSeriesId": null,
  "recurrenceSeriesIndex": 0,
  "recurrenceSeriesTotal": null,
  "recurrenceTimeZone": "",
  "organisationId": "",
  "patient": {"id":"p","name":"一","species":"🐈","breed":"","parent":{"id":"unknown-owner","name":""}},
  "lead": {"id":" A ","name":"Lead"},
  "supportStaff": [{"id":"7","name":""},{"id":"","name":""}],
  "room": {"id":"","name":""},
  "appointmentDate": "2030-01-02T03:04:05.006Z",
  "timeSlot": "Invalid Date",
  "durationMinutes": 0,
  "startTime": "2030-01-02T03:04:05.006Z",
  "endTime": null,
  "status": "REQUESTED",
  "paymentStatus": null,
  "bookingPaymentStatus": "pending",
  "concern": "",
  "createdAt": "2022-01-02T00:00:00.000Z",
  "updatedAt": "2030-01-02T03:04:05.006Z",
  "appointmentType": {"id":"","name":"General Appointment","speciality":{"id":"Z","name":"Legacy"}},
  "appointmentKind": "",
  "isEmergency": null,
  "attachments": [],
  "formIds": [],
  "templateDefaults": [
    {"templateKind":"TASK_ASSIGNMENT","templateId":null,"templateVersion":null,"source":"CATALOG_KIND"},
    {"templateKind":"INPATIENT_SCHEDULE","templateId":null,"templateVersion":null,"source":"ORGANISATION_DEFAULT"},
    {"templateKind":"X","templateId":null,"templateVersion":null,"source":"Y"}
  ]
}"#,
    );
    assert_eq!(decode(resource), expected);
}

#[test]
fn missing_fields_use_clock_and_default_codes() {
    assert_eq!(
        decode(json!({"resourceType":"Appointment","participant":[]})),
        fixture(
            r#"{
  "id": "",
  "organisationId": "unknown-org",
  "patient": {"id":"unknown-pet","name":"","species":"","breed":"","parent":{"id":"unknown-owner","name":""}},
  "supportStaff": [],
  "appointmentDate": "2030-01-02T03:04:05.006Z",
  "timeSlot": "03:04",
  "durationMinutes": 0,
  "startTime": "2030-01-02T03:04:05.006Z",
  "endTime": "2030-01-02T03:04:05.006Z",
  "concern": "",
  "createdAt": "2030-01-02T03:04:05.006Z",
  "updatedAt": "2030-01-02T03:04:05.006Z",
  "appointmentType": {"id":"general","name":"General Appointment","speciality":{"id":"","name":""}},
  "appointmentKind": "OUTPATIENT",
  "attachments": [],
  "formIds": [],
  "templateDefaults": []
}"#
        )
    );
    assert_eq!(
        encode(json!({})),
        fixture(
            r#"{
  "resourceType": "Appointment",
  "participant": [
    {"actor":{"reference":"Patient/"},"status":"accepted"},
    {"actor":{"reference":"RelatedPerson/"},"status":"accepted"},
    {"actor":{"reference":"Organization/undefined"},"status":"accepted"}
  ],
  "serviceType": [],
  "specialty": [],
  "start": "2030-01-02T03:04:05.006Z",
  "end": "2030-01-02T03:04:05.006Z",
  "extension": [
    {"id":"species","url":"http://hl7.org/fhir/animal-species"},
    {"id":"breed","url":"http://hl7.org/fhir/animal-breed"}
  ]
}"#
        )
    );
}

#[test]
fn status_and_payment_values_are_case_sensitive() {
    for status in [
        "REQUESTED",
        "UPCOMING",
        "CHECKED_IN",
        "IN_PROGRESS",
        "COMPLETED",
        "CANCELLED",
        "NO_SHOW",
        "NO_PAYMENT",
        "no_payment",
        "custom",
    ] {
        for payment in ["PAID", "UNPAID", "other"] {
            let wire = encode(
                json!({"status":status,"paymentStatus":payment,"bookingPaymentStatus":payment,"appointmentKind":"OUTPATIENT"}),
            );
            assert_eq!(wire["status"], status);
            let result = decode(wire);
            assert_eq!(
                result["status"],
                if status == "NO_PAYMENT" {
                    "REQUESTED"
                } else {
                    status
                }
            );
            assert_eq!(result["paymentStatus"], payment);
            assert_eq!(result["bookingPaymentStatus"], payment);
            assert_eq!(result["appointmentKind"], "OUTPATIENT");
        }
    }
    let wire = encode(
        json!({"status":null,"appointmentKind":"Mixed","paymentStatus":"","bookingPaymentStatus":null,"durationMinutes":null,"concern":null}),
    );
    assert_eq!(wire["extension"].as_array().unwrap().len(), 3);
    assert!(wire["status"].is_null() && wire.get("status").is_some());
    assert_eq!(decode(wire)["appointmentKind"], "Mixed");
}

#[test]
fn patient_fallback_and_lead_sentinels() {
    for id in [
        "",
        "　",
        " undefined ",
        "\u{feff}null",
        "NULL",
        "Undefined",
        " valid ",
    ] {
        let wire = encode(
            json!({"patient":null,"companion":{"id":"P","name":null,"species":null,"breed":"","parent":{"id":"O","name":"A"}},
            "lead":{"id":id,"name":"X","profileUrl":""},"organisationId":null}),
        );
        let people = wire["participant"].as_array().unwrap();
        assert_eq!(
            people[0]["actor"],
            json!({"reference":"Patient/P","display":null})
        );
        assert_eq!(people[1]["actor"]["reference"], "RelatedPerson/O");
        assert_eq!(people[2]["actor"]["reference"], "Organization/null");
        assert_eq!(
            people.len(),
            if matches!(id, "NULL" | "Undefined" | " valid ") {
                4
            } else {
                3
            }
        );
        if people.len() == 4 {
            assert!(people[3].get("extension").is_none());
        }
        assert_eq!(decode(wire).get("lead").is_some(), id == " valid ");
    }
}

#[test]
fn room_units_respect_empty_overrides_and_fallback_names() {
    for (unit, expected) in [
        (
            json!({"unitId":"","unit":{"id":"skip"}}),
            json!({"id":"r","name":"N"}),
        ),
        (
            json!({"unitId":" a ","unitName":"","unit":{"name":"skip"}}),
            json!({"id":"r","name":"N","unitId":"a","unit":{"id":"a","name":"","displayName":""}}),
        ),
        (
            json!({"unitId":"b"}),
            json!({"id":"r","name":"N","unitId":"b","unit":{"id":"b","name":"","displayName":""}}),
        ),
        (
            json!({"unit":{"id":" c ","name":" C "}}),
            json!({"id":"r","name":"N","unitId":"c","unitName":"C","unit":{"id":"c","name":"C","displayName":"C"}}),
        ),
    ] {
        let mut room = unit;
        room["id"] = json!("r");
        room["name"] = json!("N");
        assert_eq!(decode(encode(json!({"room":room})))["room"], expected);
    }
}

#[test]
fn recurrence_is_gated_and_zero_versions_survive() {
    let mut a = json!({"recurrenceSeriesIndex":0,"recurrenceSeriesTotal":-2,"recurrenceTimeZone":"UTC",
        "seriesNote":"ignored","seriesIndex":1,"seriesTotal":2,"seriesCompletedCount":0,
        "isEmergency":null,"appointmentKind":"","caseId":"","encounterId":"","formIds":["",null],
        "templateDefaults":[{"templateKind":"TASK_TEMPLATE","templateId":"","templateVersion":0,"source":"CATALOG_KIND"},
        {"templateKind":"CARE_PATHWAY","templateVersion":null,"source":"ORGANISATION_DEFAULT"}]});
    let first = encode(a.clone());
    assert_eq!(first["extension"].as_array().unwrap().len(), 4);
    assert_eq!(
        first["extension"][2]["extension"],
        json!([{"url":"templateKind","valueString":"TASK_TEMPLATE"},{"url":"templateVersion","valueInteger":0},{"url":"source","valueString":"CATALOG_KIND"}])
    );
    assert_eq!(
        first["extension"][3]["extension"].as_array().unwrap().len(),
        2
    );
    a["recurrenceSeriesId"] = json!("S");
    let received = decode(encode(a));
    assert!(received.get("recurrenceSeriesIndex").is_none());
    assert_eq!(received["recurrenceSeriesTotal"], -2);
    assert_eq!(received["recurrenceTimeZone"], "UTC");
    assert_eq!(
        received["templateDefaults"][0]["templateKind"],
        "TASK_ASSIGNMENT"
    );
}

#[test]
fn validation_and_invalid_times() {
    let c = AppointmentClock::utc(&now);
    let invalid = "Invalid payload. Expected FHIR Appointment resource.";
    assert_eq!(from_appointment_request_dto(None, &c), Err(invalid));
    for v in [json!({}), json!({"resourceType":"Patient"})] {
        assert_eq!(
            from_appointment_request_dto(Some(&from_value(v).unwrap()), &c),
            Err(invalid)
        );
    }
    for (v, error) in [
        (
            json!({}),
            "Cannot read properties of undefined (reading 'find')",
        ),
        (
            json!({"participant":null}),
            "Cannot read properties of null (reading 'find')",
        ),
    ] {
        assert_eq!(
            from_fhir_appointment(&from_value(v).unwrap(), &c),
            Err(error)
        );
    }
    for (v, error) in [
        (
            json!({"patient":{}}),
            "Cannot read properties of undefined (reading 'id')",
        ),
        (
            json!({"patient":{"parent":null}}),
            "Cannot read properties of null (reading 'id')",
        ),
        (json!({"startTime":"bad"}), "Invalid time value"),
        (json!({"endTime":null}), "Invalid time value"),
    ] {
        assert_eq!(to_fhir_appointment(&from_value(v).unwrap(), &c), Err(error));
    }
    let x = decode(
        json!({"resourceType":"Appointment","participant":[],"start":"invalid","end":"","created":"bad"}),
    );
    assert_eq!(x["timeSlot"], "Invalid Date");
    for key in ["startTime", "appointmentDate", "createdAt"] {
        assert_eq!(x.get(key), Some(&Value::Null));
    }
    assert_eq!(x["endTime"], now().as_iso());
}

#[test]
fn local_clock_and_separate_now_samples() {
    let local = encode(json!({"startTime":"2024-06-02T03:04:05","endTime":"2024-06-02T03:05:00Z"}));
    assert_eq!(local["start"], "2024-06-02T03:04:05.000Z");
    assert_eq!(decode(local)["timeSlot"], "03:04");
    let ticks = std::cell::Cell::new(0);
    let sample = || {
        let n = ticks.get() + 1;
        ticks.set(n);
        format!("2025-01-01T00:0{n}:00Z").parse().unwrap()
    };
    let c = AppointmentClock {
        now: &sample,
        resolve_wall_time: &|s| format!("{s}+05:45").parse().ok(),
        slot: &|raw, d| {
            if let Some(value) = raw {
                assert_eq!(value, "2025-01-01T00:15");
                assert_eq!(d.as_iso(), "2024-12-31T18:30:00.000Z");
                "00:15".into()
            } else {
                d.as_iso()[11..16].into()
            }
        },
    };
    let r = from_value(json!({"participant":[]})).unwrap();
    let v = to_value(from_fhir_appointment(&r, &c).unwrap()).unwrap();
    assert_eq!(v["timeSlot"], "00:02");
    for (k, i) in [
        ("appointmentDate", 1),
        ("startTime", 3),
        ("endTime", 4),
        ("createdAt", 5),
        ("updatedAt", 6),
    ] {
        assert_eq!(v[k], format!("2025-01-01T00:0{i}:00.000Z"));
    }
    let r =
        from_value(json!({"participant":[],"start":"2025-01-01T00:15","end":"2025-01-01T01:15Z"}))
            .unwrap();
    let a = from_fhir_appointment(&r, &c).unwrap();
    assert_eq!(a.time_slot, Field::Present(Some("00:15".into())));
    assert_eq!(
        to_fhir_appointment(&a, &c).unwrap().start,
        Field::Present(Some("2024-12-31T18:30:00.000Z".into()))
    );
}

#[test]
fn number_rendering_and_empty_service_codes() {
    for (n, expected) in [(1e-6, "0.000001"), (-0.0, "0"), (f64::INFINITY, "null")] {
        assert_eq!(serde_json::to_string(&Number(n)).unwrap(), expected);
    }
    let a = decode(encode(
        json!({"appointmentType":{"id":"","name":""},"attachments":[{},{"key":null}],"isEmergency":true}),
    ));
    assert_eq!(
        a["appointmentType"],
        json!({"id":"","name":"","speciality":{"id":"","name":""}})
    );
    assert_eq!(a["attachments"], json!([{"key":""},{"key":""}]));
    assert_eq!(a["isEmergency"], true);
}

fn slot_input(start: &str, clock: &AppointmentClock<'_>) -> Value {
    let dto =
        from_value(json!({"resourceType":"Appointment","participant":[],"start":start})).unwrap();
    to_value(from_appointment_request_dto(Some(&dto), clock).unwrap()).unwrap()
}

#[test]
fn slot_overflow_does_not_change_booking_dates() {
    let c = AppointmentClock::utc(&now);
    for (input, expected) in [
        ("2024-13-01", "00:00"),
        ("2024-01-32", "00:00"),
        ("2024-02-01T25:00", "01:00"),
        ("2024-02-01T12:60", "13:00"),
        ("2024-02-01T12:00:60", "12:01"),
        ("2024-13-32T99:99:99", "04:40"),
        ("2024-01-01T23:59:60", "00:00"),
    ] {
        let result = slot_input(input, &c);
        assert_eq!(result["timeSlot"], expected, "{input}");
        assert_eq!(result.get("startTime"), Some(&Value::Null));
        assert_eq!(result.get("appointmentDate"), Some(&Value::Null));
    }
    for invalid in [
        "123",
        "invalid",
        "2024-02-01T25:00Z",
        "2024-01-01T25:00+02:00",
        "2024-01-01T00:00+25:00",
        "2024-01-01T12:5a",
        "2024-01-01T12:00:00.1x",
        "2024-猫-99",
        "2024-01-01TXX:00",
    ] {
        assert_eq!(
            slot_input(invalid, &c)["timeSlot"],
            "Invalid Date",
            "{invalid}"
        );
    }
    let long = format!("2024-01-01T00:00:00.{}x", "9".repeat(8192));
    assert_eq!(slot_input(&long, &c)["timeSlot"], "Invalid Date");
}

#[test]
fn date_only_slots_use_local_midnight_and_keep_utc_booking_dates() {
    let c = AppointmentClock {
        now: &now,
        resolve_wall_time: &|s| format!("{s}+05:45").parse().ok(),
        slot: &|raw, d| {
            assert!(raw.is_some());
            assert!(d.as_iso().ends_with("T18:15:00.000Z"));
            "00:00".into()
        },
    };
    for (input, date) in [
        ("2024", "2024-01-01"),
        ("2024-02", "2024-02-01"),
        ("2024-03-01", "2024-03-01"),
    ] {
        let result = slot_input(input, &c);
        assert_eq!(result["timeSlot"], "00:00");
        assert_eq!(result["startTime"], format!("{date}T00:00:00.000Z"));
    }
}

#[test]
fn slot_resolver_handles_dst_gaps_folds_and_explicit_instants() {
    // Device-provided instants and labels for New York's 2024 transitions.
    let c = AppointmentClock {
        now: &now,
        resolve_wall_time: &|s| match s {
            "2024-03-10T00:00:00.000" => "2024-03-10T05:00Z".parse().ok(),
            "2024-03-10T02:30:00.000" => "2024-03-10T07:30Z".parse().ok(),
            "2024-11-03T01:30:00.000" => "2024-11-03T05:30Z".parse().ok(),
            _ => None,
        },
        slot: &|_, d| {
            match d.as_iso() {
                "2024-03-10T05:00:00.000Z" => "00:00",
                "2024-03-10T06:59:00.000Z" => "01:59",
                "2024-03-10T07:30:00.000Z" => "03:30",
                "2024-11-03T05:30:00.000Z" | "2024-11-03T06:30:00.000Z" => "01:30",
                other => panic!("unexpected instant {other}"),
            }
            .into()
        },
    };
    for (input, expected) in [
        ("2024-03-10", "00:00"),
        ("2024-03-09T26:30", "03:30"),
        ("2024-03-10T02:30:00.000", "03:30"),
        ("2024-03-10T06:59Z", "01:59"),
        ("2024-03-10T09:30+02:00", "03:30"),
        ("2024-11-03T01:30:00.000", "01:30"),
        ("2024-11-03T01:30-05:00", "01:30"),
        ("2024-04-01", "Invalid Date"),
    ] {
        assert_eq!(slot_input(input, &c)["timeSlot"], expected, "{input}");
    }
}

#[test]
fn booking_dates_keep_the_same_fractional_milliseconds_as_the_request() {
    for (fraction, expected) in [
        ("12", "120"),
        ("1239", "123"),
        ("001234567", "001"),
        ("0012345678", "012"),
        ("0123456789", "123"),
        ("0000123456789", "123"),
        ("000000000001", "000"),
    ] {
        let booking = decode(json!({
            "resourceType":"Appointment", "participant":[],
            "start":format!("2024-03-05T05:00:00.{fraction}-05:00"),
            "end":format!("2024-03-05T15:50:00.{fraction}+05:30"),
        }));
        let start = format!("2024-03-05T10:00:00.{expected}Z");
        assert_eq!(booking["appointmentDate"], start, "{fraction}");
        assert_eq!(booking["startTime"], start, "{fraction}");
        assert_eq!(
            booking["endTime"],
            format!("2024-03-05T10:20:00.{expected}Z")
        );
    }
}

#[test]
fn slot_calendar_carry_and_fraction_precision() {
    let c = AppointmentClock {
        now: &now,
        resolve_wall_time: &|s| s.parse().ok(),
        slot: &|_, date| date.as_iso().into(),
    };
    for (input, expected) in [
        ("2024-00-00", "2023-11-30T00:00:00.000Z"),
        ("2024-03-00", "2024-02-29T00:00:00.000Z"),
        ("2024-01-01T00:00:00.1", "2024-01-01T00:00:00.001Z"),
        ("2024-01-01T00:00:00.12", "2024-01-01T00:00:00.012Z"),
        ("2024-01-01T00:00:00.1234", "2024-01-01T00:00:00.123Z"),
        ("2024-01-01T00:00:00.1Z", "2024-01-01T00:00:00.100Z"),
        ("2024-12-31T24:00", "2025-01-01T00:00:00.000Z"),
        ("2024-13-32T99:99:99", "2025-02-05T04:40:39.000Z"),
        ("0001-01-01", "1901-01-01T00:00:00.000Z"),
        ("9999-12-32", "+010000-01-01T00:00:00.000Z"),
    ] {
        assert_eq!(slot_input(input, &c)["timeSlot"], expected, "{input}");
    }
    let a = slot_input("2024-01-01T00:00:00.1", &c);
    assert_eq!(a["startTime"], "2024-01-01T00:00:00.100Z");
    assert_eq!(
        encode(json!({"startTime":a["startTime"]}))["start"],
        a["startTime"]
    );
}
