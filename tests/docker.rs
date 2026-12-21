mod command;
mod conformance;
mod trace;

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use command::{attempt, sh};
use conformance::runtime_contract;
use funade::adapters::caddy::CaddyCompiler;
use funade::adapters::docker::{DockerCompiler, lasting_project, release_project};
use funade::compile::compile;
use funade::engine::{Engine, Outcome};
use funade::host::{self, Proxy, Stage};
use funade::model::{Action, Policy, Reason, Sha};
use funade::release::{Rollout, Target};
use serde_json::{Map, Value, json};
use trace::{say, step, traced};

const APP: &str = "fe2e";
const PROXY: &str = "fe2e-caddy";
const EDGE: &str = "fe2e-edge";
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
    attempt("docker", &["network", "rm", EDGE]);
    attempt("docker", &["network", "rm", &format!("{APP}-prod_default")]);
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
    config: PathBuf,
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
            root: dir.join("root").join(APP).join("prod"),
            repo: repo.clone(),
            branch: "main".into(),
            remote: None,
            proxy: Proxy {
                dir: proxy,
                container: PROXY.into(),
                network: EDGE.into(),
            },
        };
        let config = serde_json::json!({
            "app": APP,
            "repo": repo,
            "root": dir.join("root"),
            "proxy": {"dir": stage.proxy.dir, "container": PROXY},
            "stages": {"prod": {"branch": "main"}},
            "policy": {
                "gate_timeout": POLICY.gate_timeout.as_secs(),
                "soak": POLICY.soak.as_secs(),
                "tick": POLICY.tick.as_secs(),
            },
        });
        let config_file = dir.join("config.json");
        fs::write(&config_file, config.to_string()).unwrap();
        Bed {
            repo,
            stage,
            config: config_file,
        }
    }

    fn daemon(&self) -> Daemon {
        let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_funade"))
            .arg("daemon")
            .env("FUNADE_CONFIG", &self.config)
            .current_dir(self.config.parent().unwrap())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let stdout = child.stdout.take().unwrap();
        std::thread::spawn(move || {
            use std::io::BufRead;
            for line in std::io::BufReader::new(stdout)
                .lines()
                .map_while(Result::ok)
            {
                say(&format!("   daemon: {line}"));
            }
        });
        Daemon(child)
    }

    fn funade(&self, args: &[&str]) -> serde_json::Value {
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_funade"))
            .args(args)
            .env("FUNADE_JSON", "1")
            .env("FUNADE_CONFIG", &self.config)
            .current_dir(self.config.parent().unwrap())
            .output()
            .unwrap();
        let reply: serde_json::Value = serde_json::from_slice(&output.stdout)
            .unwrap_or_else(|e| panic!("`funade {}` printed no JSON: {e}", args.join(" ")));
        assert_eq!(output.status.success(), reply["ok"] == true);
        reply
    }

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
        Engine::new(traced(host::ports(self.stage.clone()).unwrap()), POLICY)
    }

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
                    say(&format!("   engine: {action:?}"));
                    idle = 0;
                    steps.push(action);
                }
            }
        }
        steps
    }
}

struct Daemon(std::process::Child);

impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn eventually(what: &str, seconds: u64, mut done: impl FnMut() -> bool) {
    say(&format!(
        "   waiting up to {seconds}s for the daemon to {what}"
    ));
    for waited in 0..seconds {
        if done() {
            say(&format!("   the daemon got to {what} after {waited}s"));
            return;
        }
        if waited > 0 && waited % 10 == 0 {
            say(&format!(
                "   still waiting to {what} ({waited}s of {seconds}s)"
            ));
        }
        std::thread::sleep(Duration::from_secs(1));
    }
    panic!("the daemon never got to: {what}");
}

fn deploy(engine: &Engine, sha: &Sha) -> Outcome {
    let outcome = engine.deploy(sha).unwrap();
    say(&format!("   outcome: {outcome:?}"));
    outcome
}

impl Drop for Bed {
    fn drop(&mut self) {
        remove_everything();
    }
}

