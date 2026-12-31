use super::{
    Account, InboxStore, Messages, Owner, ScopedInbox, Target, Timestamp, Update, notification,
    target,
};
use crate::fixture;
use postgres::Client;

#[path = "../../../tests/support/projection.rs"]
mod projection;

const ROW: &str = r#"SELECT
    NULLIF('id'::text, $1) AS id, NULLIF('owner'::text, $1) AS "userId",
    NULLIF('title'::text, $1) AS title, NULLIF('body'::text, $1) AS body,
    CASE WHEN $1='unknown' THEN 'OTHER' ELSE NULLIF('PAYMENTS'::text, $1) END AS type,
    CASE WHEN $1 <> 'enabled' THEN TRUE END AS enabled,
    CASE WHEN $1 <> 'seen' THEN FALSE END AS "isSeen",
    NULL::timestamp AS "archivedAt",
    CASE WHEN $1 <> 'created' THEN timestamp '2024-01-02' END AS "createdAt",
    CASE WHEN $1 <> 'updated' THEN timestamp '2024-01-03' END AS "updatedAt""#;

#[test]
fn incomplete_rows_and_unknown_categories_cannot_be_presented_as_messages() {
    let cluster = fixture::Cluster::start();
    let mut db = cluster.connect();
    assert!(notification(db.query_one(ROW, &[&"valid"]).unwrap()).is_ok());
    for missing in [
        "id", "owner", "title", "body", "PAYMENTS", "unknown", "enabled", "seen", "created",
        "updated",
    ] {
        let row = db.query_one(ROW, &[&missing]).unwrap();
        assert!(notification(row).is_err(), "{missing}");
    }
    let sql = ROW.replace("NULL::timestamp", "'invalid'::text");
    assert!(notification(db.query_one(&sql, &[&"valid"]).unwrap()).is_err());
}

#[test]
fn each_stored_category_keeps_its_original_wire_name() {
    let cluster = fixture::Cluster::start();
    let mut db = cluster.connect();
    let sql = ROW.replace("'PAYMENTS'::text", "$2::text");
    for kind in [
        "CHAT_MESSAGE",
        "APPOINTMENTS",
        "REMINDERS",
        "PROMOTIONS",
        "PAYMENTS",
    ] {
        let row = db.query_one(&sql, &[&"valid", &kind]).unwrap();
        let parsed = notification(row).unwrap();
        assert_eq!(serde_json::to_value(parsed).unwrap()["type"], kind);
    }
}

#[test]
fn a_message_update_needs_both_stored_identifiers() {
    let cluster = fixture::Cluster::start();
    let mut db = cluster.connect();
    for missing in ["id", "owner"] {
        assert!(target(db.query_one(ROW, &[&missing]).unwrap()).is_err());
    }
}

fn messages(db: &mut Client) -> Messages<'_> {
    Messages {
        tx: db.transaction().unwrap(),
        at: "2024-01-02T00:00:00".parse().unwrap(),
    }
}

#[test]
fn confirmed_ownership_cannot_be_reused_for_another_operation() {
    let (_cluster, mut db) = projection::start(&[include_str!("../../../tests/inbox/rows.sql")]);
    let mut account = Account {
        messages: messages(&mut db),
        provider: "supertokens",
        binding: None,
    };
    let owner = account.get_by_provider_user_id("owner").unwrap().unwrap();
    assert_eq!(owner.parent_id, "first");
    assert!(account.same_owner().unwrap());
    assert!(!account.same_owner().unwrap());
    assert!(account.transaction(&owner, |_| Ok(())).is_err());
}

#[test]
fn a_different_owner_cannot_use_an_existing_inbox_transaction() {
    let cluster = fixture::Cluster::start();
    let mut db = cluster.connect();
    let mut account = Account {
        messages: messages(&mut db),
        provider: "supertokens",
        binding: None,
    };
    assert!(!account.same_owner().unwrap());
    let owner = Owner {
        provider_user_id: "owner".into(),
        parent_id: "first".into(),
    };
    account.binding = Some((owner.clone(), "one:1".into()));
    assert_eq!(
        account.transaction(&owner, |_| Ok("first")).unwrap(),
        "first"
    );
    let other = Owner {
        parent_id: "second".into(),
        ..owner
    };
    let mut called = false;
    let result = account.transaction(&other, |_| {
        called = true;
        Ok(())
    });
    assert!(result.is_err() && !called);
    // The failed confirmation must also consume the binding when the account store is unavailable.
    assert!(account.same_owner().is_err());
    assert!(!account.same_owner().unwrap());
}

#[test]
fn a_failed_query_is_not_an_empty_list() {
    let cluster = fixture::Cluster::start();
    let mut db = cluster.connect();
    assert!(messages(&mut db).list_newest_first("first").is_err());
}

#[test]
fn unavailable_archive_lookup_and_out_of_range_dates_are_not_a_success() {
    let cluster = fixture::Cluster::start();
    let mut db = cluster.connect();
    let mut inbox = messages(&mut db);
    let key = Target {
        id: "a".into(),
        user_id: "first".into(),
    };
    assert!(
        inbox
            .update_many(&key, Update::ArchiveIfNull(Timestamp(i64::MAX)))
            .is_err()
    );
    assert!(inbox.tx.query_one("SELECT 1", &[]).is_ok());
    assert!(inbox.find_first_id(&key).is_err());
}
