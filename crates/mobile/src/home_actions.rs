//! Home display snapshots and inert button callbacks. The host owns the
//! records, translations, images, actual navigation and all authorization.
//! Commit after every selector change. Drop Home on release or owner change.

use crate::stacks::Screen;
use crate::tabs::{Platform, Tab};
use std::cell::Cell;
use std::rc::{Rc, Weak};

/// None is nullish. Empty stops a nullish fallback but is falsy.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Id {
    Empty,
    Alias(u32),
}

#[derive(Clone, Copy, Default)]
pub struct Companion {
    pub id: Option<Id>,
    pub legacy_id: Option<Id>,
    pub first_identifier: Option<Id>,
}

#[derive(Clone, Copy)]
pub struct Link {
    pub companion: Option<Id>,
    pub hospital: bool,
    pub active: bool,
    pub accepted: bool,
    pub business: Option<Id>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Permission {
    AssignAsPrimaryParent,
    EmergencyBasedPermissions,
    Appointments,
    CompanionProfile,
    Documents,
    Expenses,
    Tasks,
    ChatWithVet,
    MedicalRecords,
}

#[derive(Clone, Copy, Default)]
pub struct Access<'a> {
    pub role: Option<&'a str>,
    /// All true flags in one object. Some(&[]) means an object with no true flags.
    pub permissions: Option<&'a [Permission]>,
}

#[derive(Clone, Copy, Default)]
pub struct Props<'a> {
    pub platform: Platform,
    pub has_parent: bool,
    /// Host's hasUnreadNotifications value.
    pub unread: bool,
    pub companions: &'a [Companion],
    pub selected: Option<Id>,
    pub links: &'a [Link],
    /// Unique companion aliases from accessByCompanionId.
    pub scoped: &'a [(u32, Access<'a>)],
    pub default_access: Access<'a>,
    pub global: Access<'a>,
}

fn present(id: &Id) -> bool {
    matches!(id, Id::Alias(_))
}

