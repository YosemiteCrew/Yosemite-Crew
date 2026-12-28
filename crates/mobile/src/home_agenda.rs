//! Pure selectors and Home presentation. Supply the resolved companion target,
//! the host's current local calendar day, and the two existing display flags.
//! Bind one selection cache to each mounted Home. Callbacks describe intent.

use std::cmp::Ordering;

/// Aliases compare by identity within one host snapshot. Missing represents
/// JS undefined. In particular, two missing assignment IDs compare equal.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum Id {
    #[default]
    Missing,
    Null,
    Empty,
    Alias(u32),
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum Avatar {
    #[default]
    Missing,
    Null,
    Reference(u32),
}

/// The host retains the complete payload. Only the UI discriminator is exposed.
pub struct Details<'a> {
    pub reference: u32,
    pub task_type: Option<&'a str>,
}

pub struct Task<'a> {
    pub id: Id,
    pub companion_id: Id,
    pub assigned_to: Id,
    pub status: &'a str,
    pub date: &'a str,
    pub time: Option<&'a str>,
    pub title: &'a str,
    pub category: &'a str,
    pub subcategory: Option<&'a str>,
    pub details: Option<Details<'a>>,
}

impl Task<'_> {
    fn pending(&self) -> bool {
        self.status.to_uppercase() == "PENDING"
    }
}

/// Host-local YYYY-MM-DD, as returned by formatLocalDate in modern years.
/// This is a date boundary, never a UTC timestamp or a time-of-day cutoff.
#[derive(Clone, Copy)]
pub struct LocalDay<'a>(pub &'a str);

fn eligible(item: &Task<'_>, target: Id, today: LocalDay<'_>) -> bool {
    matches!(target, Id::Alias(_))
        && item.companion_id == target
        && item.pending()
        && item.date.encode_utf16().cmp(today.0.encode_utf16()).is_ge()
}

// The host supplies its locale comparison for dates and nonempty times.
// Missing and empty times sort together after the timed entries.
fn task_order(a: &Task<'_>, b: &Task<'_>, compare: &impl Fn(&str, &str) -> Ordering) -> Ordering {
    compare(a.date, b.date).then_with(|| {
        match (a.time.unwrap_or_default(), b.time.unwrap_or_default()) {
            ("", "") => Ordering::Equal,
            ("", _) => Ordering::Greater,
            (_, "") => Ordering::Less,
            (left, right) => compare(left, right),
        }
    })
}

/// Stable, including duplicate IDs. The source slice is never reordered.
pub fn select_upcoming_tasks<'a>(
    items: &'a [Task<'a>],
    target: Id,
    today: LocalDay<'_>,
    compare: impl Fn(&str, &str) -> Ordering,
) -> Vec<&'a Task<'a>> {
    let mut tasks: Vec<_> = items
        .iter()
        .filter(|item| eligible(item, target, today))
        .collect();
    tasks.sort_by(|a, b| task_order(a, b, &compare));
    tasks
}

fn next_index(
    items: &[Task<'_>],
    target: Id,
    today: LocalDay<'_>,
    compare: impl Fn(&str, &str) -> Ordering,
) -> Option<usize> {
    items
        .iter()
        .enumerate()
        .filter(|(_, item)| eligible(item, target, today))
        .min_by(|(_, a), (_, b)| task_order(a, b, &compare))
        .map(|(index, _)| index)
}

/// Returns the first task without allocating or sorting the list.
pub fn select_next_upcoming_task<'a>(
    items: &'a [Task<'a>],
    target: Id,
    today: LocalDay<'_>,
    compare: impl Fn(&str, &str) -> Ordering,
) -> Option<&'a Task<'a>> {
    next_index(items, target, today, compare).map(|index| &items[index])
}

/// Home evaluates the local day when the task collection or companion
/// changes. Metadata refreshes and midnight alone keep the current selection.
/// Drop on unmount or account replacement. Assign a new generation to every
/// replacement of the immutable task list, even when its values are identical.
#[derive(Default)]
pub struct TaskSelection {
    snapshot: Option<(u64, Id)>,
    index: Option<usize>,
}

impl TaskSelection {
    pub fn select<'a>(
        &mut self,
        items: &'a [Task<'a>],
        generation: u64,
        target: Id,
        today: LocalDay<'_>,
        compare: impl Fn(&str, &str) -> Ordering,
    ) -> Option<&'a Task<'a>> {
        let snapshot = (generation, target);
        if self.snapshot != Some(snapshot) {
            self.index = next_index(items, target, today, compare);
            self.snapshot = Some(snapshot);
        }
        self.index.and_then(|index| items.get(index))
    }
}

pub fn resolve_category_label(category: &str) -> &str {
    match category {
        "health" => "Health",
        "hygiene" => "Hygiene",
        "dietary" => "Dietary",
        "custom" => "Custom",
        other => other,
    }
}

pub struct Companion<'a> {
    pub id: Id,
    pub name: Option<&'a str>,
    pub avatar: Avatar,
}

#[derive(Clone, Copy, Default)]
pub struct User<'a> {
    pub parent_id: Id,
    pub id: Id,
    pub first_name: Option<&'a str>,
    pub avatar: Avatar,
}

