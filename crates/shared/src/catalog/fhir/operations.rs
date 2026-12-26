//! FHIR Parameters for catalog searches and selection resolution.
use super::integer;
use crate::catalog::calculations::CatalogItemType;
use crate::ecma_whitespace;
use serde::{Deserialize, Serialize};
use serde_json::Value;

mod response;
pub use response::{SearchResult, Selection};

pub const RESOLVE: &str = "$resolve-selection";
pub const SEARCH: &str = "$search-components";

#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolveRequest<'a> {
    pub product_item_id: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub organisation_id: Option<&'a str>,
}

#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchRequest<'a> {
    pub organisation_id: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub q: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub speciality_id: Option<&'a str>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub kinds: Vec<CatalogItemType>,
    pub include_archived: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exclude_package_id: Option<&'a str>,
    pub include_nested_breakdown: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub page: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub page_size: Option<i64>,
}

struct Parameters<'a>(&'a [Value]);

impl<'a> Parameters<'a> {
    fn new(resource: &'a Value) -> Result<Self, &'static str> {
        if resource["resourceType"] != "Parameters" {
            return Err("Invalid payload. Expected FHIR Parameters resource.");
        }
        Ok(Self(
            resource["parameter"].as_array().map_or(&[], Vec::as_slice),
        ))
    }

    fn get(&self, name: &str) -> &'a Value {
        self.0
            .iter()
            .find(|p| p["name"] == name)
            .unwrap_or(&Value::Null)
    }

    fn text(&self, name: &str) -> Option<&'a str> {
        self.get(name)["valueString"]
            .as_str()
            .map(|s| s.trim_matches(ecma_whitespace))
            .filter(|s| !s.is_empty())
    }

    fn organisation(&self) -> Option<&'a str> {
        let value = self.get("organization")["valueString"].as_str()?;
        let id = value
            .strip_prefix("Organization/")
            .unwrap_or(value)
            .trim_matches(ecma_whitespace);
        (!id.is_empty()).then_some(id)
    }

    fn kinds(&self) -> Result<Vec<CatalogItemType>, String> {
        self.text("kinds")
            .unwrap_or_default()
            .split(',')
            .map(|s| s.trim_matches(ecma_whitespace))
            .filter(|kind| !kind.is_empty())
            .map(|kind| {
                let input = serde::de::value::StrDeserializer::<serde::de::value::Error>::new(kind);
                CatalogItemType::deserialize(input)
                    .map_err(|_| format!("Unsupported catalog search kind: {kind}"))
            })
            .collect()
    }
}

pub fn resolve_request(resource: &Value) -> Result<ResolveRequest<'_>, &'static str> {
    let params = Parameters::new(resource)?;
    Ok(ResolveRequest {
        product_item_id: params
            .text("productItemId")
            .ok_or("Parameters.productItemId is required.")?,
        organisation_id: params.organisation(),
    })
}

pub fn search_request(resource: &Value) -> Result<SearchRequest<'_>, String> {
    let params = Parameters::new(resource)?;
    Ok(SearchRequest {
        organisation_id: params
            .organisation()
            .ok_or("Parameters.organization is required.")?,
        q: params.text("q"),
        speciality_id: params
            .text("specialty")
            .or_else(|| params.text("speciality")),
        kinds: params.kinds()?,
        include_archived: params.get("includeArchived")["valueBoolean"]
            .as_bool()
            .unwrap_or(false),
        exclude_package_id: params.text("excludePackageId"),
        include_nested_breakdown: params.get("includeNestedBreakdown")["valueBoolean"]
            .as_bool()
            .unwrap_or(false),
        page: integer(&params.get("page")["valueInteger"])?,
        page_size: integer(&params.get("pageSize")["valueInteger"])?,
    })
}
