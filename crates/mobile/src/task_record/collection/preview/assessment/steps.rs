use super::{
    Definition, normalize,
    scales::{Question, Scale},
};
use serde_json::Value;

pub struct Choice {
    pub id: String,
    pub label: String,
    pub image: Option<&'static str>,
}

pub struct Step {
    pub id: String,
    pub title: String,
    pub choices: Vec<Choice>,
    pub required: bool,
    pub(super) submission: String,
}

impl Step {
    pub fn image_layout(&self) -> bool {
        self.choices.iter().any(|c| c.image.is_some())
    }
}

fn field<'a>(fields: &'a [Value], question: &Question) -> Option<&'a Value> {
    let tokens = [normalize(question.id), normalize(question.title)];
    for exact in [true, false] {
        let found = fields.iter().find(|f| {
            ["key", "label"]
                .into_iter()
                .filter_map(|k| f[k].as_str())
                .map(normalize)
                .filter(|s| !s.is_empty())
                .any(|token| {
                    tokens.iter().any(|s| {
                        if exact {
                            s == &token
                        } else {
                            s.contains(&token) || token.contains(s)
                        }
                    })
                })
        });
        if found.is_some() {
            return found;
        }
    }
    None
}

fn step(question: Option<&Question>, remote: &Value) -> Option<Step> {
    let key = remote["key"].as_str().filter(|s| !s.is_empty());
    let id = question.map(|q| q.id).or(key)?;
    let title = question
        .map(|q| q.title)
        .or_else(|| remote["label"].as_str())
        .unwrap_or(id);
    let fallback = question.map_or(&[][..], |q| q.options);
    let choices = if let Some(options) = remote["options"].as_array().filter(|v| !v.is_empty()) {
        options
            .iter()
            .enumerate()
            .map(|(i, value)| {
                let text = value.as_str()?.to_owned();
                Some(Choice {
                    id: text.clone(),
                    label: text,
                    image: fallback.get(i).and_then(|v| v.2),
                })
            })
            .collect::<Option<Vec<_>>>()?
    } else if question.is_none() && remote["type"] == "BOOLEAN" {
        ["Yes", "No"]
            .map(|v| Choice {
                id: v.into(),
                label: v.into(),
                image: None,
            })
            .into()
    } else {
        fallback
            .iter()
            .map(|&(id, title, image)| Choice {
                id: id.into(),
                label: title.into(),
                image,
            })
            .collect()
    };
    Some(Step {
        id: id.into(),
        submission: key.unwrap_or(id).into(),
        title: title.into(),
        required: remote["required"] == true,
        choices,
    })
}

pub(super) fn steps(local: Option<&Scale>, remote: Option<&Definition>) -> Option<Vec<Step>> {
    let fields = remote.map_or(&[][..], |d| d.fields.as_ref());
    let Some(local) = local else {
        return fields.iter().map(|f| step(None, f)).collect();
    };
    local
        .questions
        .iter()
        .enumerate()
        .map(|(i, q)| {
            let matched = field(fields, q).or_else(|| {
                if fields.len() == local.questions.len() {
                    fields.get(i)
                } else {
                    None
                }
            });
            step(Some(q), matched.unwrap_or(&Value::Null))
        })
        .collect()
}