#[derive(Clone, Copy, Default)]
pub struct Display<'a> {
    pub has_companions: bool,
    pub task_access: bool,
    pub companions: &'a [Companion<'a>],
    pub auth_user: Option<User<'a>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Callback {
    OpenTasks,
    View(Id),
    Edit(Id),
    Complete(Id),
}

pub struct Button {
    pub on_press: Callback,
    pub test_id: &'static str,
    pub role: &'static str,
    pub label: &'static str,
    pub active_opacity: f64,
}

pub struct EmptyTile {
    pub key: &'static str,
    pub title: &'static str,
    pub subtitle: &'static str,
    pub button: Option<Button>,
}

impl EmptyTile {
    pub const GLASS_EFFECT: &str = "clear";
    pub const INTERACTIVE: bool = true;
}

pub struct Assignee<'a> {
    pub name: &'a str,
    pub avatar: Avatar,
}

pub struct Card<'a> {
    /// Original title, date, time, status, category, subcategory and details
    /// are passed through here, including empty strings and opaque payloads.
    pub task: &'a Task<'a>,
    pub category_label: &'a str,
    pub companion_name: &'a str,
    pub companion_avatar: Avatar,
    pub assigned_to: Option<Assignee<'a>>,
    pub on_view: Callback,
    pub on_edit: Callback,
    pub on_complete: Callback,
    pub on_observational_tool: Option<Callback>,
    pub show_edit_action: bool,
    pub show_complete_button: bool,
}

pub enum Upcoming<'a> {
    Empty(EmptyTile),
    Card(Card<'a>),
}

/// Mirrors buildUpcomingTasks. Visibility is evaluated before inspecting
/// content. Pass the selected task separately so card bindings and button
/// visibility remain distinct even if status changed since selection.
pub fn build_upcoming_tasks<'a>(display: Display<'a>, next: Option<&'a Task<'a>>) -> Upcoming<'a> {
    let tile = |title, subtitle, actionable: bool| {
        Upcoming::Empty(EmptyTile {
            key: "tasks",
            title,
            subtitle,
            button: actionable.then_some(Button {
                on_press: Callback::OpenTasks,
                test_id: "tasks-empty-tile",
                role: "button",
                label: title,
                active_opacity: 0.85,
            }),
        })
    };
    if !display.has_companions {
        return tile(
            "No companions yet",
            "Add a companion to see upcoming tasks here.",
            false,
        );
    }
    if !display.task_access {
        return tile(
            "Tasks restricted",
            "Ask the primary parent to enable tasks access for you.",
            false,
        );
    }
    let Some(task) = next else {
        return tile("No upcoming tasks", "Create a task to stay on track.", true);
    };
    let companion = display
        .companions
        .iter()
        .find(|c| c.id == task.companion_id);
    let user = display.auth_user.unwrap_or_default();
    let self_id = match user.parent_id {
        Id::Missing | Id::Null => user.id,
        parent => parent,
    };
    let assigned_to = (task.assigned_to == self_id).then(|| Assignee {
        name: user.first_name.filter(|s| !s.is_empty()).unwrap_or("User"),
        avatar: user.avatar,
    });
    let observational = task.category == "health"
        && task.details.as_ref().and_then(|d| d.task_type) == Some("take-observational-tool");
    let view = Callback::View(task.id);
    Upcoming::Card(Card {
        task,
        category_label: resolve_category_label(task.category),
        companion_name: companion.and_then(|c| c.name).unwrap_or("Companion"),
        companion_avatar: match companion.map(|c| c.avatar) {
            Some(Avatar::Reference(key)) => Avatar::Reference(key),
            _ => Avatar::Missing,
        },
        assigned_to,
        on_view: view,
        on_edit: Callback::Edit(task.id),
        on_complete: Callback::Complete(task.id),
        on_observational_tool: observational.then_some(view),
        show_edit_action: true,
        show_complete_button: task.pending(),
    })
}

pub struct Appointment<'a> {
    pub reference: u32,
    pub status: &'a str,
    pub date: &'a str,
    pub time: Option<&'a str>,
}

// Exact quarter units for Home's 0, .25, .5, 1, 2, 2.5, 3 and 5.
fn priority(status: &str) -> u8 {
    match status {
        "UPCOMING" => 0,
        "IN_PROGRESS" => 1,
        "CHECKED_IN" => 2,
        "PAID" => 4,
        "CONFIRMED" | "SCHEDULED" => 8,
        "RESCHEDULED" => 10,
        "REQUESTED" => 12,
        _ => 20,
    }
}

