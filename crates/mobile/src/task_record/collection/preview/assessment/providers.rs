//! Services stay in directory order. One practice can offer several of them.

use super::scales::species;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use yc_shared::ecma_whitespace;

pub struct Directory<'a> {
    pub practices: &'a [Value],
    pub services: &'a [Value],
    pub photos: &'a Value,
    pub user: &'a str,
}

pub struct Provider(Value);
impl Provider {
    pub fn fields(&self) -> &Value {
        &self.0
    }
    pub fn label(&self) -> String {
        format!(
            "{}, {}",
            self.0["name"].as_str().unwrap_or_default(),
            self.0["serviceName"].as_str().unwrap_or_default()
        )
    }
    pub(super) fn matches(&self, practice: &str, service: &str) -> bool {
        self.0["businessId"] == practice && self.0["serviceId"] == service
    }
    pub(super) fn same(&self, other: &Self) -> bool {
        self.0["businessId"] == other.0["businessId"] && self.0["serviceId"] == other.0["serviceId"]
    }
}

fn description(business: &Value) -> Option<&str> {
    ["description", "openHours"]
        .into_iter()
        .filter_map(|k| business[k].as_str())
        .map(|s| s.trim_matches(ecma_whitespace))
        .find(|s| !s.is_empty())
}

impl Directory<'_> {
    pub fn needs_refresh(&self) -> bool {
        self.practices.is_empty() || self.services.is_empty()
    }

    fn provider(&self, service: &Value, name: &str, animal: &str) -> Option<Provider> {
        let specialty = service["specialty"].as_str()?;
        let title = service["name"].as_str()?;
        let lower = title.to_lowercase();
        if !specialty.to_lowercase().contains("observation")
            || !(lower.contains(name) || lower.contains(animal))
        {
            return None;
        }
        let practice = service["businessId"]
            .as_str()?
            .trim_matches(ecma_whitespace);
        let id = service["id"].as_str()?;
        if practice.is_empty() || id.is_empty() || service["businessId"] != practice {
            return None;
        }
        let mut practices = self.practices.iter().filter(|b| b["id"] == practice);
        let business = practices.next()?;
        if practices.next().is_some() {
            return None;
        }
        let mut entry = json!({
           "businessId":practice,"serviceId":id,"specialityId":service["specialityId"],
           "serviceName":title,"serviceSpecialty":specialty,"name":business["name"].as_str()?,
           "description":description(business),"fallbackImage":self.photos[practice]["photo"],
           "googlePlacesId":business["googlePlacesId"],"appointmentFee":service["basePrice"]
        });
        for (src, key) in [("address", "subtitle"), ("photo", "image")] {
            if let Some(value) = business.get(src) {
                entry[key] = value.clone()
            }
        }
        Some(Provider(entry))
    }

    pub(super) fn entries(&self, title: &str, category: &str, creator: &str) -> Vec<Provider> {
        let name = title.to_lowercase();
        let animal = species(title).unwrap_or(category).to_lowercase();
        let mut counts = BTreeMap::<_, usize>::new();
        for service in self.services {
            if let (Some(b), Some(s)) = (service["businessId"].as_str(), service["id"].as_str()) {
                *counts.entry((b, s)).or_default() += 1;
            }
        }
        let mut rows: Vec<_> = self
            .services
            .iter()
            .filter_map(|s| {
                let key = (s["businessId"].as_str()?, s["id"].as_str()?);
                if counts.get(&key) != Some(&1) {
                    return None;
                }
                self.provider(s, &name, &animal)
            })
            .collect();
        if !creator.is_empty()
            && !self.user.is_empty()
            && self.user != creator
            && rows.iter().any(|e| e.0["businessId"] == creator)
        {
            rows.retain(|e| e.0["businessId"] == creator);
        }
        rows
    }
}
