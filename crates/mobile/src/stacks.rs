//! Native-stack declarations and the local appointments entry. The host owns
//! components, theme values and navigation. Resolving a route runs no screen.

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Stack {
    AdverseEvent,
    Appointment,
    Document,
    Expense,
    Home,
    LinkedBusinesses,
    Task,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Destination {
    Host(&'static str),
    Nested(Stack),
    AppointmentsEntry,
}

impl Destination {
    pub fn component(self) -> &'static str {
        match self {
            Self::Host(component) => component,
            Self::Nested(stack) => stack.component(),
            Self::AppointmentsEntry => "MyAppointmentsEntry",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Screen {
    pub name: &'static str,
    pub destination: Destination,
    /// None means the screen has no options prop.
    pub header_shown: Option<bool>,
}

type Registration = (&'static str, Destination);

use Destination::{Host, Nested};

const ADVERSE_EVENT: &[Registration] = &[
    ("Landing", Host("LandingScreen")),
    ("Step1", Host("Step1Screen")),
    ("Step2", Host("Step2Screen")),
    ("Step3", Host("Step3Screen")),
    ("Step4", Host("Step4Screen")),
    ("Step5", Host("Step5Screen")),
    ("ThankYou", Host("ThankYouScreen")),
];

const APPOINTMENT: &[Registration] = &[
    ("MyAppointments", Destination::AppointmentsEntry),
    ("MyAppointmentsEmpty", Host("MyAppointmentsEmptyScreen")),
    ("BrowseBusinesses", Host("BrowseBusinessesScreen")),
    ("BusinessDetails", Host("BusinessDetailsScreen")),
    ("BookingForm", Host("BookingFormScreen")),
    ("ViewAppointment", Host("ViewAppointmentScreen")),
    ("PaymentInvoice", Host("PaymentInvoiceScreen")),
    ("PaymentSuccess", Host("PaymentSuccessScreen")),
    ("Review", Host("ReviewScreen")),
    ("ChatChannel", Host("ChatChannelScreen")),
    ("EditAppointment", Host("EditAppointmentScreen")),
    ("BusinessesList", Host("BusinessesListScreen")),
    ("TermsAndConditions", Host("TermsAndConditionsScreen")),
    ("PrivacyPolicy", Host("PrivacyPolicyScreen")),
    ("OrganisationDocument", Host("OrganisationDocumentScreen")),
    ("AppointmentForm", Host("AppointmentFormScreen")),
    ("FormSigning", Host("FormSigningScreen")),
    ("MerckManuals", Host("MerckManualSearchScreen")),
];

const DOCUMENT: &[Registration] = &[
    ("DocumentsMain", Host("DocumentsScreen")),
    ("AddDocument", Host("AddDocumentScreen")),
    ("EditDocument", Host("EditDocumentScreen")),
    ("DocumentPreview", Host("DocumentPreviewScreen")),
    ("CategoryDetail", Host("CategoryDetailScreen")),
    ("DocumentSearch", Host("DocumentSearchScreen")),
];

const EXPENSE: &[Registration] = &[
    ("ExpensesMain", Host("ExpensesMainScreen")),
    ("AddExpense", Host("AddExpenseScreen")),
    ("EditExpense", Host("EditExpenseScreen")),
    ("ExpensePreview", Host("ExpensePreviewScreen")),
    ("ExpensesList", Host("ExpensesListScreen")),
];

const HOME: &[Registration] = &[
    ("Home", Host("HomeScreen")),
    ("Account", Host("AccountScreen")),
    ("Preferences", Host("PreferencesScreen")),
    ("FAQ", Host("FAQScreen")),
    ("ContactUs", Host("ContactUsScreen")),
    ("TermsAndConditions", Host("TermsAndConditionsScreen")),
    ("PrivacyPolicy", Host("PrivacyPolicyScreen")),
    ("AddCompanion", Host("AddCompanionScreen")),
    ("Notifications", Host("NotificationsScreen")),
    ("ProfileOverview", Host("ProfileOverviewScreen")),
    ("Passport", Host("PassportScreen")),
    ("MedicalRecords", Host("MedicalRecordsScreen")),
    ("Prescriptions", Host("PrescriptionsScreen")),
    ("CareReminders", Host("CareRemindersScreen")),
    ("EditCompanionOverview", Host("CompanionOverviewScreen")),
    ("EditParentOverview", Host("EditParentScreen")),
    ("ExpensesStack", Nested(Stack::Expense)),
    ("LinkedBusinesses", Nested(Stack::LinkedBusinesses)),
    ("AdverseEvent", Nested(Stack::AdverseEvent)),
    ("CoParents", Host("CoParentsScreen")),
    ("AddCoParent", Host("AddCoParentScreen")),
    ("EditCoParent", Host("EditCoParentScreen")),
    ("CoParentProfile", Host("CoParentProfileScreen")),
    ("Assistant", Host("AssistantScreen")),
    ("ParasiteRisk", Host("ParasiteRiskScreen")),
    ("ParasiteDetail", Host("ParasiteDetailScreen")),
];

const LINKED_BUSINESSES: &[Registration] = &[
    ("BusinessSearch", Host("BusinessSearchScreen")),
    ("BusinessAdd", Host("BusinessAddScreen")),
    ("QRScanner", Host("QRScannerScreen")),
];

const TASK: &[Registration] = &[
    ("TasksMain", Host("TasksMainScreen")),
    ("TasksList", Host("TasksListScreen")),
    ("AddTask", Host("AddTaskScreen")),
    ("EditTask", Host("EditTaskScreen")),
    ("TaskView", Host("TaskViewScreen")),
    ("ObservationalTool", Host("ObservationalToolScreen")),
    (
        "ObservationalToolPreview",
        Host("ObservationalToolPreviewScreen"),
    ),
];

/// Paths into the host theme, resolved at presentation time.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ThemedHeader {
    pub background_color: &'static str,
    pub shadow_visible: bool,
    pub tint_color: &'static str,
    pub font_family: &'static str,
    pub font_size: &'static str,
    pub font_weight: &'static str,
}

const HEADER: ThemedHeader = ThemedHeader {
    background_color: "theme.colors.background",
    shadow_visible: false,
    tint_color: "theme.colors.secondary",
    font_family: "theme.typography.screenTitle.fontFamily",
    font_size: "theme.typography.screenTitle.fontSize",
    font_weight: "theme.typography.screenTitle.fontWeight",
};

/// Stack-level props only. Absent options are left to the native host.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Presentation {
    /// Surrounds the entire navigator.
    pub wrapper: Option<&'static str>,
    pub header_shown: Option<bool>,
    pub header: Option<&'static ThemedHeader>,
    pub animation: Option<&'static str>,
}

impl Stack {
    pub const ALL: [Self; 7] = [
        Self::AdverseEvent,
        Self::Appointment,
        Self::Document,
        Self::Expense,
        Self::Home,
        Self::LinkedBusinesses,
        Self::Task,
    ];

    pub const fn component(self) -> &'static str {
        match self {
            Self::AdverseEvent => "AdverseEventStackNavigator",
            Self::Appointment => "AppointmentStackNavigator",
            Self::Document => "DocumentStackNavigator",
            Self::Expense => "ExpenseStackNavigator",
            Self::Home => "HomeStackNavigator",
            Self::LinkedBusinesses => "LinkedBusinessesStackNavigator",
            Self::Task => "TaskStackNavigator",
        }
    }

    const fn per_screen_headers(self) -> bool {
        matches!(self, Self::Home | Self::LinkedBusinesses)
    }

    const fn registrations(self) -> &'static [Registration] {
        match self {
            Self::AdverseEvent => ADVERSE_EVENT,
            Self::Appointment => APPOINTMENT,
            Self::Document => DOCUMENT,
            Self::Expense => EXPENSE,
            Self::Home => HOME,
            Self::LinkedBusinesses => LINKED_BUSINESSES,
            Self::Task => TASK,
        }
    }

    /// The two themed stacks set headerShown on every individual screen.
    const fn screen(self, (name, destination): Registration) -> Screen {
        Screen {
            name,
            destination,
            header_shown: if self.per_screen_headers() {
                Some(false)
            } else {
                None
            },
        }
    }

    pub fn screens(self) -> impl ExactSizeIterator<Item = Screen> {
        self.registrations()
            .iter()
            .map(move |&entry| self.screen(entry))
    }

    /// All seven omit initialRouteName and start with the first declaration.
    pub const fn start(self) -> Screen {
        self.screen(self.registrations()[0])
    }

    /// Match within this navigator only. Nested names need a separate lookup.
    pub fn resolve(self, name: &str) -> Option<Screen> {
        self.screens().find(|screen| screen.name == name)
    }

    pub fn presentation(self) -> Presentation {
        let themed = self.per_screen_headers();
        let slide = matches!(
            self,
            Self::AdverseEvent | Self::Document | Self::Expense | Self::Task
        );
        Presentation {
            wrapper: (self == Self::AdverseEvent).then_some("AdverseEventReportProvider"),
            header_shown: (!themed).then_some(false),
            header: themed.then_some(&HEADER),
            animation: slide.then_some("slide_from_right"),
        }
    }
}

/// Disposable selector inputs. Only the length and equality of anonymous
/// labels are significant. Missing and empty selections both suppress a match.
#[derive(Clone, Copy)]
pub struct AppointmentSnapshot<'a> {
    pub companion_count: usize,
    pub selected: Option<&'a str>,
    pub appointment_companions: &'a [Option<&'a str>],
}

