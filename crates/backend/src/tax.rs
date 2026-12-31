//! Invoice tax snapshots and Stripe charge amounts.
use crate::pricing::{
    InvoiceDiscountInput, InvoicePricingBreakdown, PricingError, TaxBehavior, allocate_minor_units,
    round_money, to_ledger_minor_units,
};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Value, json};
use std::fmt;

#[derive(Debug, PartialEq)]
pub enum TaxError {
    UnsupportedStripeCurrency { currency: String },
    Pricing(PricingError),
    Unconfigured,
    Transport { name: String, message: String },
}

impl From<PricingError> for TaxError {
    fn from(error: PricingError) -> Self {
        Self::Pricing(error)
    }
}

impl TaxError {
    pub fn name(&self) -> &str {
        match self {
            Self::UnsupportedStripeCurrency { .. } => "UnsupportedStripeCurrencyError",
            Self::Pricing(e) => e.name(),
            Self::Unconfigured => "Error",
            Self::Transport { name, .. } => name,
        }
    }
}

impl fmt::Display for TaxError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsupportedStripeCurrency { currency } => write!(
                f,
                "Stripe charges are not supported in {}",
                currency.to_uppercase()
            ),
            Self::Pricing(e) => e.fmt(f),
            Self::Unconfigured => f.write_str("STRIPE_SECRET_KEY is not configured"),
            Self::Transport { message, .. } => f.write_str(message),
        }
    }
}
impl std::error::Error for TaxError {}

fn code(currency: &str) -> String {
    currency
        .trim_matches(yc_shared::ecma_whitespace)
        .to_lowercase()
}

fn unscaled(code: &str) -> bool {
    matches!(
        code,
        "bif"
            | "clp"
            | "djf"
            | "gnf"
            | "jpy"
            | "kmf"
            | "krw"
            | "mga"
            | "pyg"
            | "rwf"
            | "vnd"
            | "vuv"
            | "xaf"
            | "xof"
            | "xpf"
    )
}

pub fn is_stripe_charge_currency_supported(currency: &str) -> bool {
    !matches!(
        code(currency).as_str(),
        "bhd" | "jod" | "kwd" | "lyd" | "omr" | "tnd"
    )
}

pub fn to_stripe_minor_units(amount: f64, currency: &str) -> Result<f64, TaxError> {
    if !is_stripe_charge_currency_supported(currency) {
        return Err(TaxError::UnsupportedStripeCurrency {
            currency: code(currency),
        });
    }
    let exponent = if unscaled(&code(currency)) { 0 } else { 2 };
    Ok(to_ledger_minor_units(amount, exponent)?)
}

pub fn from_stripe_minor_units(amount: f64, currency: &str) -> f64 {
    if unscaled(&code(currency)) {
        amount
    } else {
        amount / 100.0
    }
}

/// Round at ledger precision before allocating in the provider's charge units.
pub fn allocate_invoice_discount_across_lines(
    net: &[f64],
    discount: f64,
    currency: &str,
) -> Result<Vec<f64>, TaxError> {
    let mut bases = net
        .iter()
        .map(|&n| round_money(n, Some(currency)).map(|v| v.max(0.0)))
        .collect::<Result<Vec<_>, _>>()?;
    for base in &mut bases {
        *base = to_stripe_minor_units(*base, currency)?;
    }
    let units = to_stripe_minor_units(round_money(discount, Some(currency))?, currency)?;
    Ok(allocate_minor_units(&bases, units)
        .into_iter()
        .map(|s| from_stripe_minor_units(s, currency))
        .collect())
}

pub const DEFAULT_TAX_PROVIDER: &str = "STRIPE";
pub const DEFAULT_TAX_BEHAVIOR: TaxBehavior = TaxBehavior::Exclusive;

/// Stripe is the sole configured provider and the fallback for unknown names.
pub fn resolve_configured_tax_provider(_provider: Option<&str>) -> &'static str {
    DEFAULT_TAX_PROVIDER
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Preview,
    Finalize,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LineItem {
    pub description: String,
    pub quantity: f64,
    pub unit_price: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub discount_percent: Option<f64>,
}