impl Props<'_> {
    /// Display only. An explicit truthy ID skips the current entry even
    /// on a map miss. The first companion fallback is not the selected ID.
    pub fn can_display(self, permission: Permission, companion: Option<Id>) -> bool {
        let entry = companion
            .filter(present)
            .or(self.selected)
            .and_then(|id| self.scoped.iter().find(|(k, _)| Id::Alias(*k) == id))
            .map(|(_, access)| *access)
            .unwrap_or_default();
        let role = entry
            .role
            .or(self.default_access.role)
            .or(self.global.role)
            .unwrap_or_default();
        if role.to_uppercase().contains("PRIMARY") {
            return true;
        }
        entry
            .permissions
            .or(self.default_access.permissions)
            .or(self.global.permissions)
            .map_or(role.is_empty(), |flags| flags.contains(&permission))
    }

    fn target(self) -> Option<Id> {
        self.selected
            .or_else(|| {
                let first = self.companions.first()?;
                first.id.or(first.legacy_id).or(first.first_identifier)
            })
            .filter(present)
    }

    fn organisation(self) -> Option<Id> {
        let target = self.target()?;
        // find before checking the business ID. A later match cannot repair it.
        self.links
            .iter()
            .find(|l| l.companion == Some(target) && l.hospital && (l.active || l.accepted))?
            .business
            .filter(present)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Quick {
    Health,
    Hygiene,
    Dietary,
    Manuals,
}

impl Quick {
    pub const fn id(self) -> &'static str {
        match self {
            Self::Health => "health",
            Self::Hygiene => "hygiene",
            Self::Dietary => "dietary",
            Self::Manuals => "merck_manuals",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Press {
    Account,
    Emergency,
    Notifications,
    AddCompanion,
    Select(Id),
    ViewMore,
    RiskCard,
    OpenTasks,
    ViewTask(Id),
    EditTask(Id),
    CompleteTask(Id),
    Quick(Quick),
}

#[derive(Clone, Copy)]
pub struct HeaderButton {
    pub press: Press,
    pub label: &'static str,
    pub icon: Option<&'static str>,
    pub white_tint: bool,
    pub dot: bool,
}

#[derive(Clone, Copy)]
pub struct Tile {
    pub action: Quick,
    pub label: &'static str,
    pub icon: &'static str,
    /// Brand styling and the image error handler are both exclusive to Manuals.
    pub brand: bool,
}

impl Tile {
    pub const ROLE: &str = "button";
    pub const ACTIVE_OPACITY: f32 = 0.88;
}

pub struct Presentation {
    pub header: [HeaderButton; 3],
    pub view_more: Option<&'static str>,
    pub tiles: [Tile; 4],
}

impl Presentation {
    pub const PROFILE_ROLE: &str = "button";
    pub const PROFILE_ACTIVE_OPACITY: f32 = 0.85;
    pub const HEADER_ACTIONS_ID: &str = "header-actions";
    pub const TITLE: &str = "Quick actions";
    pub const VIEW_MORE_SIZE: &str = "small";
    pub const VIEW_MORE_COMPACT: bool = true;
    pub const VIEW_MORE_GLASS: &str = "clear";
    pub const VIEW_MORE_RADIUS: &str = "full";
    pub const VIEW_MORE_SHADOW: &str = "none";

    fn new(props: Props<'_>, failed: bool) -> Self {
        let unread = props.unread;
        Self {
            header: [
                HeaderButton {
                    press: Press::Account,
                    label: "Your profile",
                    icon: None,
                    white_tint: false,
                    dot: false,
                },
                HeaderButton {
                    press: Press::Emergency,
                    label: "Emergency",
                    icon: Some("emergencyIcon"),
                    white_tint: true,
                    dot: false,
                },
                HeaderButton {
                    press: Press::Notifications,
                    label: if unread {
                        "Notifications, unread"
                    } else {
                        "Notifications"
                    },
                    icon: Some("notificationIcon"),
                    white_tint: false,
                    dot: unread,
                },
            ],
            view_more: (!props.companions.is_empty()).then_some("View more"),
            tiles: [
                Tile {
                    action: Quick::Health,
                    label: "Manage health",
                    icon: "healthIcon",
                    brand: false,
                },
                Tile {
                    action: Quick::Hygiene,
                    label: "Hygiene maintenance",
                    icon: "hygeineIcon",
                    brand: false,
                },
                Tile {
                    action: Quick::Dietary,
                    label: "Dietary plans",
                    icon: "dietryIcon",
                    brand: false,
                },
                Tile {
                    action: Quick::Manuals,
                    label: "MSD Veterinary Manual",
                    icon: if failed {
                        "merckLogo"
                    } else {
                        "msdQuickActionLogo"
                    },
                    brand: true,
                },
            ],
        }
    }
}

/// NoParams omits params entirely. Task and Manual carry only Home's fields.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Params {
    NoParams,
    Profile {
        companion_id: Id,
    },
    Task {
        task_id: Id,
        source: &'static str,
    },
    Category {
        category: &'static str,
    },
    Manual {
        organisation_id: Id,
        context: &'static str,
    },
}

#[derive(PartialEq, Eq)]
pub enum Effect {
    /// None means local navigation. Some(tab) means parent.navigate(tab,
    /// {screen, ...}) using tab.screen().name and screen.name.
    Navigate {
        parent: Option<Tab>,
        screen: Screen,
        params: Params,
    },
    Select(Id),
    OpenEmergencySheet,
    MarkTaskInBackground {
        task_id: Id,
        status: &'static str,
    },
    ToastShort(String),
    Alert {
        title_key: &'static str,
        message: String,
    },
    ManualUnavailable {
        title_key: &'static str,
        body_key: &'static str,
    },
}

/// Implementations must revalidate ownership, subject and access separately
/// for every intent. Record is an inert sink. A false result stops the sequence.
pub trait Host {
    fn recheck(&mut self, effect: &Effect) -> bool;
    fn record(&mut self, effect: Effect);
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Skipped {
    Stale,
    Hidden,
    HostDeclined,
    MissingParent,
    MissingDestination,
    /// Original diagnostic only. This module never logs.
    MissingCompanion,
}

#[derive(Default)]
pub struct Home {
    // The only strong reference to this commit also owns its logo failure flag.
    current: Rc<Cell<bool>>,
}

pub struct Frame<'a> {
    current: Weak<Cell<bool>>,
    props: Props<'a>,
    pub view: Presentation,
}

impl Home {
    /// Replacing the commit invalidates retained callbacks. An inert Select
    /// never mutates Redux here. Supply the actual latest selection on commit.
    pub fn commit<'a>(&mut self, props: Props<'a>) -> Frame<'a> {
        let failed = self.current.get();
        self.current = Rc::new(Cell::new(failed));
        Frame {
            current: Rc::downgrade(&self.current),
            props,
            view: Presentation::new(props, failed),
        }
    }
}

