//! Main-tab presentation and ordered UI intents. Feed one snapshot per commit.
//! Hosts own navigation, translation, theme values, animations and asynchronous
//! dispatch. The view guards here never authorize access to underlying data.

use crate::stacks::Stack;
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Tab {
    HomeStack,
    Appointments,
    Documents,
    Tasks,
}

impl Tab {
    pub const fn stack(self) -> Stack {
        match self {
            Self::HomeStack => Stack::Home,
            Self::Appointments => Stack::Appointment,
            Self::Documents => Stack::Document,
            Self::Tasks => Stack::Task,
        }
    }

    pub const fn screen(self) -> Screen {
        let (name, label, icon, pop_to_top_on_blur) = match self {
            Self::HomeStack => ("HomeStack", "Home", "home", Some(true)),
            Self::Appointments => ("Appointments", "Bookings", "appointments", None),
            Self::Documents => ("Documents", "Docs", "documents", None),
            Self::Tasks => ("Tasks", "Tasks", "tasks", Some(true)),
        };
        let stack = self.stack();
        Screen {
            tab: self,
            name,
            component: stack.component(),
            root: stack.start().name,
            label,
            icon,
            pop_to_top_on_blur,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Screen {
    pub tab: Tab,
    pub name: &'static str,
    pub component: &'static str,
    pub root: &'static str,
    pub label: &'static str,
    pub icon: &'static str,
    /// None leaves the option unspecified.
    pub pop_to_top_on_blur: Option<bool>,
}

pub const SCREENS: [Screen; 4] = [
    Tab::HomeStack.screen(),
    Tab::Appointments.screen(),
    Tab::Documents.screen(),
    Tab::Tasks.screen(),
];

impl Screen {
    pub const HEADER_SHOWN: bool = false;
    pub const HEADER_SHADOW_VISIBLE: bool = false;
    pub const HEADER_BACKGROUND: &str = "background";
    pub const HEADER_TINT: &str = "secondary";
    /// Use the screenTitle family, size and weight.
    pub const HEADER_TITLE: &str = "screenTitle";
    pub const TAB_BAR: &str = "FloatingTabBar";
}

fn screen(name: &str) -> Option<&'static Screen> {
    SCREENS.iter().find(|s| s.name == name)
}

/// AdverseEvent is a legacy lookup only. It has no registered button.
pub fn root(name: &str) -> Option<&'static str> {
    match name {
        "AdverseEvent" => Some(Stack::AdverseEvent.start().name),
        _ => screen(name).map(|s| s.root),
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Views {
    pub appointments: bool,
    pub documents: bool,
    pub tasks: bool,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Access<'a> {
    pub role: Option<&'a str>,
    pub views: Option<Views>,
}

/// Nonempty IDs are represented only by anonymous host aliases.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Companion {
    Empty,
    Alias(u32),
}

#[derive(Clone, Copy, Default)]
pub struct Companions<'a> {
    pub items: &'a [Option<Companion>],
    /// Result of selectSelectedCompanionId, used by the navigator.
    pub selected: Option<Companion>,
    /// Raw selectedCompanionId, used by the floating bar.
    pub stored_selection: Option<Companion>,
    pub scoped: Option<&'a BTreeMap<u32, Access<'a>>>,
    pub default_access: Access<'a>,
    pub global: Access<'a>,
}

impl Companions<'_> {
    fn active(self) -> Option<Companion> {
        self.stored_selection
            .or_else(|| self.items.first().copied().flatten())
    }

    pub fn can_view(self, tab: Tab) -> bool {
        self.blocked_label(tab).is_none()
    }

    fn blocked_label(self, tab: Tab) -> Option<&'static str> {
        if self.items.is_empty() || tab == Tab::HomeStack {
            return None;
        }
        let scoped = match self.selected {
            Some(Companion::Alias(key)) => self.scoped.and_then(|m| m.get(&key)).copied(),
            _ => None,
        }
        .unwrap_or_default();
        let role = scoped
            .role
            .or(self.default_access.role)
            .or(self.global.role)
            .unwrap_or_default();
        // Preserve the original substring match on trusted role labels.
        if role.to_uppercase().contains("PRIMARY") {
            return None;
        }
        // Fall back by whole permissions object, never by individual flag.
        let views = scoped
            .views
            .or(self.default_access.views)
            .or(self.global.views)
            .unwrap_or_default();
        match tab {
            Tab::Appointments if !views.appointments => Some("appointments"),
            Tab::Documents if !views.documents => Some("documents"),
            Tab::Tasks if !views.tasks => Some("tasks"),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Default)]