#[test]
#[ignore = "needs Docker; run with --ignored"]
fn deploys_refuses_a_broken_release_and_rolls_back_on_real_containers() {
    step("set up a repository, a proxy and a stage");
    let bed = Bed::new();
    let engine = bed.engine();
    let worker = format!("{APP}-prod-worker-1");
    let db = format!("{APP}-prod-db-1");

    step("deploy a healthy first release (a)");
    let a = bed.commit("a", true);
    let outcome = deploy(&engine, &a);
    assert_eq!(
        outcome,
        Outcome::Live {
            sha: a.clone(),
            settled: false
        }
    );
    assert_eq!(bed.visit(), "version a");
    let db_container = bed.inspect(&db, "{{.Id}}");

    step("deploy a release with no health check endpoint (b); waits out the gate timeout");
    let b = bed.commit("b", false);
    let outcome = deploy(&engine, &b);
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

    step("read the logs of the refused release");
    let reply = bed.funade(&["logs", "--release", b.short()]);
    assert_eq!(reply["release"], b.as_str());
    let services: Vec<&str> = reply["logs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|log| log["service"].as_str().unwrap())
        .collect();
    assert_eq!(services, ["migrate", "web", "worker"]);
    let reply = bed.funade(&["logs", "--release", b.as_str(), "--build"]);
    assert!(!reply["logs"][0]["lines"].as_array().unwrap().is_empty());
    let reply = bed.funade(&["logs", "web"]);
    assert_eq!(reply["release"], a.as_str());
    assert_eq!(reply["logs"].as_array().unwrap().len(), 1);

    step("deploy a healthy release (c)");
    let c = bed.commit("c", true);
    let outcome = deploy(&engine, &c);
    assert_eq!(
        outcome,
        Outcome::Live {
            sha: c.clone(),
            settled: false
        }
    );
    assert_eq!(bed.visit(), "version c");
    step("let c soak, then retire a");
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

    step("roll back to a with the CLI");
    let reply = bed.funade(&["rollback"]);
    assert_eq!(reply["ok"], true, "{reply}");
    assert_eq!(reply["sha"], a.as_str());
    assert_eq!(reply["settled"], true);
    let status = bed.funade(&["status"]);
    assert_eq!(status["want"], a.as_str());
    assert_eq!(status["pinned"], true);
    assert_eq!(status["live"], a.as_str());
    assert_eq!(status["pending"], "retire", "{status}");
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

    step("start the daemon");
    let daemon = bed.daemon();
    eventually("retire the release rolled away from", 30, || {
        bed.releases_running() == [a.as_str()]
    });

    step("push a healthy commit (d) for the daemon");
    let d = bed.commit("d", true);
    eventually("deploy a new commit", 120, || bed.visit() == "version d");
    eventually("retire the previous release", 60, || {
        bed.releases_running() == [d.as_str()]
    });
    let status = bed.funade(&["status"]);
    assert_eq!(status["want"], d.as_str());
    assert_eq!(status["pinned"], false);
    assert_eq!(status["settled"], true, "{status}");

    step("push a broken commit (e) for the daemon");
    let e = bed.commit("e", false);
    let verdict = bed.stage.root.join("verdicts").join(e.as_str());
    eventually("refuse a broken commit", 120, || verdict.is_file());
    eventually("remove the broken release", 30, || {
        bed.releases_running() == [d.as_str()]
    });
    assert_eq!(bed.visit(), "version d");
    let status = bed.funade(&["status"]);
    assert_eq!(status["live"], d.as_str());
    assert_eq!(
        status["next"][0]["cmd"],
        format!("funade logs --release {e} --errors")
    );
    drop(daemon);

    step("check the database was never restarted");
    assert_eq!(bed.inspect(&db, "{{.Id}}"), db_container);
    assert_eq!(bed.inspect(&db, "{{.RestartCount}}"), "0");
}

fn remove_app(app: &str, edge: &str) {
    let label = format!("label=funade.app={app}");
    let dir = Path::new(".");
    for id in sh(dir, "docker", &["ps", "-aq", "--filter", &label]).split_whitespace() {
        attempt("docker", &["rm", "-f", id]);
    }
    attempt("docker", &["rm", "-f", &format!("{app}-caddy")]);
    attempt("docker", &["network", "rm", edge]);
    attempt("docker", &["network", "rm", &format!("{app}-prod_default")]);
    attempt("docker", &["volume", "rm", &format!("{app}-prod_data")]);
}

#[test]
#[ignore = "needs Docker; run with --ignored"]
fn docker_meets_the_runtime_contract() {
    let (app, edge) = ("fcon", "fcon-edge");
    remove_app(app, edge);
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("contract-{}", host::now().0));
    let (repo, proxy) = (dir.join("repo"), dir.join("proxy"));
    fs::create_dir_all(repo.join("www")).unwrap();
    fs::create_dir_all(proxy.join("sites")).unwrap();
    fs::write(proxy.join("Caddyfile"), "import sites/*/Caddyfile\n").unwrap();
    let container = format!("{app}-caddy");
    let mount = format!("{}:/etc/caddy", proxy.display());
    sh(
        &dir,
        "docker",
        &["run", "-d", "--name", &container, "-v", &mount, "caddy:2"],
    );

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
    fs::write(repo.join("www/index.html"), "contract\n").unwrap();
    fs::write(repo.join("www/healthz"), "ok\n").unwrap();
    sh(&repo, "git", &["add", "-A"]);
    sh(&repo, "git", &["commit", "-q", "-m", "contract"]);
    let sha = Sha::new(sh(&repo, "git", &["rev-parse", "HEAD"]));

    let stage = Stage {
        app: app.into(),
        stage: "prod".into(),
        root: dir.join("root"),
        repo,
        branch: "main".into(),
        remote: None,
        proxy: Proxy {
            dir: proxy,
            container,
            network: edge.into(),
        },
    };
    step("build a release");
    let ports = traced(host::ports(stage).unwrap());
    ports.releases.build(&sha).unwrap();
    step("run the runtime contract");
    runtime_contract(&*ports.runtime, &*ports.releases, &sha, host::now());
    remove_app(app, edge);
}

