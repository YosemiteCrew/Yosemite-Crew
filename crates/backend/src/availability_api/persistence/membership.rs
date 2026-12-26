use super::{Db, StorageError, Store, WebAuth, field};
use crate::availability_api::Response;
use std::{collections::BTreeMap, sync::LazyLock};
use yc_shared::ecma_whitespace;

static ROLES: LazyLock<BTreeMap<String, Vec<String>>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("role_permissions.json")).expect("role list")
});

pub(super) struct Practitioner<'a, 'db> {
    pub user: &'a str,
    pub store: &'a Store<'db>,
}

fn normalized(items: Option<Vec<Option<String>>>) -> Vec<String> {
    let mut values = Vec::new();
    for item in items.into_iter().flatten().flatten() {
        let value = item.trim_matches(ecma_whitespace);
        if !value.is_empty() && !values.iter().any(|entry| entry == value) {
            values.push(value.to_owned());
        }
    }
    values
}

fn effective(role: &str, extra: Vec<String>, revoked: &[String]) -> Vec<String> {
    if role.is_empty() {
        return extra;
    }
    let mut list = ROLES.get(role).cloned().unwrap_or_default();
    for item in extra {
        if !list.contains(&item) {
            list.push(item);
        }
    }
    list.retain(|entry| !revoked.contains(entry));
    list
}

impl WebAuth for Practitioner<'_, '_> {
    fn verified_user(&self) -> Result<String, Response> {
        Ok(self.user.to_owned())
    }

    fn permissions(&self, actor: &str, org: &str) -> Db<Option<Vec<String>>> {
        let rows = self.store.query(
            r#"SELECT id, "roleCode", "effectivePermissions", "extraPermissions", "revokedPermissions"
               FROM "UserOrganization"
               WHERE active AND "practitionerReference" = $1
                 AND "organizationReference" IN ($2, $3)
               LIMIT 1 FOR SHARE"#,
            &[&actor, &org, &format!("Organization/{org}")],
        )?;
        let Some(row) = rows.first() else {
            return Ok(None);
        };
        let stored = normalized(field(row, "effectivePermissions")?);
        let expected = effective(
            &field::<String>(row, "roleCode")?,
            normalized(field(row, "extraPermissions")?),
            &normalized(field(row, "revokedPermissions")?),
        );
        if stored.len() == expected.len() && expected.iter().all(|v| stored.contains(v)) {
            return Ok(Some(stored));
        }
        let id: String = field(row, "id")?;
        self.store.write(
            r#"UPDATE "UserOrganization"
               SET "effectivePermissions" = $1, "updatedAt" = now() AT TIME ZONE 'UTC'
               WHERE id = $2 AND active"#,
            &[&expected, &id],
            Some(1),
        )?;
        Ok(Some(expected))
    }

    fn active_target(&self, user: &str, org: &str) -> Result<bool, StorageError> {
        let rows = self.store.query(
            r#"SELECT id FROM "UserOrganization"
               WHERE active AND "practitionerReference" = $1
                 AND "organizationReference" IN ($2, $3)
               LIMIT 1 FOR SHARE"#,
            &[&user, &org, &format!("Organization/{org}")],
        )?;
        Ok(!rows.is_empty())
    }
}
