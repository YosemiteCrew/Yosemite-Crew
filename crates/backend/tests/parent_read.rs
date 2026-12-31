use serde_json::{Value, json, to_value};
use std::cell::RefCell;
use yc_backend::parent_read::{
    Actor, Binding, BoundProfile, ProfileRead, ReadError, Request, Scope, read,
};
use yc_shared::parent::{
    PARENT_ALERTS_EXTENSION_URL as ALERTS, PARENT_PROFILE_COMPLETION_EXTENSION_URL as COMPLETE,
    PARENT_TIMEZONE_EXTENSION_URL as ZONE,
};

const MOBILE: Actor<'_> = Actor::Mobile {
    user_id: "\u{feff} owner ",
};
const STAFF: Actor<'_> = Actor::Practice {
    user_id: "staff",
    organisation_id: " clinic\u{a0}",
};
const GET: Request<'_> = Request::Practice { id: Some("p") };
const OWN: Request<'_> = Request::Mobile { id: Some("p") };

struct Snapshot<'a> {
    actor: Option<Actor<'a>>,
    selector: &'a str,
    result: RefCell<Option<Result<Vec<BoundProfile>, ReadError>>>,
}

impl Snapshot<'_> {
    fn lookup(&self, scope: Scope<'_>, selector: &str) -> Result<Vec<BoundProfile>, ReadError> {
        assert!(selector == self.selector);
        assert!(matches!(
            scope.actor(),
            Actor::Mobile { user_id: "owner" }
                | Actor::Practice {
                    user_id: "staff",
                    organisation_id: "clinic"
                }
        ));
        self.result.borrow_mut().take().expect("unexpected lookup")
    }
}

impl ProfileRead for Snapshot<'_> {
    fn actor(&self) -> Option<Actor<'_>> {
        self.actor
    }

    fn get(&self, scope: Scope<'_>, id: &str) -> Result<Option<BoundProfile>, ReadError> {
        Ok(self.lookup(scope, id)?.pop())
    }

    fn search(&self, scope: Scope<'_>, pattern: &str) -> Result<Vec<BoundProfile>, ReadError> {
        assert!(matches!(scope.actor(), Actor::Practice { .. }));
        self.lookup(scope, pattern)
    }
}

fn check(
    actor: Actor<'_>,
    request: Request<'_>,
    selector: &str,
    rows: Result<Vec<BoundProfile>, ReadError>,
    status: u16,
) -> Value {
    let store = Snapshot {
        actor: Some(actor),
        selector,
        result: RefCell::new(Some(rows)),
    };
    let response = read(&store, request);
    assert!(store.result.borrow().is_none());
    assert_eq!(response.status, status);
    to_value(response.body).unwrap()
}

fn rejected(actor: Option<Actor<'_>>, request: Request<'_>, status: u16, message: &str) {
    let store = Snapshot {
        actor,
        selector: "",
        result: RefCell::new(None),
    };
    let response = read(&store, request);
    assert_eq!(response.status, status);
    assert!(to_value(response.body).unwrap() == json!({"message":message}));
}

fn practice(id: &str, data: Value) -> BoundProfile {
    BoundProfile {
        parent_id: id.into(),
        binding: Binding::Practice {
            organisation_id: "clinic".into(),
            parent_link_active: true,
            membership_active: true,
        },
        record: serde_json::from_value(data).unwrap(),
    }
}

fn mobile(data: Value) -> BoundProfile {
    BoundProfile {
        binding: Binding::Mobile {
            provider_user_id: "owner".into(),
        },
        ..practice("p", data)
    }
}

fn search(name: &Value) -> Request<'_> {
    Request::Search { name: Some(name) }
}

#[test]
fn mobile_authentication_precedes_id_and_requires_exact_ownership() {
    for actor in [
        None,
        Some(STAFF),
        Some(Actor::Mobile {
            user_id: " \u{feff}",
        }),
    ] {
        rejected(
            actor,
            Request::Mobile { id: None },
            401,
            "Authentication required",
        );
    }
    rejected(
        Some(MOBILE),
        Request::Mobile { id: Some("") },
        400,
        "Parent ID is required.",
    );
    let mut foreign = mobile(json!({"id":"p"}));
    foreign.binding = Binding::Mobile {
        provider_user_id: "another".into(),
    };
    for rows in [
        vec![],
        vec![foreign],
        vec![mobile(json!({"id":"other"}))],
        vec![practice("p", json!({"id":"p"}))],
    ] {
        let body = check(MOBILE, OWN, "p", Ok(rows), 404);
        assert!(body == json!({"message":"Parent not found."}));
    }
}