#[derive(Serialize, Deserialize, Default)]
pub struct Address {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub country: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub state: Option<String>,
    #[serde(flatten)]
    pub fields: serde_json::Map<String, Value>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaxInput {
    pub provider: Option<String>,
    pub tax_behavior: Option<TaxBehavior>,
    pub tax_rate_percent: f64,
    pub currency: String,
    pub invoice_discount: Option<InvoiceDiscountInput>,
    pub pricing: InvoicePricingBreakdown,
    pub line_items: Vec<LineItem>,
    pub customer_address: Option<Address>,
    pub liability_account_id: Option<String>,
}

#[derive(Serialize, Clone, Copy)]
#[serde(tag = "type")]
pub enum Issuer<'a> {
    #[serde(rename = "self")]
    Platform,
    #[serde(rename = "account")]
    Account { account: &'a str },
}

#[derive(Serialize)]
pub struct AutomaticTax<'a> {
    pub enabled: bool,
    pub liability: Issuer<'a>,
}
#[derive(Serialize)]
pub struct CustomerDetails<'a> {
    pub address: &'a Address,
}

#[derive(Serialize)]
pub struct PreviewLine<'a> {
    pub amount: f64,
    pub description: String,
    pub currency: &'a str,
    pub tax_behavior: &'static str,
}

#[derive(Serialize)]
pub struct PreviewRequest<'a> {
    pub currency: &'a str,
    pub issuer: Issuer<'a>,
    pub automatic_tax: AutomaticTax<'a>,
    pub customer_details: CustomerDetails<'a>,
    pub invoice_items: Vec<PreviewLine<'a>>,
}

#[derive(Serialize, Deserialize)]
pub struct TaxAmount {
    pub amount: f64,
    #[serde(flatten)]
    pub details: serde_json::Map<String, Value>,
}

// A missing subtotal is omitted from the payload, while explicit null is retained.
fn present<'de, D: Deserializer<'de>, T: Deserialize<'de>>(d: D) -> Result<Option<T>, D::Error> {
    T::deserialize(d).map(Some)
}

#[derive(Deserialize)]
pub struct Preview {
    pub id: String,
    #[serde(default, deserialize_with = "present")]
    pub total_excluding_tax: Option<Option<f64>>,
    pub total_taxes: Option<Vec<TaxAmount>>,
    #[serde(default, deserialize_with = "present")]
    pub automatic_tax: Option<Value>,
}

pub type PreviewTransport<'a> = dyn FnMut(PreviewRequest<'_>) -> Result<Preview, TaxError> + 'a;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TaxSnapshot {
    pub provider: &'static str,
    pub provider_reference_id: Option<String>,
    pub jurisdiction_country: Option<String>,
    pub jurisdiction_state: Option<String>,
    pub tax_behavior: TaxBehavior,
    pub taxable_subtotal: f64,
    pub tax_amount: f64,
    pub tax_breakdown: Value,
    pub raw_provider_payload: Value,
    pub calculated_at: String,
}

fn invoice_items(
    input: &TaxInput,
    behavior: TaxBehavior,
) -> Result<Vec<PreviewLine<'_>>, TaxError> {
    let currency = &input.currency;
    let net: Vec<_> = input.pricing.lines.iter().map(|l| l.net_amount).collect();
    let discounts = allocate_invoice_discount_across_lines(
        &net,
        input.pricing.invoice_discount_total,
        currency,
    )?;
    net.into_iter()
        .zip(discounts)
        .enumerate()
        .map(|(i, (amount, discount))| {
            let discounted = round_money((amount - discount).max(0.0), Some(currency))?;
            Ok(PreviewLine {
                amount: to_stripe_minor_units(discounted, currency)?,
                description: input.line_items.get(i).map_or_else(
                    || format!("Line {}", i + 1),
                    |line| line.description.clone(),
                ),
                currency,
                tax_behavior: match behavior {
                    TaxBehavior::Inclusive => "inclusive",
                    TaxBehavior::Exclusive => "exclusive",
                },
            })
        })
        .collect()
}

