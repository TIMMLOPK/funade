//! The safety promises, checked on thousands of random servers.
//!
//! Each run starts from an arbitrary, possibly nonsensical server state,
//! changes what git wants a few times, and checks every step the loop takes.

mod common;

use std::time::Duration;

use common::{POLICY, engine, sha};
use funade::model::{Action, Instance, Jobs, Reason, RunState, Seen, Sha, Time, Verdict};
use funade::ports::Clock;
use funade::reconcile::next;
use funade::sim::{Applied, Behaviour, Sim};

struct Rng(u64);

impl Rng {
    fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % n
    }

    fn chance(&mut self, percent: u64) -> bool {
        self.below(100) < percent
    }

    fn sha(&mut self) -> Sha {
        sha(SHAS[self.below(4) as usize])
    }
}

const SHAS: [&str; 4] = ["a", "b", "c", "d"];

fn any_behaviour(rng: &mut Rng) -> Behaviour {
    match rng.below(14) {
        0 => Behaviour::NeverHealthy,
        1 => Behaviour::Exits,
        2 => Behaviour::BreaksAfter(Duration::from_secs(10 + rng.below(400))),
        3 => Behaviour::BuildFails,
        4 => Behaviour::StartFails,
        5 => Behaviour::WorkerCrashes,
        6 => Behaviour::WorkerHangs,
        7 => Behaviour::JobFails,
        _ => Behaviour::Healthy,
    }
}

fn any_verdict(rng: &mut Rng) -> Verdict {
    match rng.below(3) {
        0 => Verdict::Failed(Reason::HealthFailed),
        _ => Verdict::Passed,
    }
}

fn any_server(rng: &mut Rng) -> Sim {
    let sim = Sim::new();
    let mut world = sim.world();
    for name in SHAS {
        let sha = sha(name);
        world.behaviours.insert(sha.clone(), any_behaviour(rng));
        if rng.chance(50) {
            world.built.insert(sha.clone());
        }
        if rng.chance(40) {
            let started = Time(world.now.0 - rng.below(600));
            let state = if rng.chance(15) {
                RunState::Exited
            } else {
                RunState::Running
            };
            world
                .instances
                .insert(sha.clone(), Instance { started, state });
        }
        if rng.chance(40) {
            world.verdicts.insert(sha.clone(), any_verdict(rng));
        }
        if rng.chance(20) {
            world.routed = Some(sha.clone());
        }
        // Some deploys do not touch the in-place services at all.
        if rng.chance(40) {
            world.same_in_place.insert(sha);
        }
    }
    if rng.chance(70) {
        world.in_place = Some(Applied {
            by: rng.sha(),
            started: Time(world.now.0 - rng.below(600)),
        });
    }
    if rng.chance(70) {
        world.jobs_run.push(rng.sha());
    }
    world.in_place_down = rng.chance(10);
    drop(world);
    sim
}

/// The four promises in `reconcile.rs`, plus: only the wanted release is ever
/// built or started, a failed release is never built, started or put in
/// place, and jobs run exactly for releases that have not passed.
fn check(action: &Action, want: &Sha, seen: &Seen) {
    let live = seen.routed.as_ref();
    match action {
        Action::Retire(sha) | Action::Evict(sha) => {
            assert_ne!(Some(sha), live, "stopped the release taking traffic");
            if seen.passed(sha) && seen.instances[sha].state == RunState::Running {
                let live = live.expect("stopped the fallback with nothing live");
                assert!(
                    seen.passed(live) && seen.healthy(live),
                    "stopped the fallback before the live release was proven"
                );
            }
        }
        Action::Admit(sha) => {
            assert!(seen.healthy(sha), "sent traffic to an unhealthy release");
            assert!(!seen.failed(sha), "sent traffic to a failed release");
            assert!(
                seen.passed(sha) || seen.in_place_ready(sha),
                "sent traffic to a new release whose in-place services are not ready"
            );
        }
        Action::Build(sha) => {
            assert_eq!(sha, want);
            assert!(!seen.failed(sha), "retried a failed release");
        }
        Action::Start(sha) => {
            assert_eq!(sha, want);
            assert!(!seen.failed(sha), "retried a failed release");
            assert!(
                seen.in_place_ready(sha),
                "started before its in-place services were ready"
            );
        }
        Action::Replace(sha, jobs) => {
            assert!(
                live.is_none_or(|live| live == sha || seen.verdict(live).is_some()),
                "replaced the in-place services under a release still on trial"
            );
            // The in-place services follow the wanted release, or the live
            // one once the wanted release has failed.
            if seen.failed(want) {
                assert_eq!(
                    Some(sha),
                    live,
                    "put back something other than the live release"
                );
            } else {
                assert_eq!(sha, want, "put in place a release nobody asked for");
            }
            assert!(!seen.failed(sha), "put a failed release in place");
            assert_eq!(*jobs == Jobs::Skip, seen.passed(sha), "wrong call on jobs");
        }
        Action::Confirm(sha) => assert!(seen.healthy(sha) && Some(sha) == live),
        Action::Reject(..) | Action::Nothing => {}
    }
}

/// Run the loop for `span` of fake time, checking every step.
fn run(sim: &Sim, want: &Sha, span: Duration, seed: u64) {
    let engine = engine(sim);
    let end = sim.now().plus(span);
    let mut burst = 0;
    while sim.now() < end {
        let seen = engine.observe(want).unwrap();
        let action = next(want, &seen, sim.now(), &POLICY);
        check(&action, want, &seen);
        if action == Action::Nothing {
            burst = 0;
            sim.sleep(POLICY.tick);
        } else {
            burst += 1;
            assert!(
                burst < 30,
                "seed {seed}: the loop spins without the clock moving: {action:?} wanting {want}: {seen:?}"
            );
            engine.apply(&action).unwrap();
        }
    }
}

fn assert_at_rest(sim: &Sim, want: &Sha, seed: u64) -> Seen {
    let seen = engine(sim).observe(want).unwrap();
    let action = next(want, &seen, sim.now(), &POLICY);
    assert_eq!(
        action,
        Action::Nothing,
        "seed {seed}: not at rest: {seen:?}"
    );
    seen
}

#[test]
fn loop_is_safe_and_converges_from_any_server() {
    for seed in 1..=5000u64 {
        let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
        let sim = any_server(&mut rng);

        // Pushes and rollbacks arrive at random moments, and the database
        // goes down and comes back for reasons of its own.
        for _ in 0..rng.below(4) {
            let want = rng.sha();
            sim.world().in_place_down = rng.chance(15);
            run(&sim, &want, Duration::from_secs(rng.below(300)), seed);
        }

        // Then git stops moving, and the loop must come to rest.
        let want = rng.sha();
        run(&sim, &want, Duration::from_secs(1200), seed);
        assert_at_rest(&sim, &want, seed);

        // Whatever state that left, a new release that works ends up live,
        // alone, with a pass on record and its in-place services in place.
        sim.world().in_place_down = false;
        let fresh = sha("fresh");
        run(&sim, &fresh, Duration::from_secs(1200), seed);
        let seen = assert_at_rest(&sim, &fresh, seed);
        assert_eq!(seen.routed.as_ref(), Some(&fresh), "seed {seed}: {seen:?}");
        assert!(
            seen.healthy(&fresh) && seen.passed(&fresh) && seen.in_place_ready(&fresh),
            "seed {seed}: {seen:?}"
        );
        assert_eq!(seen.instances.len(), 1, "seed {seed}: {seen:?}");
    }
}
