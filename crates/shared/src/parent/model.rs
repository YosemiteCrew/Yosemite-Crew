use crate::companion::{AlertSummary, Date};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// An omitted property, an explicit JSON null, or a supplied value.
#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(untagged)]
pub enum Field<T> {
    #[default]
    #[serde(skip)]
    Missing,
    Null,
    Value(T),
}

impl<T> Field<T> {
    pub fn is_missing(&self) -> bool {
        matches!(self, Self::Missing)
    }

    pub fn value(&self) -> Option<&T> {
        match self {
            Self::Value(v) => Some(v),
            _ => None,
        }
    }
}

impl Field<String> {
    pub(super) fn nonempty(&self) -> Option<&str> {
        self.value().map(String::as_str).filter(|s| !s.is_empty())
    }
}

/// A malformed date serializes as null, but cannot be formatted as a FHIR day.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(untagged)]
pub enum BirthDate {
    Valid(Date),
    Invalid,
}

impl<'de> Deserialize<'de> for BirthDate {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        Ok(s.parse().map(Self::Valid).unwrap_or(Self::Invalid))
    }
}

/// Direct address conversion preserves unvalidated decimals. DTOs select numbers only.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(untagged)]
pub enum Coordinate {
    Number(f64),
    Other(serde_json::Value),
}

impl Serialize for Coordinate {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Number(n) if n.is_finite() => {
                let mut buffer = ryu_js::Buffer::new();
                let raw: &serde_json::value::RawValue =
                    serde_json::from_str(buffer.format_finite(*n))
                        .map_err(serde::ser::Error::custom)?;
                raw.serialize(serializer)
            }
            Self::Number(_) => serializer.serialize_none(),
            Self::Other(v) => v.serialize(serializer),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum CreatedFrom {
    #[default]
    Pms,
    Mobile,
    Invited,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Parent {
    #[serde(
        default,
        deserialize_with = "parent_id",
        skip_serializing_if = "Field::is_missing"
    )]
    pub id: Field<String>,
    #[serde(default, skip_serializing_if = "Field::is_missing")]
    pub first_name: Field<String>,
    #[serde(default, skip_serializing_if = "Field::is_missing")]
    pub last_name: Field<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub birth_date: Option<BirthDate>,
    #[serde(default, skip_serializing_if = "Field::is_missing")]
    pub email: Field<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub phone_number: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub address: Option<Address>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub currency: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timezone: Option<String>,
    #[serde(default, skip_serializing_if = "Field::is_missing")]
    pub linked_user_id: Field<String>,
    #[serde(default)]
    pub created_from: CreatedFrom,
    #[serde(default, skip_serializing_if = "Field::is_missing")]
    pub profile_image_url: Field<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub alerts: Option<Vec<AlertSummary>>,
    #[serde(
        default,
        deserialize_with = "optional",
        skip_serializing_if = "Option::is_none"
    )]
    pub is_profile_complete: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub created_at: Option<Date>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<Date>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Address {
    #[serde(default, skip_serializing_if = "Field::is_missing")]
    pub address_line: Field<String>,
    #[serde(default, skip_serializing_if = "Field::is_missing")]
    pub country: Field<String>,
    #[serde(default, skip_serializing_if = "Field::is_missing")]
    pub city: Field<String>,
    #[serde(default, skip_serializing_if = "Field::is_missing")]
    pub state: Field<String>,
    #[serde(default, skip_serializing_if = "Field::is_missing")]
    pub postal_code: Field<String>,
    #[serde(default, skip_serializing_if = "Field::is_missing")]
    pub latitude: Field<Coordinate>,
    #[serde(default, skip_serializing_if = "Field::is_missing")]
    pub longitude: Field<Coordinate>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FhirAddress {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<Vec<Field<String>>>,
    #[serde(default, skip_serializing_if = "Field::is_missing")]
    pub country: Field<String>,
    #[serde(default, skip_serializing_if = "Field::is_missing")]
    pub city: Field<String>,
    #[serde(default, skip_serializing_if = "Field::is_missing")]
    pub state: Field<String>,
    #[serde(default, skip_serializing_if = "Field::is_missing")]
    pub postal_code: Field<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub extension: Option<Vec<Extension>>,
}

// Ignore mismatched types where a field is selected by its runtime type.
fn optional<'de, D: Deserializer<'de>, T: Deserialize<'de>>(d: D) -> Result<Option<T>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Candidate<T> {
        Valid(T),
        Other(serde::de::IgnoredAny),
    }
    Ok(match Candidate::deserialize(d)? {
        Candidate::Valid(v) => Some(v),
        Candidate::Other(_) => None,
    })
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Extension {
    #[serde(default)]
    pub url: String,
    #[serde(
        default,
        deserialize_with = "optional",
        skip_serializing_if = "Option::is_none"
    )]
    pub value_string: Option<String>,
    #[serde(
        default,
        deserialize_with = "optional",
        skip_serializing_if = "Option::is_none"
    )]
    pub value_boolean: Option<bool>,
    #[serde(default, skip_serializing_if = "Field::is_missing")]
    pub value_decimal: Field<Coordinate>,
    #[serde(
        default,
        deserialize_with = "optional",
        skip_serializing_if = "Option::is_none"
    )]
    pub extension: Option<Vec<Extension>>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HumanName {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub r#use: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub given: Option<Vec<Option<String>>>,
    #[serde(default, skip_serializing_if = "Field::is_missing")]
    pub family: Field<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
pub struct ContactPoint {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub system: Option<String>,
    #[serde(default, skip_serializing_if = "Field::is_missing")]
    pub value: Field<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
pub struct Photo {
    #[serde(default, skip_serializing_if = "Field::is_missing")]
    pub url: Field<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RelatedPerson {
    #[serde(
        default,
        deserialize_with = "optional",
        skip_serializing_if = "Option::is_none"
    )]
    pub resource_type: Option<String>,
    #[serde(default, skip_serializing_if = "Field::is_missing")]
    pub id: Field<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<Vec<HumanName>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub telecom: Option<Vec<ContactPoint>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub address: Option<Vec<Option<FhirAddress>>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub photo: Option<Vec<Option<Photo>>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub birth_date: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub extension: Option<Vec<Extension>>,
}

pub type ParentRequestDto = RelatedPerson;
pub type ParentResponseDto = RelatedPerson;
pub type AddressRequestDto = FhirAddress;
pub type AddressResponseDto = FhirAddress;
pub type AddressDtoAttributes = Address;

// Numeric identifiers from older profiles are converted to strings on export.
fn parent_id<'de, D: Deserializer<'de>>(d: D) -> Result<Field<String>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Id {
        Text(String),
        Number(f64),
    }
    Ok(match Option::<Id>::deserialize(d)? {
        None => Field::Null,
        Some(Id::Text(s)) => Field::Value(s),
        Some(Id::Number(0.0)) => Field::Missing,
        Some(Id::Number(n)) => Field::Value(ryu_js::Buffer::new().format_finite(n).into()),
    })
}