const DIFF_APP: &str = "fdiff";
const DIFF_EDGE: &str = "fdiff-edge";
const DIFF_SHA: &str = "0123456789abcdef0123456789abcdef01234567";
const OWN_LABELS: [&str; 2] = ["com.docker.compose.", "funade."];

fn corpus() -> Vec<PathBuf> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/corpus");
    let mut cases: Vec<PathBuf> = fs::read_dir(root)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    cases.sort();
    cases
}

fn diff_target(case: &Path) -> Target {
    let stage = case.file_name().unwrap().to_str().unwrap();
    Target::new(DIFF_APP, stage, Sha::new(DIFF_SHA)).unwrap()
}

fn inspect_all(kind: &str, names: &[String]) -> Vec<Value> {
    if names.is_empty() {
        return Vec::new();
    }
    let mut args = vec![kind, "inspect"];
    args.extend(names.iter().map(String::as_str));
    serde_json::from_str(&sh(Path::new("."), "docker", &args)).unwrap()
}

fn listed(kind: &str, project: &str) -> Vec<String> {
    let filter = format!("label=com.docker.compose.project={project}");
    let args: Vec<&str> = match kind {
        "container" => vec!["ps", "-aq", "--filter", &filter],
        _ => vec![kind, "ls", "-q", "--filter", &filter],
    };
    let printed = sh(Path::new("."), "docker", &args);
    printed.split_whitespace().map(str::to_owned).collect()
}

fn own_labels_removed(labels: &Value) -> Value {
    let kept: Map<String, Value> = labels
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(key, _)| !OWN_LABELS.iter().any(|prefix| key.starts_with(prefix)))
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
    Value::Object(kept)
}

fn container_shape(container: &Value, routed: bool) -> Value {
    let config = &container["Config"];
    let host = &container["HostConfig"];
    let mut env: Vec<Value> = config["Env"].as_array().cloned().unwrap_or_default();
    env.sort_by_key(Value::to_string);
    let mut mounts: Vec<Value> = container["Mounts"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|mount| {
            json!([
                mount["Type"],
                mount["Name"],
                mount["Destination"],
                mount["RW"]
            ])
        })
        .collect();
    mounts.sort_by_key(Value::to_string);
    let networks: Map<String, Value> = container["NetworkSettings"]["Networks"]
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(name, _)| name.as_str() != DIFF_EDGE)
        .map(|(name, network)| (name.clone(), network["IPAMConfig"].clone()))
        .collect();
    json!({
        "image": config["Image"],
        "cmd": config["Cmd"],
        "entrypoint": config["Entrypoint"],
        "env": env,
        "user": config["User"],
        "working_dir": config["WorkingDir"],
        "healthcheck": config["Healthcheck"],
        "exposed": config["ExposedPorts"],
        "labels": own_labels_removed(&config["Labels"]),
        "restart": host["RestartPolicy"]["Name"],
        "memory": host["Memory"],
        "cap_drop": host["CapDrop"],
        "read_only": host["ReadonlyRootfs"],
        "published": if routed { Value::Null } else { host["PortBindings"].clone() },
        "mounts": mounts,
        "networks": networks,
    })
}

