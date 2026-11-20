//! A fake server: every port, backed by one scripted world and a fake clock.
//!
//! The reconciler tests run against it, and the agent scenarios will too.

use std::cell::{RefCell, RefMut};
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::model::{Health, InPlace, Instance, JobState, Jobs, Log, RunState, Sha, Time, Verdict};
use crate::ports::{Clock, Ledger, PortError, Ports, Probe, Result, Router, Runtime};

/// How long a release takes to answer its first health check.
pub const BOOT: Duration = Duration::from_secs(5);

/// The name the build's output is kept under, beside the services'.
const BUILD: &str = "build";

/// How a release behaves once it is asked to run.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Behaviour {
    /// Healthy once booted, and stays healthy.
    Healthy,
    /// Runs, but never passes its health check.
    NeverHealthy,
    /// Exits as soon as it has booted.
    Exits,
    /// Healthy once booted, then fails this long after it started.
    BreaksAfter(Duration),
    BuildFails,
    StartFails,
    /// Its in-place services restart in a loop once booted.
    WorkerCrashes,
    /// Its in-place services run but never report healthy.
    WorkerHangs,
    /// Its migration job exits with an error.
    JobFails,
}

/// The in-place services as last replaced.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Applied {
    /// The release they were replaced with.
    pub by: Sha,
    pub started: Time,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct World {
    pub now: Time,
    /// Releases not listed here are `Healthy`.
    pub behaviours: BTreeMap<Sha, Behaviour>,
    pub built: BTreeSet<Sha>,
    pub instances: BTreeMap<Sha, Instance>,
    pub routed: Option<Sha>,
    pub verdicts: BTreeMap<Sha, Verdict>,
    /// The releases with a verdict, in the order they were last recorded.
    pub history: Vec<Sha>,
    /// What each release's services printed, and what its build printed
    /// under the name `build`.
    pub logs: BTreeMap<Sha, BTreeMap<String, Vec<String>>>,
    /// What a release's service prints in place of the stock lines, for a
    /// scenario whose clue is in the logs.
    pub says: BTreeMap<Sha, BTreeMap<String, Vec<String>>>,
    /// When set, every runtime call fails as unreachable.
    pub runtime_down: bool,
    pub in_place: Option<Applied>,
    /// Releases whose in-place services are identical to one another.
    /// Every other release has in-place services of its own.
    pub same_in_place: BTreeSet<Sha>,
    /// When set, the in-place services fail whatever release they belong to.
    pub in_place_down: bool,
    /// The releases whose jobs ran, in order.
    pub jobs_run: Vec<Sha>,
}

impl World {
    fn behaviour(&self, sha: &Sha) -> Behaviour {
        self.behaviours
            .get(sha)
            .copied()
            .unwrap_or(Behaviour::Healthy)
    }

    fn age(&self, instance: &Instance) -> Duration {
        Duration::from_secs(self.now.0.saturating_sub(instance.started.0))
    }

    fn state(&self, sha: &Sha, instance: &Instance) -> RunState {
        let exits = self.behaviour(sha) == Behaviour::Exits && self.age(instance) >= BOOT;
        if exits {
            RunState::Exited
        } else {
            instance.state
        }
    }

    /// What tells one release's in-place services from another's.
    fn definition<'a>(&self, sha: &'a Sha) -> Option<&'a Sha> {
        (!self.same_in_place.contains(sha)).then_some(sha)
    }

    fn print(&mut self, sha: &Sha, service: &str, lines: &[&str]) {
        let scripted = self.says.get(sha).and_then(|says| says.get(service));
        let lines = match scripted {
            Some(lines) => lines.clone(),
            None => lines.iter().map(|line| (*line).to_owned()).collect(),
        };
        let services = self.logs.entry(sha.clone()).or_default();
        services.insert(service.to_owned(), lines);
    }

    fn up(&self) -> Result<()> {
        if self.runtime_down {
            return Err(PortError::Unavailable("the runtime is down".into()));
        }
        Ok(())
    }
}

