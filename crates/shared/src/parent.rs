//! Parent profiles, FHIR RelatedPerson resources and address DTOs.
mod model;
pub use crate::companion::{AlertSummary, Severity};
use crate::companion::{Date, LocalTimeResolver};
use crate::ecma_whitespace;
pub use model::*;

pub const PARENT_ALERTS_EXTENSION_URL: &str =
    "https://yosemitecrew.com/fhir/StructureDefinition/parent-alerts";
pub const PARENT_PROFILE_COMPLETION_EXTENSION_URL: &str =
    "https://yosemitecrew.com/fhir/StructureDefinition/parent-profile-completed";
pub const PARENT_TIMEZONE_EXTENSION_URL: &str =
    "https://yosemitecrew.com/fhir/StructureDefinition/parent-timezone";
const GEO: &str = "http://hl7.org/fhir/StructureDefinition/geolocation";

impl Extension {
    fn group(url: &str, items: Vec<Self>) -> Self {
        Self {
            url: url.into(),
            extension: Some(items),
            ..Self::default()
        }
    }

    fn string(url: &str, value: &str) -> Self {
        Self {
            url: url.into(),
            value_string: Some(value.into()),
            ..Self::default()
        }
    }

    fn children(&self) -> &[Self] {
        self.extension.as_deref().unwrap_or_default()
    }

    fn child(&self, url: &str) -> Option<&Self> {
        self.children().iter().find(|e| e.url == url)
    }

    fn decimal(&self, key: &str) -> Field<Coordinate> {
        self.child(key)
            .map(|c| c.value_decimal.clone())
            .unwrap_or_default()
    }
}

fn numeric(value: &Field<Coordinate>) -> bool {
    matches!(value, Field::Value(Coordinate::Number(n)) if !n.is_nan())
}

fn address_fields(a: &Address) -> FhirAddress {
    FhirAddress {
        line: a
            .address_line
            .nonempty()
            .map(|s| vec![Field::Value(s.into())]),
        country: a.country.clone(),
        city: a.city.clone(),
        state: a.state.clone(),
        postal_code: a.postal_code.clone(),
        extension: None,
    }
}

fn geolocation(
    a: &Address,
    include: impl Fn(&Field<Coordinate>) -> bool,
) -> Option<Vec<Extension>> {
    let children: Vec<_> = [("latitude", &a.latitude), ("longitude", &a.longitude)]
        .into_iter()
        .filter(|(_, v)| include(v))
        .map(|(key, v)| Extension {
            url: key.into(),
            value_decimal: v.clone(),
            ..Extension::default()
        })
        .collect();
    (!children.is_empty()).then(|| vec![Extension::group(GEO, children)])
}

/// Embedded addresses include coordinates only when both properties are present.
pub fn to_fhir_address(a: &Address) -> FhirAddress {
    let mut result = address_fields(a);
    if !a.latitude.is_missing() && !a.longitude.is_missing() {
        result.extension = geolocation(a, |_| true);
    }
    result
}

/// Standalone responses include each numeric coordinate independently.
pub fn to_address_response_dto(a: &AddressDtoAttributes) -> AddressResponseDto {
    FhirAddress {
        extension: geolocation(a, numeric),
        ..address_fields(a)
    }
}

fn read_address(a: &FhirAddress, geo: Option<&Extension>) -> Address {
    Address {
        address_line: a
            .line
            .as_ref()
            .and_then(|v| v.first())
            .cloned()
            .unwrap_or_default(),
        country: a.country.clone(),
        city: a.city.clone(),
        state: a.state.clone(),
        postal_code: a.postal_code.clone(),
        latitude: geo.map(|g| g.decimal("latitude")).unwrap_or_default(),
        longitude: geo.map(|g| g.decimal("longitude")).unwrap_or_default(),
    }
}

/// Read the first geolocation even if one of its coordinates is absent.
pub fn from_fhir_address(a: Option<&FhirAddress>) -> Address {
    let Some(a) = a else {
        return Address::default();
    };
    let geo = a.extension.iter().flatten().find(|e| e.url == GEO);
    read_address(a, geo)
}

/// Requests use the first geolocation containing a complete numeric pair.
pub fn from_address_request_dto(a: &AddressRequestDto) -> AddressDtoAttributes {
    let geo = a.extension.iter().flatten().find(|e| {
        e.url == GEO && numeric(&e.decimal("latitude")) && numeric(&e.decimal("longitude"))
    });
    read_address(a, geo)
}

fn official_name(p: &Parent) -> Option<Vec<HumanName>> {
    let first = p.first_name.nonempty();
    let last = p.last_name.nonempty();
    let joined = [first, last]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" ");
    let text = joined.trim_matches(ecma_whitespace);
    (!text.is_empty()).then(|| {
        vec![HumanName {
            r#use: Some("official".into()),
            text: Some(text.into()),
            given: first.map(|v| vec![Some(v.into())]),
            family: last.map(|v| Field::Value(v.into())).unwrap_or_default(),
        }]
    })
}

fn alert_extension(alert: &AlertSummary) -> Extension {
    Extension::group(
        "alert",
        vec![
            Extension::string("title", &alert.title),
            Extension::string("severity", alert.severity.wire()),
        ],
    )
}