fn snapshot(projects: &[String], routed: &BTreeSet<String>) -> BTreeMap<String, Vec<Value>> {
    let mut services: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    for project in projects {
        for container in inspect_all("container", &listed("container", project)) {
            let labels = &container["Config"]["Labels"];
            let service = labels["com.docker.compose.service"]
                .as_str()
                .unwrap()
                .to_owned();
            let shape = container_shape(&container, routed.contains(&service));
            services.entry(service).or_default().push(shape);
        }
        for kind in ["volume", "network"] {
            for object in inspect_all(kind, &listed(kind, project)) {
                let name = object["Name"].as_str().unwrap().to_owned();
                let shape = json!({
                    "driver": object["Driver"],
                    "options": object["Options"],
                    "internal": object["Internal"],
                    "ipam": object["IPAM"]["Config"],
                    "labels": own_labels_removed(&object["Labels"]),
                });
                services
                    .entry(format!("{kind} {name}"))
                    .or_default()
                    .push(shape);
            }
        }
    }
    for shapes in services.values_mut() {
        shapes.sort_by_key(Value::to_string);
    }
    services
}

fn down(dir: &Path, projects: &[String]) {
    for project in projects.iter().rev() {
        attempt_in(
            dir,
            &["compose", "-p", project, "down", "-v", "--remove-orphans"],
        );
    }
}

fn attempt_in(dir: &Path, args: &[&str]) {
    let _ = std::process::Command::new("docker")
        .args(args)
        .current_dir(dir)
        .output();
}

fn edge_aliases(project: &str) -> Vec<String> {
    let mut aliases = Vec::new();
    for container in inspect_all("container", &listed("container", project)) {
        let edge = &container["NetworkSettings"]["Networks"][DIFF_EDGE];
        for name in ["Aliases", "DNSNames"] {
            let found = edge[name].as_array().into_iter().flatten();
            aliases.extend(found.filter_map(Value::as_str).map(str::to_owned));
        }
    }
    aliases
}

#[test]
#[ignore = "needs Docker; run with --ignored"]
fn compose_and_funade_start_the_same_containers() {
    attempt("docker", &["network", "create", DIFF_EDGE]);
    for case in corpus() {
        let name = case.file_name().unwrap().to_string_lossy().into_owned();
        step(&format!("corpus case {name}"));
        let target = diff_target(&case);
        let lasting = lasting_project(&target);
        let release = release_project(&target);
        let projects = vec![lasting.clone(), release.clone()];
        down(&case, &projects);

        let config = sh(
            &case,
            "docker",
            &[
                "compose",
                "-p",
                &lasting,
                "config",
                "--no-interpolate",
                "--format",
                "json",
            ],
        );
        let config: Value = serde_json::from_str(&config).unwrap();
        let caddyfile = fs::read_to_string(case.join("Caddyfile")).ok();
        let compiled = compile(
            target.clone(),
            &DockerCompiler::new(DIFF_EDGE),
            &config,
            &CaddyCompiler,
            &caddyfile,
        )
        .unwrap_or_else(|error| panic!("{name}: {error}"));
        let routed: BTreeSet<String> = compiled.release.routed().map(|s| s.name.clone()).collect();

        say("   plain docker compose up");
        sh(&case, "docker", &["compose", "-p", &lasting, "up", "-d"]);
        let plain = snapshot(&projects, &routed);
        down(&case, &projects);

        let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("corpus-{name}"));
        if folder.exists() {
            fs::remove_dir_all(&folder).unwrap();
        }
        for file in &compiled.files {
            let path = folder.join(&file.path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, &file.contents).unwrap();
        }
        let in_place: Vec<&str> = compiled
            .release
            .services
            .iter()
            .filter(|service| service.rollout != Rollout::Beside)
            .map(|service| service.name.as_str())
            .collect();
        if !in_place.is_empty() {
            let mut args = vec!["compose", "-p", &lasting, "-f", "compose.json", "up", "-d"];
            args.extend(&in_place);
            sh(&folder, "docker", &args);
        }
        if !routed.is_empty() {
            let mut args = vec![
                "compose",
                "-p",
                &release,
                "-f",
                "compose.json",
                "up",
                "-d",
                "--no-deps",
            ];
            args.extend(routed.iter().map(String::as_str));
            sh(&folder, "docker", &args);
        }
        say("   up from the files Funade wrote");
        let funade = snapshot(&projects, &routed);
        let aliases = edge_aliases(&release);
        down(&folder, &projects);

        assert_eq!(
            plain.keys().collect::<Vec<_>>(),
            funade.keys().collect::<Vec<_>>(),
            "{name}: different containers, volumes or networks"
        );
        for (key, shapes) in &plain {
            assert_eq!(shapes, &funade[key], "{name}: {key} drifted");
        }
        say(&format!(
            "   {} containers, volumes and networks match",
            plain.len()
        ));
        for service in &routed {
            let alias = funade::adapters::docker::alias(&target, service);
            assert!(
                aliases.contains(&alias),
                "{name}: {alias} not on the edge: {aliases:?}"
            );
        }
    }
    attempt("docker", &["network", "rm", DIFF_EDGE]);
}
