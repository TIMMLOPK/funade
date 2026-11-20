//! The one file that tells Funade about this server.
//!
//! ```json
//! {
//!   "app": "shop",
//!   "repo": "/srv/git/shop.git",
//!   "remote": "origin",
//!   "proxy": {"dir": "/etc/funade/proxy", "container": "funade-caddy"},
//!   "stages": {"prod": {"branch": "main"}}
//! }
//! ```
//!
//! `remote` is optional: without it, commits arrive by `git push` to `repo`.
//! An optional `policy` sets the timers, in seconds; the defaults are
//! `{"gate_timeout": 120, "soak": 300, "tick": 2, "fetch": 60}`.
//!
//! It is read from the path in `FUNADE_CONFIG`, or from
//! `/etc/funade/config.json`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;
use std::{env, fs};

use serde::Deserialize;

use crate::contract::Failure;
use crate::host::{Proxy, Stage, run};
use crate::model::Policy;

pub const VARIABLE: &str = "FUNADE_CONFIG";
pub const DEFAULT: &str = "/etc/funade/config.json";

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub app: String,
    /// A git repository on this server that has the commits to deploy.
    pub repo: PathBuf,
    /// The git remote of `repo` to fetch each stage's branch from.
    pub remote: Option<String>,
    #[serde(default)]
    pub policy: Timers,
    /// Where releases, verdicts and logs are kept, in a folder per stage.
    #[serde(default = "root")]
    pub root: PathBuf,
    pub proxy: Proxy,
    pub stages: BTreeMap<String, Follows>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Follows {
    /// The branch whose head this stage deploys.
    pub branch: String,
}

/// The engine's timers, in seconds.
#[derive(Copy, Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Timers {
    pub gate_timeout: u64,
    pub soak: u64,
    pub tick: u64,
    /// How often the daemon fetches from the remote.
    pub fetch: u64,
}

impl Default for Timers {
    fn default() -> Self {
        let policy = Policy::default();
        Timers {
            gate_timeout: policy.gate_timeout.as_secs(),
            soak: policy.soak.as_secs(),
            tick: policy.tick.as_secs(),
            fetch: 60,
        }
    }
}

fn root() -> PathBuf {
    "/var/lib/funade".into()
}

impl Config {
    pub fn load() -> Result<Config, Failure> {
        let file = env::var_os(VARIABLE).map(PathBuf::from);
        Config::read(&file.unwrap_or_else(|| DEFAULT.into()))
    }

    pub fn read(file: &Path) -> Result<Config, Failure> {
        let wrong = |what: String| {
            Failure::not_configured(format!("the config file {} {what}", file.display()))
        };
        let text = fs::read_to_string(file).map_err(|e| wrong(format!("cannot be read: {e}")))?;
        let config: Config =
            serde_json::from_str(&text).map_err(|e| wrong(format!("is not valid: {e}")))?;
        if config.stages.is_empty() {
            return Err(wrong("names no stages".into()));
        }
        Ok(config)
    }

    pub fn policy(&self) -> Policy {
        Policy {
            gate_timeout: Duration::from_secs(self.policy.gate_timeout),
            soak: Duration::from_secs(self.policy.soak),
            // A loop that never sleeps would spin.
            tick: Duration::from_secs(self.policy.tick.max(1)),
        }
    }

    pub fn fetch_every(&self) -> Duration {
        Duration::from_secs(self.policy.fetch)
    }

    /// The stage a command is about: the one named, the one that follows the
    /// branch checked out in `dir`, or the only one there is.
    pub fn stage(&self, named: Option<&str>, dir: &Path) -> Result<Stage, Failure> {
        let known = || self.stages.keys().cloned().collect::<Vec<_>>().join(", ");
        let name = match named {
            Some(name) if self.stages.contains_key(name) => name.to_owned(),
            Some(name) => {
                return Err(Failure::refused(format!(
                    "there is no stage `{name}`; the stages are: {}",
                    known()
                )));
            }
            None => {
                let branch = run("git", &["rev-parse", "--abbrev-ref", "HEAD"], dir).ok();
                let follows = |branch: &str| {
                    let mut stages = self.stages.iter().filter(|(_, s)| s.branch == branch);
                    stages.next().map(|(name, _)| name.clone())
                };
                let only = || (self.stages.len() == 1).then(|| self.stages.keys().next().cloned());
                match branch.and_then(|b| follows(b.trim())).or_else(|| only()?) {
                    Some(name) => name,
                    None => {
                        return Err(Failure::refused(format!(
                            "say which stage with --stage; the stages are: {}",
                            known()
                        )));
                    }
                }
            }
        };
        let stage = Stage {
            root: self.root.join(&self.app).join(&name),
            app: self.app.clone(),
            repo: self.repo.clone(),
            branch: self.stages[&name].branch.clone(),
            remote: self.remote.clone(),
            proxy: self.proxy.clone(),
            stage: name,
        };
        // Names end up in container and network names; find out now.
        stage.target(&crate::model::Sha::new("0"))?;
        Ok(stage)
    }
}
