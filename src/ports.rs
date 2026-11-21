use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::rc::Rc;
use std::time::Duration;

use crate::model::{Health, InPlace, Instance, Jobs, Log, Sha, Time, Verdict};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PortError {
    Failed(String),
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

pub trait Runtime {
    fn build(&self, sha: &Sha) -> Result<()>;
    fn built(&self) -> Result<BTreeSet<Sha>>;
    fn start(&self, sha: &Sha) -> Result<()>;
    fn stop(&self, sha: &Sha) -> Result<()>;
    fn running(&self) -> Result<BTreeMap<Sha, Instance>>;
    fn replace(&self, sha: &Sha, jobs: Jobs) -> Result<()>;
    fn in_place(&self, releases: &BTreeSet<Sha>) -> Result<InPlace>;
    fn logs(&self, sha: &Sha) -> Result<Vec<Log>>;
    fn build_log(&self, sha: &Sha) -> Result<Vec<String>>;
}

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

pub trait Router {
    fn route(&self, to: &Sha) -> Result<()>;
    fn routed(&self) -> Result<Option<Sha>>;
}

pub trait Probe {
    fn health(&self, sha: &Sha) -> Health;
}

pub trait Ledger {
    fn verdicts(&self) -> Result<BTreeMap<Sha, Verdict>>;
    fn record(&self, sha: &Sha, verdict: Verdict) -> Result<()>;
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
