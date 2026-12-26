use super::{Outcome, Response, Store, Value, field, instant, json, message};
use yc_shared::appointment::{
    Appointment, AppointmentClock, AppointmentResponseDto, to_appointment_response_dto,
};

pub(super) fn finish(
    store: &Store<'_>,
    org: &str,
    ids: &[String],
    clock: &AppointmentClock<'_>,
    label: &str,
) -> Outcome<Response> {
    let results = visits(store, org, ids, clock)?;
    Ok(Response {
        status: 200,
        body: json!({"message":label,"data":results}),
    })
}

pub(super) fn one(
    store: &Store<'_>,
    org: &str,
    id: String,
    clock: &AppointmentClock<'_>,
    label: &str,
) -> Outcome<Response> {
    let mut result = visits(store, org, &[id], clock)?;
    Ok(Response {
        status: 200,
        body: json!({"message":label,"data":result.pop()}),
    })
}

fn visits(
    store: &Store<'_>,
    org: &str,
    ids: &[String],
    clock: &AppointmentClock<'_>,
) -> Outcome<Vec<AppointmentResponseDto>> {
    let rows = store.query(
        r#"SELECT to_jsonb(a) AS visit, a."startTime", a."endTime",
               COALESCE(b.paid, false) AS paid, COALESCE(b.collected, false) AS collected
           FROM "Appointment" a
           LEFT JOIN LATERAL (
             SELECT bool_or(i.status = 'PAID')
                        AND NOT bool_or(i.status IN ('PENDING','AWAITING_PAYMENT','FAILED','REFUNDED')) AS paid,
                    bool_or(i."depositCollectedAmount" > 0
                        OR EXISTS (SELECT FROM "Payment" p WHERE p."invoiceId"=i.id AND p.status='SUCCEEDED')
                        OR EXISTS (SELECT FROM "PaymentAttempt" t WHERE t."invoiceId"=i.id AND t.status='SUCCEEDED')
                    ) AS collected
             FROM "Invoice" i WHERE i."appointmentId"=a.id
               AND (i."organisationId" IS NULL OR i."organisationId"=a."organisationId")
           ) b ON true
           WHERE a."organisationId"=$1 AND a.id=ANY($2)
           ORDER BY a."recurrenceSeriesIndex", a.id"#,
        &[&org, &ids],
    )?;
    let failed = || message(500, "Failed to read updated appointments");
    if rows.len() != ids.len() {
        return Err(failed());
    }
    let mut results = Vec::with_capacity(rows.len());
    for row in rows {
        let mut fields: serde_json::Map<String, Value> = super::super::read_json(&row, "visit")?;
        fields.retain(|_, v| !v.is_null());
        for key in ["startTime", "endTime"] {
            fields.insert(key.into(), json!(instant(&row, key)?));
        }
        for (flag, key) in [
            ("paid", "paymentStatus"),
            ("collected", "bookingPaymentStatus"),
        ] {
            let state = if field(&row, flag)? { "PAID" } else { "UNPAID" };
            fields.insert(key.into(), json!(state));
        }
        let mut visit = Value::Object(fields);
        if let Some(templates) = visit["appointmentType"]["templateDefaults"].as_array() {
            visit["templateDefaults"] =
                Value::Array(templates.iter().filter(|v| !v.is_null()).cloned().collect());
        }
        let appointment: Appointment = serde_json::from_value(visit).map_err(|_| failed())?;
        results.push(to_appointment_response_dto(&appointment, clock).map_err(|_| failed())?);
    }
    Ok(results)
}