/// A handle on the world. Clones share it.
#[derive(Clone)]
pub struct Sim(Rc<RefCell<World>>);

impl Sim {
    pub fn new() -> Self {
        Sim(Rc::new(RefCell::new(World {
            now: Time(1_800_000_000),
            behaviours: BTreeMap::new(),
            built: BTreeSet::new(),
            instances: BTreeMap::new(),
            routed: None,
            verdicts: BTreeMap::new(),
            history: Vec::new(),
            logs: BTreeMap::new(),
            says: BTreeMap::new(),
            runtime_down: false,
            in_place: None,
            same_in_place: BTreeSet::new(),
            in_place_down: false,
            jobs_run: Vec::new(),
        })))
    }

    /// Carry on from a world that was saved earlier.
    pub fn resume(world: World) -> Self {
        Sim(Rc::new(RefCell::new(world)))
    }

    pub fn world(&self) -> RefMut<'_, World> {
        self.0.borrow_mut()
    }

    pub fn script(&self, sha: &Sha, behaviour: Behaviour) {
        self.world().behaviours.insert(sha.clone(), behaviour);
    }

    pub fn ports(&self) -> Ports {
        Ports {
            runtime: Box::new(self.clone()),
            router: Box::new(self.clone()),
            probe: Box::new(self.clone()),
            ledger: Box::new(self.clone()),
            clock: Box::new(self.clone()),
        }
    }
}

impl Default for Sim {
    fn default() -> Self {
        Sim::new()
    }
}

impl Runtime for Sim {
    fn build(&self, sha: &Sha) -> Result<()> {
        let mut world = self.world();
        world.up()?;
        if world.behaviour(sha) == Behaviour::BuildFails {
            world.print(sha, BUILD, &["error: `npm run build` exited with status 1"]);
            return Err(PortError::Failed("the build exited with status 1".into()));
        }
        world.print(sha, BUILD, &["built web", "built worker"]);
        world.built.insert(sha.clone());
        Ok(())
    }

    fn built(&self) -> Result<BTreeSet<Sha>> {
        let world = self.world();
        world.up()?;
        Ok(world.built.clone())
    }

    fn start(&self, sha: &Sha) -> Result<()> {
        let mut world = self.world();
        world.up()?;
        if world.behaviour(sha) == Behaviour::StartFails {
            return Err(PortError::Failed(
                "the container could not be created".into(),
            ));
        }
        let instance = Instance {
            started: world.now,
            state: RunState::Running,
        };
        let printed: &[&str] = match world.behaviour(sha) {
            Behaviour::Exits => &["starting", "fatal: the port is already in use"],
            Behaviour::NeverHealthy => &["starting", "error: GET /healthz answered 500"],
            _ => &["starting", "listening on :3000"],
        };
        world.print(sha, "web", printed);
        world.instances.insert(sha.clone(), instance);
        Ok(())
    }

    fn stop(&self, sha: &Sha) -> Result<()> {
        let mut world = self.world();
        world.up()?;
        world.instances.remove(sha);
        Ok(())
    }

    fn running(&self) -> Result<BTreeMap<Sha, Instance>> {
        let world = self.world();
        world.up()?;
        Ok(world
            .instances
            .iter()
            .map(|(sha, instance)| {
                let state = world.state(sha, instance);
                (sha.clone(), Instance { state, ..*instance })
            })
            .collect())
    }

    fn replace(&self, sha: &Sha, jobs: Jobs) -> Result<()> {
        let mut world = self.world();
        world.up()?;
        if jobs == Jobs::Run {
            world.jobs_run.push(sha.clone());
            let printed: &[&str] = match world.behaviour(sha) {
                Behaviour::JobFails => &["error: the column `email` already exists"],
                _ => &["migrated"],
            };
            world.print(sha, "migrate", printed);
        }
        let printed: &[&str] = match world.behaviour(sha) {
            Behaviour::WorkerCrashes => &["starting", "panic: QUEUE_URL is not set"],
            _ => &["starting", "waiting for work"],
        };
        world.print(sha, "worker", printed);
        world.in_place = Some(Applied {
            by: sha.clone(),
            started: world.now,
        });
        Ok(())
    }

