use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde::Deserialize;

use super::client::{DockerClient, Hashes, InspectedContainer, parse_time};
use super::{
    APP_LABEL, COMPOSE_FILE, DockerConfig, JOB_LABEL, RELEASE_LABEL, STAGE_LABEL, lasting_project,
    release_project,
};
use crate::model::{Health, InPlace, Instance, JobState, Jobs, Log, RunState, Sha, Time};
use crate::ports::{Builder, LogArchive, PortError, Result, Runtime};
use crate::release::Target;

const STEADY: Duration = Duration::from_secs(5);

const SAVED_LINES: &str = "1000";

#[derive(Clone, Debug)]
struct Container {
    name: String,
    image: String,
    service: String,
    release: Option<Sha>,
    job: bool,
    hash: String,
    status: String,
    restarting: bool,
    exit_code: i64,
    started: Option<Time>,
    health: Option<String>,
}

impl From<InspectedContainer> for Container {
    fn from(inspected: InspectedContainer) -> Self {
        let labels = inspected.config.labels;
        let state = inspected.state;
        Container {
            name: inspected.name.trim_start_matches('/').to_owned(),
            image: inspected.config.image,
            service: labels.service,
            release: labels.release.map(Sha::new),
            job: labels.job.is_some(),
            hash: labels.config_hash,
            status: state.status,
            restarting: state.restarting,
            exit_code: state.exit_code,
            started: parse_time(&state.started_at),
            health: state.health.map(|health| health.status),
        }
    }
}

impl Container {
    fn up(&self) -> bool {
        matches!(self.status.as_str(), "running" | "created") && !self.restarting
    }

    fn health(&self, now: Time) -> Health {
        if !self.up() {
            return Health::Failing;
        }
        match self.health.as_deref() {
            Some("healthy") => Health::Passing,
            Some("unhealthy") => Health::Failing,
            Some(_) => Health::Unknown,
            None => match self.started {
                Some(started) if self.status == "running" && now >= started.plus(STEADY) => {
                    Health::Passing
                }
                _ => Health::Unknown,
            },
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Halves {
    routed: Vec<String>,
    in_place: Vec<String>,
    jobs: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct ReleaseFile {
    services: BTreeMap<String, ReleaseService>,
}

#[derive(Debug, Deserialize)]
struct ReleaseService {
    #[serde(default)]
    labels: BTreeMap<String, String>,
}

impl ReleaseFile {
    fn halves(self) -> Halves {
        let mut halves = Halves::default();
        for (name, service) in self.services {
            let half = if service.labels.contains_key(RELEASE_LABEL) {
                &mut halves.routed
            } else if service.labels.contains_key(JOB_LABEL) {
                &mut halves.jobs
            } else {
                &mut halves.in_place
            };
            half.push(name);
        }
        halves
    }
}

struct Judged {
    state: RunState,
    health: Health,
    started: Time,
}

fn judge<'a>(containers: impl IntoIterator<Item = &'a Container>, now: Time) -> Judged {
    let mut judged = Judged {
        state: RunState::Running,
        health: Health::Passing,
        started: Time(0),
    };
    for container in containers {
        if !container.up() {
            judged.state = RunState::Exited;
        }
        judged.health = match (judged.health, container.health(now)) {
            (Health::Failing, _) | (_, Health::Failing) => Health::Failing,
            (Health::Unknown, _) | (_, Health::Unknown) => Health::Unknown,
            (Health::Passing, Health::Passing) => Health::Passing,
        };
        judged.started = judged.started.max(container.started.unwrap_or(Time(0)));
    }
    judged
}

fn find<'a>(among: &[&'a Container], service: &str, hashes: &Hashes) -> Option<&'a Container> {
    among
        .iter()
        .find(|c| c.service == service && hashes.get(service) == Some(&c.hash))
        .copied()
}

fn job_state(jobs: &[&Container]) -> JobState {
    if jobs.iter().any(|job| !job.up() && job.exit_code != 0) {
        JobState::Failed
    } else if jobs.iter().any(|job| job.up() || job.restarting) {
        JobState::Running
    } else {
        JobState::Done
    }
}

pub struct Docker {
    config: DockerConfig,
    client: DockerClient,
    archive: Box<dyn LogArchive>,
    hashes: RefCell<BTreeMap<Sha, (Option<SystemTime>, Hashes)>>,
}

impl Docker {
    pub fn new(config: DockerConfig, archive: Box<dyn LogArchive>) -> Self {
        Docker {
            client: config.client(),
            config,
            archive,
            hashes: RefCell::default(),
        }
    }

