//! ExpensesMainScreen. Commit the current snapshot before delivering any of
//! its inert intents. The host owns selection, access, focus and all I/O.

use crate::expense_list::{self as list, Companion, Formatter, Marker, Mode, Row, State};

/// One entry per companion. Supply only string list failures and numeric
/// last-success times. Summary failures and global errors are unrelated.
pub struct Load<'a> {
    pub companion: Companion<'a>,
    pub failure: Option<&'a str>,
    pub last_loaded_at: Option<f64>,
}

#[derive(Clone, Copy, Default)]
pub struct Input<'a> {
    pub state: State<'a>,
    pub loads: &'a [Load<'a>],
    pub loading: bool,
    pub processing_payment: bool,
    pub focused: bool,
    /// Host identity aliases for the React array, dispatch and navigation.
    pub companions_identity: u64,
    pub dispatch: u64,
    pub navigation: u64,
}

impl<'a> Input<'a> {
    fn load(&self) -> Option<&'a Load<'a>> {
        let id = self.state.selected?;
        match id.0 {
            "" | "__proto__" | "constructor" | "prototype" => None,
            _ => self.loads.iter().find(|entry| entry.companion == id),
        }
    }

    fn context(&self, mode: Mode) -> list::Context {
        list::Context {
            mode,
            focused: self.focused,
            busy: self.processing_payment,
            dispatch: self.dispatch,
            navigation: self.navigation,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Ready,
    Error,
    Loading,
    Empty,
}

fn phase(count: usize, failed: bool, loading: bool, hydrated: bool) -> Phase {
    if count > 0 {
        Phase::Ready
    } else if failed {
        Phase::Error
    } else if loading || !hydrated {
        Phase::Loading
    } else {
        Phase::Empty
    }
}

pub struct Icon {
    pub name: &'static str,
    pub size: u8,
    pub color: &'static str,
}

pub struct EmptyState {
    pub test_id: &'static str,
    pub icon: Icon,
    pub title: &'static str,
    pub description: &'static str,
    pub action_label: &'static str,
    pub action_icon: Icon,
}

const EMPTY: EmptyState = EmptyState {
    test_id: "expenses-empty",
    icon: Icon {
        name: "wallet-outline",
        size: 42,
        color: "blueText",
    },
    title: "No expenses yet",
    description: "Vet bills, food and insurance will add up here, so the year's spend is a number, not a shoebox.",
    action_label: "Add first expense",
    action_icon: Icon {
        name: "add",
        size: 18,
        color: "ctaText",
    },
};

pub struct Selector<'a> {
    pub companions: &'a [Companion<'a>],
    pub selected: Option<Companion<'a>>,
    pub show_add: bool,
    pub required_permission: &'static str,
    pub permission_label: &'static str,
}

pub struct Stale {
    pub test_id: &'static str,
    pub last_loaded_at: Option<f64>,
}

pub struct Yearly<'a> {
    pub props: list::SummaryProps<'a>,
    pub disable_swipe: bool,
    pub opacity: f64,
    pub role: &'static str,
    pub accessibility_label: &'static str,
}

pub struct Section<'a> {
    pub mode: Mode,
    pub title: &'static str,
    pub empty: Option<&'static str>,
    pub rows: Vec<Row<'a>>,
}

impl<'a> Section<'a> {
    fn build(
        mode: Mode,
        items: Vec<&'a list::Expense<'a>>,
        input: Input<'a>,
        binding: &list::List<'a>,
        host: &impl Formatter,
    ) -> Self {
        let (title, empty) = match mode {
            Mode::InApp => ("Recent in-app expenses", "No in-app expenses yet"),
            Mode::External => ("Recent external expenses", "No external expenses yet"),
        };
        Self {
            mode,
            title,
            empty: items.is_empty().then_some(empty),
            rows: items
                .into_iter()
                .filter_map(|item| {
                    let mut row = binding.bind_recent(item, input.context(mode), host)?;
                    if mode == Mode::External {
                        row.card.marker = Some(Marker::Paid {
                            text: "Paid",
                            checkbox: None,
                        });
                    }
                    Some(row)
                })
                .collect(),
        }
    }

