use std::cell::RefCell;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use funade::config::Config;
use funade::contract::{Code, Failure};
use funade::host::Proxy;
use funade::init::{Change, Setup, System, run_on};

static COUNTER: AtomicU32 = AtomicU32::new(0);

fn folder() -> PathBuf {
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let name = format!("init-{}-{n}", std::process::id());
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn setup(dir: &Path) -> Setup {
    Setup {
        app: "shop".into(),
        stage: "prod".into(),
        branch: "main".into(),
        repo: dir.join("git/shop.git"),
        config: dir.join("etc/config.json"),
        proxy: Proxy {
            dir: dir.join("etc/proxy"),
            container: "funade-caddy".into(),
            network: funade::host::EDGE_NETWORK.into(),
        },
        binary: dir.join("bin/funade"),
        unit: dir.join("systemd/funade.service"),
        owner: None,
    }
}

struct Fake {
    exe: PathBuf,
    missing: Vec<&'static str>,
    proxy_up: RefCell<bool>,
    calls: RefCell<Vec<String>>,
}

impl Fake {
    fn new(dir: &Path) -> Fake {
        let exe = dir.join("build/funade");
        fs::create_dir_all(exe.parent().unwrap()).unwrap();
        fs::write(&exe, "binary v1").unwrap();
        Fake {
            exe,
            missing: Vec::new(),
            proxy_up: RefCell::new(false),
            calls: RefCell::new(Vec::new()),
        }
    }

    fn take(&self) -> Vec<String> {
        self.calls.take()
    }
}

impl System for Fake {
    fn has(&self, program: &str) -> bool {
        !self.missing.contains(&program)
    }

    fn current_exe(&self) -> Result<PathBuf, Failure> {
        Ok(self.exe.clone())
    }

    fn container_exists(&self, _: &str) -> Result<bool, Failure> {
        Ok(*self.proxy_up.borrow())
    }

    fn start_proxy(&self, proxy: &Proxy) -> Result<(), Failure> {
        self.calls
            .borrow_mut()
            .push(format!("docker run {}", proxy.container));
        *self.proxy_up.borrow_mut() = true;
        Ok(())
    }

    fn systemctl(&self, args: &[&str]) -> Result<(), Failure> {
        self.calls
            .borrow_mut()
            .push(format!("systemctl {}", args.join(" ")));
        Ok(())
    }

    fn address(&self) -> String {
        "root@box".into()
    }
}

fn changes(reply: &funade::contract::Reply<funade::init::Initialised>) -> Vec<(&str, Change)> {
    reply
        .body
        .steps
        .iter()
        .map(|s| (s.what, s.change))
        .collect()
}

#[test]
fn a_fresh_server_gets_a_repository_a_config_the_proxy_and_a_running_daemon() {
    let dir = folder();
    let setup = setup(&dir);
    let fake = Fake::new(&dir);

    let reply = run_on(&setup, &fake).unwrap();

    assert!(reply.ok);
    assert!(
        changes(&reply)
            .iter()
            .all(|(_, change)| *change == Change::Created),
        "{:?}",
        changes(&reply)
    );
    assert_eq!(
        fake.take(),
        [
            "docker run funade-caddy",
            "systemctl daemon-reload",
            "systemctl enable funade.service",
            "systemctl restart funade.service",
        ]
    );

    let config = Config::read(&setup.config).unwrap();
    assert_eq!(config.app, "shop");
    assert_eq!(config.repo, setup.repo);
    assert_eq!(config.stages["prod"].branch, "main");
    assert_eq!(fs::read(&setup.binary).unwrap(), b"binary v1");
    assert!(setup.repo.join("HEAD").is_file());
    let head = fs::read_to_string(setup.repo.join("HEAD")).unwrap();
    assert_eq!(head.trim(), "ref: refs/heads/main");
    assert_eq!(
        fs::read_to_string(setup.proxy.dir.join("Caddyfile")).unwrap(),
        "import sites/*/Caddyfile\n"
    );
    assert!(setup.proxy.dir.join("sites").is_dir());
    let unit = fs::read_to_string(&setup.unit).unwrap();
    assert!(unit.contains(&format!("ExecStart={} daemon", setup.binary.display())));
    assert!(unit.contains(&format!("FUNADE_CONFIG={}", setup.config.display())));

    let cmds: Vec<&str> = reply.next.iter().map(|h| h.cmd.as_str()).collect();
    assert_eq!(
        cmds,
        [
            format!("git remote add funade root@box:{}", setup.repo.display()).as_str(),
            "git push funade main",
            "funade status",
        ]
    );
}

#[test]
fn running_init_again_changes_nothing_and_leaves_the_daemon_running() {
    let dir = folder();
    let setup = setup(&dir);
    let fake = Fake::new(&dir);
    run_on(&setup, &fake).unwrap();
    fake.take();

    let reply = run_on(&setup, &fake).unwrap();

    assert!(
        changes(&reply)
            .iter()
            .all(|(_, change)| *change == Change::Kept),
        "{:?}",
        changes(&reply)
    );
    assert_eq!(
        fake.take(),
        [
            "systemctl enable funade.service",
            "systemctl start funade.service"
        ]
    );
}

#[test]
fn a_new_binary_is_installed_and_the_daemon_restarted_on_it() {
    let dir = folder();
    let setup = setup(&dir);
    let fake = Fake::new(&dir);
    run_on(&setup, &fake).unwrap();
    fake.take();
    fs::write(&fake.exe, "binary v2").unwrap();

    let reply = run_on(&setup, &fake).unwrap();

    assert!(changes(&reply).contains(&("binary", Change::Updated)));
    assert!(changes(&reply).contains(&("daemon", Change::Updated)));
    assert_eq!(fs::read(&setup.binary).unwrap(), b"binary v2");
    assert_eq!(
        fake.take(),
        [
            "systemctl enable funade.service",
            "systemctl restart funade.service"
        ]
    );
}

#[test]
fn edits_to_the_proxy_caddyfile_are_kept() {
    let dir = folder();
    let setup = setup(&dir);
    let fake = Fake::new(&dir);
    run_on(&setup, &fake).unwrap();
    let caddyfile = setup.proxy.dir.join("Caddyfile");
    fs::write(
        &caddyfile,
        "{\n  email ops@example.com\n}\nimport sites/*/Caddyfile\n",
    )
    .unwrap();

    run_on(&setup, &fake).unwrap();

    assert!(
        fs::read_to_string(&caddyfile)
            .unwrap()
            .contains("ops@example.com")
    );
}

#[test]
fn a_config_for_another_app_or_branch_is_refused_before_anything_is_written() {
    let dir = folder();
    let first = setup(&dir);
    let fake = Fake::new(&dir);
    run_on(&first, &fake).unwrap();
    fake.take();

    let other = Setup {
        app: "blog".into(),
        repo: dir.join("git/blog.git"),
        ..setup(&dir)
    };
    let failure = run_on(&other, &fake).unwrap_err();
    assert_eq!(failure.code, Code::Refused);
    assert!(failure.detail.contains("set up for the app `shop`"));
    assert!(!other.repo.exists());

    let moved = Setup {
        branch: "release".into(),
        ..setup(&dir)
    };
    let failure = run_on(&moved, &fake).unwrap_err();
    assert!(failure.detail.contains("already follows the branch `main`"));
    assert!(fake.take().is_empty());
}

#[test]
fn a_server_without_docker_is_told_what_to_install() {
    let dir = folder();
    let setup = setup(&dir);
    let mut fake = Fake::new(&dir);
    fake.missing = vec!["docker"];

    let failure = run_on(&setup, &fake).unwrap_err();

    assert_eq!(failure.code, Code::Unavailable);
    assert_eq!(
        failure.detail,
        "init needs docker, git, systemctl on this server; install docker first"
    );
    assert!(!setup.config.exists());
}

#[test]
fn an_app_name_that_cannot_name_containers_is_refused() {
    let dir = folder();
    let setup = Setup {
        app: "My Shop".into(),
        ..setup(&dir)
    };

    let failure = run_on(&setup, &Fake::new(&dir)).unwrap_err();

    assert_ne!(failure.code, Code::Unavailable);
    assert!(!setup.config.exists());
}

#[test]
fn init_runs_without_a_config_file() {
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_funade"))
        .args(["init", "Bad Name", "--json"])
        .env("FUNADE_CONFIG", "/nonexistent/funade.json")
        .env("PATH", "")
        .output()
        .unwrap();
    let reply: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(reply["ok"], false);
    assert_ne!(reply["code"], "not_configured");
}

#[test]
fn the_sudo_user_owns_the_repo_and_root_never_does() {
    use funade::init::Owner;
    assert_eq!(
        Owner::from_sudo(Some("ec2-user"), Some("1000"), Some("1000")),
        Some(Owner {
            name: "ec2-user".into(),
            uid: 1000,
            gid: 1000
        })
    );
    assert_eq!(
        Owner::from_sudo(None, Some("1001"), Some("50")).map(|owner| owner.name),
        Some("1001".into())
    );
    assert_eq!(Owner::from_sudo(Some("root"), Some("0"), Some("0")), None);
    assert_eq!(Owner::from_sudo(None, None, None), None);
    assert_eq!(Owner::from_sudo(Some("x"), Some("abc"), Some("1")), None);
}

#[test]
fn init_under_sudo_reports_the_repo_owner() {
    use std::os::unix::fs::MetadataExt;
    let dir = folder();
    let here = fs::metadata(&dir).unwrap();
    let setup = Setup {
        owner: Some(funade::init::Owner {
            name: "deploy".into(),
            uid: here.uid(),
            gid: here.gid(),
        }),
        ..setup(&dir)
    };
    let reply = run_on(&setup, &Fake::new(&dir)).unwrap();
    let step = reply
        .body
        .steps
        .iter()
        .find(|step| step.what == "repo owner")
        .unwrap();
    assert_eq!(step.at, format!("{} deploy", setup.repo.display()));
    assert_eq!(step.change, Change::Kept);
}
