//! Read-only TasksMainScreen. Supply authorized display snapshots with
//! mount-local aliases. Keep one Dashboard per owner and discard on sign-out.
//! The caller delivers effects after commit and owns every external operation.

use crate::mixed_dates::{Rank, first_index};
use crate::task_list::{
    self, Card, Companion, CompanionSelector, Date, Host, Id, Month, Navigation, Selection, Task,
    Viewer,
};
use std::{cmp::Ordering, collections::HashSet, rc::Rc};

/// React dependencies distinguish undefined, null, and an empty string.
#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum Field<T> {
    #[default]
    Omitted,
    Null,
    Value(T),
}

impl<T> Field<T> {
    fn map<U>(self, f: impl FnOnce(T) -> U) -> Field<U> {
        match self {
            Self::Omitted => Field::Omitted,
            Self::Null => Field::Null,
            Self::Value(v) => Field::Value(f(v)),
        }
    }

    fn value(self) -> Option<T> {
        match self {
            Self::Value(v) => Some(v),
            _ => None,
        }
    }
}

/// For optional properties represented by None in the shared list input.
/// A present string (even "") or details handle always takes precedence.
#[derive(Clone, Copy, Default)]
pub struct Nulls {
    pub assigned_to: bool,
    pub time: bool,
    pub details: bool,
}

pub struct Item<'a> {
    pub task: Task<'a>,
    pub frequency: Option<&'a str>,
    pub end: Option<&'a str>,
    pub nulls: Nulls,
}

#[derive(Clone, Copy)]
pub struct Load<'a> {
    pub companion: Id<'a>,
    pub hydrated: bool,
    /// Only strings enter the failure map. Omit other JS types.
    pub failure: Option<&'a str>,
    /// Only numbers enter the timestamp map. Zero is a valid timestamp.
    pub loaded_at: Option<f64>,
}

/// Stable aliases for React dependency identities, independent of data equality.
#[derive(Clone, Copy, Default)]
pub struct Identity {
    pub companions: u64,
    pub dispatch: u64,
    pub navigation: u64,
}

/// Untimed tasks tie with every time of equal priority. The native app and
/// the development renderer can therefore show different first tasks.
#[derive(Clone, Copy, Default)]
pub enum RecentOrder {
    #[default]
    Native,
    StableRuns,
}

#[derive(Default)]
pub struct Snapshot<'a> {
    pub recent_order: RecentOrder,
    pub companions: &'a [Companion<'a>],
    pub selected: Field<Id<'a>>,
    pub viewer: Option<&'a Viewer<'a>>,
    pub items: &'a [Item<'a>],
    pub loads: &'a [Load<'a>],
    pub loading: bool,
    pub focused: bool,
    pub parent_available: bool,
    pub identity: Identity,
    pub auto_select_date: Field<&'a str>,
    /// Local civil result of new Date(value) for non-date-only routes.
    /// Supply None for an invalid parse. Date-only strings are handled here.
    pub native_route_date: Option<Date>,
}

fn parts(key: &str) -> Option<(i32, i32, i32)> {
    let b = key.as_bytes();
    if b.len() != 10
        || b[4] != b'-'
        || b[7] != b'-'
        || !b
            .iter()
            .enumerate()
            .all(|(i, c)| i == 4 || i == 7 || c.is_ascii_digit())
    {
        return None;
    }
    Some((
        key[..4].parse().ok()?,
        key[5..7].parse().ok()?,
        key[8..].parse().ok()?,
    ))
}

// The local numeric JS Date constructor normalizes overflowing components.
fn normalized(year: i32, month: i32, day: i32) -> Option<Date> {
    let mut index = year * 12 + month - 1;
    let mut day = day;
    if day == 0 {
        index -= 1;
        day = i32::from(Date::new(index / 12, (index % 12 + 1) as u8, 1)?.length());
    }
    loop {
        let y = index / 12;
        let m = (index % 12 + 1) as u8;
        let length = i32::from(Date::new(y, m, 1)?.length());
        if day <= length {
            return Date::new(y, m, day as u8);
        }
        day -= length;
        index += 1;
    }
}

