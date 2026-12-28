use serde_json::{Map, Value, json};
use yc_mobile::persisted::{
    Error, PERSIST_VERSION, STORAGE_KEY, WHITELIST, decode_record, encode_record,
};

// Construct legacy inputs independently of the current writer.
fn envelope(state: &Value) -> String {
    let entries: Map<_, _> = state
        .as_object()
        .unwrap()
        .iter()
        .map(|(key, value)| (key.clone(), Value::String(value.to_string())))
        .collect();
    Value::Object(entries).to_string()
}

fn restore(version: u8, mut slices: Value) -> Value {
    slices["_persist"] = json!({"version": version});
    decode_record(&envelope(&slices)).unwrap()
}

fn saved_slice(record: &str, name: &str) -> Value {
    let root: Value = serde_json::from_str(record).unwrap();
    serde_json::from_str(root[name].as_str().unwrap()).unwrap()
}

#[test]
fn sparse_starts_run_only_the_remaining_steps() {
    assert_eq!(PERSIST_VERSION, 11);
    for from in 1..=11 {
        let state = restore(from, json!({}));
        assert_eq!(state["_persist"], json!({"version":11}));
        for (name, last) in [
            ("notifications", 3),
            ("preferences", 6),
            ("parasiteRisk", 8),
            ("appLock", 9),
        ] {
            assert_eq!(state.get(name).is_some(), from <= last, "{from} {name}");
        }
        for absent in [
            "businesses",
            "companion",
            "tasks",
            "appointments",
            "expenses",
            "appLockStatus",
        ] {
            assert!(state.get(absent).is_none());
        }
    }
}

#[test]
fn cache_reset_precedes_service_initialization_and_never_repeats() {
    let mut state = restore(2, json!({"businesses":{"legacy":true,"services":[1]}}));
    assert_eq!(
        state["businesses"],
        json!({
            "businesses":[], "employees":[], "availability":[], "loading":false, "error":null, "services":[]
        })
    );
    state["businesses"]["services"] = json!([{"id":"marker"}]);
    let saved = encode_record(&state).unwrap();
    let again = decode_record(&saved).unwrap();
    assert_eq!(again, state);
    assert_eq!(encode_record(&again).unwrap(), saved);
    for services in [
        json!(null),
        json!([]),
        json!(false),
        json!(0),
        json!(""),
        json!([1]),
    ] {
        let restored = restore(4, json!({"businesses":{"services":services,"extra":1}}));
        assert_eq!(restored["businesses"]["extra"], 1);
        assert_eq!(
            restored["businesses"]["services"],
            if services.is_null() {
                json!([])
            } else {
                services
            }
        );
    }
}

#[test]
fn notification_defaults_are_extended_by_both_list_steps() {
    let state = restore(3, json!({"notifications":null}));
    assert_eq!(
        state["notifications"],
        json!({
            "items":[],"loading":false,"error":null,"unreadCount":0,"hydratedCompanions":{},
            "filter":"all","sortBy":"new","failedCompanions":{},"activeRequests":{},"lastLoadedAt":{}
        })
    );
    let existing = restore(3, json!({"notifications":{"filter":"","items":[1]}}));
    assert_eq!(existing["notifications"]["filter"], "");
    assert_eq!(existing["notifications"]["items"], json!([1]));
    assert!(existing["notifications"].get("sortBy").is_none());
}

#[test]
fn companion_array_repair_and_load_flags_are_versioned_separately() {
    for old in [
        json!({}),
        json!({"companions":null}),
        json!({"companions":{}}),
    ] {
        let state = restore(5, json!({"companion":old}));
        assert_eq!(
            state["companion"],
            json!({"companions":[],"hasLoaded":false,"loadError":null})
        );
    }
    let valid = json!({"companions":[1],"hasLoaded":true,"loadError":"","extra":0});
    assert_eq!(restore(5, json!({"companion":valid}))["companion"], valid);
    let six = restore(6, json!({"companion":{"companions":null,"hasLoaded":null}}));
    assert_eq!(
        six["companion"],
        json!({"companions":null,"hasLoaded":false,"loadError":null})
    );
    assert_eq!(restore(8, json!({"companion":{}}))["companion"], json!({}));
}

#[test]
fn legacy_falsy_placeholders_are_repaired_only_by_applicable_initializers() {
    for old in [json!(false), json!(0), json!("")] {
        let slices = json!({"notifications":old,"preferences":old,"appLock":old});
        assert_eq!(restore(3, slices), restore(3, json!({})));
        let current = json!({"_persist":{"version":11},"appLock":old});
        assert_eq!(decode_record(&envelope(&current)), Err(Error::Malformed));
    }
}

