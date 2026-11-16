#![allow(dead_code)]

use std::time::Duration;

use funade::engine::Engine;
use funade::model::{Action, Policy, Sha};
use funade::ports::Clock;
use funade::sim::Sim;

pub const POLICY: Policy = Policy {
    gate_timeout: Duration::from_secs(60),
    soak: Duration::from_secs(120),
    tick: Duration::from_secs(5),
};

pub fn sha(name: &str) -> Sha {
    Sha::new(name)
}

pub fn engine(sim: &Sim) -> Engine {
    Engine::new(sim.ports(), POLICY)
}

/// Run the loop as the daemon would until it has had nothing to do for
/// longer than any timer in the policy. Returns the steps it took.
pub fn settle(engine: &Engine, sim: &Sim, want: &Sha) -> Vec<Action> {
    let quiet = POLICY.gate_timeout + POLICY.soak + POLICY.tick;
    let mut steps = Vec::new();
    let mut idle = Duration::ZERO;
    while idle <= quiet {
        match engine.step(want).expect("the fake ports are up") {
            Action::Nothing => {
                sim.sleep(POLICY.tick);
                idle += POLICY.tick;
            }
            action => {
                idle = Duration::ZERO;
                steps.push(action);
                assert!(steps.len() < 100, "the loop does not settle: {steps:?}");
            }
        }
    }
    steps
}