fn digits(text: &str, width: usize) -> Option<u32> {
    if text.len() != width || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

// Count days from a March boundary, so each leap day ends a year.
// Numeric fields may carry over to adjacent months on mobile, including
// a zero month or day. Four-digit years keep the ordinal within i32.
fn day_number(date: &str) -> Option<i32> {
    let (year, rest) = date.split_once('-')?;
    let (month, day) = rest.split_once('-')?;
    let march = digits(month, 2)? as i32 - 3;
    let y = digits(year, 4)? as i32 + march.div_euclid(12);
    let offset = (153 * march.rem_euclid(12) + 2) / 5;
    Some(
        365 * y + y.div_euclid(4) - y.div_euclid(100)
            + y.div_euclid(400)
            + offset
            + digits(day, 2)? as i32
            - 1,
    )
}

fn clock_field(value: &str) -> Option<u32> {
    if !(1..=2).contains(&value.len()) {
        return None;
    }
    digits(value, value.len())
}

fn utc_key(item: &Appointment<'_>) -> Option<(i32, u32)> {
    let day = day_number(item.date)?;
    let mut fields = item.time.unwrap_or("00:00").split(':');
    let hour = clock_field(fields.next()?)?;
    let minute = clock_field(fields.next()?)?;
    let seconds = fields.next().unwrap_or("00");
    let (second, millis) = match seconds.split_once('.') {
        Some((s, f)) => {
            let width = f.len().min(3);
            if f.is_empty() || !f.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            let ms = f
                .bytes()
                .take(width)
                .fold(0, |acc, b| acc * 10 + u32::from(b - b'0'));
            (s, ms * 10u32.pow(3 - width as u32))
        }
        None => (seconds, 0),
    };
    let second = clock_field(second)?;
    if fields.next().is_some() {
        return None;
    }
    let ms = ((hour * 60 + minute) * 60 + second) * 1000 + millis;
    // Carry numeric overflow before ordering without turning absent components into zero.
    Some((day + (ms / 86_400_000) as i32, ms % 86_400_000))
}

/// Missing starts compare equal to any instant of the same priority, so a
/// comparison involving one uses the original position. These comparisons
/// can form cycles. They must never be passed to a sort requiring a total order.
#[derive(Clone, Copy)]
struct Rank {
    status: u8,
    instant: Option<(i32, u32)>,
    index: usize,
}

impl Rank {
    fn before(self, other: Self) -> bool {
        self.status
            .cmp(&other.status)
            .then_with(|| match (self.instant, other.instant) {
                (Some(a), Some(b)) => a.cmp(&b),
                _ => Ordering::Equal,
            })
            .then(self.index.cmp(&other.index))
            .is_lt()
    }
}

// The mobile runtime stops partitioning at six entries. Only the left
// partition can supply the displayed card. Keep the same median and scan
// order for a missing start, without sorting any of the discarded suffix.
fn leading_partition(rows: &mut [Rank]) -> usize {
    let last = rows.len() - 1;
    rows.swap(1, last / 2);
    for (a, b) in [(1, last), (0, 1), (1, last)] {
        if rows[b].before(rows[a]) {
            rows.swap(a, b);
        }
    }
    let pivot = rows[1];
    let (mut low, mut high) = (2, last);
    while low <= high {
        if rows[low].before(pivot) {
            low += 1;
        } else if pivot.before(rows[high]) {
            high -= 1;
        } else {
            rows.swap(low, high);
            low += 1;
            high -= 1;
        }
    }
    rows.swap(1, high);
    high
}

fn sift(rows: &mut [Rank], mut parent: usize) {
    while parent < rows.len() / 2 {
        let left = 2 * parent + 1;
        let right = left + 1;
        let child = if right < rows.len() && rows[left].before(rows[right]) {
            right
        } else {
            left
        };
        if !rows[parent].before(rows[child]) {
            break;
        }
        rows.swap(parent, child);
        parent = child;
    }
}

fn first_in_heap(rows: &mut [Rank]) -> usize {
    for parent in (0..rows.len() / 2).rev() {
        sift(rows, parent);
    }
    for end in (1..rows.len()).rev() {
        rows.swap(0, end);
        sift(&mut rows[..end], 0);
    }
    rows[0].index
}

fn mixed_start_index(mut rows: &mut [Rank]) -> usize {
    let mut budget = 2 * rows.len().ilog2();
    while rows.len() > 6 {
        if budget == 0 {
            return first_in_heap(rows);
        }
        let count = leading_partition(rows);
        rows = &mut rows[..count];
        budget -= 1;
    }
    for i in 1..rows.len() {
        for j in (1..=i).rev() {
            if !rows[j].before(rows[j - 1]) {
                break;
            }
            rows.swap(j - 1, j);
        }
    }
    rows[0].index
}

/// Supply appointments after companion and terminal-status filtering.
/// With complete starts, keep the first minimum in one pass without allocation.
pub fn next_upcoming_appointment<'a>(items: &'a [Appointment<'a>]) -> Option<&'a Appointment<'a>> {
    let mut earliest = None;
    for (i, item) in items.iter().enumerate() {
        let Some(instant) = utc_key(item) else {
            let mut rows: Vec<_> = items
                .iter()
                .enumerate()
                .map(|(index, item)| Rank {
                    status: priority(item.status),
                    instant: utc_key(item),
                    index,
                })
                .collect();
            return Some(&items[mixed_start_index(&mut rows)]);
        };
        let key = (priority(item.status), instant, i);
        earliest = Some(earliest.map_or(key, |best| key.min(best)));
    }
    earliest.map(|(_, _, i)| &items[i])
}