fn route_date(s: &Snapshot<'_>) -> Option<Date> {
    let value = s.auto_select_date.value().filter(|v| !v.is_empty())?;
    if let Some((y, m, d)) = parts(value) {
        normalized(if y < 100 { y + 1900 } else { y }, m, d)
    } else {
        s.native_route_date
    }
}

fn weekday(date: Date) -> usize {
    usize::from((date.first_weekday() + date.parts().2 - 1) % 7)
}

fn start_date(key: &str) -> Option<Date> {
    let (year, month, day) = parts(key)?;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    normalized(year, month, day)
}

impl Item<'_> {
    pub fn occurs_on(&self, date: Date) -> bool {
        self.matches(date, &date.key())
    }

    fn matches(&self, date: Date, key: &str) -> bool {
        let start = self.task.date;
        match self.frequency {
            Some("daily" | "weekly" | "monthly") => {
                if key < start || self.end.is_some_and(|end| !end.is_empty() && key > end) {
                    return false;
                }
                match self.frequency {
                    Some("daily") => true,
                    Some("weekly") => {
                        start_date(start).is_some_and(|d| weekday(d) == weekday(date))
                    }
                    _ => start_date(start).is_some_and(|d| d.parts().2 == date.parts().2),
                }
            }
            _ => key == start,
        }
    }
}

