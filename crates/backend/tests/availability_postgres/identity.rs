#[path = "identity/session.rs"]
mod staff_requests;

use super::{Client, Cluster, ORIGINAL, Principal, Value, VerifiedSession, json, thread};
use yc_backend::availability_api::persistence::identity::sign_in_blocked;

fn setup() -> (Cluster, Client) {
    let (cluster, mut db) = Cluster::start();
    for start in [
        "CREATE TYPE \"AuthProvider\"",
        "CREATE TYPE \"PetNamePreference\"",
        "CREATE TYPE \"OrganizationType\"",
        "CREATE TABLE \"Organization\"",
        "CREATE TABLE \"User\"",
    ] {
        let sql = &ORIGINAL[ORIGINAL.find(start).unwrap()..];
        db.batch_execute(&sql[..=sql.find(';').unwrap()]).unwrap();
    }
    db.batch_execute(include_str!("../../../../packages/database/prisma/migrations/20260703090000_supertokens_provider_and_auth_identities/migration.sql")).unwrap();
    db.batch_execute(r#"
        INSERT INTO "Organization" (id,name,"taxId",type,"phoneNo","isActive","updatedAt")
        VALUES ('a','Practice A','a','HOSPITAL','0',false,now()),
               ('b','Practice B','b','HOSPITAL','0',true,now());
        INSERT INTO "UserOrganization"
            (id,"practitionerReference","organizationReference","roleCode","extraPermissions","updatedAt")
        VALUES ('member','staff','Organization/a','OTHER',ARRAY['appointments:view:any'],now()),
               ('second','person','b','OTHER',ARRAY['appointments:view:any'],now());
        INSERT INTO auth_identities
            (id,provider,"providerUserId","appUserId","authProfile",email,"updatedAt")
        VALUES ('legacy','cognito','old','staff','pims_web','shared@example.test',now()),
               ('other','firebase','mobile','person','pet_parent_mobile','shared@example.test',now()),
               ('linked','supertokens','existing','staff','pims_web','other@example.test',now());
    "#).unwrap();
    (cluster, db)
}

fn session(recipe: &str, address: Option<&str>) -> VerifiedSession {
    VerifiedSession {
        auth_profile: Some("pims_web".to_owned()),
        principal: Principal::SuperTokens {
            user_id: "current".into(),
            recipe_user_id: recipe.into(),
            verified_email: address.map(str::to_owned),
        },
    }
}

fn status(cluster: &Cluster, session: VerifiedSession) -> u16 {
    cluster.verified(session, "GET", "a/base", Value::Null).0
}

fn bound(db: &mut Client, recipe: &str) -> Option<String> {
    db.query_opt(
        r#"SELECT "appUserId" FROM auth_identities
        WHERE provider='supertokens' AND "providerUserId"=$1"#,
        &[&recipe],
    )
    .unwrap()
    .map(|r| r.get(0))
}

#[test]
fn migrated_staff_keep_their_own_schedule_and_do_not_switch_when_the_address_changes() {
    let (cluster, mut db) = setup();
    db.batch_execute(r#"INSERT INTO auth_identities
        (id,provider,"providerUserId","appUserId","authProfile",email,"updatedAt")
        VALUES ('copy','firebase','same','staff','pims_web','shared@example.test',now()),
               ('different','cognito','different','person','pims_web','different@example.test',now())"#).unwrap();
    assert_eq!(
        status(
            &cluster,
            session("new", Some(" \u{feff}SHARED@Example.Test "))
        ),
        200
    );
    assert_eq!(bound(&mut db, "new").as_deref(), Some("staff"));
    assert_eq!(
        status(&cluster, session("new", Some("different@example.test"))),
        200
    );
    assert_eq!(status(&cluster, session("existing", None)), 200);
    assert_eq!(bound(&mut db, "new").as_deref(), Some("staff"));
}

#[test]
fn uncertain_or_missing_addresses_do_not_select_a_different_person() {
    let (cluster, mut db) = setup();
    db.batch_execute(r#"UPDATE auth_identities SET "authProfile"='pims_web' WHERE id='other'"#)
        .unwrap();
    for address in [
        None,
        Some(" "),
        Some("new@example.test"),
        Some("shared@example.test"),
    ] {
        assert_eq!(status(&cluster, session("new", address)), 403);
        assert!(bound(&mut db, "new").is_none());
    }
    let mut mobile = session("existing", None);
    mobile.auth_profile = Some("pet_parent_mobile".into());
    assert_eq!(status(&cluster, mobile), 403);
    assert_eq!(status(&cluster, session("  ", None)), 500);
}

#[test]
fn denied_profile_write_rolls_back_first_use_mapping() {
    let (cluster, mut db) = setup();
    let result = cluster.verified(
        session("new", Some("shared@example.test")),
        "POST",
        "a/base",
        json!({"availabilities":[]}),
    );
    assert_eq!(result.0, 403);
    assert_eq!(result.1["message"], "Forbidden – insufficient permissions");
    assert!(bound(&mut db, "new").is_none());
}

#[test]
fn simultaneous_first_visits_preserve_a_single_practice_identity() {
    let (cluster, mut db) = setup();
    let start = std::sync::Barrier::new(2);
    let lookup = || {
        start.wait();
        status(&cluster, session("new", Some("shared@example.test")))
    };
    thread::scope(|s| {
        let other = s.spawn(lookup);
        assert_eq!(lookup(), 200);
        assert_eq!(other.join().unwrap(), 200);
    });
    assert_eq!(bound(&mut db, "new").as_deref(), Some("staff"));
}

#[test]
fn sign_in_follows_active_memberships_in_both_reference_formats() {
    let (_cluster, mut db) = setup();
    assert!(!sign_in_blocked(&mut db, " ", "").unwrap());
    assert!(!sign_in_blocked(&mut db, "parent", "unlisted").unwrap());
    assert!(sign_in_blocked(&mut db, "raw", "existing").unwrap());
    db.batch_execute(
        r#"UPDATE "UserOrganization" SET "practitionerReference"='Practitioner/staff'
        WHERE id='member'"#,
    )
    .unwrap();
    assert!(sign_in_blocked(&mut db, " existing ", "raw").unwrap());
    assert!(sign_in_blocked(&mut db, "Practitioner/staff", "").unwrap());
    db.batch_execute(
        r#"UPDATE "UserOrganization" SET "practitionerReference"='staff' WHERE id='second'"#,
    )
    .unwrap();
    assert!(!sign_in_blocked(&mut db, "raw", "existing").unwrap());
    db.batch_execute(r#"UPDATE "UserOrganization" SET active=false WHERE id='second'"#)
        .unwrap();
    assert!(sign_in_blocked(&mut db, "raw", "existing").unwrap());
    db.batch_execute(
        r#"INSERT INTO "User" (id,"userId",email,"updatedAt")
        VALUES ('local','existing','local@example.test',now())"#,
    )
    .unwrap();
    assert!(!sign_in_blocked(&mut db, "raw", "existing").unwrap());
}

#[test]
fn canonical_practitioner_references_trim_javascript_whitespace_before_prefix_removal() {
    let (_cluster, mut db) = setup();
    db.execute(
        r#"UPDATE auth_identities SET "appUserId"=$1 WHERE id='linked'"#,
        &[&"\u{feff}\tPractitioner/staff\u{a0}"],
    )
    .unwrap();
    assert!(sign_in_blocked(&mut db, "raw", "existing").unwrap());
}

#[test]
fn unavailable_identity_data_never_bypasses_sign_in_or_authorizes_a_raw_id() {
    let (cluster, mut db) = setup();
    db.batch_execute(
        r#"UPDATE "UserOrganization" SET "practitionerReference"='current' WHERE id='member';
           DROP TABLE auth_identities"#,
    )
    .unwrap();
    assert!(sign_in_blocked(&mut db, "current", "existing").is_err());
    assert_eq!(
        cluster.verified(session("existing", None), "GET", "a/base", Value::Null),
        (
            500,
            json!({"message":"Unable to load or save availability"})
        )
    );
}

#[test]
fn blank_migration_targets_and_rejected_inserts_leave_no_association() {
    let (cluster, mut db) = setup();
    db.batch_execute(r#"UPDATE auth_identities SET "appUserId"=' ' WHERE id='legacy'"#)
        .unwrap();
    let first_visit = || session("new", Some("shared@example.test"));
    assert_eq!(status(&cluster, first_visit()), 500);
    assert!(bound(&mut db, "new").is_none());
    db.batch_execute(
        r#"UPDATE auth_identities SET "appUserId"='staff' WHERE id='legacy';
           ALTER TABLE auth_identities ADD CHECK ("providerUserId" <> 'new')"#,
    )
    .unwrap();
    assert_eq!(status(&cluster, first_visit()), 500);
    assert!(bound(&mut db, "new").is_none());
}

#[test]
fn invalid_primary_ids_and_failed_email_lookup_cannot_authorize_first_use() {
    let (cluster, mut db) = setup();
    let mut invalid = session("existing", None);
    if let Principal::SuperTokens { user_id, .. } = &mut invalid.principal {
        user_id.clear();
    }
    assert_eq!(status(&cluster, invalid), 500);
    db.batch_execute("ALTER TABLE auth_identities DROP COLUMN email")
        .unwrap();
    assert_eq!(status(&cluster, session("existing", None)), 200);
    assert_eq!(
        status(&cluster, session("new", Some("shared@example.test"))),
        500
    );
    assert!(bound(&mut db, "new").is_none());
}