    fn in_place(&self, releases: &BTreeSet<Sha>) -> Result<InPlace> {
        let world = self.world();
        world.up()?;
        let Some(applied) = &world.in_place else {
            return Ok(InPlace::default());
        };
        let age = Duration::from_secs(world.now.0.saturating_sub(applied.started.0));
        let behaviour = world.behaviour(&applied.by);
        let crashed = behaviour == Behaviour::WorkerCrashes && age >= BOOT;
        let health = if crashed || world.in_place_down {
            Health::Failing
        } else if age < BOOT || behaviour == Behaviour::WorkerHangs {
            Health::Unknown
        } else {
            Health::Passing
        };
        Ok(InPlace {
            matches: releases
                .iter()
                .filter(|sha| world.definition(sha) == world.definition(&applied.by))
                .cloned()
                .collect(),
            jobs: match world.jobs_run.last() {
                None => BTreeMap::new(),
                Some(last) => {
                    let state = if world.behaviour(last) == Behaviour::JobFails {
                        JobState::Failed
                    } else {
                        JobState::Done
                    };
                    releases
                        .iter()
                        .filter(|sha| world.definition(sha) == world.definition(last))
                        .map(|sha| (sha.clone(), state))
                        .collect()
                }
            },
            started: applied.started,
            state: if crashed {
                RunState::Exited
            } else {
                RunState::Running
            },
            health,
        })
    }

    fn logs(&self, sha: &Sha) -> Result<Vec<Log>> {
        let world = self.world();
        world.up()?;
        let services = world.logs.get(sha).into_iter().flatten();
        Ok(services
            .filter(|(service, _)| *service != BUILD)
            .map(|(service, lines)| Log {
                service: service.clone(),
                lines: lines.clone(),
            })
            .collect())
    }

    fn build_log(&self, sha: &Sha) -> Result<Vec<String>> {
        let world = self.world();
        world.up()?;
        let printed = world.logs.get(sha).and_then(|services| services.get(BUILD));
        Ok(printed.cloned().unwrap_or_default())
    }
}

impl Router for Sim {
    fn route(&self, to: &Sha) -> Result<()> {
        self.world().routed = Some(to.clone());
        Ok(())
    }

    fn routed(&self) -> Result<Option<Sha>> {
        Ok(self.world().routed.clone())
    }
}

impl Probe for Sim {
    fn health(&self, sha: &Sha) -> Health {
        let world = self.world();
        let Some(instance) = world.instances.get(sha) else {
            return Health::Unknown;
        };
        if world.state(sha, instance) == RunState::Exited {
            return Health::Failing;
        }
        let age = world.age(instance);
        if age < BOOT {
            return Health::Unknown;
        }
        match world.behaviour(sha) {
            Behaviour::NeverHealthy => Health::Failing,
            Behaviour::BreaksAfter(limit) if age >= limit => Health::Failing,
            _ => Health::Passing,
        }
    }
}

impl Ledger for Sim {
    fn verdicts(&self) -> Result<BTreeMap<Sha, Verdict>> {
        Ok(self.world().verdicts.clone())
    }

    fn record(&self, sha: &Sha, verdict: Verdict) -> Result<()> {
        let mut world = self.world();
        world.verdicts.insert(sha.clone(), verdict);
        world.history.retain(|recorded| recorded != sha);
        world.history.push(sha.clone());
        Ok(())
    }

    fn history(&self) -> Result<Vec<Sha>> {
        Ok(self.world().history.clone())
    }
}

impl Clock for Sim {
    fn now(&self) -> Time {
        self.world().now
    }

    fn sleep(&self, d: Duration) {
        let mut world = self.world();
        world.now = world.now.plus(d);
    }
}
