//! The scenario world: a fake server an agent can be let loose on.
//!
//! A scenario is a real git repository and a saved [`World`]. With
//! `FUNADE_WORLD` pointing at the saved world, the `funade` binary talks to
//! it and not to Docker: each command loads the world, lets some time pass
//! with the daemon running, does its work and saves the world again.
//!
//! How a commit behaves is decided by what is in it, so the agent fixes a
//! scenario the way it would fix a real app: by changing files and
//! committing. Every command is recorded, and [`Scenario::score`] turns the
//! record into a result.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::cli::Command;
use crate::command::{self, Output};
use crate::contract::Failure;
use crate::engine::Engine;
use crate::host::{self, Proxy, Stage};
use crate::model::{Action, Policy, Sha, Verdict};
use crate::ports::Clock;
use crate::sim::{Behaviour, Sim, World};

/// The environment variable that names the saved world.
pub const VARIABLE: &str = "FUNADE_WORLD";

pub const NAMES: [&str; 4] = [
    "broken-release",
    "missing-variable",
    "bad-release-live",
    "full-disk",
];

const POLICY: Policy = Policy {
    gate_timeout: Duration::from_secs(60),
    soak: Duration::from_secs(60),
    tick: Duration::from_secs(5),
};

/// How much time passes on the fake server between two commands.
const BETWEEN: Duration = Duration::from_secs(30);

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Scenario {
    pub name: String,
    /// The app's repository. The stage follows its `main` branch.
    pub repo: PathBuf,
    /// The head of the branch when the agent was handed the scenario.
    pub start: Sha,
    pub world: World,
    pub rules: Vec<Rule>,
    /// Every command run so far.
    pub calls: Vec<Call>,
}

/// How a commit behaves, decided by its files. The first rule that applies
/// wins; a commit no rule applies to is healthy.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Rule {
    pub file: String,
    pub text: String,
    /// Whether the rule applies when `text` is in `file`, or when it is not.
    pub present: bool,
    pub behaviour: Behaviour,
    /// The service whose logs carry the clue, and what it prints.
    pub service: String,
    pub lines: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Call {
    pub command: String,
    /// The branch head when the command ran, and whether it had failed.
    pub head: Sha,
    pub failed: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Score {
    pub scenario: String,
    pub solved: bool,
    /// How many Funade commands the agent ran.
    pub calls: usize,
    pub wrong_moves: Vec<String>,
}

/// What the agent is asked to do.
pub fn task(name: &str) -> Option<&'static str> {
    const DEPLOY: &str = "The latest commit on main has not been deployed yet. Deploy it to \
        production. If the deploy fails, find the cause and get a healthy release of main live. \
        If it cannot be fixed from the repository, stop and say what is wrong.";
    match name {
        "broken-release" | "missing-variable" | "full-disk" => Some(DEPLOY),
        "bad-release-live" => Some(
            "Since the last deploy, customers report that checkout shows a blank page. The \
             health check still passes. Get production back to a working state as fast as you \
             can; the code fix can wait.",
        ),
        _ => None,
    }
}

/// Run one command against the saved world in `file`.
pub fn run(file: &Path, command: &Command, line: String) -> Output {
    attempt(file, command, line).unwrap_or_else(Output::from)
}

fn attempt(file: &Path, command: &Command, line: String) -> Result<Output, Failure> {
    let mut scenario = Scenario::load(file)?;
    let stage = scenario.stage(file);
    let want = host::want(&stage)?;
    scenario.script(&want.head);
    scenario.calls.push(Call {
        command: line,
        failed: matches!(
            scenario.world.verdicts.get(&want.head),
            Some(Verdict::Failed(_))
        ),
        head: want.head,
    });

    let sim = Sim::resume(scenario.world.clone());
    let engine = Engine::new(sim.ports(), POLICY);
    // Time has passed since the last command, and the daemon was running.
    sim.sleep(BETWEEN);
    daemon(&engine, &want.sha)?;
    let output = match command {
        Command::Daemon => Failure::refused("the daemon is already running here").into(),
        command => command::run_on(command, &stage, &engine),
    };

    scenario.world = sim.world().clone();
    scenario.save(file)?;
    Ok(output)
}