/// An opaque, mount-local reference to the navigation object.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Navigation(pub u64);

/// The host assigns the same alias iff two defined keys are Object.is equal.
/// Undefined (including absent params) maps to None. Even null, false, zero
/// and the empty string are defined and must receive aliases.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ResetKey(pub u64);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Commit {
    /// Dependencies were unchanged. The effect did not run.
    Unchanged,
    /// The effect ran with an undefined key.
    NoReset,
    /// An inert reset request scoped to the current appointment navigator.
    Reset {
        navigation: Navigation,
        index: usize,
        routes: [&'static str; 1],
    },
}

/// Keep one instance per mount. Drop it on unmount and start fresh on remount.
#[derive(Default)]
pub struct MyAppointmentsEntry {
    previous: Option<(Navigation, Option<ResetKey>)>,
}

impl MyAppointmentsEntry {
    /// Rendering does not consume an effect, even if a render is discarded.
    pub fn render(snapshot: AppointmentSnapshot<'_>) -> Destination {
        let has_any = snapshot.selected.is_some_and(|id| {
            !id.is_empty() && snapshot.appointment_companions.contains(&Some(id))
        });
        if snapshot.companion_count > 0 && has_any {
            Host("MyAppointmentsScreen")
        } else {
            Host("MyAppointmentsEmptyScreen")
        }
    }

    /// Call after committing the render. Changes to selector results alone
    /// are independent of the two dependencies of the reset effect.
    pub fn commit(&mut self, navigation: Navigation, reset_key: Option<ResetKey>) -> Commit {
        let next = (navigation, reset_key);
        if self.previous.replace(next) == Some(next) {
            Commit::Unchanged
        } else if reset_key.is_some() {
            Commit::Reset {
                navigation,
                index: 0,
                routes: [Stack::Appointment.start().name],
            }
        } else {
            Commit::NoReset
        }
    }
}
