use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;
use std::{env, fs};

use serde::Deserialize;

use crate::contract::Failure;
use crate::host::{Proxy, Stage, run};
use crate::model::Policy;
use crate::release::validate_name;

pub const VARIABLE: &str = "FUNADE_CONFIG";
pub const DEFAULT: &str = "/etc/funade/config.json";

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub app: String,
    pub repo: PathBuf,
    pub remote: Option<String>,
    #[serde(default)]
    pub policy: Timers,
    #[serde(default = "root")]
    pub root: PathBuf,
    pub proxy: Proxy,
    pub stages: BTreeMap<String, Follows>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Follows {
    pub branch: String,
}

#[derive(Copy, Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Timers {
    pub gate_timeout: u64,
    pub soak: u64,
    pub tick: u64,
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

impl Timers {
    fn problem(&self) -> Option<String> {
        (self.tick == 0).then(|| "`policy.tick` must be at least 1".to_owned())
    }
}

fn root() -> PathBuf {
    "/var/lib/funade".into()
}

impl Config {
    pub fn file() -> PathBuf {
        env::var_os(VARIABLE).map_or_else(|| DEFAULT.into(), PathBuf::from)
    }

    pub fn load() -> Result<Config, Failure> {
        Config::read(&Config::file())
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
        validate_name("app", &config.app)
            .map_err(|error| wrong(format!("is not valid: {error}")))?;
        for stage in config.stages.keys() {
            validate_name("stage", stage)
                .map_err(|error| wrong(format!("is not valid: {error}")))?;
        }
        if let Some(problem) = config.policy.problem() {
            return Err(wrong(format!("is not valid: {problem}")));
        }
        Ok(config)
    }

    pub fn policy(&self) -> Policy {
        Policy {
            gate_timeout: Duration::from_secs(self.policy.gate_timeout),
            soak: Duration::from_secs(self.policy.soak),
            tick: Duration::from_secs(self.policy.tick),
        }
    }

    pub fn fetch_every(&self) -> Duration {
        Duration::from_secs(self.policy.fetch)
    }

    pub fn stage(&self, named: Option<&str>, branch: Option<&str>) -> Result<Stage, Failure> {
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
                let follows = |branch: &str| {
                    let mut stages = self.stages.iter().filter(|(_, s)| s.branch == branch);
                    stages.next().map(|(name, _)| name.clone())
                };
                let only = || (self.stages.len() == 1).then(|| self.stages.keys().next().cloned());
                match branch.and_then(follows).or_else(|| only()?) {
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
        Ok(stage)
    }
}

pub fn current_branch(dir: &Path) -> Option<String> {
    let branch = run("git", &["symbolic-ref", "--quiet", "--short", "HEAD"], dir).ok()?;
    Some(branch.trim().to_owned()).filter(|branch| !branch.is_empty())
}
