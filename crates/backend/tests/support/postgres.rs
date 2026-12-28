//! Requires PostgreSQL 17 pg_config on PATH and a non-root Unix user.
//! Each test owns a private peer-authenticated socket and cluster.
use postgres::{Config, NoTls};
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};

fn output(exe: &Path, flag: &str) -> String {
    let result = Command::new(exe).env_clear().arg(flag).output().unwrap();
    assert!(result.status.success(), "{exe:?} {flag} failed");
    String::from_utf8(result.stdout).unwrap().trim().to_owned()
}

pub(super) struct Cluster {
    pub(super) root: PathBuf,
    bin: PathBuf,
    child: Child,
}
impl Cluster {
    pub(super) fn start() -> Self {
        Self::with_commit_delay(Duration::ZERO)
    }

    pub(super) fn with_commit_delay(delay: Duration) -> Self {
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
        let dir = tempfile::Builder::new()
            .permissions(fs::Permissions::from_mode(0o700))
            .tempdir()
            .unwrap();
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
        let log = fs::File::create(dir.path().join("server.log")).unwrap();
        let mut server = Command::new(bin.join("postgres"));
        if !delay.is_zero() {
            server
                .arg("-c")
                .arg(format!("commit_delay={}", delay.as_micros()))
                .args(["-c", "commit_siblings=0"]);
        }
        let child = server
            .env_clear()
            .current_dir(dir.path())
            .args(["-D", "data", "-k"])
            .arg(dir.path())
            .args([
                "-h",
                "",
                "-c",
                "jit=off",
                "-c",
                "unix_socket_permissions=0700",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(log)
            .spawn()
            .unwrap();
        let mut cluster = Self {
            root: dir.keep(),
            bin,
            child,
        };
        let deadline = Instant::now() + Duration::from_secs(30);
        let config = cluster.config();
        while let Err(error) = config.connect(NoTls) {
            assert!(
                cluster.child.try_wait().unwrap().is_none() && Instant::now() < deadline,
                "startup failed: {error}"
            );
            thread::sleep(Duration::from_millis(30));
        }
        cluster
    }
    fn config(&self) -> Config {
        let mut config = Config::new();
        config
            .host_path(&self.root)
            .user(&output(Path::new("/usr/bin/id"), "-un"))
            .dbname("postgres")
            .connect_timeout(Duration::from_secs(2));
        config
    }
    fn reaped(&mut self) -> bool {
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            match self.child.try_wait() {
                Ok(Some(status)) => return status.success(),
                Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(20)),
                _ => return false,
            }
        }
    }
    fn ctl(&self) -> Command {
        let mut command = Command::new(self.bin.join("pg_ctl"));
        command
            .env_clear()
            .current_dir(&self.root)
            .args(["-D", "data"]);
        command
    }
    pub(super) fn connect(&self) -> postgres::Client {
        self.session(true)
    }
    pub(super) fn session(&self, create_role: bool) -> postgres::Client {
        let mut app = self.config().connect(NoTls).unwrap();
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
        let requested = self
            .ctl()
            .args(["-m", "fast", "-W", "stop"])
            .output()
            .is_ok_and(|r| r.status.success());
        let stopped = self.reaped()
            && requested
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
                if !thread::panicking() {
                    panic!("cluster cleanup failed: {error}");
                }
                eprintln!("cluster cleanup failed: {error}");
            }
        } else if std::thread::panicking() {
            eprintln!("shutdown unconfirmed, retained {:?}", self.root);
        } else {
            panic!("shutdown unconfirmed, retained {:?}", self.root);
        }
    }
}
