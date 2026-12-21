mod common;

use std::time::Duration;

use common::{POLICY, engine, settle, sha};
use funade::engine::Outcome;
use funade::model::Action::{Admit, Build, Confirm, Evict, Reject, Replace, Retire, Start};
use funade::model::Jobs::{Run, Skip};
use funade::model::{Reason, Sha, Verdict};
use funade::ports::{Clock, PortError};
use funade::sim::{Behavior, Sim};

fn running(sim: &Sim) -> Vec<Sha> {
    sim.world().instances.keys().cloned().collect()
}

fn live(sim: &Sim) -> Option<Sha> {
    sim.world().routed.clone()
}

fn in_place(sim: &Sim) -> Option<Sha> {
    sim.world()
        .in_place
        .as_ref()
        .map(|applied| applied.by.clone())
}

fn serving_a() -> Sim {
    let sim = Sim::new();
    settle(&engine(&sim), &sim, &sha("a"));
    sim
}

#[test]
fn deploy_initial_release_sequence() {
    let sim = Sim::new();
    let a = sha("a");
    let steps = settle(&engine(&sim), &sim, &a);
    assert_eq!(
        steps,
        [
            Build(a.clone()),
            Replace(a.clone(), Run),
            Start(a.clone()),
            Admit(a.clone()),
            Confirm(a.clone())
        ]
    );
    assert_eq!(live(&sim), Some(a));
}

