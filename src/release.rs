//! A release, described without naming a runtime or a proxy.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use crate::model::Sha;

/// Where a release goes: one stage of one app, at one commit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    app: String,
    stage: String,
    sha: Sha,
}

impl Target {
    /// App and stage names end up in container, network and volume names, so
    /// they are limited to what all of those accept.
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

/// How a new version of a service takes over from the old one.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Rollout {
    /// The new copy starts beside the old one and takes traffic once healthy.
    Beside,
    /// The old copy is replaced. Left alone when nothing about it changed.
    InPlace,
    /// Runs to completion each time a new release goes in: a migration.
    /// Skipped when a release that already passed is put back.
    Job,
}

/// What a runtime adapter reports about a service, before any decision.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Facts {
    pub name: String,
    /// The ports it listens on, in the order the file declares them.
    pub ports: Vec<u16>,
    /// Whether it keeps data that a second copy would share.
    pub keeps_data: bool,
    /// Whether another service waits for it to finish before starting.
    pub runs_to_completion: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Service {
    pub name: String,
    pub rollout: Rollout,
    /// The port the proxy sends traffic to. Set exactly when routed.
    pub port: Option<u16>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    pub target: Target,
    /// Sorted by name.
    pub services: Vec<Service>,
}

impl Release {
    /// The services that start beside the old copy and take traffic.
    pub fn routed(&self) -> impl Iterator<Item = &Service> {
        self.services
            .iter()
            .filter(|s| s.rollout == Rollout::Beside)
    }

    /// The services a stage has one set of: replaced in place, jobs included.
    pub fn in_place(&self) -> impl Iterator<Item = &Service> {
        self.services
            .iter()
            .filter(|s| s.rollout != Rollout::Beside)
    }
}

/// One file of a release folder.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct File {
    /// Relative to the release folder.
    pub path: String,
    pub contents: String,
}

/// What an adapter adds to a release folder.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Emitted {
    pub files: Vec<File>,
    /// The commands that do by hand what Funade would do with these files.
    pub by_hand: Vec<String>,
}

/// Decide each service's rollout.
///
/// A service rolls out beside its old copy exactly when the proxy routes to
/// it. Everything else is replaced in place: a worker would process work
/// twice, a database cannot share its files, and a service other services
/// call by name would be reachable before it is healthy. A service that
/// others wait on to finish is a job.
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

/// The repository's files cannot be turned into a release.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CompileError {
    /// The proxy config routes to a service the app does not have.
    UnknownService(String),
    /// The proxy config routes to a service that cannot take traffic safely.
    NotRoutable {
        service: String,
        problem: &'static str,
    },
    /// Valid, but outside what this version handles.
    Unsupported(String),
    /// Not the shape the tool's own output should have.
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