/// Both modes use an invoice preview. Supply the calculation time as a UTC ISO string.
pub fn invoice_tax_snapshot(
    input: &TaxInput,
    mode: Mode,
    transport: Option<&mut PreviewTransport<'_>>,
    now: impl FnOnce() -> String,
) -> Result<TaxSnapshot, TaxError> {
    let provider = resolve_configured_tax_provider(input.provider.as_deref());
    let behavior = input.tax_behavior.unwrap_or(DEFAULT_TAX_BEHAVIOR);
    let p = &input.pricing;
    let currency = &input.currency;
    let mut raw = json!({
        "provider":provider,"taxBehavior":behavior,"taxRatePercent":input.tax_rate_percent,
        "currency":currency,"invoiceDiscount":input.invoice_discount,"lineItems":input.line_items,"mode":mode
    });
    let Some(address) = input
        .customer_address
        .as_ref()
        .filter(|_| is_stripe_charge_currency_supported(currency))
    else {
        let mut breakdown = json!(p);
        breakdown["mode"] = json!(mode);
        raw["calculationMode"] = json!("fallback");
        return Ok(TaxSnapshot {
            provider,
            provider_reference_id: None,
            jurisdiction_country: None,
            jurisdiction_state: None,
            tax_behavior: behavior,
            taxable_subtotal: p.taxable_subtotal,
            tax_amount: p.tax_total,
            tax_breakdown: breakdown,
            raw_provider_payload: raw,
            calculated_at: now(),
        });
    };
    let preview = transport.ok_or(TaxError::Unconfigured)?;
    let issuer = match input.liability_account_id.as_deref() {
        Some(account) if !account.is_empty() => Issuer::Account { account },
        _ => Issuer::Platform,
    };
    let response = preview(PreviewRequest {
        currency,
        issuer,
        automatic_tax: AutomaticTax {
            enabled: true,
            liability: issuer,
        },
        customer_details: CustomerDetails { address },
        invoice_items: invoice_items(input, behavior)?,
    })?;
    let taxes = response.total_taxes.unwrap_or_default();
    let major = |n| round_money(from_stripe_minor_units(n, currency), Some(currency));
    let tax_amount = major(taxes.iter().map(|t| t.amount).sum())?;
    let subtotal = match response.total_excluding_tax.flatten() {
        Some(n) => n,
        None => to_stripe_minor_units(p.total_amount, currency)?,
    };
    let taxable_subtotal = major(subtotal)?;
    let total = round_money(taxable_subtotal + tax_amount, Some(currency))?;
    let mut breakdown = json!({
        "subtotal":p.subtotal,"lineDiscountTotal":p.line_discount_total,
        "taxableSubtotal":taxable_subtotal,"taxTotal":tax_amount,
        "invoiceDiscountTotal":p.invoice_discount_total,"totalAmount":total,
        "totalTaxes":taxes,"invoicePreviewId":response.id
    });
    if let Some(automatic) = response.automatic_tax {
        breakdown["automaticTax"] = automatic;
    }
    raw["issuer"] = json!(issuer);
    raw["previewId"] = json!(response.id);
    if let Some(value) = response.total_excluding_tax {
        raw["totalExcludingTax"] = json!(value);
    }
    raw["totalTaxes"] = json!(taxes);
    raw["customerAddress"] = json!(address);
    raw["liabilityAccountId"] = json!(input.liability_account_id);
    Ok(TaxSnapshot {
        provider,
        provider_reference_id: Some(response.id),
        jurisdiction_country: address.country.clone(),
        jurisdiction_state: address.state.clone(),
        tax_behavior: behavior,
        taxable_subtotal,
        tax_amount,
        tax_breakdown: breakdown,
        raw_provider_payload: raw,
        calculated_at: now(),
    })
}
