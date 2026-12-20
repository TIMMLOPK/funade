#![allow(dead_code)]

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Debug;
use std::sync::OnceLock;
use std::time::Instant;

use funade::model::{Health, InPlace, Instance, Jobs, Log, RunState, Sha, Time, Verdict};
use funade::ports::{Ledger, Ports, Releases, Result, Router, Runtime};

fn started() -> Instant {
    static STARTED: OnceLock<Instant> = OnceLock::new();
    *STARTED.get_or_init(Instant::now)
}

pub fn say(line: &str) {
    let elapsed = started().elapsed().as_secs_f32();
    eprintln!("[{elapsed:>7.1}s] {line}");
}

pub fn step(name: &str) {
    say(&format!("== {name}"));
}

fn short(sha: &Sha) -> &str {
    sha.as_str().get(..7).unwrap_or(sha.as_str())
}

fn timed<T: Debug>(what: String, call: impl FnOnce() -> Result<T>) -> Result<T> {
    say(&format!("   {what} ..."));
    let begun = Instant::now();
    let result = call();
    let took = begun.elapsed().as_secs_f32();
    match &result {
        Ok(_) => say(&format!("   {what} ok in {took:.1}s")),
        Err(error) => say(&format!("   {what} {error} after {took:.1}s")),
    }
    result
}

pub fn traced(ports: Ports) -> Ports {
    started();
    Ports {
        releases: Box::new(TracedReleases(ports.releases)),
        runtime: Box::new(TracedRuntime {
            inner: ports.runtime,
            seen_instances: RefCell::default(),
            seen_in_place: RefCell::default(),
        }),
        router: Box::new(TracedRouter(ports.router)),
        ledger: Box::new(TracedLedger(ports.ledger)),
        clock: ports.clock,
    }
}

struct TracedReleases(Box<dyn Releases>);

impl Releases for TracedReleases {
    fn build(&self, sha: &Sha) -> Result<()> {
        timed(format!("build {}", short(sha)), || self.0.build(sha))
    }

    fn built(&self) -> Result<BTreeSet<Sha>> {
        self.0.built()
    }

    fn build_log(&self, sha: &Sha) -> Result<Vec<String>> {
        self.0.build_log(sha)
    }

    fn in_place_only(&self, shas: &BTreeSet<Sha>) -> Result<BTreeSet<Sha>> {
        self.0.in_place_only(shas)
    }
}

struct TracedRuntime {
    inner: Box<dyn Runtime>,
    seen_instances: RefCell<BTreeMap<Sha, (RunState, Health)>>,
    seen_in_place: RefCell<Option<(RunState, Health)>>,
}

impl Runtime for TracedRuntime {
    fn start(&self, sha: &Sha) -> Result<()> {
        timed(format!("start {}", short(sha)), || self.inner.start(sha))
    }

    fn stop(&self, sha: &Sha) -> Result<()> {
        timed(format!("stop {}", short(sha)), || self.inner.stop(sha))
    }

    fn running(&self, now: Time) -> Result<BTreeMap<Sha, Instance>> {
        let instances = self.inner.running(now)?;
        let current: BTreeMap<Sha, (RunState, Health)> = instances
            .iter()
            .map(|(sha, instance)| (sha.clone(), (instance.state, instance.health)))
            .collect();
        let mut seen = self.seen_instances.borrow_mut();
        for (sha, now_is) in &current {
            if seen.get(sha) != Some(now_is) {
                say(&format!(
                    "   release {} is {:?}, {:?}",
                    short(sha),
                    now_is.0,
                    now_is.1
                ));
            }
        }
        for sha in seen.keys().filter(|sha| !current.contains_key(*sha)) {
            say(&format!("   release {} is gone", short(sha)));
        }
        *seen = current;
        Ok(instances)
    }

    fn replace(&self, sha: &Sha, jobs: Jobs) -> Result<()> {
        let what = format!("replace in place with {} (jobs: {jobs:?})", short(sha));
        timed(what, || self.inner.replace(sha, jobs))
    }

    fn in_place(&self, releases: &BTreeSet<Sha>, now: Time) -> Result<InPlace> {
        let in_place = self.inner.in_place(releases, now)?;
        let now_is = (in_place.state, in_place.health);
        let mut seen = self.seen_in_place.borrow_mut();
        if *seen != Some(now_is) {
            say(&format!(
                "   in-place services are {:?}, {:?}",
                now_is.0, now_is.1
            ));
            *seen = Some(now_is);
        }
        Ok(in_place)
    }

    fn logs(&self, sha: &Sha) -> Result<Vec<Log>> {
        self.inner.logs(sha)
    }
}

struct TracedRouter(Box<dyn Router>);

impl Router for TracedRouter {
    fn route(&self, to: &Sha) -> Result<()> {
        timed(format!("route traffic to {}", short(to)), || {
            self.0.route(to)
        })
    }

    fn routed(&self) -> Result<Option<Sha>> {
        self.0.routed()
    }
}

struct TracedLedger(Box<dyn Ledger>);

impl Ledger for TracedLedger {
    fn verdicts(&self) -> Result<BTreeMap<Sha, Verdict>> {
        self.0.verdicts()
    }

    fn record(&self, sha: &Sha, verdict: Verdict) -> Result<()> {
        say(&format!("   verdict for {}: {verdict:?}", short(sha)));
        self.0.record(sha, verdict)
    }

    fn history(&self) -> Result<Vec<Sha>> {
        self.0.history()
    }
}