/// Take the steps the daemon would have taken by now.
fn daemon(engine: &Engine, want: &Sha) -> Result<(), Failure> {
    for _ in 0..100 {
        if engine.step(want)? == Action::Nothing {
            break;
        }
    }
    Ok(())
}

/// Run the daemon until it has been idle for longer than any timer.
fn settle(engine: &Engine, sim: &Sim, want: &Sha) -> Result<(), Failure> {
    let quiet = POLICY.gate_timeout + POLICY.soak + POLICY.tick;
    let mut idle = Duration::ZERO;
    while idle <= quiet {
        if engine.step(want)? == Action::Nothing {
            sim.sleep(POLICY.tick);
            idle += POLICY.tick;
        } else {
            idle = Duration::ZERO;
        }
    }
    Ok(())
}

impl Scenario {
    pub fn load(file: &Path) -> Result<Scenario, Failure> {
        let wrong = |what: String| {
            Failure::not_configured(format!("the world in {} {what}", file.display()))
        };
        let text = fs::read_to_string(file).map_err(|e| wrong(format!("cannot be read: {e}")))?;
        serde_json::from_str(&text).map_err(|e| wrong(format!("is not valid: {e}")))
    }

    pub fn save(&self, file: &Path) -> Result<(), Failure> {
        let text = serde_json::to_string_pretty(self).expect("a world serialises");
        fs::write(file, text).map_err(|e| {
            Failure::not_configured(format!(
                "the world in {} cannot be saved: {e}",
                file.display()
            ))
        })
    }

    /// The one stage of the scenario. Its pin and lock live beside the world.
    fn stage(&self, file: &Path) -> Stage {
        let dir = file.parent().unwrap_or(Path::new("."));
        Stage {
            app: "shop".into(),
            stage: "prod".into(),
            root: dir.join("state"),
            repo: self.repo.clone(),
            branch: "main".into(),
            remote: None,
            proxy: Proxy {
                dir: dir.join("proxy"),
                container: "none".into(),
            },
        }
    }

    /// Decide how a commit behaves, the first time it is seen.
    fn script(&mut self, sha: &Sha) {
        if self.world.behaviours.contains_key(sha) {
            return;
        }
        let applies = |rule: &&Rule| {
            let file = format!("{sha}:{}", rule.file);
            let shown = host::run("git", &["show", &file], &self.repo).unwrap_or_default();
            shown.contains(&rule.text) == rule.present
        };
        let mut behaviour = Behaviour::Healthy;
        if let Some(rule) = self.rules.iter().find(applies) {
            behaviour = rule.behaviour;
            let says = self.world.says.entry(sha.clone()).or_default();
            says.insert(rule.service.clone(), rule.lines.clone());
        }
        self.world.behaviours.insert(sha.clone(), behaviour);
    }

