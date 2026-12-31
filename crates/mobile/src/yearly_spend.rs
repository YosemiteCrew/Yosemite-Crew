//! YearlySpendCard presentation. No aggregation, loading, retry, or navigation.
//! All names, totals and handles come from the caller's current snapshot.

use std::collections::HashMap;

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Avatar(pub u64);
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct View(pub u64);

#[derive(Clone, Copy, Default)]
pub struct Summary<'a> {
    pub total: Option<f64>,
    pub currency_code: Option<&'a str>,
}

/// Only summary maps are inputs. Use stable anonymous keys and normalize an
/// absent summary-failure map to empty. Expense-list errors are independent.
#[derive(Default)]
pub struct Summaries<'a> {
    pub by_companion: HashMap<&'a str, Summary<'a>>,
    pub failures: HashMap<&'a str, &'a str>,
}

pub struct Selection<'a> {
    pub companion: Option<&'a str>,
    pub summary: Option<Summary<'a>>,
    pub failure: Option<&'a str>,
}

impl<'a> Summaries<'a> {
    pub fn select(&self, selected: Option<&'a str>) -> Selection<'a> {
        let companion = selected.filter(|id| !id.is_empty());
        Selection {
            companion,
            summary: companion.and_then(|id| self.by_companion.get(id).copied()),
            failure: companion.and_then(|id| self.failures.get(id).copied()),
        }
    }
}

impl<'a> Selection<'a> {
    /// Call only after Home has applied its own access, loading and failure
    /// gates. A failed request must not be presented as zero spending.
    pub fn home_props(&self, user_currency: &'a str, view: View) -> Props<'a> {
        let summary = self.summary.unwrap_or_default();
        let code = summary.currency_code.unwrap_or(user_currency);
        Props {
            amount: Some(summary.total.unwrap_or(0.0)),
            currency_code: Some(code),
            currency_symbol: Some(symbol(code)),
            on_view: Some(view),
            compact: true,
            ..Props::default()
        }
    }
}

#[derive(Clone, Copy, Default)]
pub struct Props<'a> {
    pub amount: Option<f64>,
    pub currency_symbol: Option<&'a str>,
    pub currency_code: Option<&'a str>,
    pub label: Option<&'a str>,
    pub avatar: Option<Avatar>,
    pub on_view: Option<View>,
    pub disable_swipe: bool,
    pub compact: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Currency {
    Usd,
    Eur,
}

impl Currency {
    pub fn code(self) -> &'static str {
        match self {
            Self::Usd => "USD",
            Self::Eur => "EUR",
        }
    }
}

/// Symbol lookup uppercases the code. The formatter table does not.
fn symbol(code: &str) -> &'static str {
    if code.eq_ignore_ascii_case("EUR") {
        "€"
    } else {
        "$"
    }
}

/// Only the two cached card formats exist. All other Intl options are
/// omitted, including maximumFractionDigits (resolved to 2 for both).
#[derive(Clone, Copy)]
pub struct Request {
    pub amount: f64,
    pub currency: Currency,
}
impl Request {
    pub const LOCALE: &str = "en-US";
    pub const STYLE: &str = "currency";
    pub const MINIMUM_FRACTION_DIGITS: u8 = 0;
}

pub struct FormatFailure;
pub struct MissingProvider;

/// Supply an explicit provider. Preserve the f64 bits, including signed
/// zero. A thrown Intl call falls through to the utility's toFixed(0).
/// A failure there takes the outer component catch. No provider is a
/// distinct integration error for a code that requires locale formatting.
pub trait NativeFormatter {
    fn currency(&mut self, request: Request) -> Result<String, FormatFailure>;

    fn fixed_zero(&mut self, amount: f64) -> Result<String, FormatFailure> {
        Ok(fixed_zero(amount))
    }
}

// Shortest round-tripping decimal magnitude. Rust's shortest conversion
// can break a tie upward. At the same precision, prefer the nearest-even
// spelling if it still round-trips (power-of-two intervals can be asymmetric).
struct Decimal {
    digits: String,
    point: i32,
}
impl Decimal {
    fn new(magnitude: f64) -> Self {
        let shortest = format!("{magnitude:e}");
        let places = shortest.find('e').unwrap().saturating_sub(2);
        let even = format!("{magnitude:.places$e}");
        let text = if even.parse::<f64>() == Ok(magnitude) {
            even
        } else {
            shortest
        };
        let (mantissa, exponent) = text.split_once('e').unwrap();
        Self {
            digits: mantissa.replace('.', ""),
            point: exponent.parse::<i32>().unwrap() + 1,
        }
    }

