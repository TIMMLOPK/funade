use std::cell::{RefCell, RefMut};
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::model::{Health, InPlace, Instance, JobState, Jobs, Log, RunState, Sha, Time, Verdict};
use crate::ports::{Clock, Ledger, PortError, Ports, Releases, Result, Router, Runtime};

pub const BOOT: Duration = Duration::from_secs(5);

const BUILD: &str = "build";

#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Behaviour {
    Healthy,
    NeverHealthy,
    Exits,
    BreaksAfter(Duration),
    BuildFails,
    StartFails,
    WorkerCrashes,
    WorkerHangs,
    JobFails,
    RouteFails,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Applied {
    pub by: Sha,
    pub started: Time,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct World {
    pub now: Time,
    pub behaviours: BTreeMap<Sha, Behaviour>,
    pub built: BTreeSet<Sha>,
    pub instances: BTreeMap<Sha, Instance>,
    pub routed: Option<Sha>,
    pub verdicts: BTreeMap<Sha, Verdict>,
    pub history: Vec<Sha>,
    pub logs: BTreeMap<Sha, BTreeMap<String, Vec<String>>>,
    pub says: BTreeMap<Sha, BTreeMap<String, Vec<String>>>,
    pub runtime_down: bool,
    pub in_place: Option<Applied>,
    pub same_in_place: BTreeSet<Sha>,
    pub in_place_down: bool,
    pub jobs_run: Vec<Sha>,
    #[serde(default)]
    pub in_place_only: BTreeSet<Sha>,
    #[serde(default)]
    pub router_down: bool,
}

impl World {
    fn behaviour(&self, sha: &Sha) -> Behaviour {
        self.behaviours
            .get(sha)
            .copied()
            .unwrap_or(Behaviour::Healthy)
    }

    fn state(&self, sha: &Sha, instance: &Instance, now: Time) -> RunState {
        let exits = self.behaviour(sha) == Behaviour::Exits && age(instance, now) >= BOOT;
        if exits {
            RunState::Exited
        } else {
            instance.state
        }
    }

    fn health(&self, sha: &Sha, instance: &Instance, now: Time) -> Health {
        if self.state(sha, instance, now) == RunState::Exited {
            return Health::Failing;
        }
        let age = age(instance, now);
        if age < BOOT {
            return Health::Unknown;
        }
        match self.behaviour(sha) {
            Behaviour::NeverHealthy => Health::Failing,
            Behaviour::BreaksAfter(limit) if age >= limit => Health::Failing,
            _ => Health::Passing,
        }
    }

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
            in_place_only: BTreeSet::new(),
            router_down: false,
        })))
    }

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
            releases: Box::new(self.clone()),
            runtime: Box::new(self.clone()),
            router: Box::new(self.clone()),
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

impl Releases for Sim {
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

    fn build_log(&self, sha: &Sha) -> Result<Vec<String>> {
        let world = self.world();
        world.up()?;
        let build_lines = world.logs.get(sha).and_then(|services| services.get(BUILD));
        Ok(build_lines.cloned().unwrap_or_default())
    }

    fn in_place_only(&self, shas: &BTreeSet<Sha>) -> Result<BTreeSet<Sha>> {
        let world = self.world();
        world.up()?;
        Ok(shas.intersection(&world.in_place_only).cloned().collect())
    }
}

impl Runtime for Sim {
    fn start(&self, sha: &Sha) -> Result<()> {
        let mut world = self.world();
        world.up()?;
        if world.in_place_only.contains(sha) {
            return Ok(());
        }
        if world.behaviour(sha) == Behaviour::StartFails {
            return Err(PortError::Failed(
                "the container could not be created".into(),
            ));
        }
        let instance = Instance {
            started: world.now,
            state: RunState::Running,
            health: Health::Unknown,
        };
        let lines: &[&str] = match world.behaviour(sha) {
            Behaviour::Exits => &["starting", "fatal: the port is already in use"],
            Behaviour::NeverHealthy => &["starting", "error: GET /healthz answered 500"],
            _ => &["starting", "listening on :3000"],
        };
        world.print(sha, "web", lines);
        world.instances.insert(sha.clone(), instance);
        Ok(())
    }

    fn stop(&self, sha: &Sha) -> Result<()> {
        let mut world = self.world();
        world.up()?;
        world.instances.remove(sha);
        Ok(())
    }

    fn running(&self, now: Time) -> Result<BTreeMap<Sha, Instance>> {
        let world = self.world();
        world.up()?;
        Ok(world
            .instances
            .iter()
            .map(|(sha, instance)| {
                let observed = Instance {
                    started: instance.started,
                    state: world.state(sha, instance, now),
                    health: world.health(sha, instance, now),
                };
                (sha.clone(), observed)
            })
            .collect())
    }

    fn replace(&self, sha: &Sha, jobs: Jobs) -> Result<()> {
        let mut world = self.world();
        world.up()?;
        if jobs == Jobs::Run {
            world.jobs_run.push(sha.clone());
            let lines: &[&str] = match world.behaviour(sha) {
                Behaviour::JobFails => &["error: the column `email` already exists"],
                _ => &["migrated"],
            };
            world.print(sha, "migrate", lines);
        }
        let lines: &[&str] = match world.behaviour(sha) {
            Behaviour::WorkerCrashes => &["starting", "panic: QUEUE_URL is not set"],
            _ => &["starting", "waiting for work"],
        };
        world.print(sha, "worker", lines);
        world.in_place = Some(Applied {
            by: sha.clone(),
            started: world.now,
        });
        Ok(())
    }

    fn in_place(&self, releases: &BTreeSet<Sha>, now: Time) -> Result<InPlace> {
        let world = self.world();
        world.up()?;
        let Some(applied) = &world.in_place else {
            return Ok(InPlace::default());
        };
        let age = Duration::from_secs(now.0.saturating_sub(applied.started.0));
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
}

impl Router for Sim {
    fn route(&self, to: &Sha) -> Result<()> {
        let mut world = self.world();
        if world.router_down {
            return Err(PortError::Unavailable("the proxy is down".into()));
        }
        if world.behaviour(to) == Behaviour::RouteFails {
            return Err(PortError::Failed("the proxy refused the new config".into()));
        }
        world.routed = Some(to.clone());
        Ok(())
    }

    fn routed(&self) -> Result<Option<Sha>> {
        Ok(self.world().routed.clone())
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

fn age(instance: &Instance, now: Time) -> Duration {
    Duration::from_secs(now.0.saturating_sub(instance.started.0))
}
