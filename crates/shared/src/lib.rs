pub mod appointment;
pub mod catalog;
pub mod companion;
pub mod form_response;
pub mod parent;
pub mod questionnaire;
pub mod rooms;
pub mod speciality;
pub mod sync;
pub mod task_schedule;

use serde::{Deserialize, Serialize};

/// Whitespace and line terminators accepted by the existing clients.
pub fn ecma_whitespace(c: char) -> bool {
    c == '\u{feff}' || (c != '\u{85}' && c.is_whitespace())
}

// Keep the leading 53 significant bits and round once, using the next bit
// and the entire remaining tail to distinguish ties from larger remainders.
fn radix_number(digits: &str, width: u32) -> Option<f64> {
    if digits.is_empty() {
        return None;
    }
    let mut leading = 0_u64;
    let mut bits = 0_u32;
    let mut guard = false;
    let mut sticky = false;
    for ch in digits.chars() {
        let digit = ch.to_digit(1 << width)?;
        for shift in (0..width).rev() {
            let bit = (digit >> shift) & 1;
            if bits == 0 && bit == 0 {
                continue;
            }
            bits = bits.saturating_add(1);
            match bits {
                1..=53 => leading = (leading << 1) | u64::from(bit),
                54 => guard = bit != 0,
                _ => sticky |= bit != 0,
            }
        }
    }
    // Validate even digits beyond the overflow point.
    if bits > 1024 {
        return Some(f64::INFINITY);
    }
    if guard && (sticky || leading & 1 != 0) {
        leading += 1;
    }
    Some(leading as f64 * 2.0_f64.powi(bits.saturating_sub(53) as i32))
}

/// Parse the numeric strings accepted by the existing form clients.
/// Empty text is zero and invalid text has no numeric representation.
pub fn ecma_number(raw: &str) -> Option<f64> {
    let value = raw.trim_matches(crate::ecma_whitespace);
    match value.as_bytes() {
        [] => Some(0.0),
        [b'0', b'b' | b'B', ..] => radix_number(&value[2..], 1),
        [b'0', b'o' | b'O', ..] => radix_number(&value[2..], 3),
        [b'0', b'x' | b'X', ..] => radix_number(&value[2..], 4),
        _ => match value {
            "Infinity" | "+Infinity" => Some(f64::INFINITY),
            "-Infinity" => Some(f64::NEG_INFINITY),
            _ if value.bytes().all(|b| b"0123456789+-.eE".contains(&b)) => value.parse().ok(),
            _ => None,
        },
    }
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
