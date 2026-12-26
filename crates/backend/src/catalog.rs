//! Catalog package checks for search results and product changes.
pub mod persistence;
pub mod web;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use yc_shared::{catalog::ProductKind, ecma_whitespace};

const MAX_DEPTH: usize = 3;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Product {
    id: String,
    organisation_id: String,
    kind: ProductKind,
    is_active: bool,
    prices: Vec<Price>,
    package: Option<Package>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Price {
    is_default: bool,
    max_discount_percent: Option<f64>,
}

#[derive(Deserialize)]
struct Package {
    items: Vec<Child>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Child {
    child_product_item_id: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Inventory {
    id: String,
    organisation_id: String,
    status: String,
}

#[derive(Deserialize)]
#[serde(try_from = "ComponentInput")]
pub struct Component {
    child_product_item_id: String,
    discount_percent: Option<f64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ComponentInput {
    child_product_item_id: String,
    discount_percent: Option<f64>,
}

impl TryFrom<ComponentInput> for Component {
    type Error = &'static str;

    fn try_from(input: ComponentInput) -> Result<Self, Self::Error> {
        let id = input.child_product_item_id.trim_matches(ecma_whitespace);
        if id.is_empty() || id.contains('$') {
            return Err("Invalid childProductItemId.");
        }
        if input
            .discount_percent
            .is_some_and(|percent| !(0.0..=100.0).contains(&percent))
        {
            return Err("discountPercent must be between 0 and 100.");
        }
        Ok(Self {
            child_product_item_id: id.into(),
            discount_percent: input.discount_percent,
        })
    }
}

#[derive(Debug, Serialize)]
pub struct Conflict {
    pub code: &'static str,
    pub message: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    details: Option<Value>,
}

impl Conflict {
    pub fn status(&self) -> u16 {
        if self.code == "VALIDATION_ERROR" {
            400
        } else {
            409
        }
    }

    fn unavailable(id: Option<&str>) -> Self {
        Self {
            code: "PACKAGE_CHILD_UNAVAILABLE",
            message: "One or more package child items are unavailable.",
            details: id.map(|id| json!({"childProductItemId":id})),
        }
    }

    fn cycle(message: &'static str) -> Self {
        Self {
            code: "PACKAGE_HAS_CYCLE",
            message,
            details: None,
        }
    }
}

pub struct Catalog<'a> {
    products: HashMap<&'a str, &'a Product>,
    inventory: HashMap<&'a str, &'a Inventory>,
    packages: HashMap<&'a str, Vec<&'a str>>,
}

impl<'a> Catalog<'a> {
    pub fn new(organisation_id: &str, products: &'a [Product], inventory: &'a [Inventory]) -> Self {
        let products: HashMap<_, _> = products
            .iter()
            .filter(|p| p.organisation_id == organisation_id)
            .map(|p| (p.id.as_str(), p))
            .collect();
        let inventory = inventory
            .iter()
            .filter(|i| i.organisation_id == organisation_id)
            .map(|i| (i.id.as_str(), i))
            .collect();
        let packages = products
            .values()
            .filter(|p| p.kind == ProductKind::Package)
            .map(|p| {
                let children = p
                    .package
                    .iter()
                    .flat_map(|package| &package.items)
                    .filter_map(|item| item.child_product_item_id.as_deref())
                    .filter(|id| !id.is_empty())
                    .collect();
                (p.id.as_str(), children)
            })
            .collect();
        Self {
            products,
            inventory,
            packages,
        }
    }

    fn contains(&self, package: &str, target: &str) -> bool {
        let mut visited = HashSet::new();
        let mut pending = vec![package];
        while let Some(id) = pending.pop() {
            if !visited.insert(id) {
                continue;
            }
            if let Some(children) = self.packages.get(id) {
                if children.contains(&target) {
                    return true;
                }
                pending.extend(children.iter().copied());
            }
        }
        false
    }

    pub fn block_reason(&self, candidate: &str, current: Option<&str>) -> Option<&'static str> {
        let current = current.filter(|id| !id.is_empty())?;
        if !self.packages.contains_key(candidate) {
            None
        } else if candidate == current {
            Some("Current package cannot include itself.")
        } else if self.contains(candidate, current) {
            Some("Adding this package would create a cycle.")
        } else {
            None
        }
    }

    fn check_component(
        &self,
        component: &Component,
        current: Option<&str>,
    ) -> Result<(), Conflict> {
        let id = component.child_product_item_id.as_str();
        if let Some(item) = self.inventory.get(id) {
            return if item.status == "ACTIVE" {
                Ok(())
            } else {
                Err(Conflict::unavailable(Some(id)))
            };
        }
        let product = self
            .products
            .get(id)
            .filter(|p| p.is_active)
            .ok_or_else(|| Conflict::unavailable(Some(id)))?;
        if current == Some(id) {
            return Err(Conflict::cycle("Package cannot include itself."));
        }
        let limit = product
            .prices
            .iter()
            .find(|p| p.is_default)
            .or_else(|| product.prices.first())
            .and_then(|price| price.max_discount_percent)
            .unwrap_or_default();
        if component
            .discount_percent
            .is_some_and(|percent| percent > limit)
        {
            return Err(Conflict {
                code: "PACKAGE_ITEM_DISCOUNT_TOO_HIGH",
                message: "Package item discountPercent cannot exceed the child item's max discount.",
                details: Some(json!({"childProductItemId":id,"maxDiscountPercent":limit})),
            });
        }
        Ok(())
    }

    /// Check the proposed contents against the current catalog without changing stored links.
    pub fn validate_composition(
        &self,
        current: Option<&str>,
        items: &[Component],
    ) -> Result<(), Conflict> {
        if items.is_empty() {
            return Err(Conflict {
                code: "VALIDATION_ERROR",
                message: "Package products must include at least one package item.",
                details: None,
            });
        }
        if items.iter().any(|c| {
            !self
                .inventory
                .contains_key(c.child_product_item_id.as_str())
                && !self.products.contains_key(c.child_product_item_id.as_str())
        }) {
            return Err(Conflict::unavailable(None));
        }
        let current = current.filter(|id| !id.is_empty());
        for item in items {
            self.check_component(item, current)?;
        }
        let mut level: HashSet<_> = items
            .iter()
            .map(|item| item.child_product_item_id.as_str())
            .filter(|id| self.packages.contains_key(id))
            .collect();
        if current.is_some_and(|id| level.iter().any(|child| self.contains(child, id))) {
            return Err(Conflict::cycle("Package composition would create a cycle."));
        }
        // A new package also consumes one level. For edits, include the longest
        // path from a containing package before counting the proposed children.
        let depth = self.root_depth(current);
        for _ in depth..MAX_DEPTH {
            level = level
                .iter()
                .flat_map(|id| self.packages[id].iter().copied())
                .filter(|id| self.packages.contains_key(id))
                .collect();
        }
        if depth > MAX_DEPTH || !level.is_empty() {
            return Err(Conflict {
                details: Some(json!({"maxDepth":MAX_DEPTH})),
                ..Conflict::cycle("Package nesting depth cannot exceed 3.")
            });
        }
        Ok(())
    }

    fn root_depth(&self, current: Option<&str>) -> usize {
        let Some(current) = current else {
            return 1;
        };
        let mut level = HashSet::from([current]);
        for depth in 1..=MAX_DEPTH {
            level = self
                .packages
                .iter()
                .filter(|(_, children)| children.iter().any(|id| level.contains(id)))
                .map(|(&id, _)| id)
                .collect();
            if level.is_empty() {
                return depth;
            }
        }
        MAX_DEPTH + 1
    }
}
