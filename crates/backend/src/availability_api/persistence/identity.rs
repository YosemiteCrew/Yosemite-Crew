//! Match an existing practice account without changing an earlier association.
use super::{Client, Db, FAILURE, StorageError, Store, Uuid, field};
use yc_shared::ecma_whitespace;

pub enum Principal {
    /// An existing application id supplied by a verified legacy session.
    Mapped(String),
    /// Identity returned by the provider after its session checks succeed.
    SuperTokens {
        user_id: String,
        recipe_user_id: String,
        verified_email: Option<String>,
    },
}

fn usable(id: &str) -> Db<&str> {
    if id.trim_matches(ecma_whitespace).is_empty() {
        return Err(StorageError("Invalid user identifier"));
    }
    Ok(id)
}

impl Principal {
    pub(super) fn practitioner(&self, store: &Store<'_>) -> Db<String> {
        let (user_id, recipe_user_id, verified_email) = match self {
            Self::Mapped(id) => return usable(id).map(str::to_owned),
            Self::SuperTokens {
                user_id,
                recipe_user_id,
                verified_email,
            } => (user_id, recipe_user_id, verified_email),
        };
        let current = usable(user_id)?;
        let recipe = usable(recipe_user_id)?;
        let bound = store.query(
            r#"SELECT "appUserId" FROM "auth_identities"
               WHERE provider='supertokens' AND "providerUserId"=$1 FOR SHARE"#,
            &[&recipe],
        )?;
        if let Some(row) = bound.first() {
            return usable(&field::<String>(row, "appUserId")?).map(str::to_owned);
        }
        let Some(address) = verified_email
            .as_deref()
            .map(|s| s.trim_matches(ecma_whitespace))
            .filter(|s| !s.is_empty())
        else {
            return Ok(current.into());
        };
        let email = address.to_lowercase();
        let candidates = store.query(
            r#"SELECT DISTINCT "appUserId" FROM "auth_identities"
               WHERE email=$1 AND "authProfile"='pims_web' AND "appUserId"<>$2 LIMIT 2"#,
            &[&email, &current],
        )?;
        let [one] = candidates.as_slice() else {
            return Ok(current.into());
        };
        let id: String = field(one, "appUserId")?;
        usable(&id)?;
        // A concurrent first visit must never replace a previously chosen account.
        store.write(
            r#"INSERT INTO "auth_identities"
              (id,provider,"providerUserId","appUserId","authProfile",email,"updatedAt")
              VALUES ($1,'supertokens',$2,$3,'pims_web',$4,now() AT TIME ZONE 'UTC')
              ON CONFLICT (provider,"providerUserId") DO NOTHING"#,
            &[&Uuid::new_v4().to_string(), &recipe, &id, &email],
            Some(1),
        )?;
        Ok(id)
    }
}

/// Check the provider's two identifiers when a person signs in. A person
/// without a practice membership can still use the pet-parent application.
pub fn sign_in_blocked(client: &mut Client, user: &str, recipe_user: &str) -> Db<bool> {
    let ids: Vec<_> = [user, recipe_user]
        .into_iter()
        .map(|id| id.trim_matches(ecma_whitespace))
        .filter(|id| !id.is_empty())
        .collect();
    if ids.is_empty() {
        return Ok(false);
    }
    // Match JavaScript trim() on stored canonical IDs before removing Practitioner/.
    // PostgreSQL's default btrim only removes ASCII spaces.
    const TRIM: &str = "\t\n\u{b}\u{c}\r \u{a0}\u{1680}\u{2000}\u{2001}\u{2002}\u{2003}\
        \u{2004}\u{2005}\u{2006}\u{2007}\u{2008}\u{2009}\u{200a}\u{2028}\u{2029}\
        \u{202f}\u{205f}\u{3000}\u{feff}";
    let row = client.query_one(
        r#"WITH supplied(id) AS (SELECT unnest($1::text[])),
           users(id) AS (
             SELECT id FROM supplied
             UNION
             SELECT m."appUserId" FROM "auth_identities" m JOIN supplied s ON m."providerUserId"=s.id
               WHERE m.provider='supertokens'
                 AND NOT EXISTS (SELECT FROM "User" u WHERE u."userId"=s.id)
           ),
           identifiers(id) AS (
             SELECT regexp_replace(btrim(id, $2), '^Practitioner/', '') FROM users
           ),
           practices(id) AS (
             SELECT DISTINCT regexp_replace(x."organizationReference", '^Organization/', '')
             FROM "UserOrganization" x
             WHERE x.active AND x."practitionerReference" IN (
               SELECT id FROM identifiers WHERE id<>''
               UNION ALL SELECT 'Practitioner/' || id FROM identifiers WHERE id<>''
             )
           )
           SELECT EXISTS(SELECT FROM practices)
             AND NOT EXISTS(SELECT FROM practices p JOIN "Organization" o ON o.id=p.id WHERE o."isActive")
             AS disabled"#,
        &[&ids, &TRIM],
    ).map_err(|_|StorageError(FAILURE))?;
    field(&row, "disabled")
}
