//! The seams between the engine and the server.
//!
//! `Runtime` and `Router` are the adapter ports: Docker and Caddy are their
//! first implementations. `Probe`, `Ledger` and `Clock` are engine code in
//! production and exist as traits so the loop can be tested against a fake
//! world.
//!
//! Every port is scoped to one stage of one app, and works on whole releases.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::rc::Rc;
use std::time::Duration;

use crate::model::{Health, InPlace, Instance, Jobs, Log, Sha, Time, Verdict};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PortError {
    /// The work itself failed, and trying again would fail the same way:
    /// a Dockerfile that does not build, a container that will not start.
    /// The release is at fault.
    Failed(String),
    /// The port could not be reached. The release is not at fault and the
    /// loop may try again.
    Unavailable(String),
}

impl fmt::Display for PortError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PortError::Failed(detail) => write!(f, "failed: {detail}"),
            PortError::Unavailable(detail) => write!(f, "unavailable: {detail}"),
        }
    }
}

impl std::error::Error for PortError {}

pub type Result<T> = std::result::Result<T, PortError>;

/// Builds and runs releases.
///
/// A release has two halves. Its routed services start beside the old copy
/// and are what `start`, `stop` and `running` are about. Its in-place
/// services cannot run twice, so a stage has one set of them, and `replace`
/// swaps that set for a release's.
///
/// The one guarantee an adapter must give: `start` never disturbs a release
/// that is already running.
pub trait Runtime {
    fn build(&self, sha: &Sha) -> Result<()>;
    fn built(&self) -> Result<BTreeSet<Sha>>;
    fn start(&self, sha: &Sha) -> Result<()>;
    /// Stop and remove a release's routed services. Its build is kept.
    fn stop(&self, sha: &Sha) -> Result<()>;
    fn running(&self) -> Result<BTreeMap<Sha, Instance>>;
    /// Make the in-place services this release's. A service the release
    /// does not change is left running.
    fn replace(&self, sha: &Sha, jobs: Jobs) -> Result<()>;
    /// The in-place services as they are, and which of `releases` they match.
    fn in_place(&self, releases: &BTreeSet<Sha>) -> Result<InPlace>;
    /// What each service of a release printed last, sorted by service. A
    /// release that was stopped or replaced still has its last lines.
    fn logs(&self, sha: &Sha) -> Result<Vec<Log>>;
    /// What building the release printed. Empty when it was never built here.
    fn build_log(&self, sha: &Sha) -> Result<Vec<String>>;
}

/// One adapter can serve several ports, as Docker does for `Runtime` and
/// `Probe`, by being shared.
impl<T: Runtime + ?Sized> Runtime for Rc<T> {
    fn build(&self, sha: &Sha) -> Result<()> {
        (**self).build(sha)
    }
    fn built(&self) -> Result<BTreeSet<Sha>> {
        (**self).built()
    }
    fn start(&self, sha: &Sha) -> Result<()> {
        (**self).start(sha)
    }
    fn stop(&self, sha: &Sha) -> Result<()> {
        (**self).stop(sha)
    }
    fn running(&self) -> Result<BTreeMap<Sha, Instance>> {
        (**self).running()
    }
    fn replace(&self, sha: &Sha, jobs: Jobs) -> Result<()> {
        (**self).replace(sha, jobs)
    }
    fn in_place(&self, releases: &BTreeSet<Sha>) -> Result<InPlace> {
        (**self).in_place(releases)
    }
    fn logs(&self, sha: &Sha) -> Result<Vec<Log>> {
        (**self).logs(sha)
    }
    fn build_log(&self, sha: &Sha) -> Result<Vec<String>> {
        (**self).build_log(sha)
    }
}

impl<T: Probe + ?Sized> Probe for Rc<T> {
    fn health(&self, sha: &Sha) -> Health {
        (**self).health(sha)
    }
}

/// Decides which release takes traffic.
pub trait Router {
    fn route(&self, to: &Sha) -> Result<()>;
    fn routed(&self) -> Result<Option<Sha>>;
}

/// The health gate. Engine code, never delegated to an adapter.
pub trait Probe {
    fn health(&self, sha: &Sha) -> Health;
}

/// Verdicts, one per release.
pub trait Ledger {
    fn verdicts(&self) -> Result<BTreeMap<Sha, Verdict>>;
    fn record(&self, sha: &Sha, verdict: Verdict) -> Result<()>;
    /// The releases that have a verdict, in the order they were last
    /// recorded, oldest first.
    fn history(&self) -> Result<Vec<Sha>>;
}

pub trait Clock {
    fn now(&self) -> Time;
    fn sleep(&self, d: Duration);
}

pub struct Ports {
    pub runtime: Box<dyn Runtime>,
    pub router: Box<dyn Router>,
    pub probe: Box<dyn Probe>,
    pub ledger: Box<dyn Ledger>,
    pub clock: Box<dyn Clock>,
}
