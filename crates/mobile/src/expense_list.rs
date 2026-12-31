//! Read-only ExpensesListScreen and ExpenseCard. IDs are mount-local aliases.
//! The caller owns focus, authorization, formatting, native views and all I/O.

use std::{cmp::Reverse, rc::Rc};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    InApp,
    External,
}

impl Mode {
    pub(crate) fn source(self) -> &'static str {
        match self {
            Self::InApp => "inApp",
            Self::External => "external",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Companion<'a>(pub &'a str);

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct ExpenseId<'a>(pub &'a str);

/// Host parse of the same instant for sorting and local day/month for display.
/// Supply None for an invalid Date. The time value is in UTC milliseconds.
#[derive(Clone, Copy)]
pub struct Date {
    pub millis: i64,
    pub day: u8,
    pub month: u8,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum Code<'a> {
    #[default]
    Missing,
    Null,
    Value(&'a str),
}

#[derive(Clone, Copy)]
pub struct Expense<'a> {
    pub id: ExpenseId<'a>,
    pub companion: Companion<'a>,
    pub title: &'a str,
    pub category: Option<&'a str>,
    pub visit_type: Option<&'a str>,
    pub date: Option<Date>,
    pub amount: f64,
    pub currency: Code<'a>,
    pub source: Option<&'a str>,
    pub status: Option<&'a str>,
    /// Boolean(invoiceId), including true for a nonempty whitespace string.
    pub has_invoice: bool,
}

pub struct Summary<'a> {
    pub companion: Companion<'a>,
    pub total: Option<f64>,
    pub currency: Option<&'a str>,
}

/// When a date is invalid the original comparator can disagree with itself.
/// The mobile app partitions the list. The desktop reference combines runs.
/// Both use stable chronological order when all dates are valid.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum DateOrder {
    #[default]
    Mobile,
    StableRuns,
}

#[derive(Clone, Copy, Default)]
pub struct State<'a> {
    pub companions: &'a [Companion<'a>],
    pub selected: Option<Companion<'a>>,
    pub date_order: DateOrder,
    pub items: &'a [Expense<'a>],
    pub summaries: &'a [Summary<'a>],
    /// The keys with truthy hydratedCompanions entries.
    pub hydrated: &'a [Companion<'a>],
    pub user_currency: Option<&'a str>,
}

impl<'a> State<'a> {
    fn target(&self) -> Option<Companion<'a>> {
        self.selected.filter(|c| !c.0.is_empty())
    }

    pub fn summary(&self) -> Option<&'a Summary<'a>> {
        let c = self.target()?;
        self.summaries.iter().find(|s| s.companion == c)
    }

    pub fn has_hydrated(&self) -> bool {
        self.target().is_some_and(|c| self.hydrated.contains(&c))
    }

    pub fn by_id(&self, id: ExpenseId<'_>) -> Option<&'a Expense<'a>> {
        self.items.iter().find(|e| e.id == id)
    }

    /// The companion list is sorted before either source is filtered.
    pub fn expenses(&self) -> Vec<&'a Expense<'a>> {
        let Some(c) = self.target() else {
            return Vec::new();
        };
        let mut rows: Vec<_> = self.items.iter().filter(|e| e.companion == c).collect();
        sort_dates(&mut rows, self.date_order);
        rows
    }

    pub fn by_source(&self, mode: Mode) -> Vec<&'a Expense<'a>> {
        let mut rows = self.expenses();
        rows.retain(|e| e.source == Some(mode.source()));
        rows
    }

    /// Array.slice(0, limit), including negative ends, NaN and truncation.
    pub fn recent(&self, mode: Mode, limit: Option<f64>) -> Vec<&'a Expense<'a>> {
        let mut rows = self.by_source(mode);
        let end = limit.unwrap_or(2.0) as isize;
        rows.truncate(if end < 0 {
            rows.len().saturating_sub(end.unsigned_abs())
        } else {
            end as usize
        });
        rows
    }
}

fn newer(a: &Expense<'_>, b: &Expense<'_>) -> bool {
    matches!((a.date, b.date), (Some(x), Some(y)) if x.millis > y.millis)
}