    pub fn show_view_more(&self) -> bool {
        !self.rows.is_empty()
    }
}

pub struct Content<'a> {
    pub stale: Option<Stale>,
    pub yearly: Yearly<'a>,
    /// Always in-app, then external. Row keys are the original expense IDs.
    pub sections: [Section<'a>; 2],
}

pub enum Body<'a> {
    Loading { test_id: &'static str },
    Error { test_id: &'static str },
    Empty(EmptyState),
    Content(Box<Content<'a>>),
}

pub struct View<'a> {
    binding: list::List<'a>,
    pub title: &'static str,
    pub show_back: bool,
    pub right_icon: &'static str,
    pub glass: bool,
    pub show_vertical_indicator: bool,
    /// Transparent full-screen View, last sibling after the glass header.
    /// The native host handles hit testing. This does not disable callbacks.
    pub overlay: bool,
    pub selector: Option<Selector<'a>>,
    pub body: Body<'a>,
}

#[derive(Clone, Copy)]
pub enum Control<'a> {
    Back { can_go_back: bool },
    HeaderAdd,
    Select(Companion<'a>),
    Retry,
    AddFirst,
    Yearly,
    ViewMore(Mode),
}

#[derive(Clone, Copy)]
pub enum Intent<'a> {
    Shared(list::Intent<'a>),
    AddExpense,
    ExpensesList(Mode),
    /// fetchExpensesForCompanion followed by the background wrapper.
    Retry(Companion<'a>),
}

impl<'a> View<'a> {
    /// Only controls present on this still-current view may emit an intent.
    pub fn press(&self, owner: &Dashboard, control: Control<'a>) -> Option<Intent<'a>> {
        if !self.binding.is_current(&owner.screen) {
            return None;
        }
        match control {
            Control::Back { can_go_back } => self
                .binding
                .back(&owner.screen, can_go_back)
                .map(Intent::Shared),
            Control::HeaderAdd => Some(Intent::AddExpense),
            Control::Select(id) if self.selector.is_some() => {
                self.binding.select(&owner.screen, id).map(Intent::Shared)
            }
            Control::Retry => {
                let visible = match &self.body {
                    Body::Error { .. } => true,
                    Body::Content(c) => c.stale.is_some(),
                    _ => false,
                };
                self.binding
                    .header
                    .selected
                    .filter(|c| visible && !c.0.is_empty())
                    .map(Intent::Retry)
            }
            Control::AddFirst if matches!(self.body, Body::Empty(_)) => Some(Intent::AddExpense),
            Control::Yearly if matches!(self.body, Body::Content(_)) => {
                Some(Intent::ExpensesList(Mode::InApp))
            }
            Control::ViewMore(mode) => {
                let Body::Content(content) = &self.body else {
                    return None;
                };
                content
                    .sections
                    .iter()
                    .any(|section| section.mode == mode && section.show_view_more())
                    .then_some(Intent::ExpensesList(mode))
            }
            _ => None,
        }
    }
}

/// A missing selection may produce a default selection. A selected companion
/// may instead produce exactly one focus or hydrated refresh.
pub enum Effect<'a> {
    SelectFirst(Companion<'a>),
    Refresh(list::Refresh<'a>),
}

pub struct Commit<'a> {
    pub phase: Phase,
    /// A null screen still runs hooks.
    pub view: Option<View<'a>>,
    pub effect: Option<Effect<'a>>,
    /// The local setter runs after the dispatch effects when its dependencies
    /// change. A different value needs another commit with the latest snapshot.
    pub empty_update: Option<bool>,
    pub needs_render: bool,
}

struct SelectionDeps {
    array: u64,
    selected: Option<String>,
    dispatch: u64,
}

#[derive(Default)]
pub struct Dashboard {
    screen: list::Screen,
    selection: Option<SelectionDeps>,
    counts: Option<(usize, usize, bool)>,
    show_empty: bool,
}

impl Dashboard {
    pub fn unmount(&mut self) {
        *self = Self::default();
    }

    pub fn press_row<'a>(&self, callback: &list::Callback<'a>) -> Option<Intent<'a>> {
        callback.press(&self.screen).map(Intent::Shared)
    }

    fn default_selection<'a>(&mut self, input: Input<'a>) -> Option<Effect<'a>> {
        let state = input.state;
        let selected = state.selected.map(|c| c.0);
        let changed = self.selection.as_ref().is_none_or(|old| {
            old.array != input.companions_identity
                || old.dispatch != input.dispatch
                || old.selected.as_deref() != selected
        });
        self.selection = Some(SelectionDeps {
            array: input.companions_identity,
            dispatch: input.dispatch,
            selected: selected.map(str::to_owned),
        });
        if changed && selected.is_none_or(str::is_empty) {
            state.companions.first().copied().map(Effect::SelectFirst)
        } else {
            None
        }
    }

    pub fn commit<'a>(&mut self, input: Input<'a>, host: &impl Formatter) -> Commit<'a> {
        let state = input.state;
        let hydrated = state.has_hydrated();
        let ordered = state.expenses();
        let recent = |mode: Mode| {
            ordered
                .iter()
                .copied()
                .filter(|item| item.source == Some(mode.source()))
                .take(2)
                .collect::<Vec<_>>()
        };
        let in_app = recent(Mode::InApp);
        let external = recent(Mode::External);
        let counts = (external.len(), in_app.len(), hydrated);
        let total = counts.0 + counts.1;
        let load = input.load();
        let failed = load.and_then(|e| e.failure).is_some_and(|s| !s.is_empty());
        let phase = phase(total, failed, input.loading, hydrated);

        // Only commit the shared header, scope and refresh dependencies.
        // Binding recent rows below avoids formatting hidden or older items.
        let mut binding = self.screen.commit(
            State {
                items: &[],
                ..state
            },
            input.context(Mode::InApp),
            host,
        );
        let effect = self
            .default_selection(input)
            .or_else(|| binding.refresh.take().map(Effect::Refresh));
        let empty_update =
            (self.counts.replace(counts) != Some(counts)).then_some(total == 0 && hydrated);
        let needs_render = empty_update.is_some_and(|value| value != self.show_empty);
        let show_empty = self.show_empty;
        if let Some(value) = empty_update {
            self.show_empty = value;
        }

        let view = (!state.companions.is_empty()).then(|| {
            let header = &binding.header;
            let body = match phase {
                Phase::Error => Body::Error {
                    test_id: "expenses-load-error",
                },
                Phase::Loading => Body::Loading {
                    test_id: "expenses-loading",
                },
                _ if show_empty => Body::Empty(EMPTY),
                _ => Body::Content(Box::new(Content {
                    stale: (failed && total > 0).then(|| Stale {
                        test_id: "expenses-stale-banner",
                        last_loaded_at: load.and_then(|e| e.last_loaded_at),
                    }),
                    yearly: Yearly {
                        props: list::SummaryProps { ..header.summary },
                        disable_swipe: true,
                        opacity: 0.85,
                        role: "button",
                        accessibility_label: "View yearly spend summary",
                    },
                    sections: [
                        Section::build(Mode::InApp, in_app, input, &binding, host),
                        Section::build(Mode::External, external, input, &binding, host),
                    ],
                })),
            };
            let selector = (!matches!(body, Body::Empty(_))).then_some(Selector {
                companions: header.companions,
                selected: header.selected,
                show_add: header.show_add,
                required_permission: header.required_permission,
                permission_label: header.permission_label,
            });
            View {
                title: header.title,
                show_back: header.show_back,
                right_icon: "addIconDark",
                glass: header.glass,
                show_vertical_indicator: binding.show_vertical_indicator,
                overlay: input.loading || input.processing_payment,
                selector,
                body,
                binding,
            }
        });
        Commit {
            phase,
            view,
            effect,
            empty_update,
            needs_render,
        }
    }
}