    fn target(&self, sha: &Sha) -> Result<Target> {
        Target::new(&self.config.app, &self.config.stage, sha.clone())
            .map_err(|error| PortError::Failed(error.to_string()))
    }

    fn release_dir(&self, sha: &Sha) -> PathBuf {
        self.config.releases.join(sha.as_str())
    }

    fn workdir(&self) -> &Path {
        self.client.workdir()
    }

    fn built_by(&self, container: &Container) -> Option<Sha> {
        let prefix = format!("{}-{}:", self.config.app, container.service);
        container.image.strip_prefix(&prefix).map(Sha::new)
    }

    fn containers(&self) -> Result<Vec<Container>> {
        let labels = [
            (APP_LABEL, self.config.app.as_str()),
            (STAGE_LABEL, self.config.stage.as_str()),
        ];
        let container_ids = self.client.container_ids(&labels)?;
        let inspected = self.client.inspect(&container_ids)?;
        Ok(inspected.into_iter().map(Container::from).collect())
    }

    fn halves(&self, sha: &Sha) -> Result<Halves> {
        let file = self.release_dir(sha).join(COMPOSE_FILE);
        let text = fs::read_to_string(&file)
            .map_err(|error| PortError::Unavailable(format!("reading a release: {error}")))?;
        let parsed: ReleaseFile = serde_json::from_str(&text).map_err(|error| {
            PortError::Failed(format!(
                "the release {} is unreadable: {error}",
                file.display()
            ))
        })?;
        Ok(parsed.halves())
    }

    fn hashes(&self, sha: &Sha) -> Result<Hashes> {
        let env_stamp = fs::metadata(&self.config.env_file)
            .and_then(|metadata| metadata.modified())
            .ok();
        if let Some((cached_stamp, hashes)) = self.hashes.borrow().get(sha)
            && *cached_stamp == env_stamp
        {
            return Ok(hashes.clone());
        }
        let project = lasting_project(&self.target(sha)?);
        let hashes = self
            .client
            .config_hashes(&project, &self.release_dir(sha), COMPOSE_FILE)?;
        self.hashes
            .borrow_mut()
            .insert(sha.clone(), (env_stamp, hashes.clone()));
        Ok(hashes)
    }

    fn save_logs(&self, sha: &Sha, container: &Container) -> Result<()> {
        let lines = match self.client.logs(&container.name, SAVED_LINES) {
            Ok(lines) => lines,
            Err(error) => vec![format!(
                "funade could not read these logs before removing the container: {error}"
            )],
        };
        let log = Log {
            service: container.service.clone(),
            lines,
        };
        self.archive.save(sha, &log)
    }

    fn save_all<'a>(&self, owned: impl Iterator<Item = (Sha, &'a Container)>) -> Result<()> {
        let mut first_error = None;
        for (sha, container) in owned {
            if let Err(error) = self.save_logs(&sha, container) {
                first_error.get_or_insert(error);
            }
        }
        first_error.map_or(Ok(()), Err)
    }

    fn after_saving(saved: Result<()>, removed: Result<()>) -> Result<()> {
        match (removed, saved) {
            (Ok(()), saved) => saved,
            (Err(error), Ok(())) => Err(error),
            (Err(error), Err(not_saved)) => Err(error.combine("and logs were lost", not_saved)),
        }
    }
}

impl Runtime for Docker {
    fn start(&self, sha: &Sha) -> Result<()> {
        let target = self.target(sha)?;
        let halves = self.halves(sha)?;
        if halves.routed.is_empty() {
            return Ok(());
        }
        self.client.ensure_network(&self.config.edge_network)?;
        let mut args = vec!["-f", COMPOSE_FILE, "up", "-d", "--no-deps", "--no-build"];
        args.extend(halves.routed.iter().map(String::as_str));
        self.client
            .compose(&release_project(&target), &self.release_dir(sha), &args)
            .map(drop)
    }

    fn stop(&self, sha: &Sha) -> Result<()> {
        let project = release_project(&self.target(sha)?);
        let containers = self.containers()?;
        let owned = containers
            .iter()
            .filter(|container| container.release.as_ref() == Some(sha))
            .map(|container| (sha.clone(), container));
        let saved = self.save_all(owned);
        let removed = self
            .client
            .compose(&project, self.workdir(), &["down"])
            .map(drop);
        Docker::after_saving(saved, removed)
    }