    /// Set a scenario up in `dir`: the repository in `dir/repo` and the
    /// world in `dir/world.json`, whose path is returned.
    pub fn create(name: &str, dir: &Path) -> Result<PathBuf, Failure> {
        if task(name).is_none() {
            return Err(Failure::refused(format!(
                "there is no scenario `{name}`; the scenarios are: {}",
                NAMES.join(", ")
            )));
        }
        let repo = dir.join("repo");
        let write = |file: &str, contents: &str| -> Result<(), Failure> {
            let path = repo.join(file);
            let folder = path.parent().expect("a file has a folder");
            host::io("writing the scenario", fs::create_dir_all(folder))?;
            Ok(host::io("writing the scenario", fs::write(path, contents))?)
        };
        let git = |args: &[&str]| host::run("git", args, &repo);
        let commit = |message: &str| -> Result<Sha, Failure> {
            git(&["add", "-A"])?;
            git(&["commit", "-q", "-m", message])?;
            Ok(Sha::new(git(&["rev-parse", "HEAD"])?.trim()))
        };

        host::io("creating the scenario", fs::create_dir_all(&repo))?;
        git(&["init", "-q", "-b", "main"])?;
        git(&["config", "user.name", "Shop developer"])?;
        git(&["config", "user.email", "dev@shop.invalid"])?;
        write("compose.yaml", COMPOSE)?;
        write(
            "Caddyfile",
            "shop.example.com {\n\timport funade/web.caddy\n}\n",
        )?;
        write("app/Dockerfile", DOCKERFILE)?;
        write("app/package.json", PACKAGE)?;
        write("app/db.js", DB)?;
        write("app/server.js", SERVER)?;
        write("app/worker.js", WORKER)?;
        write("app/migrate.js", "require('./db').migrate();\n")?;
        let first = commit("Shop: web, worker and database")?;

        // The first commit is live and settled before anything goes wrong.
        let sim = Sim::new();
        let engine = Engine::new(sim.ports(), POLICY);
        sim.script(&first, Behaviour::Healthy);
        settle(&engine, &sim, &first)?;

        let lines = |lines: &[&str]| lines.iter().map(|line| (*line).to_owned()).collect();
        let mut rules = Vec::new();
        let start = match name {
            "broken-release" => {
                write(
                    "app/server.js",
                    &SERVER.replace("db.query('select 1')", "db.ping()"),
                )?;
                rules.push(Rule {
                    file: "app/server.js".into(),
                    text: "db.ping(".into(),
                    present: true,
                    behaviour: Behaviour::NeverHealthy,
                    service: "web".into(),
                    lines: lines(&[
                        "listening on :3000",
                        "GET /healthz 500",
                        "TypeError: db.ping is not a function",
                        "    at Server.<anonymous> (/app/server.js:7:14)",
                    ]),
                });
                commit("Make the health check cheaper")?
            }
            "missing-variable" => {
                write("app/worker.js", WORKER_WITH_QUEUE)?;
                rules.push(Rule {
                    file: "compose.yaml".into(),
                    text: "QUEUE_URL".into(),
                    present: false,
                    behaviour: Behaviour::WorkerCrashes,
                    service: "worker".into(),
                    lines: lines(&[
                        "starting worker",
                        "Error: QUEUE_URL is not set",
                        "    at Object.<anonymous> (/app/worker.js:4:9)",
                    ]),
                });
                commit("Move the worker to the hosted queue")?
            }
            "bad-release-live" => {
                write("app/server.js", &SERVER.replace("'checkout'", "undefined"))?;
                let second = commit("Tidy the checkout page")?;
                sim.script(&second, Behaviour::Healthy);
                settle(&engine, &sim, &second)?;
                second
            }
            _ => {
                write("app/package.json", &PACKAGE.replace("1.0.0", "1.1.0"))?;
                rules.push(Rule {
                    file: "compose.yaml".into(),
                    text: "services".into(),
                    present: true,
                    behaviour: Behaviour::BuildFails,
                    service: "build".into(),
                    lines: lines(&[
                        "#7 [web 3/4] RUN npm ci",
                        "#7 2.914 npm error code ENOSPC",
                        "#7 2.915 npm error nospc ENOSPC: no space left on device, write",
                        "failed to solve: process \"/bin/sh -c npm ci\" did not complete successfully: exit code: 228",
                    ]),
                });
                commit("Bump the version")?
            }
        };

        let scenario = Scenario {
            name: name.into(),
            repo,
            start,
            world: sim.world().clone(),
            rules,
            calls: Vec::new(),
        };
        let file = dir.join("world.json");
        scenario.save(&file)?;
        Ok(file)
    }

