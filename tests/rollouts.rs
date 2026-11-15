//! Whole rollouts, played against the fake server.

mod common;

use std::time::Duration;

use common::{POLICY, engine, settle, sha};
use funade::engine::Outcome;
use funade::model::Action::{Admit, Build, Confirm, Evict, Reject, Retire, Start};
use funade::model::{Reason, Sha, Verdict};
use funade::ports::{Clock, PortError};
use funade::sim::{Behaviour, Sim};

fn running(sim: &Sim) -> Vec<Sha> {
    sim.world().instances.keys().cloned().collect()
}

fn live(sim: &Sim) -> Option<Sha> {
    sim.world().routed.clone()
}

/// A server where `a` has been live long enough to have passed.
fn serving_a() -> Sim {
    let sim = Sim::new();
    settle(&engine(&sim), &sim, &sha("a"));
    sim
}

#[test]
fn first_deploy_builds_starts_admits_and_confirms() {
    let sim = Sim::new();
    let a = sha("a");
    let steps = settle(&engine(&sim), &sim, &a);
    assert_eq!(
        steps,
        [
            Build(a.clone()),
            Start(a.clone()),
            Admit(a.clone()),
            Confirm(a.clone())
        ]
    );
    assert_eq!(live(&sim), Some(a));
}

#[test]
fn old_release_stays_up_through_the_soak_window_then_retires() {
    let sim = serving_a();
    let (a, b) = (sha("a"), sha("b"));
    let engine = engine(&sim);

    let outcome = engine.deploy(&b).unwrap();
    assert_eq!(
        outcome,
        Outcome::Live {
            sha: b.clone(),
            settled: false
        }
    );
    assert_eq!(running(&sim), [a.clone(), b.clone()]);

    let steps = settle(&engine, &sim, &b);
    assert_eq!(steps, [Confirm(b.clone()), Retire(a)]);
    assert_eq!(running(&sim), [b]);
}

#[test]
fn release_that_never_gets_healthy_takes_no_traffic_and_is_not_retried() {
    let sim = serving_a();
    let (a, b) = (sha("a"), sha("b"));
    sim.script(&b, Behaviour::NeverHealthy);
    let engine = engine(&sim);

    let failed = Outcome::Failed {
        sha: b.clone(),
        reason: Reason::HealthFailed,
        live: Some(a.clone()),
    };
    assert_eq!(engine.deploy(&b).unwrap(), failed);
    assert_eq!(live(&sim), Some(a.clone()));
    assert_eq!(running(&sim), [a]);

    let before = sim.now();
    assert_eq!(engine.deploy(&b).unwrap(), failed);
    assert_eq!(
        sim.now(),
        before,
        "a failed release is answered from its verdict"
    );
}

#[test]
fn release_that_exits_fails_to_start() {
    let sim = serving_a();
    let b = sha("b");
    sim.script(&b, Behaviour::Exits);
    let outcome = engine(&sim).deploy(&b).unwrap();
    assert!(matches!(
        outcome,
        Outcome::Failed {
            reason: Reason::StartFailed,
            ..
        }
    ));
    assert_eq!(running(&sim), [sha("a")]);
}

#[test]
fn failed_build_starts_nothing() {
    let sim = serving_a();
    let b = sha("b");
    sim.script(&b, Behaviour::BuildFails);
    let steps = settle(&engine(&sim), &sim, &b);
    assert_eq!(steps, [Build(b.clone())]);
    assert_eq!(
        sim.world().verdicts[&b],
        Verdict::Failed(Reason::BuildFailed)
    );
}

#[test]
fn release_that_breaks_while_soaking_hands_traffic_back() {
    let sim = serving_a();
    let (a, b) = (sha("a"), sha("b"));
    sim.script(&b, Behaviour::BreaksAfter(Duration::from_secs(60)));
    let engine = engine(&sim);

    assert!(matches!(engine.deploy(&b).unwrap(), Outcome::Live { .. }));
    let steps = settle(&engine, &sim, &b);
    assert_eq!(
        steps,
        [
            Reject(b.clone(), Reason::SoakFailed),
            Admit(a.clone()),
            Evict(b)
        ]
    );
    assert_eq!(live(&sim), Some(a.clone()));
    assert_eq!(running(&sim), [a]);
}

#[test]
fn rollback_restarts_the_old_release_behind_the_gate() {
    let sim = serving_a();
    let (a, b) = (sha("a"), sha("b"));
    let engine = engine(&sim);
    settle(&engine, &sim, &b);

    let steps = settle(&engine, &sim, &a);
    assert_eq!(steps, [Start(a.clone()), Admit(a.clone()), Retire(b)]);
    assert_eq!(live(&sim), Some(a));
}

#[test]
fn rollback_during_the_soak_window_is_one_step() {
    let sim = serving_a();
    let (a, b) = (sha("a"), sha("b"));
    let engine = engine(&sim);
    engine.deploy(&b).unwrap();

    assert_eq!(engine.step(&a).unwrap(), Admit(a.clone()));
    assert_eq!(engine.step(&a).unwrap(), Retire(b.clone()));
    assert_eq!(
        sim.world().verdicts.get(&b),
        None,
        "b did not fail; it can be deployed again"
    );
}

#[test]
fn push_during_the_soak_window_waits_for_the_verdict() {
    let sim = serving_a();
    let (a, b, c) = (sha("a"), sha("b"), sha("c"));
    let engine = engine(&sim);
    engine.deploy(&b).unwrap();

    let steps = settle(&engine, &sim, &c);
    assert_eq!(
        steps,
        [
            Build(c.clone()),
            Confirm(b.clone()),
            Retire(a),
            Start(c.clone()),
            Admit(c.clone()),
            Confirm(c.clone()),
            Retire(b),
        ]
    );
}

#[test]
fn unreachable_runtime_is_an_error_and_blames_no_release() {
    let sim = serving_a();
    sim.world().runtime_down = true;
    let result = engine(&sim).step(&sha("b"));
    assert!(matches!(result, Err(PortError::Unavailable(_))));
    assert_eq!(sim.world().verdicts.get(&sha("b")), None);
}

#[test]
fn live_release_that_dies_after_passing_stalls_a_deploy_of_itself() {
    let sim = serving_a();
    let a = sha("a");
    sim.script(&a, Behaviour::NeverHealthy);
    let outcome = engine(&sim).deploy(&a).unwrap();
    assert_eq!(
        outcome,
        Outcome::Stalled {
            sha: a.clone(),
            live: Some(a)
        }
    );
    assert!(POLICY.soak > Duration::ZERO);
}
