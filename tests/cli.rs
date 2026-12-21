mod common;

use common::{engine, settle, sha};
use funade::cli;
use funade::command::{logs, rollback, rollback_target};
use funade::contract::Code;
use funade::engine::Outcome;
use funade::model::Sha;
use funade::sim::{Behavior, Sim};
use serde_json::json;
use std::path::Path;

fn deployed(sim: &Sim, releases: &[&str]) {
    let engine = engine(sim);
    for release in releases {
        engine.deploy(&sha(release)).unwrap();
        settle(&engine, sim, &sha(release));
    }
}

#[test]
fn rollback_picks_last_passed_release_skipping_failures() {
    let sim = Sim::new();
    sim.script(&sha("b"), Behavior::NeverHealthy);
    deployed(&sim, &["a", "b", "c"]);
    let engine = engine(&sim);

    assert_eq!(rollback_target(&engine, None).unwrap(), sha("a"));
}

#[test]
fn rollback_after_rollback_and_deploy_targets_previous_live() {
    let sim = Sim::new();
    deployed(&sim, &["a", "b"]);
    let engine = engine(&sim);

    let to = rollback_target(&engine, None).unwrap();
    assert_eq!(to, sha("a"));
    let outcome = rollback(&engine, &to).unwrap();
    assert!(matches!(outcome, Outcome::Live { sha, .. } if sha == to));
    settle(&engine, &sim, &to);

    deployed(&sim, &["c"]);
    assert_eq!(rollback_target(&engine, None).unwrap(), sha("a"));
}

#[test]
fn rollback_refuses_failed_or_missing_release() {
    let sim = Sim::new();
    sim.script(&sha("b"), Behavior::NeverHealthy);
    deployed(&sim, &["a", "b"]);
    let engine = engine(&sim);

    let failure = rollback_target(&engine, Some("b")).unwrap_err();
    assert_eq!(failure.code, Code::Refused);
    assert_eq!(failure.live, Some(sha("a")));
    assert_eq!(
        failure.detail,
        "release b did not pass; the releases that passed are: a"
    );

    let failure = rollback_target(&engine, Some("zzz")).unwrap_err();
    assert_eq!(failure.code, Code::Refused);

    let failure = rollback_target(&engine, None).unwrap_err();
    assert_eq!(failure.code, Code::Refused);
}

#[test]
fn rollback_accepts_unique_sha_prefix() {
    let sim = Sim::new();
    deployed(&sim, &["3f9a1c0aa", "3f9b77e01", "81c2d4e55"]);
    let engine = engine(&sim);

    let to = rollback_target(&engine, Some("3f9a")).unwrap();
    assert_eq!(to, Sha::new("3f9a1c0aa"));
    let failure = rollback_target(&engine, Some("3f9")).unwrap_err();
    assert_eq!(
        failure.detail.split(';').next(),
        Some("more than one release starts with `3f9`")
    );
}

#[test]
fn logs_for_failed_release_survive_eviction() {
    let sim = Sim::new();
    sim.script(&sha("b"), Behavior::NeverHealthy);
    deployed(&sim, &["a", "b"]);
    let engine = engine(&sim);
    assert!(!sim.world().instances.contains_key(&sha("b")));

    let reply = logs(&engine, Some("b"), Some("web"), true, false).unwrap();
    assert_eq!(
        serde_json::to_value(&reply).unwrap(),
        json!({
            "ok": true,
            "release": "b",
            "logs": [{"service": "web", "lines": ["error: GET /healthz answered 500"]}],
            "next": [],
        })
    );
}

#[test]
fn logs_default_to_live_release_and_hint_on_empty_error_filter() {
    let sim = Sim::new();
    deployed(&sim, &["a"]);
    let engine = engine(&sim);

    let reply = logs(&engine, None, None, true, false).unwrap();
    assert_eq!(reply.body.release, sha("a"));
    assert!(reply.body.logs.iter().all(|log| log.lines.is_empty()));
    let [hint] = reply.next.as_slice() else {
        panic!("an empty error search leaves the agent with no next move");
    };
    assert_eq!(hint.cmd, "funade logs --release a");
    cli::parse(&hint.cmd).unwrap();
}

#[test]
fn logs_build_flag_returns_build_output() {
    let sim = Sim::new();
    sim.script(&sha("a"), Behavior::BuildFails);
    let engine = engine(&sim);
    engine.deploy(&sha("a")).unwrap();

    let reply = logs(&engine, Some("a"), None, false, true).unwrap();
    assert_eq!(reply.body.logs[0].service, "build");
    assert_eq!(
        reply.body.logs[0].lines,
        ["error: `npm run build` exited with status 1"]
    );
}

#[test]
fn logs_refuse_missing_release_or_service() {
    let sim = Sim::new();
    let engine = engine(&sim);
    assert_eq!(
        logs(&engine, None, None, false, false).unwrap_err().code,
        Code::Refused
    );

    deployed(&sim, &["a"]);
    let failure = logs(&engine, None, Some("cache"), false, false).unwrap_err();
    assert_eq!(
        failure.detail,
        "release a has no logs for `cache`; it has them for: migrate, web, worker"
    );
    let failure = logs(&engine, Some("nope"), None, false, false).unwrap_err();
    assert_eq!(failure.detail, "there is no release `nope` on this server");
}

#[test]
fn status_without_config_returns_not_configured_json() {
    let outside_any_repo = Path::new(env!("CARGO_TARGET_TMPDIR")).join("outside-any-repo");
    std::fs::create_dir_all(&outside_any_repo).unwrap();
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_funade"))
        .args(["status", "--json"])
        .env("FUNADE_CONFIG", "/nonexistent/funade.json")
        .env("GIT_CEILING_DIRECTORIES", env!("CARGO_TARGET_TMPDIR"))
        .env_remove("FUNADE_SERVER")
        .current_dir(&outside_any_repo)
        .output()
        .unwrap();
    assert!(!output.status.success());
    let reply: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(reply["ok"], false);
    assert_eq!(reply["code"], "not_configured");
    let next = reply["next"][0]["cmd"].as_str().unwrap();
    assert_eq!(next, "funade init <app> --server user@host");
    cli::parse(next).unwrap();
}