    fn running(&self, now: Time) -> Result<BTreeMap<Sha, Instance>> {
        let mut routed = self.containers()?;
        routed.retain(|container| container.release.is_some());
        let releases: BTreeSet<Sha> = routed.iter().filter_map(|c| c.release.clone()).collect();
        Ok(releases
            .into_iter()
            .map(|sha| {
                let owned = routed.iter().filter(|c| c.release.as_ref() == Some(&sha));
                let judged = judge(owned, now);
                let instance = Instance {
                    started: judged.started,
                    state: judged.state,
                    health: judged.health,
                };
                (sha, instance)
            })
            .collect())
    }

    fn replace(&self, sha: &Sha, jobs: Jobs) -> Result<()> {
        let target = self.target(sha)?;
        let halves = self.halves(sha)?;
        let mut services: Vec<&str> = halves.in_place.iter().map(String::as_str).collect();
        let mut args = vec![
            "-f",
            COMPOSE_FILE,
            "up",
            "-d",
            "--no-build",
            "--remove-orphans",
        ];
        match jobs {
            Jobs::Run => services.extend(halves.jobs.iter().map(String::as_str)),
            Jobs::Skip => args.push("--no-deps"),
        }

        let containers = self.containers()?;
        let replaced = containers.iter().filter_map(|container| {
            let built_by = self.built_by(container)?;
            (container.release.is_none() && built_by != *sha).then_some((built_by, container))
        });
        let saved = self.save_all(replaced);

        let project = lasting_project(&target);
        let applied = if services.is_empty() {
            self.client
                .compose(&project, self.workdir(), &["down", "--remove-orphans"])
        } else {
            args.extend(services);
            self.client.compose(&project, &self.release_dir(sha), &args)
        };
        Docker::after_saving(saved, applied.map(drop))
    }

    fn in_place(&self, releases: &BTreeSet<Sha>, now: Time) -> Result<InPlace> {
        let mut lasting = self.containers()?;
        lasting.retain(|container| container.release.is_none());
        let (jobs, services): (Vec<&Container>, Vec<&Container>) =
            lasting.iter().partition(|c| c.job);
        let mut matches = BTreeSet::new();
        let mut job_states = BTreeMap::new();
        for sha in releases {
            if !self.release_dir(sha).is_dir() {
                continue;
            }
            let halves = self.halves(sha)?;
            let hashes = self.hashes(sha)?;

            let same_services = halves.in_place.len() == services.len()
                && halves
                    .in_place
                    .iter()
                    .all(|service| find(&services, service, &hashes).is_some());
            if same_services {
                matches.insert(sha.clone());
            }

            let release_jobs: Option<Vec<&Container>> = halves
                .jobs
                .iter()
                .map(|job| find(&jobs, job, &hashes))
                .collect();
            if let Some(release_jobs) = release_jobs {
                job_states.insert(sha.clone(), job_state(&release_jobs));
            }
        }

        let judged = judge(services.iter().copied(), now);
        let latest_job = jobs.iter().filter_map(|job| job.started).max();
        Ok(InPlace {
            matches,
            jobs: job_states,
            started: judged.started.max(latest_job.unwrap_or(Time(0))),
            state: judged.state,
            health: judged.health,
        })
    }

    fn logs(&self, sha: &Sha) -> Result<Vec<Log>> {
        let now = Time(0);
        let shared = self.in_place(&BTreeSet::from([sha.clone()]), now)?;
        let shared = shared.matches.contains(sha);
        let mut logs: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for container in self.containers()? {
            let belongs = match (&container.release, self.built_by(&container)) {
                (Some(release), _) => release == sha,
                (None, Some(built_by)) => built_by == *sha,
                (None, None) => shared,
            };
            if belongs {
                let lines = self.client.logs(&container.name, SAVED_LINES)?;
                logs.insert(container.service.clone(), lines);
            }
        }
        for saved in self.archive.saved(sha)? {
            logs.entry(saved.service).or_insert(saved.lines);
        }
        Ok(logs
            .into_iter()
            .map(|(service, lines)| Log { service, lines })
            .collect())
    }
}

pub struct ImageBuilder {
    client: DockerClient,
}

impl ImageBuilder {
    pub fn new(config: &DockerConfig) -> Self {
        ImageBuilder {
            client: config.client(),
        }
    }
}

impl Builder for ImageBuilder {
    fn build(&self, target: &Target, folder: &Path, transcript: &mut String) -> Result<()> {
        let args = ["--progress", "plain", "-f", COMPOSE_FILE, "build"];
        self.client
            .compose_transcript(&release_project(target), folder, &args, transcript)
    }
}
