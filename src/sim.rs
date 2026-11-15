//! A fake server: every port, backed by one scripted world and a fake clock.
//!
//! The reconciler tests run against it, and the agent scenarios will too.

use std::cell::{RefCell, RefMut};
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use std::time::Duration;

use crate::model::{Health, Instance, RunState, Sha, Time, Verdict};
use crate::ports::{Clock, Ledger, PortError, Ports, Probe, Result, Router, Runtime};

/// How long a release takes to answer its first health check.
pub const BOOT: Duration = Duration::from_secs(5);

/// How a release behaves once it is asked to run.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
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
}

#[derive(Clone, Debug)]
pub struct World {
    pub now: Time,
    /// Releases not listed here are `Healthy`.
    pub behaviours: BTreeMap<Sha, Behaviour>,
    pub built: BTreeSet<Sha>,
    pub instances: BTreeMap<Sha, Instance>,
    pub routed: Option<Sha>,
    pub verdicts: BTreeMap<Sha, Verdict>,
    /// When set, every runtime call fails as unreachable.
    pub runtime_down: bool,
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
            runtime_down: false,
        })))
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
            return Err(PortError::Failed("the build exited with status 1".into()));
        }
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
        self.world().verdicts.insert(sha.clone(), verdict);
        Ok(())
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