#[test]
fn preferences_initialize_as_a_whole_and_preserve_choices() {
    let state = restore(6, json!({"preferences":null}));
    assert_eq!(
        state["preferences"],
        json!({
            "weightOverride":null,"distanceOverride":null,"currencyOverride":null
        })
    );
    let chosen = json!({"weightOverride":"kg","distanceOverride":null,"extra":false});
    assert_eq!(
        restore(1, json!({"preferences":chosen}))["preferences"],
        chosen
    );
    assert_eq!(
        restore(7, json!({"preferences":null}))["preferences"],
        Value::Null
    );
}

#[test]
fn list_maps_fill_only_missing_or_null_fields() {
    for name in ["tasks", "appointments", "expenses", "notifications"] {
        let slice = json!({"hydratedCompanions":null, "failedCompanions":false,
            "activeRequests":{"a":"request"}, "lastLoadedAt":0, "items":[]});
        let state = restore(7, json!({(name):slice}));
        let list = &state[name];
        assert_eq!(list["hydratedCompanions"], json!({}));
        assert_eq!(list["failedCompanions"], false);
        assert_eq!(list["activeRequests"], slice["activeRequests"]);
        assert_eq!(list["lastLoadedAt"], 0);
        let empty = restore(7, json!({(name):{}}));
        for key in [
            "hydratedCompanions",
            "failedCompanions",
            "activeRequests",
            "lastLoadedAt",
        ] {
            assert_eq!(empty[name][key], json!({}));
        }
    }
}

#[test]
fn staleness_and_summary_failures_start_at_eight_without_backfilling_seven() {
    let state = restore(
        8,
        json!({"tasks":{"activeRequests":null},"expenses":{"summaryFailedCompanions":null}}),
    );
    assert_eq!(
        state["tasks"],
        json!({"activeRequests":{},"lastLoadedAt":{}})
    );
    assert_eq!(
        state["expenses"],
        json!({"activeRequests":{},"lastLoadedAt":{},"summaryFailedCompanions":{}})
    );
    let state = restore(
        8,
        json!({"expenses":{"summaryFailedCompanions":{"a":false}}}),
    );
    assert_eq!(
        state["expenses"]["summaryFailedCompanions"],
        json!({"a":false})
    );
    assert_eq!(restore(9, json!({"expenses":{}}))["expenses"], json!({}));
}

#[test]
fn risk_defaults_match_first_introduction_without_resetting_consent() {
    let state = restore(8, json!({}));
    assert_eq!(
        state["parasiteRisk"],
        json!({
            "location":null, "reading":null, "recentLocations":[], "subscriptions":[],
            "loading":false, "subscriptionsLoading":false, "error":null,
            "disclaimerAcknowledged":false, "latestRiskRequestId":null
        })
    );
    let existing = restore(
        1,
        json!({"parasiteRisk":{"disclaimerAcknowledged":true,"recentLocations":[]}}),
    );
    assert_eq!(existing["parasiteRisk"]["disclaimerAcknowledged"], true);
    assert!(existing["parasiteRisk"].get("reading").is_none());
    assert_eq!(existing["parasiteRisk"].get("location"), Some(&Value::Null));
}

#[test]
fn lock_defaults_never_overwrite_an_existing_choice() {
    assert_eq!(
        restore(9, json!({"appLock":null}))["appLock"],
        json!({"enabled":false,"timeoutMs":60000,"ownerId":null})
    );
    let chosen = json!({"enabled":true,"timeoutMs":0,"ownerId":"marker","extra":false});
    assert_eq!(restore(1, json!({"appLock":chosen}))["appLock"], chosen);
    assert_eq!(restore(9, json!({"appLock":{}}))["appLock"], json!({}));
    assert_eq!(
        restore(10, json!({"appLock":null})).get("appLock"),
        Some(&Value::Null)
    );
}

#[test]
fn drafts_only_default_on_existing_appointments_through_ten() {
    assert_eq!(
        restore(10, json!({"appointments":{}}))["appointments"],
        json!({"visitPreparationDrafts":{}})
    );
    let old = json!({"appointments":{"visitPreparationDrafts":null}});
    assert_eq!(
        restore(10, old.clone())["appointments"]["visitPreparationDrafts"],
        json!({})
    );
    assert_eq!(
        restore(11, old.clone())["appointments"],
        old["appointments"]
    );
    let kept = json!({"visitPreparationDrafts":{"a":[1,2]},"other":true});
    assert_eq!(
        restore(10, json!({"appointments":kept}))["appointments"],
        kept
    );
    assert_eq!(
        restore(10, json!({"appointments":null})).get("appointments"),
        Some(&Value::Null)
    );
}