pub struct Nested<'a> {
    pub key: Option<&'a str>,
    pub index: Option<usize>,
    /// Actual nested routes, used exclusively by the press listener.
    pub routes: Option<&'a [Option<&'a str>]>,
    /// routeNames can exist even when routes is absent.
    pub route_names: &'a [Option<&'a str>],
}

#[derive(Clone, Copy, Default)]
pub struct Route<'a> {
    pub name: &'a str,
    pub key: &'a str,
    /// Host result of getFocusedRouteNameFromRoute.
    pub focused_name: Option<&'a str>,
    pub nested: Nested<'a>,
    pub params_screen: Option<&'a str>,
}

#[derive(Clone, Copy, Default)]
pub struct Navigation<'a> {
    pub routes: &'a [Route<'a>],
    pub index: usize,
}

impl Navigation<'_> {
    pub fn hidden(self) -> bool {
        let Some(route) = self.routes.get(self.index) else {
            return false;
        };
        let Some(expected) = root(route.name) else {
            return false;
        };
        let nested = route.nested;
        route
            .focused_name
            .or_else(|| {
                nested
                    .route_names
                    .get(nested.index.unwrap_or(0))
                    .copied()
                    .flatten()
            })
            .or(route.params_screen)
            .is_some_and(|name| !name.is_empty() && name != expected)
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Platform {
    Ios,
    Android,
    #[default]
    Other,
}

#[derive(Clone, Copy, Default)]
pub struct Props<'a> {
    pub state: Navigation<'a>,
    pub companions: Companions<'a>,
    pub platform: Platform,
    pub dark: bool,
    pub glass_supported: bool,
    /// Change these only when the corresponding JS reference changes.
    pub routes_revision: u64,
    pub dispatch_revision: u64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Layout {
    pub x: f64,
    pub width: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spring {
    pub to: f64,
    pub damping: u16,
    pub stiffness: u16,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Motion {
    Set {
        translate_x: f64,
        scale: f64,
    },
    Spring {
        translate_x: Spring,
        scale: [Spring; 2],
    },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Surface {
    Glass {
        effect: &'static str,
        tint: &'static str,
        interactive: bool,
    },
    Blur {
        amount: u8,
        fallback: &'static str,
        overlay: &'static str,
        border: &'static str,
    },
    Solid(&'static str),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Button<'a> {
    pub key: &'a str,
    pub label: &'a str,
    pub icon: &'static str,
    pub variant: &'static str,
    pub icon_tint: &'static str,
    pub label_color: &'static str,
    pub typography: &'static str,
    /// None represents the original empty accessibility state.
    pub selected: Option<bool>,
}

impl<'a> Button<'a> {
    pub const ROLE: &str = "button";
    pub const ACTIVE_OPACITY: f64 = 0.7;
    pub const RESIZE_MODE: &str = "contain";
    pub const LINES: u8 = 1;
    pub const ELLIPSIZE_MODE: &str = "tail";

    fn new(route: &Route<'a>, focused: bool) -> Self {
        let (label, icon) = screen(route.name).map_or((route.name, "home"), |s| (s.label, s.icon));
        Self {
            key: route.key,
            label,
            icon,
            variant: if focused { "focused" } else { "light" },
            icon_tint: if focused { "navActive" } else { "inkFaint" },
            label_color: if focused { "navActive" } else { "inkMuted" },
            typography: if focused {
                "tabLabelFocused"
            } else {
                "tabLabel"
            },
            selected: focused.then_some(true),
        }
    }
}

#[derive(Debug, PartialEq)]
pub struct Bar<'a> {
    pub buttons: Vec<Button<'a>>,
    pub scheme: &'static str,
    pub surface: Surface,
    pub pill: Option<Surface>,
}

impl Bar<'_> {
    pub const GLASS_BACKGROUND: &str = "glassSurfaceStrong";
    pub const OVERLAY_POINTER_EVENTS: &str = "none";
    pub const BORDER_WIDTH: u8 = 1;
    /// Theme spacing keys for the absolute wrapper and sliding pill.
    pub const SIDE: &str = "6";
    pub const BOTTOM: &str = "11";
    pub const PILL_INSET: &str = "2";
    pub const TRANSFORMS: [&str; 3] = ["translateX", "scaleX", "scaleY"];
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Refresh {
    Documents(u32),
    Tasks(u32),
}

fn refresh(name: &str, companion: Option<Companion>) -> Option<Refresh> {
    let Some(Companion::Alias(id)) = companion else {
        return None;
    };
    match name {
        "Documents" => Some(Refresh::Documents(id)),
        "Tasks" => Some(Refresh::Tasks(id)),
        _ => None,
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Effect<'a> {
    Motion(Motion),
    Refresh(Refresh),
    ToastShort(String),
    Alert {
        title_key: &'static str,
        message: String,
    },
    PreventDefault,
    PopToTop {
        target: Option<&'a str>,
    },
    Navigate {
        tab: &'a str,
        screen: Option<&'static str>,
    },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TabPress<'a> {
    pub target: &'a str,
    pub can_prevent_default: bool,
}

/// The host reports cancellation by other listeners from emit. The controller
/// runs its own registered listener once, even if another listener cancelled.
/// get_state is the live navigation snapshot at interception time.
pub trait Host<'a> {
    fn emit(&mut self, event: TabPress<'a>) -> bool;
    fn get_state(&mut self) -> Navigation<'a>;
    fn send(&mut self, effect: Effect<'a>);
}

#[derive(Debug, PartialEq)]
pub struct Frame<'a> {
    pub bar: Option<Bar<'a>>,
    pub ready: bool,
    pub pill_width: f64,
    /// Apply in order after the commit, even if the bar is hidden.
    pub effects: Vec<Effect<'a>>,
}

#[derive(Clone, Copy, Eq, PartialEq)]
struct Dependencies {
    index: usize,
    routes: u64,
    dispatch: u64,
    companion: Option<Companion>,
}

/// Keep one instance for the lifetime of the mounted bar, including hidden
/// commits. Start the shared translation at zero and the shared scale at one.
#[derive(Default)]
pub struct Tabs {
    layouts: Vec<Option<Layout>>,
    dirty: bool,
    initialized: bool,
    count: usize,
    previous: Option<Dependencies>,
}

impl Tabs {
    pub const INITIAL: Motion = Motion::Set {
        translate_x: 0.0,
        scale: 1.0,
    };

    /// Submit measured buttons before the next commit. Sparse array length
    /// follows the highest reported index, not the number of measurements.
    pub fn layout(&mut self, index: usize, layout: Layout) {
        if index >= self.count
            || !layout.x.is_finite()
            || !layout.width.is_finite()
            || layout.width < 0.0
        {
            return;
        }
        if self.layouts.len() <= index {
            self.layouts.resize(index + 1, None);
        }
        self.layouts[index] = Some(layout);
        self.dirty = true;
    }

    fn movement(&mut self, x: f64) -> Motion {
        if !self.initialized {
            self.initialized = true;
            return Motion::Set {
                translate_x: x,
                scale: 1.0,
            };
        }
        Motion::Spring {
            translate_x: Spring {
                to: x,
                damping: 22,
                stiffness: 220,
            },
            scale: [
                Spring {
                    to: 1.06,
                    damping: 16,
                    stiffness: 320,
                },
                Spring {
                    to: 1.0,
                    damping: 18,
                    stiffness: 220,
                },
            ],
        }
    }

    pub fn render<'a>(&mut self, props: &Props<'a>) -> Frame<'a> {
        let Navigation { routes, index } = props.state;
        let next = Dependencies {
            index,
            routes: props.routes_revision,
            dispatch: props.dispatch_revision,
            companion: props.companions.active(),
        };
        let measure = self.dirty
            || self.count != routes.len()
            || self.previous.is_none_or(|old| old.index != index);
        self.count = routes.len();
        self.dirty = false;
        let ready = self.count > 0 && self.layouts.len() == self.count;
        let active = self.layouts.get(index).copied().flatten().filter(|_| ready);
        let mut effects = Vec::new();
        if measure && let Some(layout) = active {
            effects.push(Effect::Motion(self.movement(layout.x)));
        }
        if self.previous.replace(next) != Some(next)
            && let Some(route) = routes.get(index)
            && let Some(action) = refresh(route.name, next.companion)
        {
            effects.push(Effect::Refresh(action));
        }
        let bar = (!props.state.hidden()).then(|| {
            let (surface, pill) = if props.platform == Platform::Ios && props.glass_supported {
                (
                    Surface::Glass {
                        effect: "clear",
                        tint: "glassBarTint",
                        interactive: false,
                    },
                    Surface::Glass {
                        effect: "clear",
                        tint: "navActiveBg",
                        interactive: true,
                    },
                )
            } else {
                (
                    Surface::Blur {
                        amount: 22,
                        fallback: "glassPill",
                        overlay: "glassSurfaceStrong",
                        border: "glassPillBorder",
                    },
                    Surface::Solid("navActiveBg"),
                )
            };
            Bar {
                buttons: routes
                    .iter()
                    .enumerate()
                    .map(|(i, r)| Button::new(r, i == index))
                    .collect(),
                scheme: if props.dark { "dark" } else { "light" },
                surface,
                pill: ready.then_some(pill),
            }
        });
        Frame {
            bar,
            ready,
            pill_width: active.map_or(0.0, |layout| layout.width),
            effects,
        }
    }

    /// The registered stack listener can also receive native tabPress events
    /// independently of a visible button. Returns whether it prevented default.
    pub fn intercept<'a>(tab: Tab, props: &Props<'a>, host: &mut impl Host<'a>) -> bool {
        let descriptor = tab.screen();
        if let Some(label) = props.companions.blocked_label(tab) {
            let message =
                format!("You don't have access to {label}. Ask the primary parent to enable it.");
            host.send(if props.platform == Platform::Android {
                Effect::ToastShort(message)
            } else {
                Effect::Alert {
                    title_key: "alerts.shared.permissionNeeded",
                    message,
                }
            });
            host.send(Effect::PreventDefault);
            return true;
        }
        let live = host.get_state();
        let Some(index) = live.routes.iter().position(|r| r.name == descriptor.name) else {
            return false;
        };
        if index != live.index {
            return false;
        }
        let nested = live.routes[index].nested;
        let Some(routes) = nested.routes else {
            return false;
        };
        let action = if routes.len() > 1 {
            Effect::PopToTop {
                target: nested.key.filter(|key| !key.is_empty()),
            }
        } else if matches!(tab, Tab::Appointments | Tab::Tasks)
            && routes
                .get(nested.index.unwrap_or(0))
                .copied()
                .flatten()
                .is_some_and(|name| !name.is_empty() && name != descriptor.root)
        {
            Effect::Navigate {
                tab: descriptor.name,
                screen: Some(descriptor.root),
            }
        } else {
            return false;
        };
        host.send(Effect::PreventDefault);
        host.send(action);
        true
    }

    /// A button press uses the rendered focus for switching. The separate
    /// focus effect is driven only by a subsequent render with new dependencies.
    pub fn press<'a>(&self, props: &Props<'a>, index: usize, host: &mut impl Host<'a>) {
        let Some(route) = props.state.routes.get(index) else {
            return;
        };
        if props.state.hidden() {
            return;
        }
        let cancelled = host.emit(TabPress {
            target: route.key,
            can_prevent_default: true,
        });
        let intercepted = screen(route.name).is_some_and(|s| Self::intercept(s.tab, props, host));
        if index != props.state.index && !cancelled && !intercepted {
            if let Some(action) = refresh(route.name, props.companions.active()) {
                host.send(Effect::Refresh(action));
            }
            host.send(Effect::Navigate {
                tab: route.name,
                screen: root(route.name),
            });
        }
    }
}