// Exponential search from the merge edge, then binary search in the gap.
// Probe order matters when an invalid date ties with every other date.
fn prefix(len: usize, reverse: bool, keep: impl Fn(usize) -> bool) -> usize {
    let (mut lo, mut hi) = (0, 0);
    while hi < len && keep(hi) {
        lo = hi + 1;
        hi = hi * 2 + 1;
    }
    hi = hi.min(len);
    if reverse {
        len - boundary(len - hi, len - lo, |i| !keep(len - 1 - i))
    } else {
        boundary(lo, hi, keep)
    }
}

fn boundary(mut lo: usize, mut hi: usize, keep: impl Fn(usize) -> bool) -> usize {
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        if keep(mid) {
            lo = mid + 1;
        } else {
            hi = mid;
        }
    }
    lo
}

fn merge(rows: &mut [&Expense<'_>], split: usize, threshold: &mut usize) {
    let len = rows.len();
    let start = prefix(split, false, |i| !newer(rows[split], rows[i]));
    let end = len
        - prefix(len - split, true, |i| {
            !newer(rows[len - 1 - i], rows[split - 1])
        });
    if start == split || end == split {
        return;
    }
    // Merge toward the longer run. Reversing both order and tie preference
    // lets the two directions share one implementation.
    let rev = split - start > end - split;
    let mut buffer = rows[start..end].to_vec();
    if rev {
        buffer.reverse();
    }
    let (short, long) = buffer.split_at(if rev { end - split } else { split - start });
    let wins = |a: &Expense<'_>, b: &Expense<'_>| if rev { !newer(a, b) } else { !newer(b, a) };
    let out = &mut rows[start..end];
    out[0] = long[0];
    let (mut i, mut j) = (0, 1);
    let mut limit = *threshold;
    // The overlap bounds already place the last short-run item at the end.
    'merge: while i + 1 < short.len() && j < long.len() {
        let (mut a, mut b) = (0, 0);
        while a < limit && b < limit {
            if wins(short[i], long[j]) {
                out[i + j] = short[i];
                i += 1;
                a += 1;
                b = 0;
                if i + 1 == short.len() {
                    break 'merge;
                }
            } else {
                out[i + j] = long[j];
                j += 1;
                b += 1;
                a = 0;
                if j == long.len() {
                    break 'merge;
                }
            }
        }
        // Gallop over streaks instead of comparing every remaining pair.
        limit += 1;
        loop {
            limit = limit.saturating_sub(1).max(1);

            for from_short in [!rev, rev] {
                if from_short {
                    a = prefix(short.len() - i, rev, |n| wins(short[i + n], long[j]));
                    out[i + j..i + j + a].copy_from_slice(&short[i..i + a]);
                    i += a;
                    if i + 1 >= short.len() {
                        break 'merge;
                    }
                    out[i + j] = long[j];
                    j += 1;
                } else {
                    b = prefix(long.len() - j, rev, |n| !wins(short[i], long[j + n]));
                    out[i + j..i + j + b].copy_from_slice(&long[j..j + b]);
                    j += b;
                    if j == long.len() {
                        break 'merge;
                    }
                    out[i + j] = short[i];
                    i += 1;
                }
                if i + 1 >= short.len() || j == long.len() {
                    break 'merge;
                }
            }
            if a < 7 && b < 7 {
                break;
            }
        }
        limit += 1;
    }
    *threshold = limit;
    out[i + j..i + long.len()].copy_from_slice(&long[j..]);
    out[i + long.len()..].copy_from_slice(&short[i..]);
    if rev {
        out.reverse();
    }
}

