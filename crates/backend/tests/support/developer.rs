pub(super) fn migrate(db: &mut postgres::Client) {
    for change in [
        include_str!(
            "../../../../packages/database/prisma/migrations/20260825100000_add_developer_api_key/migration.sql"
        ),
        include_str!(
            "../../../../packages/database/prisma/migrations/20260825110000_add_developer_subscription/migration.sql"
        ),
        include_str!(
            "../../../../packages/database/prisma/migrations/20260825120000_add_developer_api_usage/migration.sql"
        ),
        include_str!(
            "../../../../packages/database/prisma/migrations/20260830190000_developer_resources_user_scoped/migration.sql"
        ),
        include_str!(
            "../../../../packages/database/prisma/migrations/20260922090000_developer_meter_outbox/migration.sql"
        ),
    ] {
        db.batch_execute(change).unwrap();
    }
}
