//! Read-only TasksListScreen projection. Supply only authorized snapshots
//! and mount-local aliases. All actions describe props for the current view.
//! The caller owns translations, native refs, timing and event delivery.

use std::{cmp::Ordering, collections::HashSet, rc::Rc};

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];
const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];

/// Host-local Gregorian calendar date. No implicit UTC conversion or clock.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Date {
    year: i32,
    month: u8,
    day: u8,
}

impl Date {
    /// Ordinary civil years, excluding the JS constructor's 0..99 remapping.
    pub fn new(year: i32, month: u8, day: u8) -> Option<Self> {
        if !(100..=9999).contains(&year) || !(1..=12).contains(&month) {
            return None;
        }
        let date = Self { year, month, day };
        (1..=date.length()).contains(&day).then_some(date)
    }

    pub fn parts(self) -> (i32, u8, u8) {
        (self.year, self.month, self.day)
    }

    pub fn key(self) -> String {
        format!("{}-{:02}-{:02}", self.year, self.month, self.day)
    }

    pub(crate) fn length(self) -> u8 {
        match self.month {
            2 if self.year % 4 == 0 && (self.year % 100 != 0 || self.year % 400 == 0) => 29,
            2 => 28,
            4 | 6 | 9 | 11 => 30,
            _ => 31,
        }
    }

    fn month_name(self) -> &'static str {
        MONTHS[usize::from(self.month - 1)]
    }

    // Sakamoto's Gregorian offsets for the first of each month, Sunday = 0.
    pub(crate) fn first_weekday(self) -> u8 {
        let y = self.year - i32::from(self.month < 3);
        let offset = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4][usize::from(self.month - 1)];
        ((y + y / 4 - y / 100 + y / 400 + offset + 1) % 7) as u8
    }

    fn adjacent_first(self, next: bool) -> Self {
        let index = self.year * 12 + i32::from(self.month) - 1 + if next { 1 } else { -1 };
        Self {
            year: index / 12,
            month: (index % 12 + 1) as u8,
            day: 1,
        }
    }
}

/// Both dates initially refer to the same seed. A raw date change is
/// independent of the month, including for a selection outside the strip.
#[derive(Clone, Copy)]
pub struct Selection {
    pub selected: Date,
    pub current_month: Date,
}

impl Selection {
    pub fn new(initial: Option<Date>, today: Date) -> Self {
        let seed = initial.unwrap_or(today);
        Self {
            selected: seed,
            current_month: seed,
        }
    }

    pub fn select(&mut self, date: Date) {
        self.selected = date;
    }

    pub fn change_month(&mut self, month: Date) {
        self.current_month = month;
        self.selected = Date { day: 1, ..month };
    }
}

pub trait Host {
    /// JS Date.toISOString() of this local midnight, including its local
    /// offset and any DST normalization. Used only as the native list key.
    fn midnight_key(&self, date: Date) -> String;

    /// Override with the host's default localeCompare for noncanonical strings.
    /// The default covers YYYY-MM-DD and fixed-width numerical ISO times.
    fn compare(&self, left: &str, right: &str) -> Ordering {
        left.cmp(right)
    }
}

pub struct Arrow {
    pub label: &'static str,
    pub image: &'static str,
    pub target: Option<Date>,
}

pub struct Day {
    pub date: Date,
    pub key: String,
    pub day_name: &'static str,
    pub day_number: String,
    pub month_name: &'static str,
    pub today: bool,
    pub selected: bool,
    pub disabled: bool,
    pub has_task: bool,
    pub indicator: bool,
    pub accessibility_label: String,
}

impl Day {
    /// The radio's selected and disabled states are also its accessibility state.
    pub fn press(&self) -> Option<Date> {
        (!self.disabled).then_some(self.date)
    }
}

pub struct Month {
    pub title: String,
    pub previous: Arrow,
    pub next: Arrow,
    pub days: Vec<Day>,
    pub initial_scroll_index: Option<usize>,
}

impl Month {
    pub const ARROW_ROLE: &str = "button";
    pub const DAY_ROLE: &str = "radio";
    pub const ACTIVE_OPACITY: f64 = 0.7;
    pub const HORIZONTAL: bool = true;
    pub const SHOW_INDICATOR: bool = false;

    /// FlatList length and offset, including the 8 point inter-item gap.
    pub fn layout(index: usize) -> (f64, f64) {
        (70.5, index as f64 * (70.5 + 8.0))
    }

