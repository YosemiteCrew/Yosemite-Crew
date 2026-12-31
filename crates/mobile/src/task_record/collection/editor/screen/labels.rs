//! Labels shown in the task type selector.

use serde_json::Value;

fn label<'a>(key: &str, text: &'a str) -> &'a str {
    match (key, text) {
        ("subcategory", "vaccination") => "Vaccination",
        ("subcategory", "parasite-prevention") => "Parasite Prevention",
        ("subcategory", "chronic-conditions") => "Chronic Conditions",
        ("parasitePreventionType", "deworming") => "Deworming",
        ("parasitePreventionType", "flea-tick-prevention") => "Flea and tick risk prevention",
        ("chronicConditionType", "pain") => "Pain",
        ("chronicConditionType", "diabetes") => "Diabetes",
        ("chronicConditionType", "epilepsy") => "Epilepsy",
        ("hygiene", "brushing-hair") => "Brushing hair",
        ("hygiene", "dental-care") => "Take dental care",
        ("hygiene", "nail-trimming") => "Nail trimming",
        ("hygiene", "give-bath") => "Give bath",
        ("hygiene", "take-exercise") => "Take for excercise",
        ("hygiene", "give-training") => "Give training",
        ("dietary", "meals") => "Meals",
        ("dietary", "freshwater") => "Freshwater",
        _ => text,
    }
}

pub(super) fn breadcrumb(choice: &Value) -> String {
    let optional = |key: &str| {
        choice[key]
            .as_str()
            .filter(|v| !v.is_empty())
            .map(|v| label(key, v))
    };
    match choice["category"].as_str() {
        Some("custom") => "Custom".into(),
        Some("health") => {
            let Some(name) = optional("subcategory") else {
                return "Health".into();
            };
            let mut path = format!("Health - {name}");
            if let Some(detail) =
                optional("parasitePreventionType").or_else(|| optional("chronicConditionType"))
            {
                path.push_str(", ");
                path.push_str(detail);
            }
            path
        }
        Some(kind @ ("dietary" | "hygiene")) => {
            let name = if kind == "dietary" {
                "Dietary"
            } else {
                "Hygiene"
            };
            let task = label(kind, choice["taskType"].as_str().unwrap_or_default());
            format!("{name} - {task}")
        }
        _ => "Task Type".into(),
    }
}