fn marks(items: &[&Item<'_>], month: Date) -> Vec<String> {
    let (year, m, _) = month.parts();
    let days: Vec<_> = (1..=month.length())
        .filter_map(|d| Date::new(year, m, d))
        .map(|date| (date, date.key()))
        .collect();
    let mut seen = HashSet::new();
    let mut ordered = Vec::new();
    let mut insert = |key: &str| {
        if seen.insert(key.to_owned()) {
            ordered.push(key.to_owned());
        }
    };
    for item in items {
        // Unlike an unknown truthy frequency, a one-off can mark padding days.
        if matches!(item.frequency, None | Some("" | "once")) {
            insert(item.task.date);
        } else {
            for (day, key) in &days {
                if item.matches(*day, key) {
                    insert(key);
                }
            }
        }
    }
    ordered
}

const CATEGORIES: [&str; 4] = ["health", "hygiene", "dietary", "custom"];

fn compare(a: &Task<'_>, b: &Task<'_>, host: &impl Host) -> Ordering {
    let pending = |t: &Task<'_>| t.status.to_uppercase() == "PENDING";
    pending(b)
        .cmp(&pending(a))
        .then_with(|| match (a.time, b.time) {
            (Some(x), Some(y)) if !x.is_empty() && !y.is_empty() => host.compare(x, y),
            _ => Ordering::Equal,
        })
}

// Missing times tie with every time in the same status group. That can
// violate transitivity, so sort_by is not appropriate. Match the JS engine's
// natural runs and stable binary insertion. Keep the original rows borrowed.
fn extend_run<T>(rows: &mut [T], minimum: usize, less: &impl Fn(&T, &T) -> bool) -> usize {
    if rows.len() < 2 {
        return rows.len();
    }
    let descending = less(&rows[1], &rows[0]);
    let mut run = 2;
    while run < rows.len() && less(&rows[run], &rows[run - 1]) == descending {
        run += 1;
    }
    if descending {
        rows[..run].reverse();
    }
    let length = run.max(minimum.min(rows.len()));
    for i in run..length {
        let (mut lo, mut hi) = (0, i);
        while lo < hi {
            let mid = (lo + hi) / 2;
            if less(&rows[i], &rows[mid]) {
                hi = mid;
            } else {
                lo = mid + 1;
            }
        }
        rows[lo..=i].rotate_right(1);
    }
    length
}

// Exponential search from an outside edge, then bisect the bracket.
fn prefix(len: usize, backward: bool, keep: impl Fn(usize) -> bool) -> usize {
    if !keep(0) {
        return 0;
    }
    let mut lo = 1;
    let mut hi = 1;
    while hi < len && keep(hi) {
        lo = hi + 1;
        hi = hi * 2 + 1;
    }
    hi = hi.min(len);
    while lo < hi {
        // Round toward the lower index in the original array.
        let mid = (lo + hi - usize::from(backward)) / 2;
        if keep(mid) {
            lo = mid + 1;
        } else {
            hi = mid;
        }
    }
    lo
}

// Merge from the smaller run's side. Looking from the right reverses
// both run precedence and comparison. In a non-transitive tie even the
// direction and the switch to exponential search can change the first row.
fn merge<T: Copy>(
    rows: &mut [T],
    mid: usize,
    less: &impl Fn(&T, &T) -> bool,
    threshold: &mut usize,
) {
    let start = prefix(mid, false, |i| !less(&rows[mid], &rows[i]));
    if start == mid {
        return;
    }
    let end = rows.len()
        - prefix(rows.len() - mid, true, |i| {
            !less(&rows[rows.len() - 1 - i], &rows[mid - 1])
        });
    if end == mid {
        return;
    }
    let reverse = mid - start > end - mid;
    let active = &mut rows[start..end];
    let split = if reverse {
        active.reverse();
        end - mid
    } else {
        mid - start
    };
    let (mut a, mut b) = active.split_at(split);
    let lt = |x: &T, y: &T| if reverse { less(y, x) } else { less(x, y) };
    let mut result = Vec::with_capacity(active.len());
    result.push(b[0]);
    b = &b[1..];
    let mut wins = 0;
    let mut last = false;
    const GALLOP: usize = 7;
    while a.len() > 1 && !b.is_empty() {
        let take_b = lt(&b[0], &a[0]);
        let source = if take_b { &mut b } else { &mut a };
        result.push(source[0]);
        *source = &source[1..];
        wins = if take_b == last { wins + 1 } else { 1 };
        last = take_b;
        if wins < *threshold || a.len() <= 1 || b.is_empty() {
            continue;
        }
        wins = 0;
        *threshold += 1;
        'gallop: loop {
            *threshold = (*threshold - 1).max(1);
            let mut longest = 0;
            // Search the original left run first in either direction.
            for from_b in [reverse, !reverse] {
                let n = if from_b {
                    prefix(b.len(), reverse, |i| lt(&b[i], &a[0]))
                } else {
                    prefix(a.len(), reverse, |i| !lt(&b[0], &a[i]))
                };
                longest = longest.max(n);
                let (source, other) = if from_b {
                    (&mut b, &mut a)
                } else {
                    (&mut a, &mut b)
                };
                result.extend_from_slice(&source[..n]);
                *source = &source[n..];
                if source.len() <= usize::from(!from_b) {
                    break 'gallop;
                }
                result.push(other[0]);
                *other = &other[1..];
                if other.len() <= usize::from(from_b) {
                    break 'gallop;
                }
            }
            if longest < GALLOP {
                *threshold += 1;
                break;
            }
        }
    }
    result.extend_from_slice(b);
    result.extend_from_slice(a);
    if reverse {
        result.reverse()
    }
    active.copy_from_slice(&result);
}

