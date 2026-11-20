//! The words the engine thinks in. Nothing here names a runtime or a proxy.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::time::Duration;

use serde::{Deserialize, Serialize};

/// A git commit. One commit is one release of the whole app.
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

    /// The first twelve characters: enough to tell releases apart, and short
    /// enough to fit in a container name.
    pub fn short(&self) -> &str {
        self.0.get(..12).unwrap_or(&self.0)
    }
}

impl fmt::Display for Sha {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Seconds since the Unix epoch.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Time(pub u64);

impl Time {
    pub fn plus(self, d: Duration) -> Time {
        Time(self.0 + d.as_secs())
    }
}

/// What the engine's own probe says about a release.
///
/// `Failing` is a confirmed failure: the probe debounces, so one dropped
/// request is `Unknown`, not `Failing`.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Health {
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

/// A release the runtime knows about, running or crashed.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Instance {
    pub started: Time,
    pub state: RunState,
}

/// Whether a release's jobs, such as migrations, run when its in-place
/// services are put in.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Jobs {
    /// A release that has not passed yet: its jobs are part of the rollout.
    Run,
    /// A release that passed before: an old migration must not run against
    /// a newer schema.
    Skip,
}

/// How far a release's jobs have got.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum JobState {
    Running,
    Done,
    Failed,
}

/// The services of a stage that cannot run twice: workers, databases, jobs.
/// There is one set per stage, replaced in place.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InPlace {
    /// The releases, of those asked about, that would leave these services
    /// exactly as they are. Several match when a deploy did not touch them.
    pub matches: BTreeSet<Sha>,
    /// The releases, of those asked about, whose jobs are the ones that ran
    /// last, and how they ended. A release with no jobs is always `Done`.
    pub jobs: BTreeMap<Sha, JobState>,
    /// When the youngest of them started.
    pub started: Time,
    /// `Exited` when a long-running one has stopped or is in a restart loop.
    pub state: RunState,
    pub health: Health,
}

impl Default for InPlace {
    /// A stage with no in-place services yet.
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

/// What one service of a release printed, oldest line first.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Log {
    pub service: String,
    pub lines: Vec<String>,
}

/// Why a release failed.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    /// The build did not produce a release.
    BuildFailed,
    /// It could not be started, or it exited before it was healthy.
    StartFailed,
    /// It never passed its health check, so it never took traffic.
    HealthFailed,
    /// It broke after taking traffic, inside the soak window.
    SoakFailed,
}

/// The one piece of memory the engine keeps per release.
///
/// A release with no verdict is still being decided. A failed release is
/// never retried, started or routed to again.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    Passed,
    Failed(Reason),
}

/// A release's part in a rollout. Roles are derived from where traffic goes
/// and from verdicts; they are never stored.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    /// Takes traffic.
    Live,
    /// Started, not yet trusted with traffic.
    Candidate,
    /// Passed earlier and is kept running as the fallback.
    Previous,
    /// Failed and waiting to be removed.
    Failed,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct Policy {
    /// How long a candidate has to pass its health check.
    pub gate_timeout: Duration,
    /// How long the previous release stays up after traffic moves.
    pub soak: Duration,
    /// How long the loop sleeps when there is nothing to do.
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

/// Everything the engine observed in one look at the server.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Seen {
    /// Releases that are built and ready to start.
    pub built: BTreeSet<Sha>,
    pub instances: BTreeMap<Sha, Instance>,
    pub health: BTreeMap<Sha, Health>,
    /// The release traffic goes to.
    pub routed: Option<Sha>,
    pub verdicts: BTreeMap<Sha, Verdict>,
    pub in_place: InPlace,
}

impl Seen {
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
        self.health.get(sha).copied().unwrap_or(Health::Unknown)
    }

    /// Running and passing its health check right now.
    pub fn healthy(&self, sha: &Sha) -> bool {
        self.instances
            .get(sha)
            .is_some_and(|i| i.state == RunState::Running)
            && self.health(sha) == Health::Passing
    }

    /// The in-place services are this release's. For a release that has not
    /// passed, that includes its jobs having been started; a release that
    /// passed before never runs its jobs again.
    pub fn in_place_is(&self, sha: &Sha) -> bool {
        let services = &self.in_place;
        services.matches.contains(sha) && (self.passed(sha) || services.jobs.contains_key(sha))
    }

    /// The in-place services are this release's, and they are working.
    pub fn in_place_ready(&self, sha: &Sha) -> bool {
        let services = &self.in_place;
        self.in_place_is(sha)
            && services.state == RunState::Running
            && services.health == Health::Passing
            && (self.passed(sha) || services.jobs.get(sha) == Some(&JobState::Done))
    }

    /// This release is the one that changed the in-place services: they are
    /// its own, and no release that passed would leave them, jobs included,
    /// exactly as they are. Only then is it to blame when they fail.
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

/// One step toward what git wants.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    /// Build the release.
    Build(Sha),
    /// Replace the in-place services with this release's.
    Replace(Sha, Jobs),
    /// Start the release's routed services beside whatever is running. They
    /// take no traffic yet.
    Start(Sha),
    /// Send traffic to the release.
    Admit(Sha),
    /// Record that the release survived its soak window.
    Confirm(Sha),
    /// Record that the release failed. Traffic and containers are untouched.
    Reject(Sha, Reason),
    /// Stop a release that is no longer needed. It stays available to roll back to.
    Retire(Sha),
    /// Stop a failed release.
    Evict(Sha),
    Nothing,
}

impl Action {
    /// The release the step is about.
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
