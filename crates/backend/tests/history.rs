use serde_json::{Value, json};
use std::cmp::Ordering;
use yc_backend::history::*;
use yc_shared::companion::Date;

const ORG: &str = "aaaaaaaaaaaaaaaaaaaaaaaa";
const PATIENT: &str = "bbbbbbbbbbbbbbbbbbbbbbbb";
const PATH: &str = "/v1/companion-history/pms/organisation/aaaaaaaaaaaaaaaaaaaaaaaa/companion/bbbbbbbbbbbbbbbbbbbbbbbb";
const NOW: &str = "2025-01-02T03:04:05.000Z";
const INPUT: &str = r#"{
 "appointments": [
  {
   "id": "a",
   "status": "booked",
   "start": "2025-01-02T03:04:05.000Z",
   "serviceType": [
    {
     "coding": [
      {
       "display": "Review"
      }
     ]
    }
   ],
   "specialty": [
    {
     "coding": [
      {
       "display": "General"
      }
     ]
    }
   ],
   "description": "Synthetic",
   "participant": [
    {
     "type": [
      {
       "coding": [
        {
         "code": "LOC"
        }
       ]
      }
     ],
     "actor": {
      "reference": "Practitioner/lead",
      "display": "Room"
     }
    },
    {
     "type": [
      {
       "coding": [
        {
         "code": "PPRF"
        }
       ]
      }
     ],
     "actor": {
      "reference": "Practitioner/lead",
      "display": "Lead"
     }
    },
    {
     "type": [
      {
       "coding": [
        {
         "code": "SPRF"
        }
       ]
      }
     ],
     "actor": {
      "reference": "Practitioner/lead",
      "display": "β"
     }
    },
    {
     "type": [
      {
       "coding": [
        {
         "code": "SPRF"
        }
       ]
      }
     ],
     "actor": {
      "reference": "Practitioner/lead",
      "display": "Γ"
     }
    }
   ],
   "extension": [
    {
     "url": "https://yosemitecrew.com/fhir/StructureDefinition/appointment-payment-status",
     "valueString": "PENDING"
    }
   ]
  }
 ],
 "tasks": [
  {
   "id": "🐾",
   "completedAt": "2025-01-02T03:04:05.000Z",
   "dueAt": "2025-01-01T04:00:00+01:00",
   "name": "Example",
   "status": "COMPLETED",
   "assignedTo": "staff",
   "category": "care",
   "audience": null,
   "appointmentId": "a",
   "medication": {
    "name": "Sample",
    "doses": [
     {
      "dosage": "A",
      "frequency": "B",
      "time": "C"
     },
     {
      "time": "ignored"
     }
    ]
   }
  }
 ],
 "submissions": [
  {
   "id": "s",
   "formId": "f",
   "formVersion": 2,
   "formName": "Notes",
   "submittedAt": "2025-01-02T03:04:05.000Z",
   "submittedBy": "actor",
   "appointmentId": "a",
   "formCategory": "SOAP-Plan",
   "signing": {
    "status": "SIGNED"
   },
   "answers": [
    [
     "z",
     "  "
    ],
    [
     "b",
     " ν "
    ],
    [
     "a",
     false
    ],
    [
     "q",
     null
    ],
    [
     "x",
     4
    ]
   ]
  }
 ],
 "documents": [
  {
   "id": "d",
   "appointmentId": "a",
   "title": "File",
   "category": "cat",
   "subcategory": "sub",
   "issueDate": "2025-01-03",
   "issuingBusinessName": "Example",
   "attachmentCount": 2
  },
  {
   "id": "bad",
   "appointmentId": "unlinked",
   "title": "skip",
   "attachmentCount": 0
  }
 ],
 "idexx_results": [
  {
   "resultId": "r",
   "orderId": "o",
   "provider": "IDEXX",
   "status": "done",
   "patientName": "Demo",
   "accessionId": "ex",
   "updatedAt": "2025-01-02T03:04:05.000Z",
   "rawAvailable": false
  }
 ],
 "idexx_orders": [
  {
   "idexxOrderId": "o",
   "pdfUrl": "old"
  },
  {
   "idexxOrderId": "o",
   "appointmentId": "a",
   "pdfUrl": "sample"
  }
 ],
 "invoices": [
  {
   "id": "i",
   "appointmentId": "a",
   "status": "PAID",
   "totalAmount": 12.5,
   "currency": "USD",
   "paidAt": "2025-01-02T03:04:05.000Z",
   "paymentCollectionMethod": null
  }
 ],
 "appointment_ids": [
  "a"
 ],
 "encounter_ids": [
  "e"
 ],
 "vital_records": [
  {
   "id": "v",
   "measuredAt": "2025-01-02T03:04:05.000Z",
   "appointmentId": "a",
   "status": "FINAL",
   "recordedBy": "actor",
   "recordedByDisplay": "Staff",
   "vitals": [
    [
     "tempC",
     1
    ],
    [
     "tempF",
     2
    ],
    [
     "weightKg",
     0
    ],
    [
     "weightLbs",
     3
    ],
    [
     "heartRateBpm",
     4
    ],
    [
     "respRateBpm",
     5
    ],
    [
     "crtSec",
     6
    ],
    [
     "bcs",
     7
    ],
    [
     "painScore",
     8
    ],
    [
     "constructor",
     "  X ﻿"
    ],
    [
     "spo2",
     9
    ],
    [
     "empty",
     " "
    ],
    [
     "object",
     {}
    ],
    [
     "b",
     false
    ],
    [
     "nothing",
     null
    ]
   ]
  },
  {
   "id": "v2",
   "measuredAt": "2025-01-02T03:04:05.000Z",
   "encounterId": "e",
   "status": "SIGNED",
   "vitals": []
  }
 ],
 "monitoring": [
  {
   "id": "m",
   "observedAt": "2025-01-02T03:04:05.000Z",
   "admissionId": "ad",
   "encounterId": "e",
   "observedBy": "actor",
   "temperature": 1,
   "temperatureUnit": "?",
   "heartRate": 2,
   "respiratoryRate": 3,
   "crtSecs": 0,
   "painScore": 4,
   "spo2": 5,
   "bloodPressureSystolic": 6,
   "bloodPressureDiastolic": 7,
   "etco2": 8
  }
 ]
}"#;
const PAGE: &str = r#"{
 "entries": [
  {
   "id": "DOCUMENT:d",
   "type": "DOCUMENT",
   "occurredAt": "2025-01-03",
   "status": "COMPLETED",
   "title": "File",
   "subtitle": "cat • sub",
   "summary": "Example • 2 attachments",
   "link": {
    "kind": "document",
    "id": "d",
    "patientId": "bbbbbbbbbbbbbbbbbbbbbbbb",
    "appointmentId": "a"
   },
   "source": "DOCUMENT",
   "payload": {
    "documentId": "d",
    "appointmentId": "a",
    "category": "cat",
    "subcategory": "sub",
    "issueDate": "2025-01-03",
    "issuingBusinessName": "Example",
    "attachmentCount": 2,
    "openable": true
   }
  },
  {
   "id": "TASK:🐾",
   "type": "TASK",
   "occurredAt": "2025-01-02T03:04:05.000Z",
   "status": "COMPLETED",
   "title": "Example",
   "subtitle": "care",
   "summary": "Sample A B C",
   "actor": {
    "id": "staff",
    "role": "STAFF"
   },
   "link": {
    "kind": "task",
    "id": "🐾",
    "patientId": "bbbbbbbbbbbbbbbbbbbbbbbb",
    "appointmentId": "a"
   },
   "source": "TASK",
   "payload": {
    "taskId": "🐾",
    "appointmentId": "a",
    "audience": null,
    "category": "care",
    "dueAt": "2025-01-01T03:00:00.000Z",
    "completedAt": "2025-01-02T03:04:05.000Z",
    "medication": {
     "name": "Sample",
     "doses": [
      {
       "dosage": "A",
       "frequency": "B",
       "time": "C"
      },
      {
       "time": "ignored"
      }
     ]
    }
   }
  },
  {
   "id": "LAB_RESULT:r",
   "type": "LAB_RESULT",
   "occurredAt": "2025-01-02T03:04:05.000Z",
   "status": "COMPLETED",
   "title": "IDEXX Result",
   "subtitle": "done",
   "summary": "done",
   "link": {
    "kind": "lab_result",
    "id": "r",
    "patientId": "bbbbbbbbbbbbbbbbbbbbbbbb",
    "appointmentId": "a"
   },
   "source": "LAB",
   "payload": {
    "resultId": "r",
    "orderId": "o",
    "patientName": "Demo",
    "status": "done",
    "accessionId": "ex",
    "pdfUrl": "sample",
    "pdfAvailable": true
   }
  },
  {
   "id": "INVOICE:i",
   "type": "INVOICE",
   "occurredAt": "2025-01-02T03:04:05.000Z",
   "status": "PAID",
   "title": "Invoice",
   "subtitle": "PAID",
   "summary": "12.5 USD",
   "link": {
    "kind": "invoice",
    "id": "i",
    "patientId": "bbbbbbbbbbbbbbbbbbbbbbbb",
    "appointmentId": "a"
   },
   "source": "INVOICE",
   "payload": {
    "invoiceId": "i",
    "appointmentId": "a",
    "status": "PAID",
    "totalAmount": 12.5,
    "currency": "USD",
    "paymentCollectionMethod": null,
    "paidAt": "2025-01-02T03:04:05.000Z"
   }
  },
  {
   "id": "FORM_SUBMISSION:s",
   "type": "FORM_SUBMISSION",
   "occurredAt": "2025-01-02T03:04:05.000Z",
   "status": "SIGNED",
   "title": "Notes",
   "subtitle": "SOAP-Plan",
   "summary": "ν • false • null",
   "actor": {
    "id": "actor",
    "role": "PARENT"
   },
   "tags": [
    "SOAP",
    "SOAP-Plan"
   ],
   "link": {
    "kind": "form_submission",
    "id": "s",
    "patientId": "bbbbbbbbbbbbbbbbbbbbbbbb",
    "appointmentId": "a"
   },
   "source": "FORM",
   "payload": {
    "submissionId": "s",
    "formId": "f",
    "formVersion": 2,
    "formName": "Notes",
    "formCategory": "SOAP-Plan",
    "appointmentId": "a",
    "signing": {
     "status": "SIGNED"
    },
    "answers": {
     "z": "  ",
     "b": " ν ",
     "a": false,
     "q": null,
     "x": 4
    }
   }
  },
  {
   "id": "APPOINTMENT:a",
   "type": "APPOINTMENT",
   "occurredAt": "2025-01-02T03:04:05.000Z",
   "status": "booked",
   "title": "Review",
   "subtitle": "Jan 2, 2025 • Room",
   "summary": "Synthetic",
   "actor": {
    "id": "lead",
    "name": "Lead",
    "role": "VET"
   },
   "link": {
    "kind": "appointment",
    "id": "a",
    "patientId": "bbbbbbbbbbbbbbbbbbbbbbbb"
   },
   "source": "APPOINTMENT",
   "payload": {
    "appointmentId": "a",
    "serviceName": "Review",
    "specialityName": "General",
    "reason": "Synthetic",
    "roomName": "Room",
    "leadName": "Lead",
    "supportStaffNames": [
     "β",
     "Γ"
    ],
    "paymentStatus": "PENDING"
   }
  }
 ],
 "nextCursor": null,
 "summary": {
  "totalReturned": 6,
  "countsByType": {
   "APPOINTMENT": 1,
   "TASK": 1,
   "FORM_SUBMISSION": 1,
   "DOCUMENT": 1,
   "LAB_RESULT": 1,
   "INVOICE": 1
  }
 }
}"#;
const READINGS: &str = r#"{
 "entries": [
  {
   "measuredAt": "2025-01-02T03:04:05.000Z",
   "recordedBy": "actor",
   "recordedByDisplay": "Staff",
   "source": {
    "type": "VITAL_RECORD",
    "id": "v",
    "appointmentId": "a",
    "encounterId": null,
    "status": "FINAL"
   },
   "measurements": [
    {
     "code": "tempC",
     "value": 1,
     "unit": "°C"
    },
    {
     "code": "tempF",
     "value": 2,
     "unit": "°F"
    },
    {
     "code": "weightKg",
     "value": 0,
     "unit": "kg"
    },
    {
     "code": "weightLbs",
     "value": 3,
     "unit": "lb"
    },
    {
     "code": "heartRateBpm",
     "value": 4,
     "unit": "beats/min"
    },
    {
     "code": "respRateBpm",
     "value": 5,
     "unit": "breaths/min"
    },
    {
     "code": "crtSec",
     "value": 6,
     "unit": "s"
    },
    {
     "code": "bcs",
     "value": 7,
     "unit": "score"
    },
    {
     "code": "painScore",
     "value": 8,
     "unit": "score"
    },
    {
     "code": "constructor",
     "value": "X",
     "unit": null
    },
    {
     "code": "spo2",
     "value": 9,
     "unit": null
    }
   ]
  },
  {
   "measuredAt": "2025-01-02T03:04:05.000Z",
   "recordedBy": "actor",
   "recordedByDisplay": null,
   "source": {
    "type": "INPATIENT_MONITORING",
    "id": "m",
    "admissionId": "ad",
    "encounterId": "e"
   },
   "measurements": [
    {
     "code": "temp",
     "value": 1,
     "unit": null
    },
    {
     "code": "heartRateBpm",
     "value": 2,
     "unit": "beats/min"
    },
    {
     "code": "respRateBpm",
     "value": 3,
     "unit": "breaths/min"
    },
    {
     "code": "crtSec",
     "value": 0,
     "unit": "s"
    },
    {
     "code": "painScore",
     "value": 4,
     "unit": "score"
    },
    {
     "code": "spo2",
     "value": 5,
     "unit": "%"
    },
    {
     "code": "bloodPressureSystolic",
     "value": 6,
     "unit": "mmHg"
    },
    {
     "code": "bloodPressureDiastolic",
     "value": 7,
     "unit": "mmHg"
    },
    {
     "code": "etco2",
     "value": 8,
     "unit": "mmHg"
    }
   ]
  }
 ],
 "truncated": false
}"#;
fn parse(raw: &str) -> Value {
    serde_json::from_str(raw).unwrap()
}
struct Fixture {
    data: Value,
    grants: &'static str,
    fail: &'static str,
    missing: &'static str,
    calls: Vec<&'static str>,
    takes: Vec<usize>,
    patient: &'static str,
}
impl Fixture {
    fn new(grants: &'static str) -> Self {
        Self {
            data: parse(INPUT),
            grants,
            fail: "",
            missing: "",
            calls: vec![],
            takes: vec![],
            patient: PATIENT,
        }
    }
    fn call(&mut self, s: Scope<'_>, k: &'static str) -> Read<bool> {
        assert_eq!((s.organisation_id, s.patient_id), (ORG, self.patient));
        self.calls.push(k);
        if self.fail == k {
            return Err(Unavailable);
        }
        Ok(k != self.missing)
    }
    fn rows<T: serde::de::DeserializeOwned>(&mut self, s: Scope<'_>, k: &'static str) -> Rows<T> {
        self.call(s, k)?;
        Ok(self.data[k]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| Row {
                organisation_id: v["organisationId"].as_str().unwrap_or(ORG).into(),
                patient_id: v["patientId"].as_str().unwrap_or(self.patient).into(),
                value: serde_json::from_value(v.clone()).unwrap(),
            })
            .collect())
    }
    fn get(&mut self, v: bool, q: Value, status: u16) -> Value {
        self.calls.clear();
        self.takes.clear();
        let mut path = PATH.replace(PATIENT, self.patient);
        if v {
            path.push_str("/vitals");
        }
        let r = handle(self, "GET", &path, q.as_object().unwrap());
        assert_eq!(r.status, status, "{:?}", r.body);
        serde_json::to_value(r.body).unwrap()
    }
}
macro_rules! source {
    ($name:ident,$ty:ty) => {
        fn $name(&mut self, s: Scope<'_>) -> Rows<$ty> {
            self.rows(s, stringify!($name))
        }
    };
}
impl Host for Fixture {
    fn practice(&mut self, org: &str) -> Read<Access> {
        self.calls.push("practice");
        match self.grants {
            "anonymous" => Ok(Access::Anonymous),
            "inactive" => Ok(Access::Inactive),
            "error" => Err(Unavailable),
            grants => Ok(Access::Active {
                organisation_id: if grants == "other" { "elsewhere" } else { org }.into(),
                permissions: grants
                    .chars()
                    .map(|c| {
                        format!(
                            "{}:view:any",
                            match c {
                                'c' => "companions",
                                'f' => "forms",
                                'l' => "labs",
                                _ => "appointments",
                            }
                        )
                    })
                    .collect(),
            }),
        }
    }
    fn companion_exists(&mut self, s: Scope<'_>) -> Read<bool> {
        self.call(s, "exists")
    }
    fn active_patient_link(&mut self, s: Scope<'_>) -> Read<bool> {
        self.call(s, "link")
    }
    source!(appointments, Appointment);
    source!(tasks, Task);
    source!(submissions, Submission);
    source!(documents, Document);
    source!(idexx_results, LabResult);
    source!(idexx_orders, LabOrder);
    source!(invoices, Invoice);
    source!(appointment_ids, String);
    source!(encounter_ids, String);
    fn vital_records(&mut self, s: Scope<'_>, v: &Visits, n: usize) -> Rows<VitalRecord> {
        assert_eq!(v.appointment_ids, ["a"]);
        assert_eq!(v.encounter_ids, ["e"]);
        self.takes.push(n);
        self.rows(s, "vital_records")
    }
    fn monitoring(&mut self, s: Scope<'_>, n: usize) -> Rows<Monitoring> {
        self.takes.push(n);
        self.rows(s, "monitoring")
    }
    fn now(&self) -> Date {
        NOW.parse().unwrap()
    }
    fn date_label(&self, d: &Date) -> String {
        assert_eq!(d.as_iso(), NOW);
        "Jan 2, 2025".into()
    }
    fn collate(&self, a: &str, b: &str) -> Ordering {
        a.cmp(b)
    }
}

