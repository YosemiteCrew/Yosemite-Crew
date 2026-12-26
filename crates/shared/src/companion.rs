//! Conversions between companion profiles and the supported FHIR Patient fields.
mod date;
mod model;
use crate::ecma_whitespace;
pub use date::Date;
pub use model::*;

const SPECIES: &str = "http://hl7.org/fhir/animal-species";
const STATUS: &str = "http://hl7.org/fhir/animal-genderstatus";
const CHIP: &str = "http://example.org/fhir/Identifier/microchip";
const PASSPORT: &str = "http://example.org/fhir/Identifier/passport";
const PREFIX: &str = "https://yosemitecrew.com/fhir/StructureDefinition/companion-";

fn present(value: &str) -> Option<String> {
    (!value.is_empty()).then(|| value.to_owned())
}

fn nonempty<T>(v: Vec<T>) -> Option<Vec<T>> {
    (!v.is_empty()).then_some(v)
}

fn concept(display: &str, code: Option<(&str, &str)>) -> Concept {
    Concept {
        text: Some(display.into()),
        coding: code.map(|(system, code)| {
            vec![Coding {
                system: Some(system.into()),
                code: Some(code.into()),
                display: Some(display.into()),
            }]
        }),
    }
}

impl Extension {
    fn new(url: &str) -> Self {
        Self {
            url: Some(url.into()),
            ..Self::default()
        }
    }
    fn string(url: &str, s: &str) -> Self {
        Self {
            value_string: Some(s.into()),
            ..Self::new(url)
        }
    }
    fn group(url: &str, items: Vec<Self>) -> Self {
        Self {
            extension: Some(items),
            ..Self::new(url)
        }
    }
}

fn strings(fields: &[(&str, &Option<String>)]) -> Vec<Extension> {
    fields
        .iter()
        .filter_map(|(url, v)| {
            Some(Extension::string(
                url,
                v.as_deref().filter(|s| !s.is_empty())?,
            ))
        })
        .collect()
}

fn extensions(c: &Companion) -> Vec<Extension> {
    let codes = [
        ("species-code", &c.species_code),
        ("breed-code", &c.breed_code),
    ];
    let mut list = strings(&codes);
    if let Some(weight) = c.current_weight {
        list.push(Extension {
            value_decimal: Some(weight),
            ..Extension::new("weight")
        });
    }
    list.extend(strings(&[
        ("colour", &c.colour),
        ("allergy", &c.allergy),
        ("blood-group", &c.blood_group),
        ("age-when-neutered", &c.age_when_neutered),
        ("country-of-origin", &c.country_of_origin),
    ]));
    if let Some(source) = c.source {
        list.push(Extension::string("source", source.wire()));
    }
    // Both positions are part of the serialized extension sequence.
    list.extend(strings(&codes));
    if let Some(a) = &c.physical_attribute {
        let items = strings(&[
            ("coatType", &a.coat_type),
            ("coatColour", &a.coat_colour),
            ("eyeColour", &a.eye_colour),
            ("height", &a.height),
            ("weight", &a.weight),
            ("markings", &a.markings),
            ("build", &a.build),
        ]);
        if !items.is_empty() {
            list.push(Extension::group("physical-attributes", items));
        }
    }
    if let Some(info) = &c.breeding_info {
        let mut parents = vec![];
        for (url, parent) in [("sire", &info.sire), ("dam", &info.dam)] {
            let Some(p) = parent else { continue };
            let mut items = strings(&[
                ("name", &p.name),
                ("registrationNumber", &p.registration_number),
                ("breed", &p.breed),
                ("microchipNumber", &p.microchip_number),
                ("ownerBreederName", &p.owner_breeder_name),
            ]);
            if let Some(date) = &p.date_of_birth {
                items.push(Extension {
                    value_date: Some(date.day()),
                    ..Extension::new("dateOfBirth")
                });
            }
            if !items.is_empty() {
                parents.push(Extension::group(url, items));
            }
        }
        if !parents.is_empty() {
            list.push(Extension::group("breeding-info", parents));
        }
    }
    for r in c.medical_records.as_deref().unwrap_or_default() {
        if r.file_url.is_empty() || r.file_name.is_empty() {
            continue;
        }
        list.push(Extension::group(
            "medical-record",
            vec![
                Extension {
                    value_url: Some(r.file_url.clone()),
                    ..Extension::new("fileUrl")
                },
                Extension::string("fileName", &r.file_name),
                Extension {
                    value_date_time: Some(r.uploaded_at.as_iso().into()),
                    ..Extension::new("uploadedAt")
                },
            ],
        ));
    }
    if c.is_insured || c.insurance.is_some() {
        let mut items = vec![Extension {
            value_boolean: Some(c.is_insured),
            ..Extension::new("isInsured")
        }];
        if let Some(i) = &c.insurance {
            items.extend(strings(&[
                ("companyName", &i.company_name),
                ("policyNumber", &i.policy_number),
            ]));
        }
        list.push(Extension::group("insurance", items));
    }
    if let Some(value) = c.is_profile_complete {
        list.push(Extension {
            value_boolean: Some(value),
            ..Extension::new("profile-complete")
        });
    }
    if let Some(alerts) = c.alerts.as_ref().filter(|v| !v.is_empty()) {
        list.push(Extension::group(
            "alerts",
            alerts
                .iter()
                .map(|a| {
                    Extension::group(
                        "alert",
                        vec![
                            Extension::string("title", &a.title),
                            Extension::string("severity", a.severity.wire()),
                        ],
                    )
                })
                .collect(),
        ));
    }
    for item in &mut list {
        if let Some(url) = &mut item.url {
            url.insert_str(0, PREFIX);
        }
    }
    list
}

