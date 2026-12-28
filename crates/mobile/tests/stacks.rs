use yc_mobile::stacks::*;

use Destination::{Host, Nested};
use Stack::*;

fn check_stack(stack: Stack, names: &str) {
    let names: Vec<_> = names.split_whitespace().collect();
    assert_eq!(stack.component(), format!("{stack:?}StackNavigator"));
    assert_eq!(stack.start().name, names[0]);
    assert_eq!(stack.screens().len(), names.len());
    for (name, screen) in names.into_iter().zip(stack.screens()) {
        assert_eq!(name, screen.name);
        assert_eq!(stack.resolve(name), Some(screen));
        let binding = match name {
            "MyAppointments" => "MyAppointmentsEntry".into(),
            "MerckManuals" => "MerckManualSearchScreen".into(),
            "DocumentsMain" => "DocumentsScreen".into(),
            "EditCompanionOverview" => "CompanionOverviewScreen".into(),
            "EditParentOverview" => "EditParentScreen".into(),
            "ExpensesStack" => "ExpenseStackNavigator".into(),
            "LinkedBusinesses" => "LinkedBusinessesStackNavigator".into(),
            "AdverseEvent" => "AdverseEventStackNavigator".into(),
            _ => format!("{name}Screen"),
        };
        assert_eq!(screen.destination.component(), binding);
        if binding.ends_with("Screen") {
            assert!(matches!(screen.destination, Host(_)));
        }
    }
}

#[test]
fn adverse_event_wraps_the_whole_stack_in_order() {
    check_stack(
        AdverseEvent,
        "Landing Step1 Step2 Step3 Step4 Step5 ThankYou",
    );
    for stack in Stack::ALL {
        let expected = (stack == AdverseEvent).then_some("AdverseEventReportProvider");
        assert_eq!(stack.presentation().wrapper, expected);
    }
}

#[test]
fn appointment_distinguishes_entry_and_direct_empty_destination() {
    check_stack(
        Appointment,
        "MyAppointments MyAppointmentsEmpty BrowseBusinesses BusinessDetails
        BookingForm ViewAppointment PaymentInvoice PaymentSuccess Review ChatChannel
        EditAppointment BusinessesList TermsAndConditions PrivacyPolicy OrganisationDocument
        AppointmentForm FormSigning MerckManuals",
    );
    assert_eq!(
        Appointment.start().destination,
        Destination::AppointmentsEntry
    );
    assert_eq!(
        Appointment.screens().nth(1).unwrap().destination,
        Host("MyAppointmentsEmptyScreen")
    );
}

#[test]
fn document_main_uses_the_documents_component() {
    check_stack(
        Document,
        "DocumentsMain AddDocument EditDocument DocumentPreview CategoryDetail DocumentSearch",
    );
}

#[test]
fn expense_preview_precedes_list() {
    check_stack(
        Expense,
        "ExpensesMain AddExpense EditExpense ExpensePreview ExpensesList",
    );
}

#[test]
fn home_keeps_renames_and_all_feature_entries() {
    check_stack(
        Home,
        "Home Account Preferences FAQ ContactUs TermsAndConditions PrivacyPolicy AddCompanion
        Notifications ProfileOverview Passport MedicalRecords Prescriptions CareReminders
        EditCompanionOverview EditParentOverview ExpensesStack LinkedBusinesses AdverseEvent
        CoParents AddCoParent EditCoParent CoParentProfile Assistant ParasiteRisk ParasiteDetail",
    );
}

#[test]
fn home_children_are_navigators_with_independent_starts() {
    let children: Vec<_> = Home
        .screens()
        .filter_map(|s| match s.destination {
            Nested(child) => Some((s.name, child, child.start().name)),
            _ => None,
        })
        .collect();
    assert_eq!(
        children,
        [
            ("ExpensesStack", Expense, "ExpensesMain"),
            ("LinkedBusinesses", LinkedBusinesses, "BusinessSearch"),
            ("AdverseEvent", AdverseEvent, "Landing"),
        ]
    );
    for (_, _, name) in children {
        assert!(Home.resolve(name).is_none());
    }
}

#[test]
fn linked_businesses_keeps_search_add_and_scanner() {
    check_stack(LinkedBusinesses, "BusinessSearch BusinessAdd QRScanner");
}

#[test]
fn tasks_keep_both_observational_destinations() {
    check_stack(
        Task,
        "TasksMain TasksList AddTask EditTask TaskView ObservationalTool ObservationalToolPreview",
    );
}

#[test]
fn exact_lookup_is_local_even_for_shared_legal_routes() {
    assert_eq!(
        Stack::ALL,
        [
            AdverseEvent,
            Appointment,
            Document,
            Expense,
            Home,
            LinkedBusinesses,
            Task
        ]
    );
    for stack in Stack::ALL {
        for name in ["PrivacyPolicy", "TermsAndConditions"] {
            assert_eq!(
                stack.resolve(name).is_some(),
                matches!(stack, Home | Appointment)
            );
        }
        for invalid in [
            "",
            " ",
            "home",
            "Home ",
            "Privacy",
            "MyAppointmentsScreen",
            "LandingScreen",
        ] {
            assert!(stack.resolve(invalid).is_none());
        }
    }
    assert_eq!(
        Home.resolve("PrivacyPolicy").unwrap().header_shown,
        Some(false)
    );
    assert_eq!(
        Appointment.resolve("PrivacyPolicy").unwrap().header_shown,
        None
    );
}

