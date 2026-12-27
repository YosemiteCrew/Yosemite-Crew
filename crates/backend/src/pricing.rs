//! Invoice pricing and payment rounding at ledger precision.
mod currency;
pub use currency::*;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum DiscountType {
    Percentage,
    FixedAmount,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum TaxBehavior {
    Inclusive,
    Exclusive,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InvoicePricingLineInput {
    pub quantity: f64,
    pub unit_amount: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub discount_type: Option<DiscountType>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub discount_value: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tax_behavior: Option<TaxBehavior>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct InvoiceDiscountInput {
    #[serde(rename = "type")]
    pub discount_type: DiscountType,
    pub value: f64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InvoicePricingInput {
    pub lines: Vec<InvoicePricingLineInput>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tax_rate_percent: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub invoice_discount: Option<InvoiceDiscountInput>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub currency: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InvoicePricingLineBreakdown {
    pub gross_amount: f64,
    pub line_discount_amount: f64,
    pub net_amount: f64,
    pub taxable_amount: f64,
    pub tax_amount: f64,
    pub total_amount: f64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InvoicePricingBreakdown {
    pub subtotal: f64,
    pub line_discount_total: f64,
    pub taxable_subtotal: f64,
    pub tax_total: f64,
    pub invoice_discount_total: f64,
    pub total_amount: f64,
    pub lines: Vec<InvoicePricingLineBreakdown>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Refund {
    pub amount: f64,
    pub status: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Payment {
    pub amount: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub refunds: Option<Vec<Refund>>,
}

/// Payments on unsupported currencies retain legacy rounding.
pub fn round_money(value: f64, currency: Option<&str>) -> Result<f64, PricingError> {
    quantize_money(
        value,
        resolve_ledger_exponent(currency).unwrap_or(DEFAULT_LEDGER_EXPONENT),
    )
}

pub fn get_net_payment_amount(
    payment: &Payment,
    currency: Option<&str>,
) -> Result<f64, PricingError> {
    let refunds = payment
        .refunds
        .iter()
        .flatten()
        .filter(|r| r.status == "SUCCEEDED")
        .map(|r| r.amount)
        .sum();
    let net = payment.amount - round_money(refunds, currency)?;
    round_money(if net < 0.0 { 0.0 } else { net }, currency)
}

pub fn calculate_invoice_discount_percent_of_base(
    discount: f64,
    base: f64,
) -> Result<f64, PricingError> {
    if base <= 0.0 || discount <= 0.0 {
        return Ok(0.0);
    }
    round_money(discount / base * 100.0, None)
}

fn positive(value: f64) -> f64 {
    if value.is_finite() && value > 0.0 {
        value
    } else {
        0.0
    }
}

fn discount(
    base: f64,
    kind: Option<DiscountType>,
    value: f64,
    exponent: u8,
) -> Result<f64, PricingError> {
    let value = positive(value);
    let amount = match kind {
        Some(DiscountType::FixedAmount) => value,
        Some(DiscountType::Percentage) => base * (value / 100.0),
        None => return Ok(0.0),
    };
    quantize_money(amount.min(base), exponent)
}

fn allocate(
    lines: &[InvoicePricingLineBreakdown],
    discount: f64,
    exponent: u8,
) -> Result<Vec<f64>, PricingError> {
    let bases = lines
        .iter()
        .map(|line| to_ledger_minor_units(line.net_amount, exponent))
        .collect::<Result<Vec<_>, _>>()?;
    let units = to_ledger_minor_units(discount, exponent)?;
    Ok(allocate_minor_units(&bases, units)
        .into_iter()
        .map(|units| from_ledger_minor_units(units, exponent))
        .collect())
}

/// Distribute a discount after converting every amount to the same units.
pub(crate) fn allocate_minor_units(bases: &[f64], discount: f64) -> Vec<f64> {
    let total: f64 = bases.iter().sum();
    let units = discount.min(total);
    if total == 0.0 || units == 0.0 {
        return vec![0.0; bases.len()];
    }
    let mut shares: Vec<_> = bases
        .iter()
        .map(|base| (base * units / total).floor())
        .collect();
    let mut remainder = units - shares.iter().sum::<f64>();
    // Distribute in input order, skipping exhausted lines on the first pass.
    for capped in [true, false] {
        for (share, base) in shares.iter_mut().zip(bases) {
            if remainder <= 0.0 {
                break;
            }
            if !capped || *share < *base {
                *share += 1.0;
                remainder -= 1.0;
            }
        }
    }
    shares
}

pub fn calculate_invoice_pricing(
    input: &InvoicePricingInput,
) -> Result<InvoicePricingBreakdown, PricingError> {
    let exponent = resolve_ledger_exponent(input.currency.as_deref())?;
    let post = |value| quantize_money(value, exponent);
    let rate = positive(input.tax_rate_percent.unwrap_or_default());
    let mut result = InvoicePricingBreakdown::default();
    for line in &input.lines {
        let gross_amount = post(positive(line.quantity) * positive(line.unit_amount))?;
        let line_discount_amount = discount(
            gross_amount,
            line.discount_type,
            line.discount_value.unwrap_or_default(),
            exponent,
        )?;
        let net_amount = post(gross_amount - line_discount_amount)?;
        result.subtotal = post(result.subtotal + gross_amount)?;
        result.line_discount_total = post(result.line_discount_total + line_discount_amount)?;
        result.lines.push(InvoicePricingLineBreakdown {
            gross_amount,
            line_discount_amount,
            net_amount,
            ..Default::default()
        });
    }

    let base = post(result.lines.iter().map(|line| line.net_amount).sum())?;
    if let Some(invoice) = input.invoice_discount {
        result.invoice_discount_total =
            discount(base, Some(invoice.discount_type), invoice.value, exponent)?;
    }
    let allocations = allocate(&result.lines, result.invoice_discount_total, exponent)?;
    for ((line, source), share) in result.lines.iter_mut().zip(&input.lines).zip(allocations) {
        let discounted = post(line.net_amount - share)?;
        let inclusive = source.tax_behavior == Some(TaxBehavior::Inclusive);
        let tax = if inclusive && rate > 0.0 {
            // The included tax is the remainder after posting the taxable amount.
            line.taxable_amount = post(discounted / (1.0 + rate / 100.0))?;
            discounted - line.taxable_amount
        } else {
            line.taxable_amount = discounted;
            discounted * (rate / 100.0)
        };
        line.tax_amount = post(tax)?;
        line.total_amount = if inclusive {
            discounted
        } else {
            post(discounted + line.tax_amount)?
        };
        result.taxable_subtotal = post(result.taxable_subtotal + line.taxable_amount)?;
        result.tax_total = post(result.tax_total + line.tax_amount)?;
    }
    result.total_amount = post(result.taxable_subtotal + result.tax_total)?;
    Ok(result)
}

#[cfg(test)]
mod allocation_tests {
    use super::*;

    #[test]
    fn zero_discount_still_checks_every_line_at_ledger_precision() {
        let mut lines =
            [0.01, 90_071_992_547_409.92].map(|net_amount| InvoicePricingLineBreakdown {
                net_amount,
                ..Default::default()
            });
        assert_eq!(
            allocate(&lines, 0.0, 2),
            Err(PricingError::OutOfRange {
                value: 90_071_992_547_409.92,
                exponent: 2,
            })
        );
        // One cent plus the previous representable amount is exactly
        // MAX_SAFE_INTEGER cents. The leftover cent goes to the first line.
        lines[1].net_amount = 90_071_992_547_409.9;
        assert_eq!(allocate(&lines, 0.0, 2), Ok(vec![0.0, 0.0]));
        assert_eq!(allocate(&lines, 0.01, 2), Ok(vec![0.01, 0.0]));
    }

    #[test]
    fn exhausted_lines_do_not_hide_an_unpostable_discount() {
        let lines = vec![InvoicePricingLineBreakdown::default(); 2];
        assert_eq!(
            allocate(&lines, 9_007_199_254_740.99, 3),
            Ok(vec![0.0, 0.0])
        );
        assert_eq!(
            allocate(&lines, 9_007_199_254_740.992, 3),
            Err(PricingError::OutOfRange {
                value: 9_007_199_254_740.992,
                exponent: 3,
            })
        );
    }
}
