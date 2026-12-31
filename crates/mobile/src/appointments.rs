//! Business details, distances and clinic markers for appointment maps.
use std::collections::HashMap;

#[derive(Debug, Default, PartialEq, Clone, Copy)]
pub struct BusinessCoordinates {
    pub lat: Option<f64>,
    pub lng: Option<f64>,
}

/// The caller retains ownership of the complete record, including custom fields.
#[derive(Debug, Default, PartialEq)]
pub struct Business<M = ()> {
    pub coordinates: BusinessCoordinates,
    pub google_places_id: Option<String>,
    pub name: Option<String>,
    pub address: Option<String>,
    pub metadata: M,
}

#[derive(Debug, Default)]
pub struct Appointment {
    pub business_id: String,
    pub business_coordinates: BusinessCoordinates,
    pub business_google_places_id: Option<String>,
    pub organisation_name: Option<String>,
    pub organisation_address: Option<String>,
}

pub fn get_business_coordinates<M>(
    appointment: &Appointment,
    businesses: &HashMap<String, Business<M>>,
) -> BusinessCoordinates {
    let business = businesses.get(&appointment.business_id);
    let fallback = appointment.business_coordinates;
    BusinessCoordinates {
        lat: business.and_then(|b| b.coordinates.lat).or(fallback.lat),
        lng: business.and_then(|b| b.coordinates.lng).or(fallback.lng),
    }
}

#[derive(Debug)]
pub struct BusinessData<'a, M = ()> {
    pub google_places_id: Option<&'a str>,
    pub business_name: &'a str,
    pub business_address: &'a str,
    pub biz: Option<&'a Business<M>>,
}

/// Empty place IDs are valid. Empty display fields use the appointment details.
pub fn extract_business_data<'a, M>(
    appointment: &'a Appointment,
    businesses: &'a HashMap<String, Business<M>>,
) -> BusinessData<'a, M> {
    let biz = businesses.get(&appointment.business_id);
    BusinessData {
        google_places_id: biz
            .and_then(|b| b.google_places_id.as_deref())
            .or(appointment.business_google_places_id.as_deref()),
        business_name: biz
            .and_then(|b| b.name.as_deref())
            .filter(|s| !s.is_empty())
            .or(appointment.organisation_name.as_deref())
            .unwrap_or_default(),
        business_address: biz
            .and_then(|b| b.address.as_deref())
            .filter(|s| !s.is_empty())
            .or(appointment.organisation_address.as_deref())
            .unwrap_or_default(),
        biz,
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Coords {
    pub lat: f64,
    pub lng: f64,
}

/// Great-circle distance between two points given in degrees.
pub fn calculate_distance_km(from: Coords, to: Coords) -> f64 {
    const EARTH_RADIUS_KM: f64 = 6371.0;
    let d_lat = (to.lat - from.lat).to_radians();
    let d_lng = (to.lng - from.lng).to_radians();
    let a = (d_lat / 2.0).sin().powi(2)
        + from.lat.to_radians().cos() * to.lat.to_radians().cos() * (d_lng / 2.0).sin().powi(2);
    EARTH_RADIUS_KM * (2.0 * a.sqrt().atan2((1.0 - a).sqrt()))
}

pub fn km_to_mi(km: f64) -> f64 {
    km * 0.621371
}

pub fn mi_to_km(mi: f64) -> f64 {
    mi * 1.60934
}

#[derive(Debug, PartialEq)]
pub enum MapItem<'a, M = ()> {
    Clinic(&'a Business<M>),
    Cluster {
        id: String,
        lat: f64,
        lng: f64,
        count: usize,
    },
}

fn cell_index(value: f64) -> String {
    match value.floor() {
        0.0 => "0".into(),
        f64::INFINITY => "Infinity".into(),
        f64::NEG_INFINITY => "-Infinity".into(),
        n if n.abs() >= 1e21 => format!("{n:e}").replace('e', "e+"),
        n => n.to_string(),
    }
}

/// Emit cells in order of first appearance. Incomplete locations are skipped
/// only when grouping is active.
pub fn cluster_clinics<M>(clinics: &[Business<M>], latitude_delta: f64) -> Vec<MapItem<'_, M>> {
    const CLUSTER_THRESHOLD: f64 = 0.08;
    const GRID_DIVISIONS: f64 = 5.0;
    if latitude_delta < CLUSTER_THRESHOLD || clinics.len() < 2 {
        return clinics.iter().map(MapItem::Clinic).collect();
    }

    let size = latitude_delta / GRID_DIVISIONS;
    let mut indices = HashMap::new();
    let mut cells = Vec::new();
    for clinic in clinics {
        let BusinessCoordinates {
            lat: Some(lat),
            lng: Some(lng),
        } = clinic.coordinates
        else {
            continue;
        };
        let row = cell_index(lat / size);
        let col = cell_index(lng / size);
        let index = *indices.entry((row, col)).or_insert_with_key(|(row, col)| {
            cells.push((clinic, format!("cluster_{row}:{col}"), 0.0, 0.0, 0usize));
            cells.len() - 1
        });
        let (_, _, sum_lat, sum_lng, count) = &mut cells[index];
        *sum_lat += lat;
        *sum_lng += lng;
        *count += 1;
    }
    cells
        .into_iter()
        .map(|(first, id, lat, lng, count)| {
            if count == 1 {
                MapItem::Clinic(first)
            } else {
                MapItem::Cluster {
                    id,
                    lat: lat / count as f64,
                    lng: lng / count as f64,
                    count,
                }
            }
        })
        .collect()
}