#[test]
fn all_sections() {
    let mut f = Fixture::new("cl");
    let page = parse(PAGE);
    assert_eq!(f.get(false, json!({}), 200), page);
    assert_eq!(
        f.calls,
        [
            "practice",
            "exists",
            "link",
            "appointments",
            "appointments",
            "tasks",
            "submissions",
            "documents",
            "idexx_results",
            "idexx_orders",
            "invoices"
        ]
    );
    let first = f.get(false, json!({"limit":2}), 200);
    assert_eq!(
        first["entries"].as_array().unwrap(),
        &page["entries"].as_array().unwrap()[..2]
    );
    assert_eq!(
        first["nextCursor"],
        "eyJvY2N1cnJlZEF0IjoiMjAyNS0wMS0wMlQwMzowNDowNS4wMDBaIiwiaWQiOiJUQVNLOvCfkL4ifQ=="
    );
    let url =
        "eyJvY2N1cnJlZEF0IjoiMjAyNS0wMS0wMlQwMzowNDowNS4wMDBaIiwiaWQiOiJUQVNLOn5-fj8_P35-fj8_PyJ9";
    assert_eq!(
        f.get(false, json!({"cursor":url}), 200)["entries"]
            .as_array()
            .unwrap()
            .len(),
        4
    );
    let second = f.get(false, json!({"cursor":first["nextCursor"]}), 200);
    assert_eq!(
        second["entries"].as_array().unwrap(),
        &page["entries"].as_array().unwrap()[2..]
    );
    assert_eq!(second["summary"]["totalReturned"], 4);
    assert_eq!(second["nextCursor"], Value::Null);
}
#[test]
fn monitoring_and_visits() {
    let mut f = Fixture::new("cfa");
    let readings = parse(READINGS);
    assert_eq!(f.get(true, json!({}), 200), readings);
    assert_eq!(
        f.calls,
        [
            "practice",
            "exists",
            "link",
            "appointment_ids",
            "encounter_ids",
            "vital_records",
            "monitoring"
        ]
    );
    assert_eq!(f.takes, [201, 201]);
    f.grants = "cf";
    assert_eq!(
        f.get(true, json!({"limit":"1","includeInpatient":true}), 200),
        json!({"entries":[readings["entries"][0]],"truncated":true})
    );
    assert_eq!(f.takes, [2]);
    assert_eq!(
        f.calls,
        [
            "practice",
            "exists",
            "link",
            "appointment_ids",
            "encounter_ids",
            "vital_records"
        ]
    );
}
#[test]
fn access_before_records() {
    for (grant, v, status) in [
        ("anonymous", false, 401),
        ("inactive", true, 403),
        ("error", false, 500),
        ("other", false, 403),
        ("l", false, 403),
        ("c", true, 403),
        ("f", true, 403),
    ] {
        let mut f = Fixture::new(grant);
        let b = f.get(
            v,
            json!({"userPermissions":["companions:view:any","forms:view:any"]}),
            status,
        );
        if grant == "c" {
            assert_eq!(b["message"], "Forbidden: missing required permissions");
        }
        assert_eq!(f.calls, ["practice"]);
    }
    for v in [true, false] {
        for k in ["exists", "link"] {
            let mut f = Fixture::new("cfla");
            f.missing = k;
            assert_eq!(
                f.get(v, json!({}), 404),
                json!({"message":"Companion not found"})
            );
            assert_eq!(f.calls.last(), Some(&k));
            f.fail = k;
            assert_eq!(
                f.get(v, json!({}), 500),
                json!({"message":"Internal Server Error"})
            );
        }
    }
}
#[test]
fn filters_and_fault_isolation() {
    let mut f = Fixture::new("c");
    let page = parse(PAGE);
    let b = f.get(
        false,
        json!({"types":" , , ","limit":["2"],"userPermissions":["labs:view:any"]}),
        200,
    );
    assert_eq!(b["entries"].as_array().unwrap().len(), 5);
    assert_eq!(b["summary"]["countsByType"]["LAB_RESULT"], 0);
    assert_eq!(
        f.calls,
        [
            "practice",
            "exists",
            "link",
            "appointments",
            "appointments",
            "tasks",
            "submissions",
            "documents",
            "invoices"
        ]
    );
    assert_eq!(
        f.get(
            false,
            json!({"types":" LAB_RESULT ,UNKNOWN","cursor":"!"}),
            403
        )["message"],
        "Forbidden – insufficient permissions"
    );
    assert_eq!(f.calls, ["practice"]);
    assert_eq!(
        f.get(false, json!({"types":", TASK,TASK ,","limit":"0x1"}), 200)["entries"],
        json!([page["entries"][1]])
    );
    assert_eq!(f.calls, ["practice", "exists", "link", "tasks"]);
    f.fail = "tasks";
    assert_eq!(
        f.get(false, json!({"types":"TASK,DOCUMENT"}), 200)["entries"],
        json!([page["entries"][0]])
    );
    assert_eq!(
        f.calls,
        [
            "practice",
            "exists",
            "link",
            "tasks",
            "documents",
            "appointments"
        ]
    );
    f.fail = "appointments";
    assert_eq!(
        f.get(false, json!({"types":"DOCUMENT"}), 200)["entries"],
        json!([])
    );
    f.grants = "cl";
    f.fail = "idexx_orders";
    assert_eq!(
        f.get(false, json!({"types":"LAB_RESULT,INVOICE"}), 200)["entries"],
        json!([page["entries"][3]])
    );
}
#[test]
fn route_and_query_validation() {
    let mut f = Fixture::new("cf");
    for (method, path, status) in [
        ("POST", PATH, 404),
        ("GET", "/", 404),
        ("GET", &format!("{PATH}/bad"), 404),
        ("GET", &PATH.replace(ORG, "bad"), 400),
        (
            "GET",
            &PATH.replace(PATIENT, "00000000-0000-0000-8000-000000000001"),
            400,
        ),
        ("GET", &PATH.replace(PATIENT, "x"), 400),
    ] {
        assert_eq!(
            handle(&mut f, method, path, &Default::default()).status,
            status
        );
    }
    f.get(false, json!({"types":"task"}), 400);
    f.get(false, json!({"types":"bad","cursor":"!"}), 400);
    f.patient = "01234567-89ab-4cde-8567-890123456789";
    f.get(false, json!({"types":"TASK","limit":"1e2"}), 200);
    for q in [
        json!({"types":["TASK"]}),
        json!({"cursor":[]}),
        json!({"limit":"101"}),
        json!({"limit":"1.2"}),
        json!({"limit":0}),
        json!({"limit":"no"}),
        json!({"limit":"0x+1"}),
    ] {
        assert_eq!(f.get(false, q, 400)["message"], "Invalid query parameters");
        assert_eq!(f.calls, ["practice"]);
    }
    assert_eq!(
        f.get(false, json!({"types":"task"}), 400)["message"],
        "Invalid types filter"
    );
    for c in ["!", "e30=", "eyJvY2N1cnJlZEF0IjoiYmFkIiwiaWQiOiJhIn0="] {
        assert_eq!(
            f.get(false, json!({"cursor":c,"types":"bad"}), 400)["message"],
            "Invalid cursor"
        );
    }
    f.get(true, json!({"limit":"501"}), 400);
    f.get(true, json!({"limit":"500"}), 200);
    assert_eq!(f.takes, [501]);
    f.get(true, json!({"limit":3}), 200);
    assert_eq!(f.takes, [201]);
}
#[test]
fn foreign_rows_and_visit_links() {
    let mut f = Fixture::new("clfa");
    for key in [
        "appointments",
        "tasks",
        "submissions",
        "documents",
        "invoices",
        "idexx_orders",
        "idexx_results",
        "vital_records",
        "monitoring",
    ] {
        let mut v = f.data[key][0].clone();
        v["organisationId"] = json!("elsewhere");
        let mut w = f.data[key][0].clone();
        w["patientId"] = json!("another");
        f.data[key] = json!([v, w]);
    }
    assert_eq!(f.get(false, json!({}), 200)["entries"], json!([]));
    let mut v = parse(INPUT)["vital_records"][0].clone();
    for (a, e) in [
        (json!("a"), json!("bad")),
        (json!("bad"), json!("e")),
        (Value::Null, Value::Null),
    ] {
        v["appointmentId"] = a;
        v["encounterId"] = e;
        f.data["vital_records"]
            .as_array_mut()
            .unwrap()
            .push(v.clone());
    }
    assert_eq!(
        f.get(true, json!({}), 200),
        json!({"entries":[],"truncated":false})
    );
}
#[test]
fn missing_values_and_ties() {
    let mut f = Fixture::new("cl");
    f.data = json!({"appointments":[{"status":"open"}],
 "tasks":[{"name":"first","id":"😀","status":"open","medication":{"name":""},"description":"one"},{"id":"😀","name":"second","status":"open","additionalNotes":"two"},{"id":"\u{e000}","name":"third","status":"open"}],
 "documents":[{"id":"d","title":"doc","attachmentCount":1},{"id":"z","title":"none","attachmentCount":0}],
 "submissions":[{"id":"f"}],"idexx_results":[{"resultId":"r","rawAvailable":true}],"idexx_orders":[],
 "invoices":[{"status":"open","totalAmount":1.0,"currency":"EUR"}]});
    let b = f.get(false, json!({}), 200);
    let x = b["entries"].as_array().unwrap();
    assert!(x.iter().all(|v| v["occurredAt"] == NOW));
    assert_eq!(x[0]["title"], "third");
    assert_eq!(x[1]["summary"], "one");
    assert_eq!(x[2]["summary"], "two");
    assert_eq!(x[3]["status"], "PENDING");
    assert_eq!(x[3]["payload"]["pdfAvailable"], true);
    assert_eq!(x[4]["summary"], "1 EUR");
    assert!(x[4]["payload"].get("invoiceId").is_none());
    assert_eq!(x[5]["summary"], "Submitted");
    assert!(x[5].get("tags").is_none());
    assert!(x[6].get("summary").is_none());
    assert_eq!(x[7]["summary"], "1 attachment");
    assert_eq!(x[8]["title"], "Appointment");
    let p = f.get(false, json!({"types":"TASK","limit":"2"}), 200);
    assert_eq!(
        f.get(false, json!({"types":"TASK","cursor":p["nextCursor"]}), 200)["entries"],
        json!([])
    );
}
#[test]
fn vitals_cutoff_and_failures() {
    let mut f = Fixture::new("cfa");
    for (unit, code) in [("C", "tempC"), ("F", "tempF")] {
        f.data["monitoring"][0]["temperatureUnit"] = json!(unit);
        f.data["monitoring"][0]["observedAt"] = json!("2025-01-04");
        let b = f.get(true, json!({"limit":"1"}), 200);
        assert_eq!(b["entries"][0]["measurements"][0]["code"], code);
        assert_eq!(b["truncated"], true);
    }
    f.data["monitoring"] = json!([]);
    f.data["vital_records"][0]["vitals"] = json!([]);
    assert_eq!(
        f.get(true, json!({"limit":"1"}), 200),
        json!({"entries":[],"truncated":true})
    );
    for key in [
        "appointment_ids",
        "encounter_ids",
        "vital_records",
        "monitoring",
    ] {
        f.fail = key;
        assert_eq!(
            f.get(true, json!({}), 500),
            json!({"message":"Internal Server Error"})
        );
    }
}