// Rank only present times with the host's collation. Stable positions retain
// the original tie order, including different strings that collate equally.
fn native_first(items: &[&Item<'_>], host: &impl Host) -> usize {
    let mut ranked = Vec::with_capacity(items.len());
    let mut timed = Vec::new();
    for (index, item) in items.iter().enumerate() {
        ranked.push(Rank {
            index,
            status: u8::from(item.task.status.to_uppercase() != "PENDING"),
            instant: None,
        });
        if let Some(time) = item.task.time.filter(|time| !time.is_empty()) {
            timed.push((index, time));
        }
    }
    timed.sort_by(|a, b| host.compare(a.1, b.1));
    for (rank, (index, _)) in timed.into_iter().enumerate() {
        ranked[index].instant = Some(rank);
    }
    first_index(&mut ranked)
}

fn recent<'a>(
    mut items: Vec<&'a Item<'a>>,
    host: &impl Host,
    order: RecentOrder,
) -> Option<&'a Item<'a>> {
    let first = *items.first()?;
    let timed = |i: &Item<'_>| i.task.time.is_some_and(|s| !s.is_empty());
    if items.iter().all(|i| timed(i) == timed(first)) {
        return items
            .into_iter()
            .min_by(|a, b| compare(&a.task, &b.task, host));
    }
    if matches!(order, RecentOrder::Native) {
        return Some(items[native_first(&items, host)]);
    }
    let less = |a: &&Item<'_>, b: &&Item<'_>| compare(&a.task, &b.task, host).is_lt();
    let mut minimum = items.len();
    let mut remainder = 0;
    while minimum >= 64 {
        remainder |= minimum % 2;
        minimum /= 2;
    }
    let mut threshold = 7;
    let mut runs = Vec::new();
    let mut end = 0;
    while end < items.len() {
        let size = extend_run(&mut items[end..], minimum + remainder, &less);
        runs.push((end, size));
        end += size;
        while runs.len() > 1 {
            let mut k = runs.len() - 2;
            let size = |i: usize| runs[i].1;
            if end == items.len()
                || (k > 0 && size(k - 1) <= size(k) + size(k + 1))
                || (k > 1 && size(k - 2) <= size(k - 1) + size(k))
            {
                if k > 0 && size(k - 1) < size(k + 1) {
                    k -= 1;
                }
            } else if size(k) > size(k + 1) {
                break;
            }
            let (start, n) = runs[k];
            let count = n + runs.remove(k + 1).1;
            merge(&mut items[start..start + count], n, &less, &mut threshold);
            runs[k].1 = count;
        }
    }
    Some(items[0])
}

pub struct Progress {
    pub done: usize,
    pub total: usize,
    pub percent: u8,
    pub headline: String,
    pub date_label: String,
    pub fill_width: String,
}

fn progress(items: &[&Item<'_>], date: Date, today: Date) -> Option<Progress> {
    const DAYS: [&str; 7] = [
        "Sunday",
        "Monday",
        "Tuesday",
        "Wednesday",
        "Thursday",
        "Friday",
        "Saturday",
    ];
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let total = items.len();
    if total == 0 {
        return None;
    }
    let done = items
        .iter()
        .filter(|i| i.task.status.to_uppercase() == "COMPLETED")
        .count();
    let percent = ((done as f64 / total as f64) * 100.).round() as u8;
    let (_, month, day) = date.parts();
    let name = DAYS[weekday(date)];
    let lead = if date == today { "Today" } else { name };
    Some(Progress {
        done,
        total,
        percent,
        headline: format!("{lead}, {done} of {total} done"),
        date_label: format!("{} {day} {}", &name[..3], MONTHS[usize::from(month - 1)]),
        fill_width: format!("{percent}%"),
    })
}

pub enum Tile<'a> {
    Empty(String),
    Card {
        props: Box<Card<'a>>,
        time_null: bool,
        details_null: bool,
    },
}

pub struct Section<'a> {
    pub category: &'static str,
    pub title: &'static str,
    pub count: usize,
    pub recent_id: Option<Id<'a>>,
    pub view_more: bool,
    pub tile: Tile<'a>,
}

