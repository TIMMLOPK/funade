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
use std::time::Duration;

use crate::model::{Health, Instance, Sha, Time, Verdict};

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
/// The one guarantee an adapter must give: `start` never disturbs a release
/// that is already running.
pub trait Runtime {
    fn build(&self, sha: &Sha) -> Result<()>;
    fn built(&self) -> Result<BTreeSet<Sha>>;
    fn start(&self, sha: &Sha) -> Result<()>;
    /// Stop and remove a release's instances. Its build is kept.
    fn stop(&self, sha: &Sha) -> Result<()>;
    fn running(&self) -> Result<BTreeMap<Sha, Instance>>;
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
