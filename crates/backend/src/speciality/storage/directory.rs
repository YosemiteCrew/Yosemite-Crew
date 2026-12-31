//! Read a practice's speciality catalogue and product counts in one snapshot.
use super::{COLUMNS, database, decode};
use crate::speciality::{Directory, Error, Filter, Result, Summary, clean, err, scoped};
use postgres::{GenericClient, types::Json};
use serde::Deserialize;
use std::cmp::Ordering;

/// The calling request supplies the practice and its locale's name comparison.
pub struct Specialities<'a, C, F> {
    pub client: &'a mut C,
    pub practice: &'a str,
    pub compare: F,
}

#[derive(Deserialize)]
struct Product(bool, bool, String);

fn required<'a>(input: &'a str, field: &str) -> Result<&'a str> {
    let value = clean(input);
    if value.is_empty() {
        return Err(err(400, format!("{field} is required.")));
    }
    if value.contains('$') {
        return Err(err(400, format!("Invalid {field}.")));
    }
    Ok(value)
}

fn summary(row: postgres::Row, search: &str) -> Result<Option<Summary>> {
    let active = row.try_get("isActive").map_err(database)?;
    let Json(products): Json<Vec<Product>> = row.try_get("products").map_err(database)?;
    let row = decode(row)?;
    let mut fields = row.data.fields;
    let mut found = search.is_empty()
        || format!(
            "{} {}",
            fields.name,
            fields.head_name.as_deref().unwrap_or_default()
        )
        .to_lowercase()
        .contains(search);
    let mut counts = [[0u32; 2]; 2];
    for Product(package, current, text) in products {
        found = found || text.to_lowercase().contains(search);
        counts[usize::from(package)][usize::from(current)] += 1;
    }
    if !found {
        return Ok(None);
    }
    let mut members = fields.team_member_ids.take().unwrap_or_default();
    members.extend(
        fields
            .head_user_id
            .iter()
            .filter(|id| !id.is_empty())
            .cloned(),
    );
    let mut seen = std::collections::HashSet::new();
    members.retain(|id| seen.insert(id.clone()));
    fields.team_member_ids = Some(members);
    let [
        [archived_services, active_services],
        [archived_packages, active_packages],
    ] = counts;
    Ok(Some(Summary {
        id: row.id,
        organisation: row.organisation,
        fields,
        active,
        active_services,
        archived_services,
        active_packages,
        archived_packages,
        created: row.data.created.ok_or(Error::Unexpected)?,
        updated: row.data.updated.ok_or(Error::Unexpected)?,
    }))
}

impl<C: GenericClient, F> Specialities<'_, C, F> {
    fn load(
        &mut self,
        org: &str,
        id: Option<&str>,
        active: Option<bool>,
        search: &str,
    ) -> Result<Vec<Summary>> {
        let org = required(org, "organisationId")?;
        scoped(self.practice, org)?;
        // Detail and archive views include archived products. An active listing
        // omits them from both the search terms and the displayed totals.
        let query = format!(
            r#"
            SELECT {COLUMNS}, "isActive", (
              SELECT coalesce(jsonb_agg(jsonb_build_array(p.kind='PACKAGE',p."isActive",
                CASE WHEN $4 THEN p.name || ' ' || coalesce(p.code,'') || ' ' || coalesce(p.description,'')
                     ELSE '' END)), '[]'::jsonb)
              FROM "ProductItem" p WHERE p."organisationId"=s."organisationId"
                AND p."specialityId"=s.id AND ($3 IS NOT TRUE OR p."isActive")
            ) AS products
            FROM "Speciality" s WHERE s."organisationId"=$1
              AND ($2::text IS NULL OR s.id=$2)
              AND ($3::boolean IS NULL OR s."isActive"=$3)"#
        );
        self.client
            .query(&query, &[&org, &id, &active, &!search.is_empty()])
            .map_err(database)?
            .into_iter()
            .filter_map(|row| summary(row, search).transpose())
            .collect()
    }
}

impl<C: GenericClient, F: Fn(&str, &str) -> Ordering> Directory for Specialities<'_, C, F> {
    fn summary(&mut self, org: &str, id: &str) -> Result<Summary> {
        let id = required(id, "specialityId")?;
        self.load(org, Some(id), None, "")?
            .pop()
            .ok_or_else(|| Error::Catalog {
                status: 404,
                message: "Speciality not found.".into(),
                code: Some("NOT_FOUND".into()),
                details: None,
            })
    }

    fn list(&mut self, org: &str, filter: Filter<'_>) -> Result<Vec<Summary>> {
        let name = clean(filter.search.unwrap_or_default()).to_lowercase();
        let active = filter.status != Some("ARCHIVED");
        let mut rows = self.load(org, None, Some(active), &name)?;
        rows.sort_by(|a, b| (self.compare)(&a.fields.name, &b.fields.name));
        let page = filter.page.filter(|&x| x > 0.).unwrap_or(1.);
        let size = filter.page_size.filter(|&x| x > 0.).unwrap_or(50.);
        let start = (page - 1.) * size;
        let end = (start + size) as usize;
        rows.truncate(end);
        Ok(rows.into_iter().skip(start as usize).collect())
    }
}
