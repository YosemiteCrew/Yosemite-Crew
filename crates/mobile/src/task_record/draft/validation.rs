//! Field errors shown by the add and edit task forms, in display order.

use super::{Date, Fields, Form, Host, insert, present};
use yc_shared::ecma_whitespace;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Add { selected: bool },
    Edit,
}

fn missing(input: Option<&str>) -> bool {
    input.and_then(present).is_none()
}

fn require(errors: &mut Fields, invalid: bool, key: &str, text: &str) {
    if invalid {
        insert(errors, key, Some(text));
    }
}

fn prior_day(host: &impl Host, instant: &Date) -> bool {
    let day = |v: &Date| host.local_clock(v).unix_ms().div_euclid(86_400_000);
    day(instant) < day(&host.now())
}

impl Form {
    pub fn validate(&self, mode: Mode, host: &impl Host) -> Fields {
        let mut errors = Fields::new();
        let adding = mode != Mode::Edit;
        require(
            &mut errors,
            matches!(mode, Mode::Add { selected: false }),
            "category",
            "Please select a task type",
        );
        require(
            &mut errors,
            self.title.trim_matches(ecma_whitespace).is_empty(),
            "title",
            "Task name is required",
        );
        require(
            &mut errors,
            adding && missing(self.assigned_to.as_deref()),
            "assignedTo",
            "Assigned to is required",
        );
        require(
            &mut errors,
            self.sync_with_calendar && missing(self.calendar_provider.as_deref()),
            "calendarProvider",
            "Please select a calendar provider",
        );
        let medication = self.health_task_type.as_deref() == Some("give-medication");
        let (key, name, date) = if medication {
            require(
                &mut errors,
                self.medicine_name.trim_matches(ecma_whitespace).is_empty(),
                "medicineName",
                "Medicine name is required",
            );
            require(
                &mut errors,
                missing(self.medicine_type.as_deref()),
                "medicineType",
                "Medication type is required",
            );
            require(
                &mut errors,
                self.dosages.is_empty(),
                "dosages",
                "At least one dosage is required",
            );
            require(
                &mut errors,
                missing(self.medication_frequency.as_deref()),
                "medicationFrequency",
                "Medication frequency is required",
            );
            ("startDate", "Start date", &self.start_date)
        } else {
            require(
                &mut errors,
                self.health_task_type.as_deref() == Some("take-observational-tool")
                    && missing(self.observational_tool.as_deref()),
                "observationalTool",
                "Please select an observational tool",
            );
            ("date", "Date", &self.date)
        };
        let date_error = match date {
            None => Some(format!("{name} is required")),
            Some(d) if adding && prior_day(host, d) => {
                Some(format!("{name} cannot be in the past"))
            }
            Some(_) => None,
        };
        insert(&mut errors, key, date_error.as_deref());
        require(
            &mut errors,
            !medication && missing(self.frequency.as_deref()),
            "frequency",
            "Task frequency is required",
        );
        errors
    }
}
