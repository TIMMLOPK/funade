use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde::de::IgnoredAny;
use serde_json::Value;

use crate::host::process::{self, Output, Transcript};
use crate::model::Time;
use crate::ports::{PortError, Result};

const DAEMON_DOWN: [&str; 3] = [
    "Cannot connect to the Docker daemon",
    "Is the docker daemon running",
    "error during connect",
];

const MISSING_OBJECT: [&str; 4] = [
    "No such object",
    "No such container",
    "No such network",
    "not found",
];

pub fn classify(detail: String, stderr: &str) -> PortError {
    if DAEMON_DOWN.iter().any(|sign| stderr.contains(sign)) {
        PortError::Unavailable(detail)
    } else {
        PortError::Failed(detail)
    }
}

#[derive(Clone, Debug)]
pub struct DockerClient {
    workdir: PathBuf,
    env_file: PathBuf,
}

impl DockerClient {
    pub fn new(workdir: PathBuf, env_file: PathBuf) -> Self {
        DockerClient { workdir, env_file }
    }

    pub fn workdir(&self) -> &Path {
        &self.workdir
    }

    pub fn docker(&self, args: &[&str], dir: &Path) -> Result<String> {
        let output = process::output("docker", args, dir)?;
        stdout_of(output)
    }

    pub fn compose(&self, project: &str, dir: &Path, args: &[&str]) -> Result<String> {
        let line = self.compose_args(project, args);
        let line: Vec<&str> = line.iter().map(String::as_str).collect();
        self.docker(&line, dir)
    }

    pub fn compose_transcript(
        &self,
        project: &str,
        dir: &Path,
        args: &[&str],
        transcript: &mut String,
    ) -> Result<()> {
        let line = self.compose_args(project, args);
        let line: Vec<&str> = line.iter().map(String::as_str).collect();
        let ran = process::transcript("docker", &line, dir)?;
        transcript.push_str(&ran.text);
        exit_of(ran)
    }

    pub fn compose_config(&self, project: &str, dir: &Path) -> Result<Value> {
        let args = ["config", "--no-interpolate", "--format", "json"];
        let stdout = self.compose(project, dir, &args)?;
        serde_json::from_str(&stdout).map_err(|error| {
            PortError::Failed(format!("Compose did not print valid JSON: {error}"))
        })
    }

    pub fn config_hashes(&self, project: &str, dir: &Path, file: &str) -> Result<Hashes> {
        let stdout = self.compose(project, dir, &["-f", file, "config", "--hash", "*"])?;
        Ok(stdout
            .lines()
            .filter_map(|line| line.split_once(' '))
            .map(|(service, hash)| (service.to_owned(), hash.trim().to_owned()))
            .collect())
    }

    pub fn container_ids(&self, labels: &[(&str, &str)]) -> Result<Vec<String>> {
        let filters: Vec<String> = labels
            .iter()
            .map(|(label, value)| format!("label={label}={value}"))
            .collect();
        let mut args = vec!["ps", "-aq"];
        for filter in &filters {
            args.extend(["--filter", filter]);
        }
        let stdout = self.docker(&args, &self.workdir)?;
        Ok(stdout.split_whitespace().map(str::to_owned).collect())
    }

    pub fn inspect(&self, container_ids: &[String]) -> Result<Vec<InspectedContainer>> {
        if container_ids.is_empty() {
            return Ok(Vec::new());
        }
        let mut args = vec!["inspect", "--type", "container"];
        args.extend(container_ids.iter().map(String::as_str));
        let output = process::output("docker", &args, &self.workdir)?;
        if !output.exit_ok && !only_vanished(&output.stderr) {
            return Err(classify(output.detail(), &output.stderr));
        }
        serde_json::from_str(&output.stdout).map_err(|error| {
            PortError::Failed(format!(
                "`docker inspect` printed an unexpected shape: {error}"
            ))
        })
    }

    pub fn logs(&self, container: &str, lines: &str) -> Result<Vec<String>> {
        let args = ["logs", "--tail", lines, container];
        let ran = process::transcript("docker", &args, &self.workdir)?;
        let text = ran.text.clone();
        exit_of(ran)?;
        Ok(text.lines().map(str::to_owned).collect())
    }

    pub fn ensure_network(&self, name: &str) -> Result<()> {
        let inspected = process::output("docker", &["network", "inspect", name], &self.workdir)?;
        if inspected.exit_ok {
            return Ok(());
        }
        if !only_vanished(&inspected.stderr) {
            return Err(classify(inspected.detail(), &inspected.stderr));
        }
        self.docker(&["network", "create", name], &self.workdir)
            .map(drop)
    }

    fn compose_args(&self, project: &str, args: &[&str]) -> Vec<String> {
        let mut line = vec!["compose".to_owned(), "-p".to_owned(), project.to_owned()];
        if self.env_file.is_file() {
            line.push("--env-file".into());
            line.push(self.env_file.to_string_lossy().into_owned());
        }
        line.extend(args.iter().map(|arg| (*arg).to_owned()));
        line
    }
}

pub type Hashes = BTreeMap<String, String>;

fn stdout_of(output: Output) -> Result<String> {
    if output.exit_ok {
        return Ok(output.stdout);
    }
    Err(classify(output.detail(), &output.stderr))
}

fn exit_of(ran: Transcript) -> Result<()> {
    if ran.exit_ok {
        return Ok(());
    }
    Err(classify(ran.detail(), &ran.text))
}

