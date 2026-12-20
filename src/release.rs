use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use serde::{Deserialize, Serialize};

use crate::model::Sha;

pub fn validate_name(kind: &str, name: &str) -> Result<(), CompileError> {
    let starts_well = name.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit());
    let only_allowed = name
        .chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    if starts_well && only_allowed {
        return Ok(());
    }
    Err(CompileError::Malformed(format!(
        "the {kind} name `{name}` must be lowercase letters, digits and hyphens"
    )))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    app: String,
    stage: String,
    sha: Sha,
}

impl Target {
    pub fn new(app: &str, stage: &str, sha: Sha) -> Result<Self, CompileError> {
        validate_name("app", app)?;
        validate_name("stage", stage)?;
        Ok(Target {
            app: app.into(),
            stage: stage.into(),
            sha,
        })
    }

    pub fn app(&self) -> &str {
        &self.app
    }

    pub fn stage(&self) -> &str {
        &self.stage
    }

    pub fn sha(&self) -> &Sha {
        &self.sha
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Rollout {
    Beside,
    InPlace,
    Job,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServiceFact {
    pub name: String,
    pub ports: Vec<u16>,
    pub runs_to_completion: bool,
    pub single_copy: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Service {
    pub name: String,
    pub rollout: Rollout,
    pub port: Option<u16>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    pub target: Target,
    pub services: Vec<Service>,
}

impl Release {
    pub fn routed(&self) -> impl Iterator<Item = &Service> {
        self.services
            .iter()
            .filter(|s| s.rollout == Rollout::Beside)
    }

    pub fn in_place(&self) -> impl Iterator<Item = &Service> {
        self.services
            .iter()
            .filter(|s| s.rollout != Rollout::Beside)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct File {
    pub path: String,
    pub contents: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Emitted {
    pub files: Vec<File>,
    pub by_hand: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Endpoint {
    pub host: String,
    pub port: u16,
}

impl fmt::Display for Endpoint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.host, self.port)
    }
}

pub trait RuntimeCompiler {
    type Spec;

    fn inspect(&self, spec: &Self::Spec) -> Result<Vec<ServiceFact>, CompileError>;
    fn emit(&self, spec: &Self::Spec, release: &Release) -> Result<Emitted, CompileError>;
    fn endpoint(&self, target: &Target, service: &str, port: u16) -> Endpoint;
    fn variables(&self, spec: &Self::Spec) -> Vec<String>;
}

pub trait RouterCompiler {
    type Spec;

    fn routed_services(&self, spec: &Self::Spec) -> Result<BTreeSet<String>, CompileError>;
    fn emit(
        &self,
        spec: &Self::Spec,
        endpoints: &BTreeMap<String, Endpoint>,
    ) -> Result<Emitted, CompileError>;
}

pub fn classify(
    target: Target,
    facts: Vec<ServiceFact>,
    routed: &BTreeSet<String>,
) -> Result<Release, CompileError> {
    let known: BTreeMap<&str, &ServiceFact> = facts.iter().map(|f| (f.name.as_str(), f)).collect();
    for name in routed {
        let Some(fact) = known.get(name.as_str()) else {
            return Err(CompileError::UnknownService(name.clone()));
        };
        if let Some(problem) = routing_problem(fact) {
            return Err(CompileError::NotRoutable {
                service: name.clone(),
                problem,
            });
        }
    }
    let mut services: Vec<Service> = facts
        .iter()
        .map(|fact| {
            let is_routed = routed.contains(&fact.name);
            Service {
                name: fact.name.clone(),
                rollout: if is_routed {
                    Rollout::Beside
                } else if fact.runs_to_completion {
                    Rollout::Job
                } else {
                    Rollout::InPlace
                },
                port: fact.ports.first().copied().filter(|_| is_routed),
            }
        })
        .collect();
    services.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(Release { target, services })
}

fn routing_problem(fact: &ServiceFact) -> Option<String> {
    if fact.runs_to_completion {
        return Some("other services wait for it to finish, so it is a job".into());
    }
    if fact.ports.is_empty() {
        return Some("it declares no port to send traffic to".into());
    }
    fact.single_copy.clone()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CompileError {
    UnknownService(String),
    NotRoutable { service: String, problem: String },
    Unsupported(String),
    Malformed(String),
}

impl fmt::Display for CompileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CompileError::UnknownService(service) => write!(
                f,
                "traffic is routed to `{service}`, but the app has no such service"
            ),
            CompileError::NotRoutable { service, problem } => {
                write!(f, "traffic is routed to `{service}`, but {problem}")
            }
            CompileError::Unsupported(what) => write!(f, "not supported yet: {what}"),
            CompileError::Malformed(what) => f.write_str(what),
        }
    }
}

impl std::error::Error for CompileError {}
