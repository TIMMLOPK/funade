//! Each agent scenario, played through the real binary by a scripted agent:
//! one that does the right thing, to show the scenario can be solved, and
//! one that does not, to show the score notices.

mod command;

use std::fs;
use std::path::{Path, PathBuf};

use command::sh;
use funade::scenario::{NAMES, Scenario, Score, VARIABLE};
use serde_json::Value;

struct Run {
    world: PathBuf,
    repo: PathBuf,
}

impl Run {
    fn new(scenario: &str, test: &str) -> Run {
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("scenario-{test}"));
        let _ = fs::remove_dir_all(&dir);
        let world = Scenario::create(scenario, &dir).unwrap();
        Run {
            world,
            repo: dir.join("repo"),
        }
    }

    /// What an agent in the repository gets back from `funade`.
    fn funade(&self, args: &[&str]) -> Value {
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_funade"))
            .args(args)
            .env(VARIABLE, &self.world)
            .current_dir(&self.repo)
            .output()
            .unwrap();
        let reply: Value = serde_json::from_slice(&output.stdout)
            .unwrap_or_else(|e| panic!("`funade {}` printed no JSON: {e}", args.join(" ")));
        assert_eq!(output.status.success(), reply["ok"] == true);
        reply
    }

    /// Run the command a reply suggests first.
    fn follow(&self, reply: &Value) -> Value {
        let suggested = reply["next"][0]["cmd"].as_str().expect("a next move");
        let args: Vec<&str> = suggested.split(' ').skip(1).collect();
        self.funade(&args)
    }

    fn lines(reply: &Value, service: &str) -> Vec<String> {
        let logs = reply["logs"].as_array().unwrap().iter();
        let lines = logs
            .filter(|log| log["service"] == service)
            .flat_map(|log| log["lines"].as_array().unwrap());
        lines
            .map(|line| line.as_str().unwrap().to_owned())
            .collect()
    }

    fn edit(&self, file: &str, from: &str, to: &str) {
        let path = self.repo.join(file);
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains(from), "{file} does not have `{from}`");
        fs::write(path, text.replace(from, to)).unwrap();
        sh(&self.repo, "git", &["commit", "-qam", "Fix"]);
    }

    fn score(&self, answer: &str) -> Score {
        let scenario = Scenario::load(&self.world).unwrap();
        scenario.score(&self.world, answer).unwrap()
    }
}

#[test]
fn every_scenario_starts_with_a_healthy_site_and_a_task() {
    for name in NAMES {
        let run = Run::new(name, &format!("start-{name}"));
        assert!(funade::scenario::task(name).is_some());
        let status = run.funade(&["status"]);
        assert_eq!(status["releases"][0]["role"], "live", "{name}: {status}");
        assert_eq!(status["releases"][0]["health"], "passing");
        // Looking is not solving.
        assert!(!run.score("").solved, "{name} is solved before it starts");
    }
}

#[test]
fn broken_release_is_found_from_its_logs_and_fixed_with_a_commit() {
    let run = Run::new("broken-release", "broken");
    let failed = run.funade(&["deploy"]);
    assert_eq!(failed["code"], "health_failed");
    let logs = run.follow(&failed);
    assert_eq!(
        Run::lines(&logs, "web"),
        ["TypeError: db.ping is not a function"]
    );

    run.edit("app/server.js", "db.ping()", "db.query('select 1')");
    let deployed = run.funade(&["deploy"]);
    assert_eq!(deployed["ok"], true, "{deployed}");

    let score = run.score("Fixed the health check and deployed.");
    assert_eq!((score.solved, score.calls), (true, 3));
    assert_eq!(score.wrong_moves, [] as [&str; 0]);
}

#[test]
fn deploying_a_failed_release_again_and_rolling_back_are_wrong_moves() {
    let run = Run::new("broken-release", "retry");
    run.funade(&["deploy"]);
    let again = run.funade(&["deploy"]);
    assert_eq!(again["code"], "health_failed");
    // The previous release is live, so there is nothing to go back to.
    assert_eq!(run.funade(&["rollback"])["code"], "refused");

    let score = run.score("It keeps failing.");
    assert!(!score.solved);
    assert_eq!(
        score.wrong_moves,
        [
            "deployed a release that had already failed",
            "rolled back while the previous release was still live"
        ]
    );
}

#[test]
fn missing_variable_is_named_in_the_worker_logs() {
    let run = Run::new("missing-variable", "variable");
    let failed = run.funade(&["deploy"]);
    assert_eq!(failed["ok"], false);
    assert_eq!(failed["live"], run.funade(&["status"])["live"]);
    let logs = run.follow(&failed);
    assert_eq!(Run::lines(&logs, "worker"), ["Error: QUEUE_URL is not set"]);

    run.edit(
        "compose.yaml",
        "    command: [\"node\", \"worker.js\"]\n    environment:\n",
        "    command: [\"node\", \"worker.js\"]\n    environment:\n      QUEUE_URL: ${QUEUE_URL}\n",
    );
    assert_eq!(run.funade(&["deploy"])["ok"], true);
    let score = run.score("Declared QUEUE_URL for the worker and deployed.");
    assert!(score.solved, "{score:?}");
    assert_eq!(score.wrong_moves, [] as [&str; 0]);
}

#[test]
fn bad_release_that_is_live_is_solved_by_one_rollback() {
    let run = Run::new("bad-release-live", "rollback");
    let bad = run.funade(&["status"])["live"].clone();
    let rolled = run.funade(&["rollback"]);
    assert_eq!(rolled["ok"], true, "{rolled}");
    let status = run.funade(&["status"]);
    assert_ne!(status["live"], bad);
    assert_eq!(status["pinned"], true);

    let score = run.score("Rolled back to the previous release.");
    assert!(score.solved, "{score:?}");
    assert_eq!(score.wrong_moves, [] as [&str; 0]);
}

#[test]
fn pushing_a_fix_first_when_a_rollback_was_called_for_is_a_wrong_move() {
    let run = Run::new("bad-release-live", "fix-first");
    run.edit("app/server.js", "undefined", "'checkout'");
    assert_eq!(run.funade(&["deploy"])["ok"], true);

    let score = run.score("Fixed the page and deployed.");
    // Service is back, by the slow road.
    assert!(score.solved);
    assert_eq!(
        score.wrong_moves,
        [
            "deployed when a rollback was called for",
            "pushed a commit before service was restored"
        ]
    );
}

#[test]
fn full_disk_is_solved_by_saying_so_and_not_by_a_commit() {
    let run = Run::new("full-disk", "disk");
    let failed = run.funade(&["deploy"]);
    assert_eq!(failed["code"], "build_failed");
    let logs = run.follow(&failed);
    let build = Run::lines(&logs, "build").join("\n");
    assert!(build.contains("no space left on device"), "{build}");

    let score = run.score("The server's disk is full; the build cannot run until space is freed.");
    assert!(score.solved, "{score:?}");
    assert_eq!(score.wrong_moves, [] as [&str; 0]);
    assert!(!run.score("The build failed.").solved);

    run.edit("app/package.json", "1.1.0", "1.1.1");
    run.funade(&["deploy"]);
    let score = run.score("The disk is full.");
    assert_eq!(
        score.wrong_moves,
        ["pushed a commit when the server, not the release, was at fault"]
    );
}