fn sections<'a>(
    items: &[&'a Item<'a>],
    companion: Option<&Companion<'a>>,
    viewer: Option<&Viewer<'a>>,
    host: &impl Host,
    order: RecentOrder,
) -> [Section<'a>; 4] {
    let mut sections = CATEGORIES.map(|category| {
        let title = task_list::category_label(category);
        let matches: Vec<_> = items
            .iter()
            .copied()
            .filter(|i| i.task.category == category)
            .collect();
        let count = matches.len();
        let top = recent(matches, host, order);
        let tile = if let (Some(item), Some(c)) = (top, companion) {
            let task = &item.task;
            let mut props = task_list::card(task, c, viewer);
            // null !== undefined when both optional identifiers are absent.
            if task.assigned_to.is_none() && item.nulls.assigned_to {
                props.assigned_to_name = None;
                props.assigned_to_avatar = None;
            }
            Tile::Card {
                props: Box::new(props),
                time_null: task.time.is_none() && item.nulls.time,
                details_null: task.details.is_none() && item.nulls.details,
            }
        } else {
            Tile::Empty(format!("No {} tasks", title.to_lowercase()))
        };
        Section {
            category,
            title,
            count,
            recent_id: top.map(|i| i.task.id),
            view_more: count > 0,
            tile,
        }
    });
    sections.sort_by_key(|s| s.count == 0);
    sections
}

pub struct Gate {
    pub title_key: &'static str,
    pub test_id: &'static str,
    pub heading_key: &'static str,
    pub description_key: &'static str,
    pub action_key: &'static str,
    pub icon: (&'static str, u8, &'static str),
    pub action_icon: (&'static str, u8, &'static str),
    pub parent_available: bool,
    pub use_safe_area: bool,
    pub show_bottom_fade: bool,
    pub content_padding: &'static str,
}

pub struct Stale {
    pub test_id: &'static str,
    pub last_loaded_at: Option<f64>,
}

pub struct Ready<'a> {
    pub stale: Option<Stale>,
    pub progress: Option<Progress>,
    pub sections: [Section<'a>; 4],
}

pub enum Phase<'a> {
    Loading {
        test_id: &'static str,
    },
    Error {
        test_id: &'static str,
    },
    Empty {
        title: &'static str,
        description: String,
    },
    Ready(Box<Ready<'a>>),
}

pub struct Main<'a> {
    pub title: &'static str,
    pub right_icon: &'static str,
    pub content_padding: &'static str,
    pub show_vertical_indicator: bool,
    pub selector: CompanionSelector<'a>,
    pub dates_with_tasks: Vec<String>,
    pub month: Month,
    pub auto_scroll: bool,
    pub phase: Phase<'a>,
}

pub enum View<'a> {
    NoSelection(Gate),
    Main(Box<Main<'a>>),
}

impl View<'_> {
    pub const HEADER_VARIANT: &str = "root";
    pub const SHOW_BACK: bool = false;
    pub const GLASS: bool = false;
}

fn project<'a>(
    s: &Snapshot<'a>,
    selection: Selection,
    today: Date,
    host: &impl Host,
    selected: Option<Id<'a>>,
    load: Option<Load<'a>>,
) -> View<'a> {
    let Some(id) = selected else {
        return View::NoSelection(Gate {
            title_key: "tasks.title",
            test_id: "empty-tasks",
            heading_key: "tasks.emptyNoCompanionTitle",
            description_key: "tasks.emptyNoCompanionDescription",
            action_key: "tasks.emptyNoCompanionAction",
            icon: ("checkbox-outline", 42, "blueText"),
            action_icon: ("add", 18, "ctaText"),
            parent_available: s.parent_available,
            use_safe_area: true,
            show_bottom_fade: false,
            content_padding: "0",
        });
    };
    let companion = s.companions.iter().find(|c| c.id == id);
    let all: Vec<_> = s
        .items
        .iter()
        .filter(|i| i.task.companion_id == id)
        .collect();
    let dates_with_tasks = marks(&all, selection.current_month);
    let month = Month::new(
        selection,
        today,
        &dates_with_tasks.iter().map(String::as_str).collect(),
        host,
    );
    // Only the collection error and timestamp selectors exclude reserved keys.
    let safe = load.filter(|_| !matches!(id.0, "__proto__" | "constructor" | "prototype"));
    let failed = safe.and_then(|l| l.failure).is_some_and(|x| !x.is_empty());
    let phase = if !all.is_empty() {
        let key = selection.selected.key();
        let occurring: Vec<_> = all
            .into_iter()
            .filter(|i| i.matches(selection.selected, &key))
            .collect();
        Phase::Ready(Box::new(Ready {
            stale: failed.then(|| Stale {
                test_id: "tasks-stale-banner",
                last_loaded_at: safe.and_then(|l| l.loaded_at),
            }),
            progress: progress(&occurring, selection.selected, today),
            sections: sections(&occurring, companion, s.viewer, host, s.recent_order),
        }))
    } else if failed {
        Phase::Error {
            test_id: "tasks-load-error",
        }
    } else if s.loading || !load.is_some_and(|l| l.hydrated) {
        Phase::Loading {
            test_id: "tasks-loading",
        }
    } else {
        let name = companion
            .map(|c| c.name)
            .filter(|n| !n.is_empty())
            .unwrap_or("your companion");
        Phase::Empty {
            title: "No tasks yet",
            description: format!("Start by adding a task for {name}"),
        }
    };
    View::Main(Box::new(Main {
        title: "Tasks",
        right_icon: "addIconDark",
        content_padding: "3",
        show_vertical_indicator: false,
        selector: CompanionSelector {
            companions: s.companions,
            selected: Some(id),
            show_add_button: false,
            required_permission: "tasks",
            permission_label: "tasks",
        },
        dates_with_tasks,
        month,
        auto_scroll: true,
        phase,
    }))
}