fn sort_dates(rows: &mut [&Expense<'_>], order: DateOrder) {
    if rows.iter().all(|e| e.date.is_some()) {
        rows.sort_by_key(|e| Reverse(e.date.map(|d| d.millis)));
        return;
    }
    if order == DateOrder::Mobile {
        let mut positions = rows
            .iter()
            .enumerate()
            .map(|(index, item)| crate::mixed_dates::Rank {
                status: 0,
                instant: item.date.map(|date| Reverse(date.millis)),
                index,
            })
            .collect::<Vec<_>>();
        crate::mixed_dates::sort(&mut positions);
        let source = rows.to_vec();
        for (row, position) in rows.iter_mut().zip(positions) {
            *row = source[position.index];
        }
        return;
    }
    // A JS comparison involving an invalid date returns NaN (treated as
    // equal), violating the total-order requirement of Rust's sort. Use
    // stable binary insertion on short runs, then merge. Long mixed lists
    // can still differ by engine, run boundaries and comparison sequence.
    let mut width = rows.len();
    let mut extra = 0;
    while width >= 64 {
        extra |= width & 1;
        width /= 2;
    }
    width += extra;
    let mut runs = Vec::<(usize, usize)>::new();
    let mut threshold = 7;
    let mut pos = 0;
    while pos < rows.len() {
        let part = &mut rows[pos..];
        let reverse = part.len() > 1 && newer(part[1], part[0]);
        let mut run = 1;
        while run < part.len() && newer(part[run], part[run - 1]) == reverse {
            run += 1;
        }
        if reverse {
            part[..run].reverse();
        }
        let count = run.max(width.min(part.len()));
        for i in run..count {
            let at = boundary(0, i, |j| !newer(part[i], part[j]));
            part[at..=i].rotate_right(1);
        }

        runs.push((pos, count));
        pos += count;
        while runs.len() > 1 {
            let n = runs.len();
            let left = runs[n - 2].1;
            let right = runs[n - 1].1;
            let full = pos == rows.len();
            let collapse = n >= 3 && runs[n - 3].1 <= left + right;
            if !full && !collapse && left > right {
                break;
            }
            let i = if n >= 3 && runs[n - 3].1 < right {
                n - 3
            } else {
                n - 2
            };
            let (start, len) = runs[i];
            let combined = len + runs.remove(i + 1).1;
            merge(&mut rows[start..start + combined], len, &mut threshold);
            runs[i].1 = combined;
        }
    }
}

pub fn category_label(id: &str) -> &str {
    match id {
        "admin" => "Admin",
        "health" => "Health",
        "hygiene-maintenance" => "Hygiene maintenance",
        "dietary-plans" => "Dietary plans",
        "others" => "Others",
        other => other,
    }
}

pub fn visit_label(id: &str) -> &str {
    match id {
        "hospital" => "Hospital",
        "groomer" => "Groomer",
        "boarder" => "Boarder",
        "breeder" => "Breeder",
        "shop" => "Shop",
        "other" => "Other",
        other => other,
    }
}

pub struct Visual {
    pub icon: &'static str,
    pub background: &'static str,
    pub color: &'static str,
}

fn visual(label: &str) -> Visual {
    let key = label.to_lowercase();
    let (icon, background, color) = if key.contains("health") {
        ("medkit-outline", "blueSoft", "blueText")
    } else if key.contains("hygiene") {
        ("cut-outline", "pinkGlow", "pinkDeep")
    } else if ["diet", "food", "nutrition"]
        .iter()
        .any(|word| key.contains(word))
    {
        ("nutrition-outline", "avatarGreenBg", "avatarGreenInk")
    } else if key.contains("admin") {
        ("folder-open-outline", "avatarVioletBg", "avatarVioletInk")
    } else {
        ("pricetag-outline", "screen2", "inkMuted")
    };
    Visual {
        icon,
        background,
        color,
    }
}

fn meta(category: Option<&str>, visit: Option<&str>, date: Option<Date>) -> Option<String> {
    let mut parts: Vec<_> = [category, visit]
        .into_iter()
        .flatten()
        .map(|s| s.trim_matches(|c: char| c == '\u{feff}' || (c.is_whitespace() && c != '\u{85}')))
        .filter(|s| !s.is_empty())
        .collect();
    let formatted;
    if let Some(Date {
        day: day @ 1..=31,
        month: month @ 1..=12,
        ..
    }) = date
    {
        let name = [
            "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
        ][month as usize - 1];
        formatted = format!("{day} {name}");
        parts.push(&formatted);
    }
    (!parts.is_empty()).then(|| parts.join("  ·  "))
}

fn symbol(code: Option<&str>) -> &'static str {
    if code.is_some_and(|s| s.eq_ignore_ascii_case("EUR")) {
        "€"
    } else {
        "$"
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Currency {
    Usd,
    Eur,
}

/// Implement with Intl.NumberFormat("en-US", {style: "currency", currency,
/// minimumFractionDigits: 0}), default maximum digits. None denotes failure.
pub trait Formatter {
    fn currency(&self, amount: f64, currency: Currency) -> Option<String>;
}

// JS Number.toFixed(0 or 2). Round the exact binary value with ties away
// from zero. Multiplying in floating point first can change the result.
fn fixed(amount: f64, cents: bool) -> String {
    if amount.is_nan() {
        return "NaN".into();
    }
    if amount.is_infinite() {
        return if amount.is_sign_negative() {
            "-Infinity"
        } else {
            "Infinity"
        }
        .into();
    }
    if amount.abs() >= 1e21 {
        return format!("{amount:e}").replace('e', "e+");
    }
    let sign = if amount < 0.0 { "-" } else { "" };
    let bits = amount.abs().to_bits();
    let exponent = (bits >> 52) as i32 - 1023 - 52;
    let mantissa = ((bits & ((1 << 52) - 1)) | (1 << 52)) as u128;
    let scaled = mantissa * if cents { 100 } else { 1 };
    let n = if exponent >= 0 {
        scaled << exponent
    } else if exponent < -60 {
        0
    } else {
        (scaled + (1 << (-exponent - 1))) >> -exponent
    };
    if cents {
        format!("{sign}{}.{:02}", n / 100, n % 100)
    } else {
        format!("{sign}{n}")
    }
}

impl Code<'_> {
    fn symbol(self) -> &'static str {
        match self {
            Self::Value(code) => symbol(Some(code)),
            _ => "$",
        }
    }
    fn amount(self, number: f64, host: &impl Formatter) -> String {
        let kind = match self {
            Self::Missing | Self::Value("USD") => Some(Currency::Usd),
            Self::Value("EUR") => Some(Currency::Eur),
            _ => None,
        };
        kind.and_then(|c| host.currency(number, c))
            .unwrap_or_else(|| format!("{}{}", self.symbol(), fixed(number, false)))
            .replace('\u{a0}', " ")
    }
}