fn only_vanished(stderr: &str) -> bool {
    let mut lines = stderr
        .lines()
        .filter(|line| !line.trim().is_empty())
        .peekable();
    lines.peek().is_some()
        && lines.all(|line| MISSING_OBJECT.iter().any(|sign| line.contains(sign)))
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct InspectedContainer {
    pub name: String,
    pub config: ContainerConfig,
    pub state: ContainerState,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct ContainerConfig {
    pub image: String,
    pub labels: ContainerLabels,
}

#[derive(Clone, Debug, Deserialize)]
pub struct ContainerLabels {
    #[serde(rename = "com.docker.compose.service")]
    pub service: String,
    #[serde(rename = "com.docker.compose.config-hash")]
    pub config_hash: String,
    #[serde(rename = "funade.release")]
    pub release: Option<String>,
    #[serde(rename = "funade.job")]
    pub job: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct ContainerState {
    pub status: String,
    pub restarting: bool,
    pub exit_code: i64,
    pub started_at: String,
    pub health: Option<ContainerHealth>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct ContainerHealth {
    pub status: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct ComposeFile {
    #[serde(default)]
    pub services: BTreeMap<String, ComposeService>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct ComposeService {
    #[serde(default)]
    pub depends_on: DependsOn,
    #[serde(default)]
    pub ports: Vec<PortEntry>,
    #[serde(default)]
    pub expose: Vec<Value>,
    #[serde(default)]
    pub volumes: Vec<MountEntry>,
    #[serde(default)]
    pub network_mode: Option<String>,
    #[serde(default)]
    pub volumes_from: Vec<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
pub enum DependsOn {
    Conditions(BTreeMap<String, Dependency>),
    Names(Vec<String>),
}

impl Default for DependsOn {
    fn default() -> Self {
        DependsOn::Names(Vec::new())
    }
}

impl DependsOn {
    pub fn names(&self) -> Vec<&str> {
        match self {
            DependsOn::Conditions(conditions) => conditions.keys().map(String::as_str).collect(),
            DependsOn::Names(names) => names.iter().map(String::as_str).collect(),
        }
    }

    pub fn awaited_to_complete(&self) -> Vec<&str> {
        let DependsOn::Conditions(conditions) = self else {
            return Vec::new();
        };
        conditions
            .iter()
            .filter(|(_, dependency)| {
                dependency.condition.as_deref() == Some("service_completed_successfully")
            })
            .map(|(name, _)| name.as_str())
            .collect()
    }
}

#[derive(Clone, Debug, Deserialize)]
pub struct Dependency {
    pub condition: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
pub enum PortEntry {
    Long { target: Value },
    Short(Value),
}

impl PortEntry {
    pub fn container_port(&self) -> &Value {
        match self {
            PortEntry::Long { target } => target,
            PortEntry::Short(value) => value,
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
pub enum MountEntry {
    Long {
        #[serde(rename = "type")]
        kind: String,
        #[serde(default)]
        read_only: bool,
    },
    Short(IgnoredAny),
}

impl MountEntry {
    pub fn keeps_data(&self) -> bool {
        match self {
            MountEntry::Long { kind, read_only } => match kind.as_str() {
                "volume" => true,
                "bind" => !read_only,
                _ => false,
            },
            MountEntry::Short(_) => false,
        }
    }
}

pub fn parse_time(stamp: &str) -> Option<Time> {
    let number = |range: std::ops::Range<usize>| stamp.get(range)?.parse::<i64>().ok();
    let (year, month, day) = (number(0..4)?, number(5..7)?, number(8..10)?);
    let (hour, minute, second) = (number(11..13)?, number(14..16)?, number(17..19)?);
    if year < 1970 || !stamp.ends_with('Z') {
        return None;
    }
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let year_of_era = y.rem_euclid(400);
    let shifted_month = (month + 9) % 12;
    let day_of_year = (153 * shifted_month + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    let days = era * 146_097 + day_of_era - 719_468;
    u64::try_from(days * 86_400 + hour * 3_600 + minute * 60 + second)
        .ok()
        .map(Time)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn docker_timestamps_parse_to_epoch_seconds() {
        assert_eq!(parse_time("1970-01-01T00:00:00Z"), Some(Time(0)));
        assert_eq!(
            parse_time("2026-11-15T09:13:11.069823011Z"),
            Some(Time(1_794_733_991))
        );
        assert_eq!(
            parse_time("2024-02-29T12:00:00Z"),
            Some(Time(1_709_208_000))
        );
        assert_eq!(parse_time("0001-01-01T00:00:00Z"), None);
        assert_eq!(parse_time("soon"), None);
    }

    #[test]
    fn a_container_that_vanished_between_listing_and_inspecting_is_not_an_error() {
        assert!(only_vanished("Error: No such object: 3f9a1c0d\n"));
        assert!(!only_vanished(""));
        assert!(!only_vanished(
            "Error: No such object: 3f9a\npermission denied while trying to connect\n"
        ));
    }

    #[test]
    fn a_daemon_that_is_down_is_unavailable_and_anything_else_failed() {
        let down = "Cannot connect to the Docker daemon at unix:///var/run/docker.sock.";
        assert!(matches!(
            classify("x".into(), down),
            PortError::Unavailable(_)
        ));
        assert!(matches!(
            classify("x".into(), "service \"web\" has no image"),
            PortError::Failed(_)
        ));
    }
}
