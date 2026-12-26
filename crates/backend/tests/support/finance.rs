use super::test_db::Cluster;

pub(super) fn migrated() -> (Cluster, postgres::Client) {
    let cluster = Cluster::start();
    let mut app = cluster.connect();
    let version: String = app.query_one("SHOW server_version", &[]).unwrap().get(0);
    assert!(version.starts_with("17."));
    for migration in [
        include_str!(
            "../../../../packages/database/prisma/migrations/20260403050659_yc_term_migration/migration.sql"
        ),
        include_str!(
            "../../../../packages/database/prisma/migrations/20260618233000_add_invoice_finalized_at/migration.sql"
        ),
        include_str!(
            "../../../../packages/database/prisma/migrations/20260618240000_add_invoice_payments/migration.sql"
        ),
        include_str!(
            "../../../../packages/database/prisma/migrations/20260618250000_add_invoice_visit_billing_fields/migration.sql"
        ),
        include_str!(
            "../../../../packages/database/prisma/migrations/20260618270000_finance_events/migration.sql"
        ),
        include_str!(
            "../../../../packages/database/prisma/migrations/20260618280000_credit_notes/migration.sql"
        ),
        include_str!(
            "../../../../packages/database/prisma/migrations/20260918110000_provider_receipt_journal/migration.sql"
        ),
        include_str!(
            "../../../../packages/database/prisma/migrations/20260918150000_provider_receipt_refunded_amount/migration.sql"
        ),
        include_str!(
            "../../../../packages/database/prisma/migrations/20260921120000_provider_receipt_allocation/migration.sql"
        ),
        include_str!(
            "../../../../packages/database/prisma/migrations/20260926170000_client_statements/migration.sql"
        ),
        include_str!(
            "../../../../packages/database/prisma/migrations/20260930120000_client_payment_terms/migration.sql"
        ),
        include_str!(
            "../../../../packages/database/prisma/migrations/20261003190000_invoice_revisions/migration.sql"
        ),
        include_str!(
            "../../../../packages/database/prisma/migrations/20261003210000_receipt_refund_history/migration.sql"
        ),
        include_str!(
            "../../../../packages/database/prisma/migrations/20261003220000_undated_receipt_refunds/migration.sql"
        ),
        include_str!(
            "../../../../packages/database/prisma/migrations/20261003230000_individual_receipt_refunds/migration.sql"
        ),
    ] {
        app.batch_execute(migration).unwrap();
    }
    assert!(app.query_one(r#"SELECT count(*)=6 AND bool_and(relrowsecurity AND pg_get_userbyid(relowner)=current_user)
        FROM pg_class WHERE relnamespace='public'::regnamespace AND relname IN
        ('ProviderReceipt','ProviderReceiptAllocation','ProviderReceiptRefund','ClientStatement','ClientPaymentTerm','InvoiceRevision')"#,&[]).unwrap().get::<_,bool>(0));
    (cluster, app)
}