/// Callback values belong to the caller. A standalone card can supply a
/// toggle or a custom CTA, neither of which the list supplies.
pub enum Payment<'a, C> {
    Paid { toggle: Option<C> },
    Unpaid { cta: Option<(C, Option<&'a str>)> },
}

pub struct CardProps<'a, C> {
    pub title: &'a str,
    pub category_label: Option<&'a str>,
    pub visit_label: Option<&'a str>,
    pub date: Option<Date>,
    pub amount: f64,
    pub currency: Code<'a>,
    pub view: Option<C>,
    pub edit: Option<C>,
    pub hide_edit: bool,
    pub hide_swipe: bool,
    pub payment: Option<Payment<'a, C>>,
}

pub struct Checkbox<C> {
    pub role: &'static str,
    pub checked: bool,
    pub opacity: f64,
    pub toggle: C,
}

pub enum Marker<C> {
    Paid {
        text: &'static str,
        checkbox: Option<Checkbox<C>>,
    },
    Button {
        label: String,
        icon: &'static str,
        variant: &'static str,
        press: C,
    },
}

/// SwipeableActionCard wraps a button containing icon, title/meta, amount
/// and optional paid badge, followed by the optional primary button.
pub struct Card<'a, C> {
    pub title: &'a str,
    pub meta: Option<String>,
    pub lines: u8,
    pub ellipsize: &'static str,
    pub visual: Visual,
    pub icon_size: u8,
    pub amount: String,
    pub marker: Option<Marker<C>>,
    pub role: &'static str,
    pub accessibility_label: String,
    pub opacity: f64,
    /// Shared by the body and the swipe wrapper.
    pub view: Option<C>,
    pub edit: Option<C>,
    pub show_edit_action: bool,
    pub hide_swipe_actions: bool,
}