#[test]
fn deploy_keeps_previous_release_through_soak_then_retires() {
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
fn deploy_unhealthy_release_keeps_old_traffic_and_skips_retry() {
    let sim = serving_a();
    let (a, b) = (sha("a"), sha("b"));
    sim.script(&b, Behavior::NeverHealthy);
    let engine = engine(&sim);

    let failed = Outcome::Failed {
        sha: b.clone(),
        reason: Reason::HealthFailed,
        live: Some(a.clone()),
    };
    assert_eq!(engine.deploy(&b).unwrap(), failed);
    assert_eq!(live(&sim), Some(a.clone()));
    assert_eq!(
        in_place(&sim),
        Some(a.clone()),
        "the old in-place services are back"
    );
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
fn deploy_exiting_release_fails_start() {
    let sim = serving_a();
    let b = sha("b");
    sim.script(&b, Behavior::Exits);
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
fn deploy_build_failure_leaves_running_state_untouched() {
    let sim = serving_a();
    let b = sha("b");
    sim.script(&b, Behavior::BuildFails);
    let steps = settle(&engine(&sim), &sim, &b);
    assert_eq!(steps, [Build(b.clone())]);
    assert_eq!(
        sim.world().verdicts[&b],
        Verdict::Failed(Reason::BuildFailed)
    );
}

#[test]
fn deploy_soak_failure_restores_previous_traffic_first() {
    let sim = serving_a();
    let (a, b) = (sha("a"), sha("b"));
    sim.script(&b, Behavior::BreaksAfter(Duration::from_secs(60)));
    let engine = engine(&sim);

    assert!(matches!(engine.deploy(&b).unwrap(), Outcome::Live { .. }));
    let steps = settle(&engine, &sim, &b);
    assert_eq!(
        steps,
        [
            Reject(b.clone(), Reason::SoakFailed),
            Admit(a.clone()),
            Evict(b),
            Replace(a.clone(), Skip),
        ]
    );
    assert_eq!(live(&sim), Some(a.clone()));
    assert_eq!(running(&sim), [a]);
}

#[test]
fn rollback_restores_previous_release_without_rerunning_jobs() {
    let sim = serving_a();
    let (a, b) = (sha("a"), sha("b"));
    let engine = engine(&sim);
    settle(&engine, &sim, &b);

    let steps = settle(&engine, &sim, &a);
    assert_eq!(
        steps,
        [
            Replace(a.clone(), Skip),
            Start(a.clone()),
            Admit(a.clone()),
            Retire(b.clone())
        ]
    );
    assert_eq!(live(&sim), Some(a.clone()));
    assert_eq!(sim.world().jobs_run, [a, b], "each release migrated once");
}

#[test]
fn rollback_during_soak_switches_traffic_immediately() {
    let sim = serving_a();
    let (a, b) = (sha("a"), sha("b"));
    let engine = engine(&sim);
    engine.deploy(&b).unwrap();

    assert_eq!(engine.step(&a).unwrap(), Admit(a.clone()));
    assert_eq!(engine.step(&a).unwrap(), Retire(b.clone()));
    assert_eq!(engine.step(&a).unwrap(), Replace(a.clone(), Skip));
    assert_eq!(
        sim.world().verdicts.get(&b),
        None,
        "b did not fail; it can be deployed again"
    );
}

#[test]
fn deploy_during_soak_waits_for_verdict() {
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
            Replace(c.clone(), Run),
            Start(c.clone()),
            Admit(c.clone()),
            Confirm(c.clone()),
            Retire(b),
        ]
    );
}

#[test]
fn deploy_crashing_worker_fails_before_starting_routed_services() {
    let sim = serving_a();
    let (a, b) = (sha("a"), sha("b"));
    sim.script(&b, Behavior::WorkerCrashes);

    let steps = settle(&engine(&sim), &sim, &b);
    assert_eq!(
        steps,
        [
            Build(b.clone()),
            Replace(b.clone(), Run),
            Reject(b.clone(), Reason::StartFailed),
            Replace(a.clone(), Skip),
        ]
    );
    assert_eq!(live(&sim), Some(a.clone()));
    assert_eq!(running(&sim), [a]);
}

#[test]
fn deploy_failed_migration_restores_previous_in_place_services() {
    let sim = serving_a();
    let (a, b) = (sha("a"), sha("b"));
    sim.script(&b, Behavior::JobFails);

    let outcome = engine(&sim).deploy(&b).unwrap();
    assert!(matches!(
        outcome,
        Outcome::Failed {
            reason: Reason::StartFailed,
            ..
        }
    ));
    assert_eq!(in_place(&sim), Some(a));
}

#[test]
fn deploy_skips_in_place_replace_when_unchanged() {
    let sim = Sim::new();
    let (a, b) = (sha("a"), sha("b"));
    sim.world().same_in_place.extend([a.clone(), b.clone()]);
    let engine = engine(&sim);
    settle(&engine, &sim, &a);

    let steps = settle(&engine, &sim, &b);
    assert_eq!(
        steps,
        [
            Build(b.clone()),
            Start(b.clone()),
            Admit(b.clone()),
            Confirm(b.clone()),
            Retire(a.clone())
        ]
    );
    assert_eq!(in_place(&sim), Some(a), "never replaced");
}

#[test]
fn deploy_stalls_without_blaming_release_when_unchanged_db_is_down() {
    let sim = Sim::new();
    let (a, b) = (sha("a"), sha("b"));
    sim.world().same_in_place.extend([a.clone(), b.clone()]);
    let engine = engine(&sim);
    settle(&engine, &sim, &a);
    sim.world().in_place_down = true;

    let outcome = engine.deploy(&b).unwrap();
    assert_eq!(
        outcome,
        Outcome::Stalled {
            sha: b.clone(),
            live: Some(a)
        }
    );
    assert_eq!(sim.world().verdicts.get(&b), None);
    assert_eq!(running(&sim), [sha("a")], "nothing started against it");
}

#[test]
fn deploy_unreachable_runtime_errors_without_blaming_release() {
    let sim = serving_a();
    sim.world().runtime_down = true;
    let result = engine(&sim).step(&sha("b"));
    assert!(matches!(result, Err(PortError::Unavailable(_))));
    assert_eq!(sim.world().verdicts.get(&sha("b")), None);
}

#[test]
fn deploy_stalls_when_redeploying_already_live_unhealthy_release() {
    let sim = serving_a();
    let a = sha("a");
    sim.script(&a, Behavior::NeverHealthy);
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

fn in_place_only(sim: &Sim, shas: &[&Sha]) {
    let mut world = sim.world();
    world
        .in_place_only
        .extend(shas.iter().map(|sha| (*sha).clone()));
}

#[test]
fn deploy_in_place_only_app_succeeds() {
    let sim = Sim::new();
    let (a, b) = (sha("a"), sha("b"));
    in_place_only(&sim, &[&a, &b]);
    let engine = engine(&sim);

    let steps = settle(&engine, &sim, &a);
    assert_eq!(
        steps,
        [
            Build(a.clone()),
            Replace(a.clone(), Run),
            Admit(a.clone()),
            Confirm(a.clone())
        ]
    );
    assert_eq!(live(&sim), Some(a.clone()));
    assert!(running(&sim).is_empty(), "nothing runs beside");

    let steps = settle(&engine, &sim, &b);
    assert_eq!(
        steps,
        [
            Build(b.clone()),
            Replace(b.clone(), Run),
            Admit(b.clone()),
            Confirm(b.clone())
        ]
    );
    assert_eq!(live(&sim), Some(b.clone()));
    assert_eq!(in_place(&sim), Some(b));
}

#[test]
fn deploy_in_place_only_app_rolls_back_on_worker_crash() {
    let sim = Sim::new();
    let (a, b) = (sha("a"), sha("b"));
    in_place_only(&sim, &[&a, &b]);
    let engine = engine(&sim);
    settle(&engine, &sim, &a);
    sim.script(&b, Behavior::WorkerCrashes);

    let outcome = engine.deploy(&b).unwrap();
    assert_eq!(
        outcome,
        Outcome::Failed {
            sha: b.clone(),
            reason: Reason::StartFailed,
            live: Some(a.clone()),
        }
    );
    assert_eq!(in_place(&sim), Some(a.clone()), "the old workers are back");
    assert_eq!(settle(&engine, &sim, &b), [], "nothing flaps afterwards");
    assert_eq!(live(&sim), Some(a));
}

#[test]
fn deploy_router_rejection_fails_release_and_keeps_live() {
    let sim = serving_a();
    let (a, b) = (sha("a"), sha("b"));
    sim.script(&b, Behavior::RouteFails);
    let outcome = engine(&sim).deploy(&b).unwrap();
    assert_eq!(
        outcome,
        Outcome::Failed {
            sha: b,
            reason: Reason::StartFailed,
            live: Some(a.clone()),
        }
    );
    assert_eq!(live(&sim), Some(a));
}

#[test]
fn deploy_router_down_errors_without_blaming_release() {
    let sim = serving_a();
    let b = sha("b");
    sim.world().router_down = true;
    let error = engine(&sim).deploy(&b).unwrap_err();
    assert!(matches!(error, PortError::Unavailable(_)), "{error}");
    assert_eq!(sim.world().verdicts.get(&b), None);
    assert_eq!(live(&sim), Some(sha("a")));
}
