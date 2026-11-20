//! The daemon: the loop, run on every stage for as long as the server is up.
//!
//! It keeps nothing between steps but the time of its last fetch, so a
//! crash needs no resume logic: started again, it looks and carries on.
//! It prints one line of JSON for every step it takes and for every problem
//! it meets.

use std::thread;
use std::time::{Duration, Instant};

use serde_json::json;

use crate::engine::Engine;
use crate::host::{self, Stage};
use crate::model::{Action, Policy};
use crate::ports::Result;

/// Watch every stage, each on a thread of its own so that a long build in
/// one does not hold up the others. Returns only if a thread dies.
pub fn run(stages: &[Stage], policy: Policy, fetch_every: Duration) {
    thread::scope(|scope| {
        for stage in stages {
            scope.spawn(move || watch(stage, policy, fetch_every));
        }
    });
}

fn watch(stage: &Stage, policy: Policy, fetch_every: Duration) {
    let say = |event: serde_json::Value| {
        let mut line = json!({"at": host::now(), "stage": stage.stage});
        let fields = event.as_object().expect("an event is an object").clone();
        line.as_object_mut()
            .expect("a line is an object")
            .extend(fields);
        println!("{line}");
    };
    // A problem that lasts is said once, not on every tick.
    let mut last_problem = None;
    let mut problem = |problem: String| {
        if last_problem.as_ref() != Some(&problem) {
            say(json!({"error": problem}));
            last_problem = Some(problem);
        }
    };
    let mut engine = None;
    let mut fetched: Option<Instant> = None;
    loop {
        if fetched.is_none_or(|at| at.elapsed() >= fetch_every) {
            fetched = Some(Instant::now());
            // The last head fetched is still worth converging on.
            if let Err(error) = host::fetch(stage) {
                problem(error.to_string());
            }
        }
        match step(stage, policy, &mut engine) {
            Ok(Action::Nothing) => thread::sleep(policy.tick),
            Ok(action) => say(json!({"action": action.verb(), "sha": action.release()})),
            Err(error) => {
                problem(error.to_string());
                thread::sleep(policy.tick);
            }
        }
    }
}

/// Look once and take one step, holding the stage while doing so.
fn step(stage: &Stage, policy: Policy, engine: &mut Option<Engine>) -> Result<Action> {
    let engine = match engine {
        Some(engine) => engine,
        None => engine.insert(Engine::new(host::ports(stage.clone())?, policy)),
    };
    let _held = host::lock(stage)?;
    engine.step(&host::want(stage)?.sha)
}