/// Encode a profile, retaining the order of identifiers, records and alerts.
pub fn to_fhir_companion(c: &Companion) -> Patient {
    let species = match c.r#type {
        CompanionType::Dog => concept("Dog", Some((SPECIES, "canislf"))),
        CompanionType::Cat => concept("Cat", Some((SPECIES, "feliscat"))),
        CompanionType::Horse => concept("Horse", Some((SPECIES, "equuscab"))),
        CompanionType::Other => concept("Other", None),
    };
    let identifier = [(CHIP, &c.microchip_number), (PASSPORT, &c.passport_number)]
        .into_iter()
        .filter_map(|(system, v)| {
            Some(Identifier {
                system: Some(system.into()),
                value: Some(present(v.as_deref()?)?),
            })
        })
        .collect();
    Patient {
        resource_type: Some("Patient".into()),
        id: c.id.clone(),
        active: match c.status {
            Some(RecordStatus::Active) => Some(true),
            Some(RecordStatus::Archived) => Some(false),
            _ => None,
        },
        name: present(&c.name).map(|name| {
            vec![HumanName {
                text: Some(name),
                given: None,
                family: None,
            }]
        }),
        gender: Some(
            match c.gender {
                Gender::Male => "male",
                Gender::Female => "female",
                Gender::Unknown => "unknown",
            }
            .into(),
        ),
        birth_date: Some(c.date_of_birth.day()),
        photo: c
            .photo_url
            .as_deref()
            .and_then(present)
            .map(|url| vec![Photo { url: Some(url) }]),
        identifier: nonempty(identifier),
        extension: nonempty(extensions(c)),
        animal: Some(Animal {
            species: Some(species),
            breed: (!c.breed.is_empty()).then(|| concept(&c.breed, None)),
            gender_status: c.isneutered.map(|n| {
                if n {
                    concept("Neutered", Some((STATUS, "neutered")))
                } else {
                    concept("Intact", Some((STATUS, "intact")))
                }
            }),
        }),
        meta: c.updated_at.as_ref().map(|d| Meta {
            last_updated: Some(d.as_iso().into()),
        }),
    }
}

pub fn to_companion_response_dto(c: &Companion) -> CompanionResponseDto {
    to_fhir_companion(c)
}

fn trim(s: &str) -> Option<String> {
    present(s.trim_matches(ecma_whitespace))
}

fn name(n: &HumanName) -> Option<String> {
    n.text
        .as_deref()
        .and_then(trim)
        .or_else(|| n.given.as_ref()?.iter().find(|s| !s.is_empty()).cloned())
        .or_else(|| trim(n.family.as_deref()?))
}

fn species(c: &Concept) -> Option<CompanionType> {
    for item in c.coding.as_deref().unwrap_or_default() {
        if item.system.as_deref() == Some(SPECIES) {
            match item.code.as_deref() {
                Some("canislf") => return Some(CompanionType::Dog),
                Some("feliscat") => return Some(CompanionType::Cat),
                Some("equuscab") => return Some(CompanionType::Horse),
                _ => {}
            }
        }
    }
    match c
        .text
        .as_deref()?
        .trim_matches(ecma_whitespace)
        .to_ascii_lowercase()
        .as_str()
    {
        "dog" => Some(CompanionType::Dog),
        "cat" => Some(CompanionType::Cat),
        "horse" => Some(CompanionType::Horse),
        _ => None,
    }
}