    pub fn new(selection: Selection, today: Date, marks: &HashSet<&str>, host: &impl Host) -> Self {
        let month = selection.current_month;
        let previous = month.adjacent_first(false);
        let next = month.adjacent_first(true);
        let leading = month.first_weekday();
        let limit = leading + month.length();
        let count = limit.next_multiple_of(7);
        let mut days = Vec::with_capacity(usize::from(count));
        for index in 0..count {
            let date = if index < leading {
                Date {
                    day: previous.length() + index + 1 - leading,
                    ..previous
                }
            } else if index >= limit {
                Date {
                    day: index + 1 - limit,
                    ..next
                }
            } else {
                Date {
                    day: index + 1 - leading,
                    ..month
                }
            };
            let day_name = DAYS[usize::from(index % 7)];
            let has_task = marks.contains(date.key().as_str());
            let suffix = if has_task { ", has tasks" } else { "" };
            let selected = date == selection.selected;
            days.push(Day {
                date,
                key: host.midnight_key(date),
                day_name,
                day_number: format!("{:02}", date.day),
                month_name: date.month_name(),
                today: date == today,
                selected,
                disabled: date.month != month.month,
                has_task,
                indicator: has_task && !selected,
                accessibility_label: format!("{day_name} {}{suffix}", date.day),
            });
        }
        Self {
            title: format!("{} {}", month.month_name(), month.year),
            previous: Arrow {
                label: "Previous month",
                image: "leftArrowIcon",
                target: (previous.year >= 100).then_some(previous),
            },
            next: Arrow {
                label: "Next month",
                image: "rightArrowIcon",
                target: (next.year <= 9999).then_some(next),
            },
            initial_scroll_index: days.iter().position(|d| d.selected),
            days,
        }
    }
}

/// Host timer identity. Cancel both handles during cleanup even if one fired.
#[derive(Clone)]
pub struct Timer(Rc<()>);

impl PartialEq for Timer {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}
impl Eq for Timer {}

pub enum TimerIntent {
    Schedule { timer: Timer, after_ms: u32 },
    Clear(Timer),
}

#[derive(PartialEq)]
struct Dependencies {
    auto: bool,
    length: usize,
    index: Option<usize>,
}

pub struct ScrollToIndex {
    pub index: usize,
    pub view_position: f64,
    pub animated: bool,
}

#[derive(Default)]
pub struct Scroll {
    deps: Option<Dependencies>,
    timers: Vec<(Timer, bool)>,
}

impl Scroll {
    /// Run after commit. Ref availability gates the effect but is not a
    /// dependency. A changed set of task marks alone does not reschedule.
    pub fn sync(&mut self, month: &Month, auto: bool, attached: bool) -> Vec<TimerIntent> {
        let deps = Dependencies {
            auto,
            length: month.days.len(),
            index: month.initial_scroll_index,
        };
        if self.deps.as_ref() == Some(&deps) {
            return vec![];
        }
        let mut effects = self.unmount();
        if auto && attached && deps.length != 0 && deps.index.is_some() {
            for after_ms in [100, 400] {
                let timer = Timer(Rc::new(()));
                self.timers.push((timer.clone(), false));
                effects.push(TimerIntent::Schedule { timer, after_ms });
            }
        }
        self.deps = Some(deps);
        effects
    }

    /// The host delivers the corresponding timer at most once. A detached
    /// ref consumes the callback without a scroll.
    pub fn fire(&mut self, timer: &Timer, attached: bool) -> Option<ScrollToIndex> {
        let (_, fired) = self.timers.iter_mut().find(|(t, _)| t == timer)?;
        if std::mem::replace(fired, true) || !attached {
            return None;
        }
        Some(ScrollToIndex {
            index: self.deps.as_ref()?.index?,
            view_position: 0.5,
            animated: true,
        })
    }

    pub fn unmount(&mut self) -> Vec<TimerIntent> {
        self.deps = None;
        self.timers
            .drain(..)
            .map(|(timer, _)| TimerIntent::Clear(timer))
            .collect()
    }

    /// Inert diagnostic only. Failure never schedules another attempt.
    pub fn failed(index: usize) -> (&'static str, usize) {
        ("ScrollToIndex failed:", index)
    }
}

/// String aliases retain the distinction between absent and empty IDs.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Id<'a>(pub &'a str);

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Avatar {
    Empty,
    Image(u64),
}

pub struct Companion<'a> {
    pub id: Id<'a>,
    pub name: &'a str,
    pub avatar: Option<Avatar>,
}

#[derive(Default)]
pub struct Viewer<'a> {
    pub parent_id: Option<Id<'a>>,
    pub id: Option<Id<'a>>,
    pub first_name: Option<&'a str>,
    pub avatar: Option<Avatar>,
}