    fn plain(&self) -> String {
        if self.point <= 0 {
            return format!("0.{}{}", "0".repeat((-self.point) as usize), self.digits);
        }
        let point = self.point as usize;
        if point >= self.digits.len() {
            return format!("{}{}", self.digits, "0".repeat(point - self.digits.len()));
        }
        let (left, right) = self.digits.split_at(point);
        format!("{left}.{right}")
    }

    // Half-expand the shortest decimal, not the exact binary fraction and
    // not a floating-point multiplication by 100. Whole numbers can be much
    // larger than u64. The fractional branch uses at most 18 decimal digits.
    fn card_parts(&self) -> (String, u8) {
        if self.point >= self.digits.len() as i32 {
            return (self.plain(), 0);
        }
        let cut = self.point + 2;
        if cut < 0 {
            return ("0".into(), 0);
        }
        let mut digits = self
            .digits
            .bytes()
            .map(|b| b - b'0')
            .chain(std::iter::repeat(0));
        let mut scaled = digits
            .by_ref()
            .take(cut as usize)
            .fold(0_u64, |n, d| 10 * n + u64::from(d));
        if digits.next().unwrap() >= 5 {
            scaled += 1;
        }
        ((scaled / 100).to_string(), (scaled % 100) as u8)
    }
}

fn number_string(n: f64) -> String {
    if n.is_nan() {
        return "NaN".into();
    }
    let sign = if n < 0.0 { "-" } else { "" };
    if n.is_infinite() {
        return format!("{sign}Infinity");
    }
    if n == 0.0 {
        return "0".into();
    }
    let decimal = Decimal::new(n.abs());
    if (-5..=21).contains(&decimal.point) {
        return format!("{sign}{}", decimal.plain());
    }
    let mut coefficient = decimal.digits;
    if coefficient.len() > 1 {
        coefficient.insert(1, '.');
    }
    format!("{sign}{coefficient}e{:+}", decimal.point - 1)
}

fn fixed_zero(n: f64) -> String {
    if !n.is_finite() || n.abs() >= 1e21 {
        return number_string(n);
    }
    // toFixed rounds the actual binary value away from zero at a tie.
    // Negative nonzero inputs retain the sign even when rounded to zero.
    let sign = if n < 0.0 { "-" } else { "" };
    format!("{sign}{}", n.abs().round() as u128)
}

/// Opt-in Rust implementation limited to the card's two en-US formats.
/// This is not a general locale service or a host installation.
pub struct EnUsCard;
impl NativeFormatter for EnUsCard {
    fn currency(&mut self, request: Request) -> Result<String, FormatFailure> {
        let n = request.amount;
        let mut out = String::new();
        if n.is_sign_negative() && !n.is_nan() {
            out.push('-');
        }
        out.push_str(symbol(request.currency.code()));
        if !n.is_finite() {
            out.push_str(if n.is_nan() { "NaN" } else { "∞" });
            return Ok(out);
        }
        let (integer, fraction) = Decimal::new(n.abs()).card_parts();
        for (i, d) in integer.chars().enumerate() {
            if i != 0 && (integer.len() - i).is_multiple_of(3) {
                out.push(',');
            }
            out.push(d);
        }
        if fraction != 0 {
            out.push('.');
            out.push(char::from(b'0' + fraction / 10));
            if !fraction.is_multiple_of(10) {
                out.push(char::from(b'0' + fraction % 10));
            }
        }
        Ok(out)
    }
}

fn format_amount(
    p: Props<'_>,
    mut provider: Option<&mut dyn NativeFormatter>,
) -> Result<String, MissingProvider> {
    let amount = p.amount.unwrap_or(0.0);
    let code = p.currency_code.unwrap_or("USD");
    let currency = match code {
        "USD" => Some(Currency::Usd),
        "EUR" => Some(Currency::Eur),
        _ => None,
    };
    if let Some(currency) = currency {
        let host = provider.as_deref_mut().ok_or(MissingProvider)?;
        if let Ok(value) = host.currency(Request { amount, currency }) {
            return Ok(value);
        }
    }
    let fixed = match provider {
        Some(host) => host.fixed_zero(amount),
        None => Ok(fixed_zero(amount)),
    };
    Ok(match fixed {
        Ok(value) => format!("{}{value}", symbol(code)),
        Err(_) => {
            let custom = p.currency_symbol.unwrap_or("$");
            let resolved = if custom.is_empty() {
                symbol(code)
            } else {
                custom
            };
            format!("{resolved} {}", number_string(amount))
        }
    })
}