#[test]
fn practice_requires_verified_context_and_both_active_links() {
    rejected(
        None,
        Request::Practice { id: None },
        400,
        "Parent ID is required.",
    );
    for actor in [
        None,
        Some(MOBILE),
        Some(Actor::Practice {
            user_id: "",
            organisation_id: "clinic",
        }),
        Some(Actor::Practice {
            user_id: "staff",
            organisation_id: " ",
        }),
    ] {
        rejected(actor, GET, 404, "Parent not found.");
    }
    for (org, linked, member) in [
        ("other", true, true),
        ("clinic", false, true),
        ("clinic", true, false),
    ] {
        let mut row = practice("p", json!({"id":"p"}));
        row.binding = Binding::Practice {
            organisation_id: org.into(),
            parent_link_active: linked,
            membership_active: member,
        };
        check(STAFF, GET, "p", Ok(vec![row]), 404);
    }
    for row in [
        practice("q", json!({"id":"q"})),
        practice("p", json!({})),
        mobile(json!({"id":"p"})),
    ] {
        check(STAFF, GET, "p", Ok(vec![row]), 404);
    }
    check(
        STAFF,
        Request::Practice { id: Some(" p ") },
        " p ",
        Ok(vec![]),
        404,
    );
}

#[test]
fn only_practice_reads_include_alerts_and_private_columns_stay_private() {
    let data = json!({
        "id":"p", "firstName":"Nia", "lastName":"Q", "phoneNumber":"000",
        "email":"fixture@example.invalid", "isProfileComplete":true, "timezone":"UTC",
        "linkedUserId":"internal", "currency":"ZZZ", "profileImageUrl":"urn:example",
        "createdAt":"2020-01-01T04:05:06Z", "updatedAt":"2021-06-07T08:09:10Z",
        "alerts":[{"title":"Example","severity":"high"}]
    });
    let mut expected = json!({
        "resourceType":"RelatedPerson","id":"p",
        "name":[{"use":"official","text":"Nia Q","given":["Nia"],"family":"Q"}],
        "telecom":[{"system":"phone","value":"000"},{"system":"email","value":"fixture@example.invalid"}],
        "photo":[{"url":"urn:example"}],
        "extension":[{"url":COMPLETE,"valueBoolean":true},{"url":ZONE,"valueString":"UTC"}]
    });
    let own = check(MOBILE, OWN, "p", Ok(vec![mobile(data.clone())]), 200);
    assert!(own == expected);
    expected["extension"].as_array_mut().unwrap().push(json!({
        "url":ALERTS,"extension":[{"url":"alert","extension":[
            {"url":"title","valueString":"Example"},{"url":"severity","valueString":"high"}
        ]}]
    }));
    let staff = check(STAFF, GET, "p", Ok(vec![practice("p", data)]), 200);
    assert!(staff == expected);
}

#[test]
fn absent_and_null_columns_do_not_create_spurious_fields() {
    for data in [
        json!({"id":"p"}),
        json!({"id":"p","address":null,"alerts":null,"isProfileComplete":null,"createdAt":null}),
        json!({"id":"p","lastName":null,"birthDate":null,"profileImageUrl":null,
               "phoneNumber":null,"email":"a@example.invalid","updatedAt":null,
               "alerts":{"broken":true},"address":{"latitude":0,"longitude":null,"city":null}}),
    ] {
        let body = check(STAFF, GET, "p", Ok(vec![practice("p", data)]), 200);
        assert!(
            body == json!({"id":"p","resourceType":"RelatedPerson",
            "extension":[{"url":COMPLETE,"valueBoolean":false}]})
        );
    }
}