impl<'a, C> CardProps<'a, C> {
    pub fn render(self, host: &impl Formatter) -> Card<'a, C> {
        let amount = self.currency.amount(self.amount, host);
        let marker = match self.payment {
            Some(Payment::Paid { toggle }) => Some(Marker::Paid {
                text: "Paid",
                checkbox: toggle.map(|toggle| Checkbox {
                    role: "checkbox",
                    checked: true,
                    opacity: 0.8,
                    toggle,
                }),
            }),
            Some(Payment::Unpaid {
                cta: Some((press, label)),
            }) => {
                let text = label
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .unwrap_or_else(|| {
                        format!("{}{}", self.currency.symbol(), fixed(self.amount, true))
                    });
                Some(Marker::Button {
                    label: format!("Pay {text}"),
                    icon: "currencyIcon",
                    variant: "primary",
                    press,
                })
            }
            _ => None,
        };
        Card {
            title: self.title,
            meta: meta(self.category_label, self.visit_label, self.date),
            lines: 1,
            ellipsize: "tail",
            visual: visual(self.category_label.unwrap_or_default()),
            icon_size: 18,
            amount,
            marker,
            role: "button",
            accessibility_label: format!("View expense: {}", self.title),
            opacity: if self.view.is_some() { 0.85 } else { 1.0 },
            view: self.view,
            edit: self.edit,
            show_edit_action: !self.hide_edit,
            hide_swipe_actions: self.hide_swipe,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Trigger {
    Focus,
    HydratedEffect,
}

pub struct Refresh<'a> {
    pub companion: Companion<'a>,
    pub trigger: Trigger,
}

/// Render inputs include hook dependency identity. Change these handles
/// when React receives a different dispatch or navigation object.
#[derive(Clone, Copy)]
pub struct Context {
    pub mode: Mode,
    pub focused: bool,
    pub busy: bool,
    pub dispatch: u64,
    pub navigation: u64,
}

#[derive(Clone, Copy)]
pub enum Intent<'a> {
    Back,
    Select(Companion<'a>),
    ExpensePreview(ExpenseId<'a>),
    EditExpense(ExpenseId<'a>),
    /// Inert reference into this snapshot. No invoice or payment data.
    OpenPaymentScreen(&'a Expense<'a>),
}

/// Scope tokens expire on the next commit or unmount, also across owners.
pub struct Callback<'a> {
    scope: Rc<()>,
    action: Option<Intent<'a>>,
}

impl<'a> Callback<'a> {
    /// Busy leaves a visible button with a guarded callback. No disabled
    /// prop was set on the original CardActionButton.
    pub fn guarded(&self) -> bool {
        self.action.is_none()
    }

    pub fn press(&self, owner: &Screen) -> Option<Intent<'a>> {
        if owner.current(&self.scope) {
            self.action
        } else {
            None
        }
    }
}

pub struct Row<'a> {
    pub item: &'a Expense<'a>,
    pub card: Card<'a, Callback<'a>>,
}

fn row<'a>(item: &'a Expense<'a>, cx: Context, scope: &Rc<()>, host: &impl Formatter) -> Row<'a> {
    let bind = |action| Callback {
        scope: Rc::clone(scope),
        action,
    };
    let external = cx.mode == Mode::External;
    let status = item.status.unwrap_or_default().to_uppercase();
    let payment = if status == "PAID" {
        Some(Payment::Paid { toggle: None })
    } else if !external && item.has_invoice && !matches!(status.as_str(), "REFUNDED" | "CANCELLED")
    {
        let press = bind((!cx.busy).then_some(Intent::OpenPaymentScreen(item)));
        Some(Payment::Unpaid {
            cta: Some((press, None)),
        })
    } else {
        None
    };
    let card = CardProps {
        title: item.title,
        category_label: item.category.map(category_label),
        visit_label: item.visit_type.map(visit_label),
        date: item.date,
        amount: item.amount,
        currency: item.currency,
        view: Some(bind(Some(Intent::ExpensePreview(item.id)))),
        edit: external.then(|| bind(Some(Intent::EditExpense(item.id)))),
        hide_edit: !external,
        hide_swipe: false,
        payment,
    }
    .render(host);
    Row { item, card }
}

pub struct SummaryProps<'a> {
    pub amount: f64,
    pub currency: Option<&'a str>,
    pub symbol: &'static str,
    pub label: &'static str,
}

pub struct Header<'a> {
    pub title: &'static str,
    pub show_back: bool,
    pub glass: bool,
    pub companions: &'a [Companion<'a>],
    pub selected: Option<Companion<'a>>,
    pub show_add: bool,
    pub required_permission: &'static str,
    pub permission_label: &'static str,
    pub summary: SummaryProps<'a>,
    pub heading: &'static str,
}