/// Both wrappers have a press handler, even with no caller callback.
/// A swipe action exists only on the swipeable wrapper.
#[derive(Clone, Copy)]
pub struct Handler {
    pub on_view: Option<View>,
}

#[derive(Clone, Copy)]
pub struct Swipe {
    pub action: Handler,
    pub icon: &'static str,
    pub background: &'static str,
    pub use_native_driver: bool,
    pub damping: u8,
    pub stiffness: u16,
    pub mass: f64,
}
impl Swipe {
    pub const WIDTH: &str = "100%";
    pub const ALIGN_SELF: &str = "center";
}

pub struct Glass {
    pub interactive: bool,
    pub effect: &'static str,
    pub shadow: &'static str,
    pub swipe: Option<Swipe>,
}

impl Glass {
    pub const BACKGROUND: &str = "screen";
    pub const BORDER: &str = "hairline";
    pub const BORDER_WIDTH: u8 = 1;
    pub const RADIUS: &str = "borderRadius.card";
    pub const OVERFLOW: &str = "hidden";
    /// Main surface first, fallback second.
    pub const PADDING: [Option<&str>; 2] = [Some("spacing.4.5"), None];
}

pub struct Text<T> {
    pub content: T,
    pub typography: &'static str,
    pub color: &'static str,
    pub font_variant: Option<&'static str>,
    /// None inherits the theme. The compact amount overrides size and height.
    pub font_size: Option<u8>,
    pub line_height: Option<u8>,
}
impl<T> Text<T> {
    pub const LINES: u8 = 1;
    pub const ELLIPSIZE_MODE: &str = "tail";
}

impl Avatar {
    pub const SIZE: &str = "spacing.10";
    pub const RADIUS: &str = "borderRadius.full";
    pub const BORDER: &str = "hairline";
    pub const BORDER_WIDTH: u8 = 1;
    pub const OVERFLOW: &str = "hidden";
    pub const IMAGE_SIZE: &str = "100%";
    pub const RESIZE_MODE: &str = "cover";
}

/// Glass wraps one pressable. Render the label then amount in the text
/// column, followed by the optional avatar. All callbacks are inert aliases.
pub struct Card<'a> {
    pub glass: Glass,
    pub press: Handler,
    pub accessibility_label: String,
    pub label: Text<&'a str>,
    pub amount: Text<String>,
    pub avatar: Option<Avatar>,
}
impl Card<'_> {
    pub const ROLE: &str = "button";
    pub const ACTIVE_OPACITY: f64 = 0.85;
    pub const DIRECTION: &str = "row";
    pub const ALIGN_ITEMS: &str = "flex-start";
    pub const JUSTIFY: &str = "space-between";
    pub const GAP: &str = "spacing.3";
    pub const TEXT_FLEX: u8 = 1;
    pub const TEXT_GAP: &str = "spacing.1";
}

pub fn render<'a>(
    p: Props<'a>,
    provider: Option<&mut dyn NativeFormatter>,
) -> Result<Card<'a>, MissingProvider> {
    let label = p.label.unwrap_or("Yearly spend summary");
    let amount = format_amount(p, provider)?.replace('\u{a0}', " ");
    let press = Handler { on_view: p.on_view };
    let swipe = (!p.disable_swipe).then_some(Swipe {
        action: press,
        icon: "viewIconSlide",
        background: "success",
        use_native_driver: true,
        damping: 18,
        stiffness: 180,
        mass: 0.8,
    });
    Ok(Card {
        glass: Glass {
            interactive: true,
            effect: "clear",
            shadow: "card",
            swipe,
        },
        press,
        accessibility_label: format!("{label}, {amount}"),
        label: Text {
            content: label,
            typography: "caption",
            color: "inkMuted",
            font_variant: None,
            font_size: None,
            line_height: None,
        },
        amount: Text {
            content: amount,
            typography: "amountHero",
            color: "ink",
            font_variant: Some("tabular-nums"),
            font_size: p.compact.then_some(24),
            line_height: p.compact.then_some(30),
        },
        avatar: p.avatar,
    })
}