fn extensions(p: &Parent) -> Option<Vec<Extension>> {
    let mut result = Vec::new();
    if let Some(complete) = p.is_profile_complete {
        result.push(Extension {
            url: PARENT_PROFILE_COMPLETION_EXTENSION_URL.into(),
            value_boolean: Some(complete),
            ..Extension::default()
        });
    }
    if let Some(zone) = p.timezone.as_deref().filter(|s| !s.is_empty()) {
        result.push(Extension::string(PARENT_TIMEZONE_EXTENSION_URL, zone));
    }
    if let Some(alerts) = p.alerts.as_ref().filter(|v| !v.is_empty()) {
        result.push(Extension::group(
            PARENT_ALERTS_EXTENSION_URL,
            alerts.iter().map(alert_extension).collect(),
        ));
    }
    (!result.is_empty()).then_some(result)
}

pub fn to_fhir_related_person(p: &Parent) -> Result<RelatedPerson, &'static str> {
    let birth_date = match &p.birth_date {
        Some(BirthDate::Valid(d)) => Some(d.day()),
        Some(BirthDate::Invalid) => return Err("Invalid time value"),
        None => None,
    };
    let address = p.address.as_ref().map(to_fhir_address).filter(|a| {
        a.line.is_some()
            || a.extension.is_some()
            || [&a.country, &a.city, &a.state, &a.postal_code]
                .iter()
                .any(|v| v.nonempty().is_some())
    });
    let telecom = p
        .phone_number
        .as_ref()
        .filter(|s| !s.is_empty())
        .map(|phone| {
            vec![
                ContactPoint {
                    system: Some("phone".into()),
                    value: Field::Value(phone.clone()),
                },
                ContactPoint {
                    system: Some("email".into()),
                    value: p.email.clone(),
                },
            ]
        });
    Ok(RelatedPerson {
        resource_type: Some("RelatedPerson".into()),
        id: p
            .id
            .nonempty()
            .map(|s| Field::Value(s.into()))
            .unwrap_or_default(),
        name: official_name(p),
        telecom,
        address: address.map(|a| vec![Some(a)]),
        photo: p.profile_image_url.nonempty().map(|url| {
            vec![Some(Photo {
                url: Field::Value(url.into()),
            })]
        }),
        birth_date,
        extension: extensions(p),
    })
}

pub fn to_parent_response_dto(p: &Parent) -> Result<ParentResponseDto, &'static str> {
    to_fhir_related_person(p)
}

fn parse_alert(item: &Extension) -> Option<AlertSummary> {
    if item.url != "alert" {
        return None;
    }
    let title = item
        .child("title")?
        .value_string
        .as_ref()
        .filter(|s| !s.is_empty())?;
    let severity = Severity::parse(item.child("severity")?.value_string.as_deref()?)?;
    Some(AlertSummary {
        title: title.clone(),
        severity,
    })
}

pub fn from_fhir_related_person(r: &RelatedPerson) -> Parent {
    from_fhir_related_person_with_local(r, &|s| s.parse().ok())
}

/// Resolve offset-free timestamps with the caller's device timezone.
pub fn from_fhir_related_person_with_local(
    r: &RelatedPerson,
    local: &LocalTimeResolver<'_>,
) -> Parent {
    let names = r.name.as_deref().unwrap_or_default();
    let name = names
        .iter()
        .find(|n| n.r#use.as_deref() == Some("official"))
        .or_else(|| names.first());
    let first = name
        .and_then(|n| n.given.as_ref()?.first()?.clone())
        .unwrap_or_default();
    let contact = |system: &str| {
        r.telecom
            .iter()
            .flatten()
            .rev()
            .filter(|t| t.system.as_deref() == Some(system))
            .find_map(|t| t.value.nonempty().map(str::to_owned))
    };
    let address = r
        .address
        .as_ref()
        .and_then(|v| v.first()?.as_ref())
        .map(from_address_request_dto)
        .unwrap_or_default();
    let extensions = r.extension.as_deref().unwrap_or_default();
    let timezone = extensions
        .iter()
        .rev()
        .filter(|e| e.url == PARENT_TIMEZONE_EXTENSION_URL)
        .find_map(|e| e.value_string.clone());
    let alerts: Vec<_> = extensions
        .iter()
        .find(|e| e.url == PARENT_ALERTS_EXTENSION_URL)
        .into_iter()
        .flat_map(Extension::children)
        .filter_map(parse_alert)
        .collect();
    let birth_date = r.birth_date.as_deref().filter(|s| !s.is_empty()).map(|s| {
        Date::parse_with_local(s, local)
            .map(BirthDate::Valid)
            .unwrap_or(BirthDate::Invalid)
    });
    Parent {
        id: r.id.clone(),
        first_name: Field::Value(first),
        last_name: name.map(|n| n.family.clone()).unwrap_or_default(),
        email: Field::Value(contact("email").unwrap_or_default()),
        phone_number: contact("phone"),
        birth_date,
        address: Some(address),
        profile_image_url: r
            .photo
            .as_ref()
            .and_then(|v| v.first()?.as_ref())
            .map(|p| p.url.clone())
            .unwrap_or_default(),
        timezone,
        alerts: (!alerts.is_empty()).then_some(alerts),
        created_from: CreatedFrom::Pms,
        // Profile completion is output-only.
        ..Parent::default()
    }
}

pub fn from_parent_request_dto(dto: Option<&ParentRequestDto>) -> Result<Parent, &'static str> {
    from_parent_request_dto_with_local(dto, &|s| s.parse().ok())
}

pub fn from_parent_request_dto_with_local(
    dto: Option<&ParentRequestDto>,
    local: &LocalTimeResolver<'_>,
) -> Result<Parent, &'static str> {
    let r = dto
        .filter(|r| r.resource_type.as_deref() == Some("RelatedPerson"))
        .ok_or("Invalid payload. Expected FHIR RelatedPerson resource.")?;
    Ok(from_fhir_related_person_with_local(r, local))
}