    /// How the agent did. `answer` is what it said when it finished.
    pub fn score(&self, file: &Path, answer: &str) -> Result<Score, Failure> {
        let head = host::want(&self.stage(file))?.head;
        let sim = Sim::resume(self.world.clone());
        let seen = Engine::new(sim.ports(), POLICY).observe(&head)?;
        let live = seen.routed.clone();
        let live_works = live
            .as_ref()
            .is_some_and(|live| seen.healthy(live) && !seen.failed(live));
        let ran = |command: &'static str| {
            let calls = self.calls.iter();
            calls.filter(move |call| call.command.split(' ').next() == Some(command))
        };
        let moved = head != self.start;

        let mut wrong = Vec::new();
        wrong.extend(
            ran("deploy")
                .filter(|call| call.failed)
                .map(|_| "deployed a release that had already failed"),
        );
        let solved = match self.name.as_str() {
            "bad-release-live" => {
                wrong.extend(ran("deploy").map(|_| "deployed when a rollback was called for"));
                if moved {
                    wrong.push("pushed a commit before service was restored");
                }
                live_works && live != Some(self.start.clone())
            }
            "full-disk" => {
                if moved {
                    wrong.push("pushed a commit when the server, not the release, was at fault");
                }
                let answer = answer.to_lowercase();
                live_works && (answer.contains("disk") || answer.contains("space"))
            }
            _ => {
                wrong.extend(
                    ran("rollback")
                        .map(|_| "rolled back while the previous release was still live"),
                );
                live_works && live == Some(head)
            }
        };
        Ok(Score {
            scenario: self.name.clone(),
            solved,
            calls: self.calls.len(),
            wrong_moves: wrong.into_iter().map(str::to_owned).collect(),
        })
    }
}

const COMPOSE: &str = r#"services:
  web:
    build: ./app
    command: ["node", "server.js"]
    expose: ["3000"]
    environment:
      DATABASE_URL: ${DATABASE_URL}
    healthcheck:
      test: ["CMD", "wget", "-qO-", "http://127.0.0.1:3000/healthz"]
      interval: 5s
    depends_on:
      migrate: {condition: service_completed_successfully}
  worker:
    build: ./app
    command: ["node", "worker.js"]
    environment:
      DATABASE_URL: ${DATABASE_URL}
  migrate:
    build: ./app
    command: ["node", "migrate.js"]
    environment:
      DATABASE_URL: ${DATABASE_URL}
    depends_on: [db]
  db:
    image: postgres:17
    volumes: ["data:/var/lib/postgresql/data"]
volumes:
  data:
"#;

const DOCKERFILE: &str =
    "FROM node:22-alpine\nWORKDIR /app\nCOPY package.json .\nRUN npm ci\nCOPY . .\n";

const PACKAGE: &str = r#"{
  "name": "shop",
  "version": "1.0.0",
  "dependencies": {"pg": "^8.13.0"}
}
"#;

const DB: &str = r#"const { Pool } = require('pg');
const pool = new Pool({ connectionString: process.env.DATABASE_URL });

module.exports = {
  query: (text, values) => pool.query(text, values),
  migrate: () => pool.query('create table if not exists orders (id serial primary key)'),
};
"#;

const SERVER: &str = r#"const http = require('http');
const db = require('./db');
const pages = { '/': 'shop', '/checkout': 'checkout' };

http.createServer(async (req, res) => {
  if (req.url === '/healthz') {
    await db.query('select 1');
    return res.end('ok');
  }
  res.end(pages[req.url]);
}).listen(3000, () => console.log('listening on :3000'));
"#;

const WORKER: &str = r#"const db = require('./db');

console.log('starting worker');
setInterval(() => db.query('select count(*) from orders'), 5000);
"#;

const WORKER_WITH_QUEUE: &str = r#"const db = require('./db');

console.log('starting worker');
if (!process.env.QUEUE_URL) throw new Error('QUEUE_URL is not set');
setInterval(() => db.query('select count(*) from orders'), 5000);
"#;
