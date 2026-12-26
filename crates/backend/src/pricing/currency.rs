use serde_json::Number;
use std::fmt;

pub const DEFAULT_LEDGER_EXPONENT: u8 = 2;
pub const AMBIGUOUS_LEDGER_CURRENCIES: &[&str] = &[
    "AFN", "ALL", "COP", "HUF", "IDR", "IQD", "IRR", "KPW", "LAK", "LBP", "MGA", "MMK", "PKR",
    "SLL", "SOS", "SYP", "YER",
];

/// ICU 78.3 currency precision, excluding ambiguous ledger codes. Sorted by code.
pub const LEDGER_CURRENCY_EXPONENTS: &[(&str, u8)] = &[
    ("AED", 2),
    ("AMD", 2),
    ("ANG", 2),
    ("AOA", 2),
    ("ARS", 2),
    ("AUD", 2),
    ("AWG", 2),
    ("AZN", 2),
    ("BAM", 2),
    ("BBD", 2),
    ("BDT", 2),
    ("BGN", 2),
    ("BHD", 3),
    ("BIF", 0),
    ("BMD", 2),
    ("BND", 2),
    ("BOB", 2),
    ("BRL", 2),
    ("BSD", 2),
    ("BTN", 2),
    ("BWP", 2),
    ("BYN", 2),
    ("BZD", 2),
    ("CAD", 2),
    ("CDF", 2),
    ("CHF", 2),
    ("CLP", 0),
    ("CNY", 2),
    ("CRC", 2),
    ("CUC", 2),
    ("CUP", 2),
    ("CVE", 2),
    ("CZK", 2),
    ("DJF", 0),
    ("DKK", 2),
    ("DOP", 2),
    ("DZD", 2),
    ("EGP", 2),
    ("ERN", 2),
    ("ETB", 2),
    ("EUR", 2),
    ("FJD", 2),
    ("FKP", 2),
    ("GBP", 2),
    ("GEL", 2),
    ("GHS", 2),
    ("GIP", 2),
    ("GMD", 2),
    ("GNF", 0),
    ("GTQ", 2),
    ("GYD", 2),
    ("HKD", 2),
    ("HNL", 2),
    ("HRK", 2),
    ("HTG", 2),
    ("ILS", 2),
    ("INR", 2),
    ("ISK", 0),
    ("JMD", 2),
    ("JOD", 3),
    ("JPY", 0),
    ("KES", 2),
    ("KGS", 2),
    ("KHR", 2),
    ("KMF", 0),
    ("KRW", 0),
    ("KWD", 3),
    ("KYD", 2),
    ("KZT", 2),
    ("LKR", 2),
    ("LRD", 2),
    ("LSL", 2),
    ("LYD", 3),
    ("MAD", 2),
    ("MDL", 2),
    ("MKD", 2),
    ("MNT", 2),
    ("MOP", 2),
    ("MRU", 2),
    ("MUR", 2),
    ("MVR", 2),
    ("MWK", 2),
    ("MXN", 2),
    ("MYR", 2),
    ("MZN", 2),
    ("NAD", 2),
    ("NGN", 2),
    ("NIO", 2),
    ("NOK", 2),
    ("NPR", 2),
    ("NZD", 2),
    ("OMR", 3),
    ("PAB", 2),
    ("PEN", 2),
    ("PGK", 2),
    ("PHP", 2),
    ("PLN", 2),
    ("PYG", 0),
    ("QAR", 2),
    ("RON", 2),
    ("RSD", 2),
    ("RUB", 2),
    ("RWF", 0),
    ("SAR", 2),
    ("SBD", 2),
    ("SCR", 2),
    ("SDG", 2),
    ("SEK", 2),
    ("SGD", 2),
    ("SHP", 2),
    ("SLE", 2),
    ("SRD", 2),
    ("SSP", 2),
    ("STN", 2),
    ("SVC", 2),
    ("SZL", 2),
    ("THB", 2),
    ("TJS", 2),
    ("TMT", 2),
    ("TND", 3),
    ("TOP", 2),
    ("TRY", 2),
    ("TTD", 2),
    ("TWD", 2),
    ("TZS", 2),
    ("UAH", 2),
    ("UGX", 0),
    ("USD", 2),
    ("UYU", 2),
    ("UZS", 2),
    ("VES", 2),
    ("VND", 0),
    ("VUV", 0),
    ("WST", 2),
    ("XAF", 0),
    ("XCD", 2),
    ("XCG", 2),
    ("XDR", 2),
    ("XOF", 0),
    ("XPF", 0),
    ("XSU", 2),
    ("ZAR", 2),
    ("ZMW", 2),
    ("ZWG", 2),
    ("ZWL", 2),
];

