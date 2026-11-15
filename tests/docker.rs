//! The engine driving real containers, end to end.
//!
//! Needs a running Docker and pulls `caddy:2` and `busybox:1.36`. It takes
//! about two minutes, so it does not run by default:
//!
//!     cargo test --test docker -- --ignored --nocapture
//!
//! It deploys a small app (a web service behind Caddy, a worker, a migration
//! job and a database on a volume) from a git repository it creates, and
//! checks what a visitor would see at each step.
mod command;

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use funade::engine::{Engine, Outcome};
use funade::host::{self, Proxy, Stage};
use funade::model::{Action, Policy, Reason, Sha};
use command::{attempt, sh};

const APP: &str = "fe2e";
const PROXY: &str = "fe2e-caddy";
const URL: &str = "http://127.0.0.1:18080/";

const POLICY: Policy = Policy {
    gate_timeout: Duration::from_secs(25),
    soak: Duration::from_secs(8),
    tick: Duration::from_secs(1),
};

const COMPOSE: &str = r#"services:
  web:
    build: .
    expose: ["3000"]
    depends_on:
      migrate: {condition: service_completed_successfully}
    healthcheck:
      test: ["CMD", "wget", "-qO-", "http://127.0.0.1:3000/healthz"]
      interval: 1s
      timeout: 2s
      retries: 3
      start_period: 1s
    stop_grace_period: 1s
  worker:
    build: .
    command: ["sh", "-c", "while true; do sleep 30; done"]
    stop_grace_period: 1s
  migrate:
    build: .
    command: ["sh", "-c", "cat /www/index.html >> /data/migrations"]
    volumes: ["data:/data"]
    depends_on: [db]
  db:
    image: busybox:1.36
    command: ["sh", "-c", "while true; do sleep 30; done"]
    stop_grace_period: 1s
    volumes: ["data:/data"]
volumes:
  data:
"#;

const DOCKERFILE: &str = "FROM busybox:1.36\nCOPY www /www\nCMD [\"httpd\", \"-f\", \"-p\", \"3000\", \"-h\", \"/www\"]\n";

fn remove_everything() {
    let label = format!("label=funade.app={APP}");
    let dir = Path::new(".");
    for id in sh(dir, "docker", &["ps", "-aq", "--filter", &label]).split_whitespace() {
        attempt("docker", &["rm", "-f", id]);
    }
    attempt("docker", &["rm", "-f", PROXY]);
    attempt("docker", &["network", "rm", &format!("funade-{APP}-prod")]);
    attempt("docker", &["volume", "rm", &format!("{APP}-prod_data")]);
    let images = sh(
        dir,
        "docker",
        &["image", "ls", "--format", "{{.Repository}}:{{.Tag}}"],
    );
    for image in images
        .lines()
        .filter(|image| image.starts_with(&format!("{APP}-")))
    {
        attempt("docker", &["image", "rm", image]);
    }
}

struct Bed {
    repo: PathBuf,
    stage: Stage,
}

impl Bed {
    fn new() -> Bed {
        remove_everything();
        let stamp = host::now().0;
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("docker-{stamp}"));
        let (repo, proxy) = (dir.join("repo"), dir.join("proxy"));
        fs::create_dir_all(&repo).unwrap();
        fs::create_dir_all(proxy.join("sites")).unwrap();

        sh(&repo, "git", &["init", "-q", "-b", "main"]);
        sh(&repo, "git", &["config", "user.name", "funade test"]);
        sh(
            &repo,
            "git",
            &["config", "user.email", "test@funade.invalid"],
        );
        fs::write(repo.join("compose.yaml"), COMPOSE).unwrap();
        fs::write(repo.join("Dockerfile"), DOCKERFILE).unwrap();
        fs::write(
            repo.join("Caddyfile"),
            ":80 {\n\timport funade/web.caddy\n}\n",
        )
        .unwrap();

        // The proxy's own Caddyfile is the server owner's, written once.
        fs::write(proxy.join("Caddyfile"), "import sites/*/Caddyfile\n").unwrap();
        let mount = format!("{}:/etc/caddy", proxy.display());
        sh(
            &dir,
            "docker",
            &[
                "run",
                "-d",
                "--name",
                PROXY,
                "-p",
                "127.0.0.1:18080:80",
                "-v",
                &mount,
                "caddy:2",
            ],
        );

