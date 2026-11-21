use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use crate::model::Sha;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    app: String,
    stage: String,
    sha: Sha,
}

impl Target {
    pub fn new(app: &str, stage: &str, sha: Sha) -> Result<Self, CompileError> {
        for (what, name) in [("app", app), ("stage", stage)] {
            let ok = name.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
                && name
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
            if !ok {
                return Err(CompileError::Malformed(format!(
                    "the {what} name `{name}` must be lowercase letters, digits and hyphens"
                )));
            }
        }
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

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Rollout {
    Beside,
    InPlace,
    Job,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Facts {
    pub name: String,
    pub ports: Vec<u16>,
    pub keeps_data: bool,
    pub runs_to_completion: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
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

pub fn classify(
    target: Target,
    facts: Vec<Facts>,
    routed: &BTreeSet<String>,
) -> Result<Release, CompileError> {
    let known: BTreeMap<&str, &Facts> = facts.iter().map(|f| (f.name.as_str(), f)).collect();
    for name in routed {
        let Some(facts) = known.get(name.as_str()) else {
            return Err(CompileError::UnknownService(name.clone()));
        };
        let problem = if facts.runs_to_completion {
            "other services wait for it to finish, so it is a job and not a server"
        } else if facts.ports.is_empty() {
            "it declares no port to send traffic to"
        } else if facts.keeps_data {
            "it has a volume, so two copies cannot run side by side"
        } else {
            continue;
        };
        return Err(CompileError::NotRoutable {
            service: name.clone(),
            problem,
        });
    }
    if routed.is_empty() {
        return Err(CompileError::Unsupported(
            "an app where nothing takes traffic; the Caddyfile must import \
             `funade/<service>.caddy` for at least one service"
                .into(),
        ));
    }
    let mut services: Vec<Service> = facts
        .iter()
        .map(|facts| {
            let is_routed = routed.contains(&facts.name);
            Service {
                name: facts.name.clone(),
                rollout: if is_routed {
                    Rollout::Beside
                } else if facts.runs_to_completion {
                    Rollout::Job
                } else {
                    Rollout::InPlace
                },
                port: facts.ports.first().copied().filter(|_| is_routed),
            }
        })
        .collect();
    services.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(Release { target, services })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CompileError {
    UnknownService(String),
    NotRoutable {
        service: String,
        problem: &'static str,
    },
    Unsupported(String),
    Malformed(String),
}

impl fmt::Display for CompileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CompileError::UnknownService(service) => write!(
                f,
                "the Caddyfile routes to `{service}`, but the Compose file has no such service"
            ),
            CompileError::NotRoutable { service, problem } => {
                write!(f, "the Caddyfile routes to `{service}`, but {problem}")
            }
            CompileError::Unsupported(what) => write!(f, "not supported yet: {what}"),
            CompileError::Malformed(what) => f.write_str(what),
        }
    }
}

impl std::error::Error for CompileError {}
