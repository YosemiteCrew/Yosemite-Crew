use super::fixture::Cluster;
use postgres::{Client, Config, NoTls};

pub(super) fn start(scripts: &[&str]) -> (Cluster, Client) {
    let cluster = Cluster::start();
    let mut app = cluster.connect();
    // Bootstrap a separate DDL role only on this freshly initialized private cluster.
    let user = std::process::Command::new("/usr/bin/id")
        .arg("-un")
        .output()
        .unwrap();
    assert!(user.status.success());
    let mut schema = Config::new()
        .host_path(&cluster.root)
        .user(String::from_utf8(user.stdout).unwrap().trim())
        .dbname("postgres")
        .connect(NoTls)
        .unwrap();
    schema
        .batch_execute(
            "CREATE ROLE fixture_schema NOLOGIN NOSUPERUSER NOBYPASSRLS;
 GRANT CREATE ON SCHEMA public TO fixture_schema; SET SESSION AUTHORIZATION fixture_schema",
        )
        .unwrap();
    for script in scripts {
        schema.batch_execute(script).unwrap();
    }
    drop(schema);
    assert!(
        app.query_one(
            r#"SELECT current_user=session_user AND current_user='test_app'
              AND EXISTS(SELECT FROM pg_tables WHERE schemaname='public')
              AND NOT EXISTS(SELECT FROM pg_tables
                             WHERE schemaname='public' AND tableowner <> 'fixture_schema')"#,
            &[]
        )
        .unwrap()
        .get::<_, bool>(0)
    );
    (cluster, app)
}
