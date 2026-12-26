use super::*;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StatementInput {
    pub client: Client,
    pub period_start: Timestamp,
    pub period_end: Timestamp,
    pub generated_at: Timestamp,
    pub time_zone: Option<String>,
    pub invoices: Vec<Invoice>,
    #[serde(default)]
    pub receipts: Vec<Receipt>,
}
#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Client {
    pub id: String,
    pub first_name: String,
    pub last_name: Option<String>,
    pub email: String,
}
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Invoice {
    pub id: String,
    pub currency: String,
    pub total_amount: f64,
    pub deposit_collected_amount: f64,
    pub finalized_at: Option<Timestamp>,
    pub due_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub statement_organisation_id: Option<String>,
    pub statement_parent_id: Option<String>,
    #[serde(default)]
    pub refund_closes_later: bool,
    pub payments: Vec<Payment>,
    #[serde(default)]
    pub deposits: Vec<Deposit>,
    pub revisions: Option<Vec<Revision>>,
    pub credit_notes: Vec<CreditNote>,
}
// A JS BigInt must cross JSON as decimal text without a Number conversion.
// Continue accepting integer tokens from native serializers.
fn revision_id<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<i64, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Id {
        Integer(i64),
        Decimal(String),
    }
    match Id::deserialize(deserializer)? {
        Id::Integer(id) => Ok(id),
        Id::Decimal(text) => text.parse::<i64>().map_err(serde::de::Error::custom),
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Revision {
    #[serde(deserialize_with = "revision_id")]
    pub id: i64,
    pub total_amount: f64,
    pub currency: String,
    pub status: String,
    pub finalized_at: Option<Timestamp>,
    pub organisation_id: Option<String>,
    pub parent_id: Option<String>,
    pub due_at: Option<Timestamp>,
    pub recorded_at: Timestamp,
    pub baseline: bool,
}
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Payment {
    pub id: String,
    pub receipt_id: Option<String>,
    pub amount: f64,
    pub currency: Option<String>,
    pub paid_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub refunds: Vec<Refund>,
}
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Refund {
    pub id: String,
    pub amount: f64,
    pub currency: Option<String>,
    pub created_at: Timestamp,
}
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Deposit {
    pub id: String,
    pub amount: f64,
    pub occurred_at: Timestamp,
}
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreditNote {
    pub id: String,
    pub amount: f64,
    pub created_at: Timestamp,
    pub voided_at: Option<Timestamp>,
}
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Receipt {
    pub id: String,
    pub invoice_id: String,
    pub currency: String,
    pub amount: f64,
    pub allocated_amount: f64,
    pub refunded_amount: f64,
    pub captured_at: Timestamp,
    pub refunds: Vec<ReceiptRefund>,
}
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReceiptRefund {
    pub id: String,
    pub cumulative_amount: f64,
    pub amount: Option<f64>,
    pub currency: String,
    pub occurred_at: Timestamp,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientStatementSnapshot {
    pub version: u8,
    pub client: Client,
    pub period: Period,
    pub generated_at: String,
    pub currencies: Vec<Currency>,
}
#[derive(Debug, Serialize)]
pub struct Period {
    pub start: String,
    pub end: String,
}
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Currency {
    pub currency: String,
    pub opening_balance: f64,
    pub closing_balance: f64,
    pub entries: Vec<Entry>,
    pub aging: Aging,
}
#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Aging {
    pub current: f64,
    pub days1_to30: f64,
    pub days31_to60: f64,
    pub days61_to90: f64,
    pub days91_plus: f64,
    pub total_outstanding: f64,
}
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
#[derive(Clone)]
pub struct Entry {
    pub id: String,
    pub invoice_id: String,
    pub occurred_at: String,
    pub kind: Kind,
    pub direction: Direction,
    pub amount: f64,
}
#[derive(Debug, Copy, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Kind {
    Invoice,
    Payment,
    Refund,
    CreditNote,
    CreditNoteVoid,
    Receipt,
    ReceiptRefund,
    CreditAllocation,
    CreditAllocationRefund,
}
#[derive(Debug, Copy, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum Direction {
    Debit,
    Credit,
}
