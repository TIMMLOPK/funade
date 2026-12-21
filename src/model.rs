use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::time::Duration;

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Sha(String);

impl Sha {
    pub fn new(sha: impl Into<String>) -> Self {
        Sha(sha.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn short(&self) -> &str {
        self.0.get(..12).unwrap_or(&self.0)
    }
}

impl fmt::Display for Sha {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Time(pub u64);

impl Time {
    pub fn plus(self, d: Duration) -> Time {
        Time(self.0 + d.as_secs())
    }
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Health {
    #[default]
    Unknown,
    Passing,
    Failing,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunState {
    Running,
    Exited,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Instance {
    pub started: Time,
    pub state: RunState,
    #[serde(default)]
    pub health: Health,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Jobs {
    Run,
    Skip,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum JobState {
    Running,
    Done,
    Failed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InPlace {
    pub matches: BTreeSet<Sha>,
    pub jobs: BTreeMap<Sha, JobState>,
    pub started: Time,
    pub state: RunState,
    pub health: Health,
}

impl Default for InPlace {
    fn default() -> Self {
        InPlace {
            matches: BTreeSet::new(),
            jobs: BTreeMap::new(),
            started: Time(0),
            state: RunState::Running,
            health: Health::Unknown,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Log {
    pub service: String,
    pub lines: Vec<String>,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    BuildFailed,
    StartFailed,
    HealthFailed,
    SoakFailed,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    Passed,
    Failed(Reason),
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    Live,
    Candidate,
    Previous,
    Failed,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct Policy {
    pub gate_timeout: Duration,
    pub soak: Duration,
    pub tick: Duration,
}

impl Default for Policy {
    fn default() -> Self {
        Policy {
            gate_timeout: Duration::from_secs(120),
            soak: Duration::from_secs(300),
            tick: Duration::from_secs(2),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ObservedState {
    pub built: BTreeSet<Sha>,
    pub instances: BTreeMap<Sha, Instance>,
    pub routed: Option<Sha>,
    pub verdicts: BTreeMap<Sha, Verdict>,
    pub in_place: InPlace,
}

impl ObservedState {
    pub fn verdict(&self, sha: &Sha) -> Option<Verdict> {
        self.verdicts.get(sha).copied()
    }

    pub fn passed(&self, sha: &Sha) -> bool {
        self.verdict(sha) == Some(Verdict::Passed)
    }

    pub fn failed(&self, sha: &Sha) -> bool {
        matches!(self.verdict(sha), Some(Verdict::Failed(_)))
    }

    pub fn health(&self, sha: &Sha) -> Health {
        self.instances
            .get(sha)
            .map_or(Health::Unknown, |instance| instance.health)
    }

    pub fn stand_in_for<'a>(&mut self, in_place_only: impl IntoIterator<Item = &'a Sha>) {
        for sha in in_place_only {
            let standing = self.in_place_is(sha) && self.in_place.state == RunState::Running;
            if self.instances.contains_key(sha) || self.failed(sha) || !standing {
                continue;
            }
            let services = &self.in_place;
            let stand_in = Instance {
                started: services.started,
                state: services.state,
                health: services.health,
            };
            self.instances.insert(sha.clone(), stand_in);
        }
    }

    pub fn healthy(&self, sha: &Sha) -> bool {
        self.instances
            .get(sha)
            .is_some_and(|i| i.state == RunState::Running)
            && self.health(sha) == Health::Passing
    }

    pub fn in_place_is(&self, sha: &Sha) -> bool {
        let services = &self.in_place;
        services.matches.contains(sha) && (self.passed(sha) || services.jobs.contains_key(sha))
    }

    pub fn in_place_ready(&self, sha: &Sha) -> bool {
        let services = &self.in_place;
        self.in_place_is(sha)
            && services.state == RunState::Running
            && services.health == Health::Passing
            && (self.passed(sha) || services.jobs.get(sha) == Some(&JobState::Done))
    }

    pub fn changed_in_place(&self, sha: &Sha) -> bool {
        let services = &self.in_place;
        self.in_place_is(sha)
            && !services.matches.iter().any(|other| {
                other != sha && self.passed(other) && services.jobs.contains_key(other)
            })
    }

    pub fn role(&self, sha: &Sha) -> Option<Role> {
        if self.routed.as_ref() == Some(sha) {
            return Some(Role::Live);
        }
        self.instances.get(sha)?;
        Some(match self.verdict(sha) {
            None => Role::Candidate,
            Some(Verdict::Passed) => Role::Previous,
            Some(Verdict::Failed(_)) => Role::Failed,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    Build(Sha),
    Replace(Sha, Jobs),
    Start(Sha),
    Admit(Sha),
    Confirm(Sha),
    Reject(Sha, Reason),
    Retire(Sha),
    Evict(Sha),
    Nothing,
}

impl Action {
    pub fn release(&self) -> Option<&Sha> {
        match self {
            Action::Build(sha)
            | Action::Replace(sha, _)
            | Action::Start(sha)
            | Action::Admit(sha)
            | Action::Confirm(sha)
            | Action::Reject(sha, _)
            | Action::Retire(sha)
            | Action::Evict(sha) => Some(sha),
            Action::Nothing => None,
        }
    }

    pub fn verb(&self) -> &'static str {
        match self {
            Action::Build(_) => "build",
            Action::Replace(..) => "replace",
            Action::Start(_) => "start",
            Action::Admit(_) => "admit",
            Action::Confirm(_) => "confirm",
            Action::Reject(..) => "reject",
            Action::Retire(_) => "retire",
            Action::Evict(_) => "evict",
            Action::Nothing => "nothing",
        }
    }
}