#[test]
fn date_is_utc_and_address_requires_a_coordinate_pair() {
    let row = practice(
        "p",
        json!({
            "id":"p","birthDate":"2000-03-01T01:02:03+02:00",
            "address":{"addressLine":"Unit 1","country":null,"city":"Å","state":"",
                "postalCode":null,"latitude":0,"longitude":-73.625}
        }),
    );
    let body = check(STAFF, GET, "p", Ok(vec![row]), 200);
    assert!(body["birthDate"] == "2000-02-29");
    assert!(
        body["address"]
            == json!([{"line":["Unit 1"],"city":"Å","state":"",
        "extension":[{"url":"http://hl7.org/fhir/StructureDefinition/geolocation",
          "extension":[{"url":"latitude","valueDecimal":0},{"url":"longitude","valueDecimal":-73.625}]}]}])
    );
}

#[test]
fn search_validation_preserves_controller_and_service_order() {
    for name in [None, Some(&Value::Null), Some(&json!([])), Some(&json!(""))] {
        rejected(
            None,
            Request::Search { name },
            400,
            "A valid search name is required.",
        );
    }
    for actor in [
        None,
        Some(MOBILE),
        Some(Actor::Practice {
            user_id: "staff",
            organisation_id: "",
        }),
    ] {
        rejected(
            actor,
            search(&json!(" ")),
            400,
            "Organisation context is required.",
        );
    }
    let blank = Some(Actor::Practice {
        user_id: "staff",
        organisation_id: "\u{feff}",
    });
    rejected(
        blank,
        search(&json!("\t")),
        400,
        "Name is required for searching.",
    );
    rejected(
        blank,
        search(&json!("q")),
        400,
        "Organisation is required for searching.",
    );
}

#[test]
fn search_escapes_literals_preserving_order_duplicates_and_alerts() {
    let make = |id: &str| {
        practice(
            id,
            json!({"id":id,"alerts":[{"title":"Example","severity":"low"}]}),
        )
    };
    let body = check(
        STAFF,
        search(&json!("\u{feff} Jean-Luc_%\\\t")),
        r"%Jean-Luc\_\%\\%",
        Ok(vec![make("z"), make("a"), make("z")]),
        200,
    );
    let list = body.as_array().unwrap();
    assert_eq!(list.len(), 3);
    assert!(list[0]["id"] == "z" && list[1]["id"] == "a" && list[0] == list[2]);
    assert!(list[1]["extension"][1]["url"] == ALERTS);
    assert!(check(STAFF, search(&json!("\u{85}")), "%\u{85}%", Ok(vec![]), 200) == json!([]));
}

#[test]
fn foreign_or_invalid_search_rows_fail_the_entire_response() {
    for bad in [
        mobile(json!({"id":"p"})),
        practice("p", json!({"id":"foreign"})),
        practice("", json!({"id":""})),
        practice("p", json!({"id":"p","birthDate":"invalid"})),
    ] {
        let rows = vec![practice("a", json!({"id":"a"})), bad];
        let body = check(STAFF, search(&json!("a")), "%a%", Ok(rows), 500);
        assert!(body == json!({"message":"Unable to search companions."}));
    }
}

#[test]
fn failures_expose_only_client_safe_messages() {
    let error = json!({"message":"Unable to fetch parent."});
    for (actor, req) in [(STAFF, GET), (MOBILE, OWN)] {
        assert!(check(actor, req, "p", Err(ReadError::Unavailable), 500) == error);
    }
    for data in [
        json!({"id":"p","birthDate":"invalid"}),
        json!({"id":"p","alerts":[null]}),
    ] {
        assert!(check(STAFF, GET, "p", Ok(vec![practice("p", data)]), 500) == error);
    }
    let denied = ReadError::Service {
        status: 403,
        message: "Forbidden",
    };
    assert!(check(STAFF, GET, "p", Err(denied), 403) == json!({"message":"Forbidden"}));
    let query = json!("q");
    let invalid = ReadError::Service {
        status: 200,
        message: "Invalid status",
    };
    for e in [invalid, ReadError::Unavailable] {
        let body = check(STAFF, search(&query), "%q%", Err(e), 500);
        assert!(body == json!({"message":"Unable to search companions."}));
    }
}