impl Frame<'_> {
    /// Returns true only when the host needs to redraw the brand image.
    pub fn image_error(&self, action: Quick) -> bool {
        action == Quick::Manuals
            && self
                .current
                .upgrade()
                .is_some_and(|flag| !flag.replace(true))
    }

    fn live(&self) -> Result<(), Skipped> {
        if self.current.strong_count() == 0 {
            Err(Skipped::Stale)
        } else {
            Ok(())
        }
    }

    fn send(&self, host: &mut impl Host, effect: Effect) -> Result<(), Skipped> {
        self.live()?;
        if !host.recheck(&effect) {
            return Err(Skipped::HostDeclined);
        }
        self.live()?;
        host.record(effect);
        Ok(())
    }

    fn navigate(
        &self,
        host: &mut impl Host,
        tab: Tab,
        name: &str,
        params: Params,
    ) -> Result<(), Skipped> {
        let parent = (tab != Tab::HomeStack).then_some(tab);
        if parent.is_some() && !self.props.has_parent {
            return Err(Skipped::MissingParent);
        }
        let screen = tab
            .stack()
            .resolve(name)
            .ok_or(Skipped::MissingDestination)?;
        self.send(
            host,
            Effect::Navigate {
                parent,
                screen,
                params,
            },
        )
    }

    pub fn press(&self, action: Press, host: &mut impl Host) -> Result<(), Skipped> {
        self.live()?;
        let p = self.props;
        let guard = match action {
            Press::ViewMore if p.companions.is_empty() => return Err(Skipped::Hidden),
            Press::ViewMore => Some((Permission::CompanionProfile, "companion profile")),
            Press::Emergency => Some((Permission::EmergencyBasedPermissions, "emergency actions")),
            Press::Quick(Quick::Manuals) => Some((Permission::Appointments, "appointments")),
            Press::Quick(_)
            | Press::OpenTasks
            | Press::ViewTask(_)
            | Press::EditTask(_)
            | Press::CompleteTask(_) => Some((Permission::Tasks, "tasks")),
            _ => None,
        };
        if let Some((permission, label)) = guard
            && !p.companions.is_empty()
            && !p.can_display(permission, None)
        {
            let message =
                format!("You don't have access to {label}. Ask the primary parent to enable it.");
            return self.send(
                host,
                if p.platform == Platform::Android {
                    Effect::ToastShort(message)
                } else {
                    Effect::Alert {
                        title_key: "alerts.shared.permissionNeeded",
                        message,
                    }
                },
            );
        }
        use Params::NoParams;
        match action {
            Press::Account => self.navigate(host, Tab::HomeStack, "Account", NoParams),
            Press::Emergency => self.send(host, Effect::OpenEmergencySheet),
            Press::Notifications => self.navigate(host, Tab::HomeStack, "Notifications", NoParams),
            Press::AddCompanion => self.navigate(host, Tab::HomeStack, "AddCompanion", NoParams),
            Press::Select(id) => self.send(host, Effect::Select(id)),
            Press::ViewMore => {
                let companion_id = p.target().ok_or(Skipped::MissingCompanion)?;
                self.send(host, Effect::Select(companion_id))?;
                self.navigate(
                    host,
                    Tab::HomeStack,
                    "ProfileOverview",
                    Params::Profile { companion_id },
                )
            }
            Press::RiskCard => self.navigate(host, Tab::HomeStack, "ParasiteRisk", NoParams),
            Press::OpenTasks => self.navigate(host, Tab::Tasks, "TasksMain", NoParams),
            Press::ViewTask(task_id) | Press::EditTask(task_id) => {
                let name = if matches!(action, Press::ViewTask(_)) {
                    "TaskView"
                } else {
                    "EditTask"
                };
                self.navigate(
                    host,
                    Tab::Tasks,
                    name,
                    Params::Task {
                        task_id,
                        source: "home",
                    },
                )
            }
            Press::CompleteTask(task_id) => self.send(
                host,
                Effect::MarkTaskInBackground {
                    task_id,
                    status: "completed",
                },
            ),
            Press::Quick(Quick::Manuals) => match p.organisation() {
                Some(organisation_id) => self.navigate(
                    host,
                    Tab::Appointments,
                    "MerckManuals",
                    Params::Manual {
                        organisation_id,
                        context: "home",
                    },
                ),
                None => self.send(
                    host,
                    Effect::ManualUnavailable {
                        title_key: "alerts.home.msdVeterinaryManualsUnavailable",
                        body_key: "alerts.home.msdVeterinaryManualsUnavailableBody",
                    },
                ),
            },
            Press::Quick(category) => self.navigate(
                host,
                Tab::Tasks,
                "TasksList",
                Params::Category {
                    category: category.id(),
                },
            ),
        }
    }
}
