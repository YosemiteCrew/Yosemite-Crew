//! Requires PostgreSQL 17 pg_config on PATH and a non-root Unix user.
//! Each test owns a private peer-authenticated socket and cluster.
use postgres::{Config, NoTls};
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::Command,
};

fn output(exe: &Path, flag: &str) -> String {
    let result = Command::new(exe).env_clear().arg(flag).output().unwrap();
    assert!(result.status.success(), "{exe:?} {flag} failed");
    String::from_utf8(result.stdout).unwrap().trim().to_owned()
}

pub(super) struct Cluster {
    pub(super) root: PathBuf,
    bin: PathBuf,
}
impl Cluster {
    pub(super) fn start() -> Self {
        let config = std::env::split_paths(&std::env::var_os("PATH").unwrap())
            .filter(|p| p.is_absolute())
            .map(|p| p.join("pg_config"))
            .find(|p| p.is_file())
            .expect("pg_config required");
        let bin = PathBuf::from(output(&config, "--bindir"));
        assert!(bin.is_absolute());
        for name in ["initdb", "pg_ctl", "postgres"] {
            assert!(output(&bin.join(name), "--version").contains("(PostgreSQL) 17."));
        }
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(
            dir.path().metadata().unwrap().permissions().mode() & 0o077,
            0
        );
        let init = Command::new(bin.join("initdb"))
            .env_clear()
            .current_dir(dir.path())
            .args([
                "-D",
                "data",
                "--no-locale",
                "-E",
                "UTF8",
                "--auth-local=peer",
                "--auth-host=reject",
            ])
            .output()
            .unwrap();
        assert!(
            init.status.success(),
            "{}",
            String::from_utf8_lossy(&init.stderr)
        );
        // Guard before starting. A failed or uncertain stop must leave the data directory intact.
        let cluster = Self {
            root: dir.keep(),
            bin,
        };
        let start = cluster
            .ctl()
            .args([
                "-l",
                "server.log",
                "-o",
                "-k .. -h '' -c jit=off -c unix_socket_permissions=0700",
                "start",
            ])
            .output()
            .unwrap();
        assert!(
            start.status.success(),
            "{}",
            String::from_utf8_lossy(&start.stderr)
        );
        cluster
    }
    fn ctl(&self) -> Command {
        let mut command = Command::new(self.bin.join("pg_ctl"));
        command
            .env_clear()
            .current_dir(&self.root)
            .args(["-D", "data", "-w"]);
        command
    }
    pub(super) fn connect(&self) -> postgres::Client {
        self.session(true)
    }
    pub(super) fn session(&self, create_role: bool) -> postgres::Client {
        let mut app = Config::new()
            .host_path(&self.root)
            .user(&output(Path::new("/usr/bin/id"), "-un"))
            .dbname("postgres")
            .connect(NoTls)
            .unwrap();
        let local=app.query_one(r#"SELECT current_setting('data_directory'),
            inet_server_addr() IS NULL AND inet_client_addr() IS NULL
            AND current_setting('listen_addresses')=''
            AND current_setting('unix_socket_permissions')='0700'
            AND NOT EXISTS (SELECT FROM pg_hba_file_rules WHERE error IS NOT NULL
                OR auth_method IS DISTINCT FROM CASE WHEN type='local' THEN 'peer' ELSE 'reject' END)"#,&[]).unwrap();
        assert_eq!(
            PathBuf::from(local.get::<_, String>(0)),
            self.root.join("data").canonicalize().unwrap()
        );
        assert!(local.get::<_, bool>(1));
        if create_role {
            app.batch_execute(
                "CREATE ROLE test_app NOLOGIN NOSUPERUSER NOBYPASSRLS;
            GRANT CREATE ON SCHEMA public TO test_app",
            )
            .unwrap();
        }
        app.batch_execute("SET SESSION AUTHORIZATION test_app")
            .unwrap();
        assert!(
            app.query_one(
                "SELECT current_user=session_user AND current_user='test_app'
            AND NOT rolsuper AND NOT rolbypassrls AND current_setting('row_security')='on'
            FROM pg_roles WHERE rolname=current_user",
                &[]
            )
            .unwrap()
            .get::<_, bool>(0)
        );
        app
    }
}
impl Drop for Cluster {
    fn drop(&mut self) {
        let stopped = self
            .ctl()
            .args(["-m", "fast", "stop"])
            .output()
            .is_ok_and(|r| r.status.success())
            && self
                .ctl()
                .arg("status")
                .output()
                .is_ok_and(|r| r.status.code() == Some(3))
            && matches!(
                self.root.join("data/postmaster.pid").try_exists(),
                Ok(false)
            );
        if stopped {
            if let Err(error) = fs::remove_dir_all(&self.root) {
                eprintln!("cluster cleanup failed: {error}");
            }
        } else if std::thread::panicking() {
            eprintln!("shutdown unconfirmed, retained {:?}", self.root);
        } else {
            panic!("shutdown unconfirmed, retained {:?}", self.root);
        }
    }
}