#[derive(Debug, Clone, PartialEq)]
pub enum PricingError {
    UnsupportedLedgerCurrency { currency: String },
    NonFinite { value: f64 },
    OutOfRange { value: f64, exponent: u8 },
}

impl PricingError {
    pub fn name(&self) -> &'static str {
        match self {
            Self::UnsupportedLedgerCurrency { .. } => "UnsupportedLedgerCurrencyError",
            _ => "RangeError",
        }
    }
}

impl std::error::Error for PricingError {}

impl fmt::Display for PricingError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsupportedLedgerCurrency { currency } => {
                write!(f, "Unsupported ledger currency: {currency}")
            }
            Self::NonFinite { value } => {
                let label = if value.is_nan() {
                    "NaN"
                } else if value.is_sign_negative() {
                    "-Infinity"
                } else {
                    "Infinity"
                };
                write!(f, "Cannot quantize a non-finite amount: {label}")
            }
            Self::OutOfRange { value, exponent } => {
                write!(
                    f,
                    "Amount exceeds exact integer range at {exponent} decimals: "
                )?;
                if value.abs() >= 1e21 {
                    f.write_str(&format!("{value:e}").replace('e', "e+"))
                } else if value.fract() == 0.0 {
                    write!(f, "{value}")
                } else {
                    write!(f, "{}", serde_json::Value::from(*value))
                }
            }
        }
    }
}

fn normalized(code: &str) -> String {
    code.trim_matches(yc_shared::ecma_whitespace).to_uppercase()
}

pub fn same_currency(a: &str, b: &str) -> bool {
    normalized(a) == normalized(b)
}

fn lookup(code: &str) -> Option<u8> {
    LEDGER_CURRENCY_EXPONENTS
        .binary_search_by_key(&code, |&(currency, _)| currency)
        .ok()
        .map(|i| LEDGER_CURRENCY_EXPONENTS[i].1)
}

pub fn is_ledger_currency_supported(currency: Option<&str>) -> bool {
    currency.is_some_and(|code| lookup(&normalized(code)).is_some())
}

pub fn resolve_ledger_exponent(currency: Option<&str>) -> Result<u8, PricingError> {
    let currency = normalized(currency.unwrap_or_default());
    if currency.is_empty() {
        return Ok(DEFAULT_LEDGER_EXPONENT);
    }
    lookup(&currency).ok_or(PricingError::UnsupportedLedgerCurrency { currency })
}

/// Use the shortest round-trip decimal, so binary approximation cannot move
/// a decimal tie below the midpoint. The floating result preserves negative zero.
pub fn to_ledger_minor_units(value: f64, exponent: u8) -> Result<f64, PricingError> {
    let number = Number::from_f64(value.abs()).ok_or(PricingError::NonFinite { value })?;
    if value == 0.0 {
        return Ok(0.0);
    }
    let text = number.to_string();
    let (mantissa, power) = text.split_once('e').map_or((text.as_str(), 0), |(m, p)| {
        (m, p.parse::<i32>().unwrap_or_default())
    });
    let (whole, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    let shift = power + i32::from(exponent) - fraction.len() as i32;
    let overflow = || PricingError::OutOfRange { value, exponent };
    let digits = format!("{whole}{fraction}")
        .parse::<u64>()
        .ok()
        .ok_or_else(overflow)?;
    let units = if shift < 0 {
        let Some(divisor) = 10_u64.checked_pow(shift.unsigned_abs()) else {
            return Ok(0.0_f64.copysign(value));
        };
        digits / divisor + u64::from(digits % divisor >= divisor / 2)
    } else {
        10_u64
            .checked_pow(shift.unsigned_abs())
            .and_then(|factor| digits.checked_mul(factor))
            .ok_or_else(overflow)?
    };
    if units > 9_007_199_254_740_991 {
        return Err(overflow());
    }
    Ok((units as f64).copysign(value))
}

pub fn from_ledger_minor_units(units: f64, exponent: u8) -> f64 {
    units / 10_f64.powi(i32::from(exponent))
}

pub fn quantize_money(value: f64, exponent: u8) -> Result<f64, PricingError> {
    Ok(from_ledger_minor_units(
        to_ledger_minor_units(value, exponent)?,
        exponent,
    ))
}