fn breed(c: &Concept) -> Option<String> {
    c.coding
        .as_deref()
        .unwrap_or_default()
        .iter()
        .find_map(|i| i.display.as_deref())
        .and_then(present)
        .or_else(|| trim(c.text.as_deref()?))
}

fn neutered(c: &Concept) -> Option<bool> {
    let code = c
        .coding
        .as_deref()
        .unwrap_or_default()
        .iter()
        .filter(|i| i.system.as_deref() == Some(STATUS))
        .find_map(|i| i.code.as_deref().filter(|v| !v.is_empty()))
        .or_else(|| Some(c.text.as_deref()?.trim_matches(ecma_whitespace)))?;
    match code.to_ascii_lowercase().as_str() {
        "neutered" => Some(true),
        "intact" => Some(false),
        _ => None,
    }
}

/// Resolve an offset-free timestamp with the device's timezone and daylight
/// saving policy. Return the resulting UTC instant, or None for invalid input.
pub type LocalTimeResolver<'a> = dyn Fn(&str) -> Option<Date> + 'a;

fn utc(value: &str) -> Option<Date> {
    value.parse().ok()
}

fn date(value: &Option<String>, local: &LocalTimeResolver<'_>) -> Option<Date> {
    let value = value.as_deref()?;
    Date::parse_with_local(value, local)
}

#[derive(Clone, Copy)]
struct Fields<'a>(&'a [Extension]);
impl<'a> Fields<'a> {
    fn first(self, key: &str) -> Option<&'a Extension> {
        self.0.iter().find(|e| e.url.as_deref() == Some(key))
    }
    fn text(self, key: &str) -> Option<String> {
        self.first(key)?.value_string.clone()
    }
    fn group(self, key: &str) -> Self {
        Self(
            self.first(key)
                .and_then(|e| e.extension.as_deref())
                .unwrap_or_default(),
        )
    }
    fn physical(self) -> Option<PhysicalAttribute> {
        let a = PhysicalAttribute {
            coat_type: self.text("coatType"),
            coat_colour: self.text("coatColour"),
            eye_colour: self.text("eyeColour"),
            height: self.text("height"),
            weight: self.text("weight"),
            markings: self.text("markings"),
            build: self.text("build"),
        };
        [
            &a.coat_type,
            &a.coat_colour,
            &a.eye_colour,
            &a.height,
            &a.weight,
            &a.markings,
            &a.build,
        ]
        .iter()
        .any(|v| v.is_some())
        .then_some(a)
    }
    fn parent(self, local: &LocalTimeResolver<'_>) -> Option<BreedingParent> {
        let p = BreedingParent {
            name: self.text("name"),
            registration_number: self.text("registrationNumber"),
            breed: self.text("breed"),
            microchip_number: self.text("microchipNumber"),
            owner_breeder_name: self.text("ownerBreederName"),
            date_of_birth: self
                .first("dateOfBirth")
                .and_then(|e| date(&e.value_date, local)),
        };
        (p.date_of_birth.is_some()
            || [
                &p.name,
                &p.registration_number,
                &p.breed,
                &p.microchip_number,
                &p.owner_breeder_name,
            ]
            .iter()
            .any(|v| v.is_some()))
        .then_some(p)
    }
    fn breeding(self, local: &LocalTimeResolver<'_>) -> Option<BreedingInfo> {
        let sire = self.group("sire").parent(local);
        let dam = self.group("dam").parent(local);
        (sire.is_some() || dam.is_some()).then_some(BreedingInfo { sire, dam })
    }
    fn record(self, local: &LocalTimeResolver<'_>) -> Option<MedicalRecord> {
        let url = self.first("fileUrl")?;
        Some(MedicalRecord {
            file_url: present(url.value_url.as_ref().or(url.value_uri.as_ref())?)?,
            file_name: present(&self.text("fileName")?)?,
            uploaded_at: date(&self.first("uploadedAt")?.value_date_time, local)?,
        })
    }
    fn alerts(self) -> Option<Vec<AlertSummary>> {
        nonempty(
            self.0
                .iter()
                .filter(|e| e.url.as_deref() == Some("alert"))
                .filter_map(|e| {
                    let fields = Fields(e.extension.as_deref()?);
                    Some(AlertSummary {
                        title: present(&fields.text("title")?)?,
                        severity: Severity::parse(&fields.text("severity")?)?,
                    })
                })
                .collect(),
        )
    }
    fn insurance(self) -> (bool, Option<InsuranceDetails>) {
        let is_insured = self
            .first("isInsured")
            .and_then(|e| e.value_boolean)
            .unwrap_or_default();
        let company_name = self.text("companyName");
        let policy_number = self.text("policyNumber");
        let details = company_name.as_ref().is_some_and(|s| !s.is_empty())
            || policy_number.as_ref().is_some_and(|s| !s.is_empty());
        (
            is_insured,
            details.then_some(InsuranceDetails {
                is_insured,
                company_name,
                policy_number,
            }),
        )
    }
}

