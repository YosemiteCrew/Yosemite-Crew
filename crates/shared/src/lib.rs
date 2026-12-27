pub mod appointment;
pub mod catalog;
pub mod companion;
pub mod parent;
pub mod questionnaire;
pub mod rooms;
pub mod sync;

use serde::{Deserialize, Serialize};

/// Whitespace and line terminators accepted by the existing clients.
pub fn ecma_whitespace(c: char) -> bool {
    c == '\u{feff}' || (c != '\u{85}' && c.is_whitespace())
}

#[derive(Debug, PartialEq, Serialize)]
#[serde(tag = "type")]
pub enum GeoPoint {
    Point { coordinates: [f64; 2] },
}

pub fn build_geo_point(latitude: Option<f64>, longitude: Option<f64>) -> Option<GeoPoint> {
    let (lat, lon) = (latitude?, longitude?);
    (lat.is_finite() && lon.is_finite()).then_some(GeoPoint::Point {
        coordinates: [lon, lat],
    })
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub enum PaymentCollectionMethod {
    #[serde(rename = "PAYMENT_INTENT")]
    Intent,
    #[serde(rename = "PAYMENT_LINK")]
    Link,
    #[serde(rename = "PAYMENT_AT_CLINIC")]
    AtClinic,
}

pub fn resolve_payment_collection_method(
    value: Option<&str>,
) -> Result<Option<PaymentCollectionMethod>, &'static str> {
    let Some(value) = value.filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    let normalized = value.trim_matches(ecma_whitespace).to_uppercase();
    let method = PaymentCollectionMethod::deserialize(serde::de::value::StrDeserializer::<
        serde::de::value::Error,
    >::new(&normalized))
    .map_err(|_| "Invalid payment collection method.")?;
    Ok(Some(method))
}
