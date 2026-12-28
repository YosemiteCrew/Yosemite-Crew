//! People and note fields shared by the task forms.

use super::{Effects, Screen, Stop, Value, json};
use std::collections::{BTreeMap, BTreeSet};
use yc_shared::ecma_whitespace;

#[derive(Default)]
pub struct Person<'a> {
    pub first_name: Option<&'a str>,
    pub last_name: Option<&'a str>,
    pub email: Option<&'a str>,
    /// Image reference already resolved by the host.
    pub avatar: Option<&'a str>,
}

pub struct CoParent<'a> {
    pub companion: &'a str,
    pub status: &'a str,
    pub role: &'a str,
    pub tasks: Option<bool>,
    pub parent: Option<&'a str>,
    pub id: Option<&'a str>,
    pub user: Option<&'a str>,
    pub person: Person<'a>,
}

fn present(text: Option<&str>) -> Option<&str> {
    text.filter(|s| !s.is_empty())
}

impl Person<'_> {
    fn label(&self, me: bool) -> String {
        if me {
            return present(self.first_name)
                .or_else(|| present(self.email))
                .unwrap_or("You")
                .into();
        }
        let full = format!(
            "{} {}",
            self.first_name.unwrap_or_default(),
            self.last_name.unwrap_or_default()
        );
        present(Some(full.trim_matches(ecma_whitespace)))
            .or_else(|| present(self.email))
            .unwrap_or("Co-parent")
            .into()
    }
}

#[derive(Default)]
pub(super) struct People {
    items: Vec<Value>,
    names: BTreeMap<String, String>,
}

impl People {
    fn list(
        companion: &str,
        me: Option<&str>,
        person: &Person<'_>,
        contacts: &[CoParent<'_>],
    ) -> Self {
        let mut result = Self::default();
        let mut seen = BTreeSet::new();
        let mut add = |id: &str, name: &str, photo: Option<&str>| {
            if seen.insert(id.to_owned()) {
                let mut item = json!({"id":id,"label":name});
                if let Some(value) = present(photo) {
                    item["avatar"] = json!(value);
                }
                result.items.push(item);
            }
        };
        if let Some(id) = present(me) {
            let name = person.label(true);
            add(id, &name, person.avatar);
            result.names.insert(id.to_owned(), name);
        }
        for contact in contacts
            .iter()
            .filter(|c| c.companion == companion && c.status.eq_ignore_ascii_case("accepted"))
        {
            let name = contact.person.label(false);
            let ids = [contact.parent, contact.id, contact.user]
                .into_iter()
                .filter_map(present);
            if let Some(id) = ids.clone().next()
                && !contact.role.eq_ignore_ascii_case("primary")
                && contact.tasks.unwrap_or(true)
            {
                add(id, &name, contact.person.avatar);
            }
            // A saved assignment can use an older identifier even when it is
            // no longer a selectable contact.
            for id in ids {
                result
                    .names
                    .entry(id.to_owned())
                    .or_insert_with(|| name.clone());
            }
        }
        result
    }

    fn item(&self, id: &str) -> Option<&Value> {
        self.items.iter().find(|row| row["id"] == id)
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Effect {
    Open,
    Close,
}

pub enum Action<'a> {
    Loaded {
        companion: &'a str,
        me: Person<'a>,
        contacts: &'a [CoParent<'a>],
    },
    Open,
    Choose(Option<&'a str>),
    Note(&'a str),
}

impl<E: Effects> Screen<'_, '_, E> {
    pub(super) fn selectable(&self, id: &str) -> bool {
        !id.is_empty()
            && (self.profile.parent.or(self.profile.user) == Some(id)
                || self.people.item(id).is_some())
    }

    pub fn assignment(&mut self, action: Action<'_>) -> Result<Option<Effect>, Stop> {
        self.current()?;
        match action {
            Action::Loaded {
                companion,
                me,
                contacts,
            } => {
                if self.companion.as_deref() != Some(companion) {
                    return Err(Stop::Unavailable);
                }
                self.people = People::list(
                    companion,
                    self.profile.parent.or(self.profile.user),
                    &me,
                    contacts,
                );
            }
            Action::Open => return Ok(Some(Effect::Open)),
            Action::Choose(Some(id)) => {
                if self.people.item(id).is_none() {
                    return Err(Stop::InvalidChoice);
                }
                self.change("assignedTo", json!(id))?;
                return Ok(Some(Effect::Close));
            }
            Action::Choose(None) => {}
            Action::Note(note) => self.change("additionalNote", json!(note))?,
        }
        Ok(None)
    }

    pub fn assignment_view(&self) -> Result<Value, Stop> {
        self.current()?;
        let id = present(self.values["assignedTo"].as_str());
        let name = id.map(|id| self.people.names.get(id).map_or(id, String::as_str));
        let initial = name.map(|n| {
            n.trim_matches(ecma_whitespace)
                .chars()
                .next()
                .map(char::to_uppercase)
                .into_iter()
                .flatten()
                .collect::<String>()
        });
        let selected = id.map(|id| {
            self.people
                .item(id)
                .cloned()
                .unwrap_or_else(|| json!({"id":id,"label":"Unknown"}))
        });
        Ok(json!({
            "display":{"label":name.map(|_|"Assign to"),"placeholder":"Assign to","value":name.unwrap_or_default(),"initial":initial,"error":self.errors.get("assignedTo")},
            "note":{"label":"Additional note","value":self.values["additionalNote"].as_str().unwrap_or_default(),"multiline":true,"numberOfLines":3},
            "menu":{"title":"Assign task to","items":self.people.items,"selectedItem":selected,"emptyMessage":"No users available"}
        }))
    }
}
