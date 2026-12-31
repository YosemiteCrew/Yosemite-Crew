//! Fetch client details and their address in the same snapshot.
use super::{
    Actor, Binding, BoundProfile, ProfileRead, ReadError, Record, Request, Response, Scope,
};
use postgres::{GenericClient, types::Json};
use serde::Deserialize;
use std::cell::RefCell;
use yc_shared::{companion::Date, parent::BirthDate};

macro_rules! profiles {
    ($selection:literal) => {
        concat!(
            r#"
WITH input AS (
    SELECT $1::text AS owner, $2::text AS practice, $3::text AS client, $4::text AS pattern
)
SELECT jsonb_build_object(
    'client', p.id,
    'birth_ms', (extract(epoch FROM p."birthDate") * 1000)::bigint,
    'record', jsonb_build_object(
        'id', p.id, 'firstName', p."firstName", 'lastName', p."lastName",
        'email', p.email, 'phoneNumber', p."phoneNumber", 'timezone', p.timezone,
        'profileImageUrl', p."profileImageUrl", 'isProfileComplete', p."isProfileComplete",
        'alerts', CASE WHEN i.practice IS NOT NULL THEN p.alerts END,
        'address', CASE WHEN a.id IS NOT NULL THEN jsonb_build_object(
            'addressLine', a."addressLine", 'country', a.country, 'city', a.city,
            'state', a.state, 'postalCode', a."postalCode",
            'latitude', a.latitude, 'longitude', a.longitude
        ) END
    )
)
FROM input i CROSS JOIN "Parent" p
LEFT JOIN "ParentAddress" a ON a."parentId" = p.id
WHERE (p.id = i.client OR (i.pattern IS NOT NULL AND (
    p."firstName" ILIKE i.pattern ESCAPE '\'
    OR p."lastName" ILIKE i.pattern ESCAPE '\'
    OR p.email ILIKE i.pattern ESCAPE '\'
)))
AND "#,
            $selection
        )
    };
}

const MOBILE: &str = profiles!(
    r#"p.id = (
        SELECT min(u."parentId") FROM "AuthUser" u WHERE u."providerUserId" = i.owner
        HAVING count(*) = count(u."parentId") AND count(DISTINCT u."parentId") = 1
)"#
);
const PRACTICE: &str = profiles!(
    r#"EXISTS (
        SELECT FROM "ParentPatient" l
        JOIN "PatientOrganisation" o ON o."patientId" = l."patientId"
        WHERE l."parentId" = p.id AND l.status = 'ACTIVE'
          AND o."organisationId" = i.practice AND o.status = 'ACTIVE'
)"#
);

#[derive(Deserialize)]
struct Stored {
    client: String,
    birth_ms: Option<i64>,
    record: Record,
}

struct Profiles<'a, C> {
    client: RefCell<&'a mut C>,
    actor: Option<Actor<'a>>,
}

impl<C: GenericClient> Profiles<'_, C> {
    fn lookup(
        &self,
        scope: Scope<'_>,
        id: Option<&str>,
        pattern: Option<&str>,
    ) -> Result<Vec<BoundProfile>, ReadError> {
        let (query, owner, practice) = match scope.actor() {
            Actor::Mobile { user_id } => (MOBILE, Some(user_id), None),
            Actor::Practice {
                organisation_id, ..
            } => (PRACTICE, None, Some(organisation_id)),
        };
        let rows = self
            .client
            .borrow_mut()
            .query(query, &[&owner, &practice, &id, &pattern])
            .map_err(|_| ReadError::Unavailable)?;
        rows.into_iter()
            .map(|row| {
                let Json(Stored {
                    client: parent_id,
                    mut record,
                    birth_ms,
                }) = row.try_get(0).map_err(|_| ReadError::Unavailable)?;
                record.parent.birth_date = birth_ms
                    .map(|ms| Date::from_unix_ms(ms).map_or(BirthDate::Invalid, BirthDate::Valid));
                let binding = match scope.actor() {
                    Actor::Mobile { user_id } => Binding::Mobile {
                        provider_user_id: user_id.into(),
                    },
                    Actor::Practice {
                        organisation_id, ..
                    } => Binding::Practice {
                        organisation_id: organisation_id.into(),
                        parent_link_active: true,
                        membership_active: true,
                    },
                };
                Ok(BoundProfile {
                    parent_id,
                    binding,
                    record,
                })
            })
            .collect()
    }
}

impl<C: GenericClient> ProfileRead for Profiles<'_, C> {
    fn actor(&self) -> Option<Actor<'_>> {
        self.actor
    }

    fn get(&self, scope: Scope<'_>, id: &str) -> Result<Option<BoundProfile>, ReadError> {
        self.lookup(scope, Some(id), None)
            .map(|mut rows| rows.pop())
    }

    fn search(&self, scope: Scope<'_>, pattern: &str) -> Result<Vec<BoundProfile>, ReadError> {
        self.lookup(scope, None, Some(pattern))
    }
}

/// Read from a client or an existing transaction.
pub fn read_postgres(
    client: &mut impl GenericClient,
    actor: Option<Actor<'_>>,
    request: Request<'_>,
) -> Response {
    super::read(
        &Profiles {
            client: RefCell::new(client),
            actor,
        },
        request,
    )
}