#[test]
fn saving_snaps_both_locations_and_strips_only_the_three_request_fields() {
    let state = json!({"_persist":{"version":11},"parasiteRisk":{
        "location":{"lat":-0.01,"lon":0.25,"extra":"x"},
        "recentLocations":[null,{"lat":-0.25,"lon":-0.251,"extra":2}],
        "loading":true,"subscriptionsLoading":false,"latestRiskRequestId":"marker",
        "extra":{"loading":true},"subscriptions":[1]
    },"tasks":{"loading":true,"activeRequests":{"k":1}}});
    let before = state.clone();
    let saved = encode_record(&state).unwrap();
    assert_eq!(state, before);
    assert_eq!(
        saved_slice(&saved, "parasiteRisk"),
        json!({
            "location":{"lat":-0.125,"lon":0.375,"extra":"x"},
            "recentLocations":[null,{"lat":-0.125,"lon":-0.375,"extra":2}],
            "extra":{"loading":true},"subscriptions":[1]
        })
    );
    assert_eq!(saved_slice(&saved, "tasks"), state["tasks"]);
}

#[test]
fn restore_clears_stale_flags_and_caps_positive_cell_centres() {
    for (lat, lon, x, y) in [
        (90.0, 180.0, 89.875, 179.875),
        (-90.0, -180.0, -89.875, -179.875),
        (0.0, -0.0, 0.125, 0.125),
        (0.24999999999999997, -0.25000000000000006, 0.125, -0.375),
    ] {
        let point = json!({"lat":lat,"lon":lon});
        let state = restore(
            11,
            json!({"parasiteRisk":{
                "location":point,"recentLocations":[point],"loading":true,
                "subscriptionsLoading":true,"latestRiskRequestId":"marker"
            }}),
        );
        let expected = json!({"lat":x,"lon":y});
        assert_eq!(
            state["parasiteRisk"],
            json!({"location":expected,"recentLocations":[expected],
            "loading":false,"subscriptionsLoading":false,"latestRiskRequestId":null})
        );
        assert_eq!(
            decode_record(&encode_record(&state).unwrap()).unwrap(),
            state
        );
    }
}

#[test]
fn envelope_uses_exact_whitelist_and_never_restores_transient_slices() {
    assert_eq!(STORAGE_KEY, "persist:root");
    let keys = [
        "auth",
        "theme",
        "documents",
        "companion",
        "expenses",
        "tasks",
        "appointments",
        "businesses",
        "coParent",
        "linkedBusinesses",
        "notifications",
        "forms",
        "preferences",
        "parasiteRisk",
        "appLock",
    ];
    assert_eq!(WHITELIST, keys);
    let mut state = json!({"_persist":{"version":11,"rehydrated":false,"extension":1}});
    for key in keys {
        state[key] = json!({"extra":[null,true,-4,2.25,"a\n\"λ"]});
    }
    state["parasiteRisk"]["recentLocations"] = json!([]);
    for key in ["appLockStatus", "assistant", "passport"] {
        state[key] = json!({"transient":true});
    }
    let saved = encode_record(&state).unwrap();
    let outer: Value = serde_json::from_str(&saved).unwrap();
    assert_eq!(outer.as_object().unwrap().len(), keys.len() + 1);
    let restored = decode_record(&envelope(&state)).unwrap();
    for key in ["appLockStatus", "assistant", "passport"] {
        assert!(outer.get(key).is_none() && restored.get(key).is_none());
    }
    for key in keys {
        assert_eq!(saved_slice(&saved, key)["extra"], state[key]["extra"]);
    }
    assert_eq!(saved_slice(&saved, "_persist"), state["_persist"]);
}

#[test]
fn current_metadata_and_opaque_extensions_survive_semantic_round_trips() {
    let input = json!({"_persist":{"version":1,"rehydrated":true,"extension":null},
        "auth":"opaque","documents":{"field":[{"$serde_json::private::RawValue":"marker"}]},
        "theme":null,"tasks":null});
    let state = decode_record(&envelope(&input)).unwrap();
    assert_eq!(
        state["_persist"],
        json!({"version":11,"rehydrated":true,"extension":null})
    );
    assert_eq!(state["auth"], "opaque");
    assert_eq!(state["documents"], input["documents"]);
    assert_eq!(state.get("theme"), Some(&Value::Null));
    assert_eq!(state.get("tasks"), Some(&Value::Null));
    assert!(state.get("forms").is_none());
    assert_eq!(
        decode_record(&encode_record(&state).unwrap()).unwrap(),
        state
    );
}