/// Decode a Patient after resource validation. Breed, birth date and name are required.
/// Profile completion is output-only.
pub fn from_fhir_companion(p: &Patient) -> Result<Companion, &'static str> {
    from_fhir_companion_with_local(p, &utc)
}

/// Decode a Patient using the device's timezone for timestamps without offsets.
/// Date-only values and instants with explicit offsets always use UTC normalization.
pub fn from_fhir_companion_with_local(
    p: &Patient,
    local: &LocalTimeResolver<'_>,
) -> Result<Companion, &'static str> {
    let animal = p.animal.as_ref();
    let breed = animal
        .and_then(|a| a.breed.as_ref())
        .and_then(breed)
        .ok_or("Cannot convert FHIR Patient to Companion: missing animal.breed.text")?;
    let date_of_birth = date(&p.birth_date, local)
        .ok_or("Cannot convert FHIR Patient to Companion: missing birthDate")?;
    let name = p
        .name
        .as_ref()
        .and_then(|v| v.first())
        .and_then(name)
        .ok_or("Cannot convert FHIR Patient to Companion: missing name")?;
    let identifier = |system: &str| {
        present(
            p.identifier
                .as_ref()?
                .iter()
                .find(|i| i.system.as_deref() == Some(system))?
                .value
                .as_deref()?,
        )
    };
    let fields = Fields(p.extension.as_deref().unwrap_or_default());
    let matching = |key: &str| {
        let url = format!("{PREFIX}{key}");
        fields
            .0
            .iter()
            .filter(move |e| e.url.as_ref() == Some(&url))
    };
    let text = |key: &str| matching(key).find_map(|e| e.value_string.clone());
    let group = |key: &str| fields.group(&format!("{PREFIX}{key}"));
    let (is_insured, insurance) = group("insurance").insurance();
    Ok(Companion {
        id: p.id.clone(),
        name,
        breed,
        date_of_birth,
        r#type: animal
            .and_then(|a| a.species.as_ref())
            .and_then(species)
            .unwrap_or(CompanionType::Other),
        gender: match p.gender.as_deref() {
            Some("male") => Gender::Male,
            Some("female") => Gender::Female,
            _ => Gender::Unknown,
        },
        photo_url: p
            .photo
            .as_ref()
            .and_then(|v| v.iter().find_map(|i| i.url.clone())),
        species_code: text("species-code"),
        breed_code: text("breed-code"),
        current_weight: matching("weight").find_map(|e| e.value_decimal),
        colour: text("colour"),
        allergy: text("allergy").as_deref().and_then(trim),
        blood_group: text("blood-group"),
        isneutered: animal
            .and_then(|a| a.gender_status.as_ref())
            .and_then(neutered),
        age_when_neutered: text("age-when-neutered"),
        microchip_number: identifier(CHIP),
        passport_number: identifier(PASSPORT),
        is_insured,
        insurance,
        country_of_origin: text("country-of-origin"),
        source: text("source").as_deref().and_then(SourceType::parse),
        physical_attribute: group("physical-attributes").physical(),
        breeding_info: group("breeding-info").breeding(local),
        medical_records: nonempty(
            matching("medical-record")
                .filter_map(|e| Fields(e.extension.as_deref()?).record(local))
                .collect(),
        ),
        alerts: group("alerts").alerts(),
        status: p.active.map(|active| {
            if active {
                RecordStatus::Active
            } else {
                RecordStatus::Archived
            }
        }),
        created_at: None,
        is_profile_complete: None,
        updated_at: p.meta.as_ref().and_then(|m| date(&m.last_updated, local)),
    })
}

/// The request boundary also rejects a missing resource or incorrect resource type.
pub fn from_companion_request_dto(
    dto: Option<&CompanionRequestDto>,
) -> Result<Companion, &'static str> {
    from_companion_request_dto_with_local(dto, &utc)
}

/// Validate a request and resolve offset-free timestamps on the caller's device.
pub fn from_companion_request_dto_with_local(
    dto: Option<&CompanionRequestDto>,
    local: &LocalTimeResolver<'_>,
) -> Result<Companion, &'static str> {
    let p = dto
        .filter(|p| p.resource_type.as_deref() == Some("Patient"))
        .ok_or("Invalid payload. Expected FHIR Patient resource.")?;
    from_fhir_companion_with_local(p, local)
}
