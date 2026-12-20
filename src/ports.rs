use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::Path;
use std::time::Duration;

use crate::model::{InPlace, Instance, Jobs, Log, Sha, Time, Verdict};
use crate::release::Target;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PortError {
    Failed(String),
    Unavailable(String),
}

impl PortError {
    pub fn combine(self, context: &str, second: PortError) -> PortError {
        let detail = format!("{self}; {context}: {second}");
        match self {
            PortError::Failed(_) => PortError::Failed(detail),
            PortError::Unavailable(_) => PortError::Unavailable(detail),
        }
    }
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

pub trait Releases {
    fn build(&self, sha: &Sha) -> Result<()>;
    fn built(&self) -> Result<BTreeSet<Sha>>;
    fn build_log(&self, sha: &Sha) -> Result<Vec<String>>;
    fn in_place_only(&self, shas: &BTreeSet<Sha>) -> Result<BTreeSet<Sha>>;
}

pub trait Runtime {
    fn start(&self, sha: &Sha) -> Result<()>;
    fn stop(&self, sha: &Sha) -> Result<()>;
    fn running(&self, now: Time) -> Result<BTreeMap<Sha, Instance>>;
    fn replace(&self, sha: &Sha, jobs: Jobs) -> Result<()>;
    fn in_place(&self, releases: &BTreeSet<Sha>, now: Time) -> Result<InPlace>;
    fn logs(&self, sha: &Sha) -> Result<Vec<Log>>;
}

pub trait Router {
    fn route(&self, to: &Sha) -> Result<()>;
    fn routed(&self) -> Result<Option<Sha>>;
}

pub trait Builder {
    fn build(&self, target: &Target, folder: &Path, transcript: &mut String) -> Result<()>;
}

pub trait LogArchive {
    fn save(&self, sha: &Sha, log: &Log) -> Result<()>;
    fn saved(&self, sha: &Sha) -> Result<Vec<Log>>;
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
    pub releases: Box<dyn Releases>,
    pub runtime: Box<dyn Runtime>,
    pub router: Box<dyn Router>,
    pub ledger: Box<dyn Ledger>,
    pub clock: Box<dyn Clock>,
}