#[test]
fn rejects_duplicate_outer_and_nested_members() {
    for raw in [
        r#"{"_persist":"{\"version\":1}","_persist":"{\"version\":11}"}"#,
        r#"{"_persist":"{\"version\":11,\"version\":1}"}"#,
        r#"{"_persist":"{\"version\":11}","theme":"{\"nested\":[{\"k\":1,\"\u006b\":2}]}"}"#,
    ] {
        assert_eq!(decode_record(raw), Err(Error::Malformed));
    }
}

#[test]
fn unsupported_versions_cannot_be_loaded_or_relabelled_on_save() {
    for v in [json!(0), json!(-1), json!(1.5), json!(12), json!(99)] {
        let state = json!({"_persist":{"version":v}});
        assert_eq!(
            decode_record(&envelope(&state)),
            Err(Error::UnsupportedVersion)
        );
        assert_eq!(encode_record(&state), Err(Error::UnsupportedVersion));
    }
    for version in 1..11 {
        assert_eq!(
            encode_record(&json!({"_persist":{"version":version}})),
            Err(Error::UnsupportedVersion)
        );
    }
    assert_eq!(restore(11, json!({})), json!({"_persist":{"version":11}}));
    let integral = json!({"_persist":{"version":10.0},"appointments":{}});
    assert_eq!(
        decode_record(&envelope(&integral)).unwrap()["appointments"]["visitPreparationDrafts"],
        json!({})
    );
}

#[test]
fn corrupt_records_fail_without_echoing_input() {
    for raw in [
        "",
        "[]",
        "{}",
        "null",
        r#"{"_persist":{}}"#,
        r#"{"_persist":"{}"}"#,
        r#"{"_persist":"{\"version\":11}","theme":"marker"}"#,
        r#"{"_persist":"{\"version\":11}","tasks":"{} trailing"}"#,
    ] {
        assert_eq!(decode_record(raw), Err(Error::Malformed));
    }
    for state in [
        json!({}),
        json!({"_persist":null}),
        json!({"_persist":{"version":null}}),
        json!({"_persist":{"version":"11"}}),
        json!({"_persist":{"version":true}}),
        json!({"_persist":{"version":11,"rehydrated":"marker"}}),
        json!({"_persist":{"version":11},"tasks":[1]}),
    ] {
        assert_eq!(decode_record(&envelope(&state)), Err(Error::Malformed));
        assert_eq!(encode_record(&state), Err(Error::Malformed));
    }
    assert_eq!(encode_record(&Value::Null), Err(Error::Malformed));
    for (error, message) in [
        (Error::Malformed, "Malformed persisted record"),
        (Error::UnknownSlice, "Unrecognized persisted slice"),
        (Error::UnsupportedVersion, "Unsupported persistence version"),
    ] {
        assert_eq!(error.to_string(), message);
        assert!(!format!("{error:?}").contains("marker"));
    }
}

#[test]
fn unknown_root_slices_block_lossy_rollback_in_both_directions() {
    let state = json!({"_persist":{"version":11},"future":{"extra":"marker"}});
    let original = envelope(&state);
    assert_eq!(decode_record(&original), Err(Error::UnknownSlice));
    assert_eq!(encode_record(&state), Err(Error::UnknownSlice));
    assert_eq!(original, envelope(&state));
}

#[test]
fn invalid_risk_shapes_abort_the_entire_conversion() {
    for bad in [
        Value::Null,
        json!({}),
        json!({"recentLocations":null}),
        json!({"recentLocations":{}}),
        json!({"recentLocations":[true]}),
        json!({"recentLocations":[{"lat":0}]}),
        json!({"recentLocations":[],"location":{"lat":null,"lon":0}}),
        json!({"recentLocations":[],"location":{"lat":91,"lon":0}}),
        json!({"location":{"lat":0,"lon":0},"recentLocations":[{"lat":0,"lon":-181}]}),
    ] {
        let state = json!({"_persist":{"version":11},"parasiteRisk":bad});
        let before = state.clone();
        let record = envelope(&state);
        assert_eq!(decode_record(&record), Err(Error::Malformed));
        assert_eq!(encode_record(&state), Err(Error::Malformed));
        assert_eq!(state, before);
        assert_eq!(record, envelope(&before));
    }
}