#[test]
fn headers_preserve_theme_references_and_screen_scope() {
    for stack in [Home, LinkedBusinesses] {
        assert_eq!(
            stack.presentation(),
            Presentation {
                wrapper: None,
                header_shown: None,
                animation: None,
                header: Some(&ThemedHeader {
                    background_color: "theme.colors.background",
                    shadow_visible: false,
                    tint_color: "theme.colors.secondary",
                    font_family: "theme.typography.screenTitle.fontFamily",
                    font_size: "theme.typography.screenTitle.fontSize",
                    font_weight: "theme.typography.screenTitle.fontWeight",
                }),
            }
        );
        assert!(stack.screens().all(|s| s.header_shown == Some(false)));
    }
}

#[test]
fn native_defaults_leave_appointment_animation_unspecified() {
    for stack in [AdverseEvent, Appointment, Document, Expense, Task] {
        let p = stack.presentation();
        assert_eq!(p.header_shown, Some(false));
        assert_eq!(p.header, None);
        assert!(stack.screens().all(|s| s.header_shown.is_none()));
        assert_eq!(
            p.animation,
            (stack != Appointment).then_some("slide_from_right")
        );
    }
}

fn view(count: usize, selected: Option<&str>, items: &[Option<&str>]) -> Destination {
    MyAppointmentsEntry::render(AppointmentSnapshot {
        companion_count: count,
        selected,
        appointment_companions: items,
    })
}

const EMPTY: Destination = Host("MyAppointmentsEmptyScreen");
const LIST: Destination = Host("MyAppointmentsScreen");

#[test]
fn matching_rows_cannot_replace_the_companion_count_gate() {
    assert_eq!(view(0, Some("a"), &[Some("a")]), EMPTY);
    assert_eq!(view(1, Some("a"), &[Some("a")]), LIST);
}

#[test]
fn missing_and_empty_selection_never_match_rows() {
    let rows = [None, Some(""), Some("a")];
    assert_eq!(view(2, None, &rows), EMPTY);
    assert_eq!(view(2, Some(""), &rows), EMPTY);
    assert_eq!(view(2, None, &[]), EMPTY);
}

#[test]
fn exact_selected_label_can_match_later_in_the_list() {
    let rows = [Some("b"), None, Some("a")];
    assert_eq!(view(1, Some("a"), &[]), EMPTY);
    assert_eq!(view(1, Some("a"), &rows[..2]), EMPTY);
    assert_eq!(view(1, Some("a"), &rows), LIST);
    assert_eq!(view(1, Some("A"), &rows), EMPTY);
    assert_eq!(view(1, Some(" "), &[Some(" ")]), LIST);
}

const NAV: Navigation = Navigation(1);
const KEY: Option<ResetKey> = Some(ResetKey(0));

fn reset(navigation: Navigation) -> Commit {
    Commit::Reset {
        navigation,
        index: 0,
        routes: ["MyAppointments"],
    }
}

#[test]
fn absent_key_does_nothing_and_rearms_the_previous_value() {
    let mut entry = MyAppointmentsEntry::default();
    assert_eq!(entry.commit(NAV, None), Commit::NoReset);
    assert_eq!(entry.commit(NAV, None), Commit::Unchanged);
    assert_eq!(entry.commit(NAV, KEY), reset(NAV));
    assert_eq!(entry.commit(NAV, None), Commit::NoReset);
    assert_eq!(entry.commit(NAV, KEY), reset(NAV));
}

#[test]
fn renders_and_selection_changes_do_not_replay_a_reset() {
    let mut entry = MyAppointmentsEntry::default();
    assert_eq!(view(1, None, &[]), EMPTY);
    assert_eq!(view(1, Some("a"), &[Some("a")]), LIST);
    assert_eq!(entry.commit(NAV, KEY), reset(NAV));
    assert_eq!(view(0, Some("a"), &[Some("a")]), EMPTY);
    assert_eq!(entry.commit(NAV, KEY), Commit::Unchanged);
    assert_eq!(entry.commit(NAV, Some(ResetKey(1))), reset(NAV));
    assert_eq!(entry.commit(NAV, Some(ResetKey(1))), Commit::Unchanged);
}

#[test]
fn navigation_replacement_targets_the_new_object() {
    let mut entry = MyAppointmentsEntry::default();
    assert_eq!(entry.commit(NAV, KEY), reset(NAV));
    let next = Navigation(2);
    assert_eq!(entry.commit(next, KEY), reset(next));
    assert_eq!(entry.commit(next, KEY), Commit::Unchanged);
    assert_eq!(entry.commit(next, None), Commit::NoReset);
    assert_eq!(entry.commit(NAV, None), Commit::NoReset);
}

#[test]
fn a_new_mount_resets_to_one_unparameterized_route_even_with_the_same_key() {
    for _ in 0..2 {
        let mut entry = MyAppointmentsEntry::default();
        assert_eq!(
            entry.commit(NAV, KEY),
            Commit::Reset {
                navigation: NAV,
                index: 0,
                routes: ["MyAppointments"],
            }
        );
        assert_eq!(entry.commit(NAV, KEY), Commit::Unchanged);
    }
}
