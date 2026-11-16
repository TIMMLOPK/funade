//! The JSON contract: every failure tells the agent what to run next, and
//! what it says to run is a real command.

mod common;

use common::{POLICY, engine, sha};
use funade::cli;
use funade::contract::{self, Code, Failure};
use funade::ports::Clock;
use funade::sim::{Behaviour, Sim};
use serde_json::json;

/// Adding a code without listing it in `Code::ALL` fails to compile here.
fn position(code: Code) -> usize {
    match code {
        Code::BuildFailed => 0,
        Code::StartFailed => 1,
        Code::HealthFailed => 2,
        Code::SoakFailed => 3,
        Code::Stalled => 4,
        Code::Unavailable => 5,
        Code::Invalid => 6,
        Code::Refused => 7,
        Code::NotConfigured => 8,
    }
}

#[test]
fn every_failure_carries_a_next_move_that_is_a_real_command() {
    for (i, code) in Code::ALL.into_iter().enumerate() {
        assert_eq!(position(code), i);
        for sha in [None, Some(sha("3f9a1c0"))] {
            let failure = Failure {
                code,
                sha,
                live: None,
                detail: String::new(),
            };
            let hints = failure.hints();
            assert!(
                !hints.is_empty(),
                "{code:?} leaves the agent with no next move"
            );
            for hint in hints {
                cli::parse(&hint.cmd)
                    .unwrap_or_else(|e| panic!("{code:?} suggests `{}`: {e}", hint.cmd));
            }
        }
    }
}

#[test]
fn failed_deploy_reads_as_documented() {
    let sim = Sim::new();
    let engine = engine(&sim);
    engine.deploy(&sha("a")).unwrap();
    sim.script(&sha("b"), Behaviour::NeverHealthy);

    let reply = contract::deploy(engine.deploy(&sha("b")).unwrap());
    assert_eq!(
        serde_json::to_value(&reply).unwrap(),
        json!({
            "ok": false,
            "code": "health_failed",
            "sha": "b",
            "live": "a",
            "detail": "the release never passed its health check and took no traffic",
            "next": [
                {"cmd": "funade logs --release b --errors", "why": "see why the health check never passed"},
                {"cmd": "funade status", "why": "confirm the previous release still takes traffic"},
            ],
        })
    );
}

#[test]
fn successful_deploy_and_status_read_as_documented() {
    let sim = Sim::new();
    let engine = engine(&sim);
    let a = sha("a");

    let reply = contract::deploy(engine.deploy(&a).unwrap());
    assert_eq!(
        serde_json::to_value(&reply).unwrap(),
        json!({
            "ok": true,
            "sha": "a",
            "settled": false,
            "next": [{"cmd": "funade status", "why": "check it settles when the soak window ends"}],
        })
    );

    let status = contract::status(&a, false, &engine.observe(&a).unwrap(), sim.now(), &POLICY);
    assert_eq!(
        serde_json::to_value(&status).unwrap(),
        json!({
            "ok": true,
            "want": "a",
            "pinned": false,
            "live": "a",
            "settled": false,
            "pending": null,
            "in_place": "passing",
            "releases": [{"sha": "a", "role": "live", "health": "passing", "verdict": null}],
            "next": [],
        })
    );
}