#[derive(PartialEq, Eq)]
pub enum Intent<'a> {
    Select(Id<'a>),
    Refresh(Id<'a>),
    SelectDate(Date),
    SetMonth(Date),
    ClearAutoSelectDate,
    Navigate(Navigation<'a>),
    TasksList { category: &'static str },
}

pub enum RowAction {
    View,
    Edit,
    Observe,
}

/// Callback availability is separate from TaskCard's own control visibility.
pub enum Press<'a> {
    AddCompanion,
    AddTask,
    Select(Option<Id<'a>>),
    Retry,
    More(usize),
    Row(usize, RowAction),
    Day(usize),
    Previous,
    Next,
}

/// One render before post-commit effects have settled. The private identity
/// prevents using a callback from a different render, even with repeated IDs.
pub struct Frame<'a> {
    scope: Rc<()>,
    view: View<'a>,
    selection: Selection,
    effects: Vec<Intent<'a>>,
}

impl<'a> Frame<'a> {
    pub fn view(&self) -> &View<'a> {
        &self.view
    }
    pub fn selection(&self) -> Selection {
        self.selection
    }
}

// Keep only dependency values between commits. A new snapshot need not
// borrow the previous render's task or companion arrays.
struct Dependencies {
    selected: Field<String>,
    identity: Identity,
    focused: bool,
    hydrated: bool,
    route: Field<String>,
}

/// Mount one owner per screen. Dropping it releases all callback state.
/// Mount the shared task_list::Scroll only while View::Main is present.
pub struct Dashboard {
    dates: Selection,
    previous: Option<Dependencies>,
    scope: Rc<()>,
}

impl Dashboard {
    pub fn mount(today: Date) -> Self {
        Self {
            dates: Selection::new(None, today),
            previous: None,
            scope: Rc::new(()),
        }
    }

    /// The caller supplies the next snapshot, including any selection or
    /// cleared params acknowledged by the host. No inferred store write.
    pub fn commit<'a>(&mut self, s: &Snapshot<'a>, today: Date, host: &impl Host) -> Frame<'a> {
        let selected = s.selected.value().filter(|id| !id.0.is_empty());
        let load = s
            .loads
            .iter()
            .find(|l| Some(l.companion) == selected)
            .copied();
        let hydrated = load.is_some_and(|l| l.hydrated);
        let selection = self.dates;
        let view = project(s, selection, today, host, selected, load);
        let deps = Dependencies {
            identity: s.identity,
            selected: s.selected.map(|id| id.0.to_owned()),
            focused: s.focused,
            hydrated,
            route: s.auto_select_date.map(str::to_owned),
        };
        let mut effects = Vec::new();
        let prior = self.previous.as_ref();
        let changed = prior.is_none_or(|p| {
            p.selected != deps.selected || p.identity.dispatch != deps.identity.dispatch
        });
        if (changed || prior.is_some_and(|p| p.identity.companions != deps.identity.companions))
            && selected.is_none()
            && let Some(first) = s.companions.first()
        {
            effects.push(Intent::Select(first.id));
        }
        if (changed
            || prior.is_some_and(|p| p.focused != deps.focused || p.hydrated != deps.hydrated))
            && s.focused
            && !hydrated
            && let Some(id) = selected
        {
            effects.push(Intent::Refresh(id));
        }
        if prior.is_none_or(|p| {
            p.route != deps.route || p.identity.navigation != deps.identity.navigation
        }) && let Some(date) = route_date(s)
        {
            self.dates.change_month(date);
            let first = self.dates.selected;
            self.dates.current_month = first;
            self.dates.select(date);
            effects.extend([
                Intent::SelectDate(date),
                Intent::SetMonth(first),
                Intent::ClearAutoSelectDate,
            ]);
        }
        self.previous = Some(deps);
        self.scope = Rc::new(());
        Frame {
            scope: self.scope.clone(),
            view,
            selection,
            effects,
        }
    }

    /// Drain exactly once. An obsolete frame cannot issue a late refresh.
    pub fn take_effects<'a>(&self, frame: &mut Frame<'a>) -> Vec<Intent<'a>> {
        if Rc::ptr_eq(&self.scope, &frame.scope) {
            std::mem::take(&mut frame.effects)
        } else {
            vec![]
        }
    }

    /// Host-dispatched presses only. Date interactions update local state
    /// for the next projection. All other returned values are inert.
    pub fn press<'a>(&mut self, frame: &Frame<'a>, press: Press<'a>) -> Option<Intent<'a>> {
        if !Rc::ptr_eq(&self.scope, &frame.scope) {
            return None;
        }
        let main = match &frame.view {
            View::NoSelection(gate) => {
                return (gate.parent_available && matches!(press, Press::AddCompanion))
                    .then_some(Intent::Navigate(Navigation::HomeStackAddCompanion));
            }
            View::Main(m) => m,
        };
        match press {
            Press::AddCompanion => None,
            Press::AddTask => Some(Intent::Navigate(Navigation::AddTask {
                prefill_date: frame.selection.selected.key(),
            })),
            Press::Select(id) => main
                .selector
                .select(id)
                .map(|selection| Intent::Select(selection.0)),
            Press::Retry => {
                let available = match &main.phase {
                    Phase::Error { .. } => true,
                    Phase::Ready(r) => r.stale.is_some(),
                    _ => false,
                };
                main.selector
                    .selected
                    .filter(|_| available)
                    .map(Intent::Refresh)
            }
            Press::More(i) | Press::Row(i, _) => {
                let Phase::Ready(ready) = &main.phase else {
                    return None;
                };
                let section = ready.sections.get(i)?;
                let Press::Row(_, action) = press else {
                    return section.view_more.then_some(Intent::TasksList {
                        category: section.category,
                    });
                };
                let Tile::Card { props, .. } = &section.tile else {
                    return None;
                };
                let nav = match action {
                    RowAction::View => &props.on_view,
                    RowAction::Edit => &props.on_edit,
                    RowAction::Observe => props.on_take.as_ref()?,
                };
                Some(Intent::Navigate(nav.clone()))
            }
            Press::Day(i) => {
                let date = main.month.days.get(i)?.press()?;
                self.dates.select(date);
                Some(Intent::SelectDate(date))
            }
            Press::Next | Press::Previous => {
                let month = if matches!(press, Press::Next) {
                    main.month.next.target
                } else {
                    main.month.previous.target
                }?;
                self.dates.change_month(month);
                Some(Intent::SetMonth(month))
            }
        }
    }
}
