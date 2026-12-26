use yc_database::tenant::{TenantSchema, is_tenant_schema_name, schema_scoped_database_url};

#[test]
fn clinic_keys_use_client_whitespace_and_separator_rules() {
    for (key, expected) in [
        ("Blue-Hill Clinic", "tenant_blue_hill_clinic"),
        ("\u{feff} North -\t- Park2  ", "tenant_north_park2"),
        ("A_--_B-", "tenant_a___b_"),
        ("A\u{a0}B", "tenant_a_b"),
    ] {
        assert_eq!(TenantSchema::from_key(key).unwrap().as_str(), expected);
    }
    assert_eq!(
        TenantSchema::with_prefix("GENERAL", "group_")
            .unwrap()
            .as_str(),
        "group_general"
    );
    assert_eq!(
        TenantSchema::from_key(" \n\t").unwrap_err(),
        "Tenant key is required to derive a schema name."
    );
    for invalid in [
        "123 clinic",
        "_start",
        "a.b",
        "a\u{85}b",
        "two/three",
        "x\"",
    ] {
        assert!(
            TenantSchema::from_key(invalid)
                .unwrap_err()
                .starts_with("Tenant key must start")
        );
    }
}

#[test]
fn reserved_names_and_length_are_checked_after_derivation() {
    assert!(is_tenant_schema_name(&"a".repeat(63)));
    assert!(TenantSchema::from_key(&"a".repeat(56)).is_ok());
    assert!(TenantSchema::from_key(&"a".repeat(57)).is_err());
    for name in [
        "",
        "public",
        "information_schema",
        "pg_catalog",
        "pg_extra",
        "PRACTICE",
        "a-b",
    ] {
        assert!(!is_tenant_schema_name(name));
    }
    assert!(TenantSchema::with_prefix("catalog", "pg_").is_err());
    assert!(TenantSchema::with_prefix("public", "").is_err());
    assert!(is_tenant_schema_name("public_2"));
}

#[test]
fn connection_options_follow_the_selected_schema_without_losing_other_values() {
    let base = "postgresql://localhost:5432/clinic";
    let next = "tenant_blue";
    assert_eq!(
        schema_scoped_database_url(next, base).unwrap(),
        format!("{base}?schema={next}")
    );
    let options = format!("{base}?x=two%20words&schema=public&limit=5&sc%68ema=old&x=a%2Bb#end");
    assert_eq!(
        schema_scoped_database_url(next, &options).unwrap(),
        format!("{base}?x=two+words&schema={next}&limit=5&x=a%2Bb#end")
    );
    assert_eq!(
        schema_scoped_database_url("public", base).unwrap(),
        format!("{base}?schema=public")
    );
    assert!(schema_scoped_database_url("pg_extra", base).is_err());
    assert!(schema_scoped_database_url(next, "").is_err());
    assert_eq!(
        schema_scoped_database_url(next, "bad address").unwrap_err(),
        "Invalid URL"
    );
}