/// Keep the original details opaque. Only the exact taskType discriminator
/// is needed to decide whether to supply the observational callback.
#[derive(Clone, Copy)]
pub struct Details<'a> {
    pub handle: u64,
    pub task_type: Option<&'a str>,
}

pub struct Task<'a> {
    pub id: Id<'a>,
    pub companion_id: Id<'a>,
    pub category: &'a str,
    pub subcategory: Option<&'a str>,
    pub title: &'a str,
    pub date: &'a str,
    pub time: Option<&'a str>,
    pub status: &'a str,
    pub assigned_to: Option<Id<'a>>,
    pub details: Option<Details<'a>>,
}

pub struct Snapshot<'a> {
    pub category: &'a str,
    pub companions: &'a [Companion<'a>],
    pub selected: Option<Id<'a>>,
    pub viewer: Option<&'a Viewer<'a>>,
    pub tasks: &'a [Task<'a>],
    pub parent_available: bool,
}

pub fn category_label(category: &str) -> &str {
    match category {
        "health" => "Health",
        "hygiene" => "Hygiene",
        "dietary" => "Dietary",
        "custom" => "Custom",
        other => other,
    }
}

fn priority(status: &str) -> u8 {
    match status.to_uppercase().as_str() {
        "PENDING" | "IN_PROGRESS" | "OVERDUE" => 0,
        "CANCELLED" => 2,
        _ => 1,
    }
}

/// selectAllTasksByCategory. Keep equal rows stable and sort only a new
/// collection of references. This screen does not expand recurring dates.
pub fn by_category<'a>(input: &Snapshot<'a>, host: &impl Host) -> Vec<&'a Task<'a>> {
    let Some(id) = input.selected.filter(|id| !id.0.is_empty()) else {
        return Vec::new();
    };
    let mut tasks: Vec<_> = input
        .tasks
        .iter()
        .filter(|t| t.companion_id == id && t.category == input.category)
        .collect();
    tasks.sort_by(|a, b| {
        priority(a.status)
            .cmp(&priority(b.status))
            .then_with(|| host.compare(b.date, a.date))
            .then_with(|| {
                match (
                    a.time.filter(|s| !s.is_empty()),
                    b.time.filter(|s| !s.is_empty()),
                ) {
                    (Some(x), Some(y)) => host.compare(x, y),
                    (Some(_), None) => Ordering::Less,
                    (None, Some(_)) => Ordering::Greater,
                    (None, None) => Ordering::Equal,
                }
            })
    });
    tasks
}

#[derive(Clone, PartialEq, Eq)]
pub enum Navigation<'a> {
    GoBack,
    AddTask { prefill_date: String },
    HomeStackAddCompanion,
    TaskView(Id<'a>),
    EditTask(Id<'a>),
    ObservationalTool(Id<'a>),
}

pub struct Header<'a> {
    pub title: String,
    pub back: Navigation<'a>,
    pub glass: bool,
    pub right_icon: Option<&'static str>,
    pub right_press: Option<Navigation<'a>>,
    pub right_accessibility_key: &'static str,
}

pub struct CompanionSelector<'a> {
    pub companions: &'a [Companion<'a>],
    pub selected: Option<Id<'a>>,
    pub show_add_button: bool,
    pub required_permission: &'static str,
    pub permission_label: &'static str,
}

#[derive(PartialEq, Eq)]
pub struct SelectCompanion<'a>(pub Id<'a>);

impl<'a> CompanionSelector<'a> {
    /// Just the onSelect intent. Visibility and access remain host-owned.
    pub fn select(&self, id: Option<Id<'a>>) -> Option<SelectCompanion<'a>> {
        id.filter(|id| !id.0.is_empty()).map(SelectCompanion)
    }
}

pub struct Empty<'a> {
    pub title_key: &'static str,
    pub category_argument: Option<String>,
    pub description_key: &'static str,
    pub action_key: &'static str,
    /// The action remains visible even if the optional parent is absent.
    pub navigation: Option<Navigation<'a>>,
}

pub struct Card<'a> {
    pub title: &'a str,
    pub category_label: &'a str,
    pub subcategory_label: Option<&'a str>,
    pub date: &'a str,
    pub time: Option<&'a str>,
    pub companion_name: &'a str,
    pub companion_avatar: Option<Avatar>,
    pub assigned_to_name: Option<&'a str>,
    pub assigned_to_avatar: Option<Avatar>,
    pub status: &'a str,
    pub on_view: Navigation<'a>,
    pub on_edit: Navigation<'a>,
    /// Prop presence only. There is deliberately no completion operation.
    pub has_completion_callback: bool,
    pub on_take: Option<Navigation<'a>>,
    pub show_edit_action: bool,
    pub show_complete_button: bool,
    pub category: &'a str,
    pub details: Option<Details<'a>>,
}