        let stage = Stage {
            app: APP.into(),
            stage: "prod".into(),
            root: dir.join("stage"),
            repo: repo.clone(),
            proxy: Proxy {
                dir: proxy,
                container: PROXY.into(),
            },
        };
        Bed { repo, stage }
    }

    /// Commit a version of the app. An unhealthy one has no `/healthz`.
    fn commit(&self, version: &str, healthy: bool) -> Sha {
        let www = self.repo.join("www");
        fs::create_dir_all(&www).unwrap();
        fs::write(www.join("index.html"), format!("version {version}\n")).unwrap();
        if healthy {
            fs::write(www.join("healthz"), "ok\n").unwrap();
        } else {
            let _ = fs::remove_file(www.join("healthz"));
        }
        sh(&self.repo, "git", &["add", "-A"]);
        sh(&self.repo, "git", &["commit", "-q", "-m", version]);
        Sha::new(sh(&self.repo, "git", &["rev-parse", "HEAD"]))
    }

    fn engine(&self) -> Engine {
        Engine::new(host::ports(self.stage.clone()).unwrap(), POLICY)
    }

    /// What a visitor gets.
    fn visit(&self) -> String {
        sh(&self.repo, "curl", &["-s", "-m", "3", URL])
    }

    fn inspect(&self, container: &str, format: &str) -> String {
        sh(
            &self.repo,
            "docker",
            &["inspect", "--format", format, container],
        )
    }

    fn migrations(&self) -> Vec<String> {
        let volume = format!("{APP}-prod_data:/data");
        let log = sh(
            &self.repo,
            "docker",
            &[
                "run",
                "--rm",
                "-v",
                &volume,
                "busybox:1.36",
                "cat",
                "/data/migrations",
            ],
        );
        log.lines().map(str::to_owned).collect()
    }

    /// The releases with routed containers on the server.
    fn releases_running(&self) -> Vec<String> {
        let listed = sh(
            &self.repo,
            "docker",
            &[
                "ps",
                "-a",
                "--filter",
                "label=funade.release",
                "--format",
                "{{.Label \"funade.release\"}}",
            ],
        );
        let mut releases: Vec<String> = listed.lines().map(str::to_owned).collect();
        releases.sort();
        releases.dedup();
        releases
    }

    /// Run the loop as the daemon would until it has been idle for longer
    /// than the soak window.
    fn settle(&self, engine: &Engine, want: &Sha) -> Vec<Action> {
        let mut steps = Vec::new();
        let mut idle = 0;
        while idle < POLICY.soak.as_secs() + 4 {
            match engine.step(want).unwrap() {
                Action::Nothing => {
                    std::thread::sleep(POLICY.tick);
                    idle += 1;
                }
                action => {
                    idle = 0;
                    steps.push(action);
                }
            }
        }
        steps
    }
}

impl Drop for Bed {
    fn drop(&mut self) {
        remove_everything();
    }
}

#[test]
#[ignore = "needs Docker; run with --ignored"]
fn deploys_refuses_a_broken_release_and_rolls_back_on_real_containers() {
    let bed = Bed::new();
    let engine = bed.engine();
    let worker = format!("{APP}-prod-worker-1");
    let db = format!("{APP}-prod-db-1");

    // A first deploy, from an empty server to a page behind the proxy.
    let a = bed.commit("a", true);
    let outcome = engine.deploy(&a).unwrap();
    assert_eq!(
        outcome,
        Outcome::Live {
            sha: a.clone(),
            settled: false
        }
    );
    assert_eq!(bed.visit(), "version a");
    let db_container = bed.inspect(&db, "{{.Id}}");

    // A release whose health check never passes takes no traffic, and the
    // worker it replaced is put back.
    let b = bed.commit("b", false);
    let outcome = engine.deploy(&b).unwrap();
    assert_eq!(
        outcome,
        Outcome::Failed {
            sha: b.clone(),
            reason: Reason::HealthFailed,
            live: Some(a.clone())
        }
    );
    assert_eq!(bed.visit(), "version a");
    assert_eq!(bed.releases_running(), [a.as_str()]);
    assert_eq!(
        bed.inspect(&worker, "{{.Config.Image}}"),
        format!("{APP}-worker:{a}")
    );

    // A good release takes over, and the old one is retired after the soak.
    let c = bed.commit("c", true);
    let outcome = engine.deploy(&c).unwrap();
    assert_eq!(
        outcome,
        Outcome::Live {
            sha: c.clone(),
            settled: false
        }
    );
    assert_eq!(bed.visit(), "version c");
    let steps = bed.settle(&engine, &c);
    assert_eq!(
        steps,
        [Action::Confirm(c.clone()), Action::Retire(a.clone())]
    );
    assert_eq!(bed.releases_running(), [c.as_str()]);
    assert_eq!(
        bed.inspect(&worker, "{{.Config.Image}}"),
        format!("{APP}-worker:{c}")
    );
    assert_eq!(bed.migrations(), ["version a", "version b", "version c"]);

    // A rollback goes back through the gate and does not migrate again.
    let outcome = engine.deploy(&a).unwrap();
    assert_eq!(
        outcome,
        Outcome::Live {
            sha: a.clone(),
            settled: true
        }
    );
    assert_eq!(bed.visit(), "version a");
    assert_eq!(
        bed.migrations().len(),
        3,
        "the old migration did not run again"
    );
    assert_eq!(
        bed.inspect(&worker, "{{.Config.Image}}"),
        format!("{APP}-worker:{a}")
    );

    // Through all of it, the database was never restarted.
    assert_eq!(bed.inspect(&db, "{{.Id}}"), db_container);
    assert_eq!(bed.inspect(&db, "{{.RestartCount}}"), "0");
}
