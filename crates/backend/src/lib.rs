pub mod activity_history;
pub mod assignments;
pub mod availability;
pub mod availability_api;
pub mod catalog;
pub mod credit;
pub mod dashboard_metrics;
pub mod developer_data;
pub mod developer_meter;
pub mod due_reminders;
pub mod feedback;
pub mod history;
mod keyset;
pub mod mobile_configuration;
pub mod notification_inbox;
pub mod parent_read;
pub mod patient_flags;
pub mod platform_status;
pub mod practice_search;
pub mod pricing;
pub mod public_site;
pub mod refund;
pub mod rooms;
pub mod speciality;
pub mod statement;
pub mod task_schedule;
pub mod tax;
pub mod templates;
mod utc;

#[cfg(test)]
#[path = "../tests/support/postgres.rs"]
mod fixture;