pub(crate) fn card<'a>(
    task: &Task<'a>,
    companion: &Companion<'a>,
    viewer: Option<&Viewer<'a>>,
) -> Card<'a> {
    let status = task.status.to_uppercase();
    let self_id = viewer.and_then(|v| v.parent_id.or(v.id));
    // JS strict equality also matches two absent values.
    let own = task.assigned_to == self_id;
    let observational = task.category == "health"
        && task.details.and_then(|d| d.task_type) == Some("take-observational-tool");
    Card {
        title: task.title,
        category_label: category_label(task.category),
        subcategory_label: task.subcategory.filter(|s| !s.is_empty()),
        date: task.date,
        time: task.time,
        companion_name: companion.name,
        companion_avatar: companion.avatar,
        assigned_to_name: own.then(|| {
            viewer
                .and_then(|v| v.first_name)
                .filter(|n| !n.is_empty())
                .unwrap_or("User")
        }),
        assigned_to_avatar: viewer.filter(|_| own).and_then(|v| v.avatar),
        status: task.status,
        on_view: Navigation::TaskView(task.id),
        on_edit: Navigation::EditTask(task.id),
        has_completion_callback: true,
        on_take: observational.then_some(Navigation::ObservationalTool(task.id)),
        show_edit_action: !matches!(status.as_str(), "COMPLETED" | "CANCELLED"),
        show_complete_button: status == "PENDING",
        category: task.category,
        details: task.details,
    }
}

pub struct Row<'a> {
    pub key: Id<'a>,
    /// A missing companion yields a null renderItem, still occupying a
    /// position in FlatList.data and suppressing ListEmptyComponent.
    pub card: Option<Card<'a>>,
}

pub struct List<'a> {
    pub header: Header<'a>,
    pub companion_selector: CompanionSelector<'a>,
    pub month: Month,
    pub auto_scroll: bool,
    pub show_vertical_indicator: bool,
    pub extra_data: String,
    pub dates_with_tasks: Vec<&'a str>,
    pub rows: Vec<Row<'a>>,
    pub empty: Option<Empty<'a>>,
}

pub fn render<'a>(
    input: &Snapshot<'a>,
    selection: Selection,
    today: Date,
    host: &impl Host,
) -> List<'a> {
    let label = category_label(input.category);
    let date = selection.selected.key();
    let has_companions = !input.companions.is_empty();
    let add = || Navigation::AddTask {
        prefill_date: date.clone(),
    };
    let header = Header {
        title: format!("{label} tasks"),
        back: Navigation::GoBack,
        glass: false,
        right_icon: has_companions.then_some("addIconDark"),
        right_press: has_companions.then(add),
        right_accessibility_key: "tasks.addTaskAccessibilityLabel",
    };
    let companion_selector = CompanionSelector {
        companions: input.companions,
        selected: input.selected,
        show_add_button: false,
        required_permission: "tasks",
        permission_label: "tasks",
    };
    let mut marks = HashSet::new();
    let mut dates_with_tasks = Vec::new();
    let mut rows = Vec::new();
    let companion = input
        .companions
        .iter()
        .find(|c| Some(c.id) == input.selected);
    for task in by_category(input, host) {
        if marks.insert(task.date) {
            dates_with_tasks.push(task.date);
        }
        if task.date == date {
            rows.push(Row {
                key: task.id,
                card: companion.map(|c| card(task, c, input.viewer)),
            });
        }
    }
    let empty = rows.is_empty().then(|| {
        if has_companions {
            Empty {
                title_key: "tasks.emptyCategoryTitle",
                category_argument: Some(label.to_lowercase()),
                description_key: "tasks.emptyCategoryDescription",
                action_key: "tasks.addTask",
                navigation: Some(add()),
            }
        } else {
            Empty {
                title_key: "tasks.emptyNoCompanionTitle",
                category_argument: None,
                description_key: "tasks.emptyNoCompanionDescription",
                action_key: "tasks.addCompanion",
                navigation: input
                    .parent_available
                    .then_some(Navigation::HomeStackAddCompanion),
            }
        }
    });
    let selected = input.selected.map_or("none", |id| id.0);
    List {
        header,
        companion_selector,
        month: Month::new(selection, today, &marks, host),
        auto_scroll: true,
        show_vertical_indicator: false,
        extra_data: format!("{selected}-{date}"),
        dates_with_tasks,
        rows,
        empty,
    }
}
