//! Tenant selection for shared and practice-specific connections.
use url::Url;
use yc_shared::ecma_whitespace;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TenantSchema(String);

fn valid_key(key: &str) -> bool {
    key.starts_with(|c: char| c.is_ascii_lowercase())
        && key
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

pub fn is_tenant_schema_name(name: &str) -> bool {
    name.len() <= 63
        && valid_key(name)
        && !name.starts_with("pg_")
        && !matches!(name, "public" | "information_schema")
}

impl TenantSchema {
    pub fn from_key(key: &str) -> Result<Self, String> {
        Self::with_prefix(key, "tenant_")
    }

    pub fn with_prefix(key: &str, prefix: &str) -> Result<Self, String> {
        let mut normalized = String::new();
        let mut separator = false;
        for c in key.trim_matches(ecma_whitespace).to_lowercase().chars() {
            if c == '-' || ecma_whitespace(c) {
                if !separator {
                    normalized.push('_');
                }
                separator = true;
            } else {
                normalized.push(c);
                separator = false;
            }
        }
        if normalized.is_empty() {
            return Err("Tenant key is required to derive a schema name.".into());
        }
        if !valid_key(&normalized) {
            return Err("Tenant key must start with a letter and contain only letters, numbers, spaces, hyphens, or underscores.".into());
        }
        let name = format!("{prefix}{normalized}");
        if !is_tenant_schema_name(&name) {
            return Err(format!(
                "Derived schema name \"{name}\" is invalid. PostgreSQL schema names must be lowercase, not reserved, and at most 63 characters."
            ));
        }
        Ok(Self(name))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Preserve the order of connection options, replacing only the first schema
/// and removing any subsequent copies, as URLSearchParams.set does.
pub fn schema_scoped_database_url(schema: &str, base: &str) -> Result<String, String> {
    if base.is_empty() {
        return Err("DATABASE_URL is required to create a tenant Prisma client.".into());
    }
    if schema != "public" && !is_tenant_schema_name(schema) {
        return Err(format!("Invalid PostgreSQL schema name \"{schema}\"."));
    }
    let mut url = Url::parse(base).map_err(|_| "Invalid URL")?;
    let mut found = false;
    let options: Vec<_> = url
        .query_pairs()
        .into_owned()
        .filter_map(|(key, value)| {
            if key != "schema" {
                return Some((key, value));
            }
            if std::mem::replace(&mut found, true) {
                return None;
            }
            Some((key, schema.to_owned()))
        })
        .collect();
    url.query_pairs_mut().clear().extend_pairs(options);
    if !found {
        url.query_pairs_mut().append_pair("schema", schema);
    }
    Ok(url.into())
}