pub struct List<'a> {
    scope: Rc<()>,
    pub header: Header<'a>,
    /// Both FlatList keyExtractor and the card key use row.item.id.
    pub rows: Vec<Row<'a>>,
    pub empty: Option<&'static str>,
    pub show_vertical_indicator: bool,
    /// One post-commit fetchExpensesForCompanion intent, then the host's
    /// background wrapper. Focus and hydrated guards are mutually exclusive.
    pub refresh: Option<Refresh<'a>>,
}

impl<'a> List<'a> {
    pub fn back(&self, owner: &Screen, can_go_back: bool) -> Option<Intent<'a>> {
        (owner.current(&self.scope) && can_go_back).then_some(Intent::Back)
    }

    /// The host selector supplies the permitted selection. No implied grant.
    pub fn select(&self, owner: &Screen, id: Companion<'a>) -> Option<Intent<'a>> {
        owner.current(&self.scope).then_some(Intent::Select(id))
    }
}

struct Dependencies {
    selected: Option<String>,
    hydrated: bool,
    currency: Option<String>,
    context: Context,
}

#[derive(Default)]
pub struct Screen {
    mounted: Option<(Rc<()>, Dependencies)>,
}

impl Screen {
    fn current(&self, scope: &Rc<()>) -> bool {
        self.mounted
            .as_ref()
            .is_some_and(|(active, _)| Rc::ptr_eq(active, scope))
    }

    pub fn unmount(&mut self) {
        self.mounted = None;
    }

    /// Commit once per render or focus transition. A commit after unmount
    /// starts a fresh instance. No automatic retry on an unchanged snapshot.
    pub fn commit<'a>(&mut self, state: State<'a>, cx: Context, host: &impl Formatter) -> List<'a> {
        let hydrated = state.has_hydrated();
        let refresh = state.target().and_then(|companion| {
            let changed = self.mounted.as_ref().is_none_or(|(_, old)| {
                let common = old.context.dispatch != cx.dispatch
                    || old.selected.as_deref() != state.selected.map(|c| c.0)
                    || old.hydrated != hydrated;
                common
                    || if hydrated {
                        old.currency.as_deref() != state.user_currency
                    } else {
                        !old.context.focused || old.context.navigation != cx.navigation
                    }
            });
            (changed && (hydrated || cx.focused)).then_some(Refresh {
                companion,
                trigger: if hydrated {
                    Trigger::HydratedEffect
                } else {
                    Trigger::Focus
                },
            })
        });
        let summary = state.summary();
        let currency = summary.and_then(|s| s.currency).or(state.user_currency);
        let header = Header {
            title: "Expenses",
            show_back: true,
            glass: false,
            companions: state.companions,
            selected: state.selected,
            show_add: false,
            required_permission: "expenses",
            permission_label: "expenses",
            summary: SummaryProps {
                amount: summary.and_then(|s| s.total).unwrap_or(0.0),
                currency,
                symbol: symbol(currency),
                label: "Yearly spend summary",
            },
            heading: match cx.mode {
                Mode::InApp => "In-app expenses",
                Mode::External => "External expenses",
            },
        };
        let scope = Rc::new(());
        let rows: Vec<_> = state
            .by_source(cx.mode)
            .into_iter()
            .map(|item| row(item, cx, &scope, host))
            .collect();
        self.mounted = Some((
            Rc::clone(&scope),
            Dependencies {
                selected: state.selected.map(|c| c.0.to_owned()),
                hydrated,
                currency: state.user_currency.map(str::to_owned),
                context: cx,
            },
        ));
        List {
            scope,
            header,
            empty: rows.is_empty().then_some("No expenses to show yet."),
            rows,
            show_vertical_indicator: false,
            refresh,
        }
    }
}

impl<'a> List<'a> {
    /// Share one committed list's scope across the dashboard's two sections.
    pub(crate) fn bind_recent(
        &self,
        item: &'a Expense<'a>,
        cx: Context,
        host: &impl Formatter,
    ) -> Option<Row<'a>> {
        (self.header.selected == Some(item.companion) && item.source == Some(cx.mode.source()))
            .then(|| row(item, cx, &self.scope, host))
    }

    pub(crate) fn is_current(&self, owner: &Screen) -> bool {
        owner.current(&self.scope)
    }
}
