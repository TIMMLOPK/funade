//! Docker as the engine's runtime: every step is a `docker` command a person
//! could type, and everything it reports is read back from Docker itself.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;
use std::time::{Duration, SystemTime};

use serde_json::Value;

use super::{
    APP_LABEL, COMPOSE_FILE, Halves, JOB_LABEL, RELEASE_LABEL, STAGE_LABEL, halves,
    lasting_project, network, release_project,
};
use crate::adapters::caddy::CADDYFILE;
use crate::compile::{Source, compile};
use crate::host::{self, Stage, checkout, io, path, run};
use crate::model::{Health, InPlace, Instance, JobState, Jobs, RunState, Sha, Time};
use crate::ports::{PortError, Probe, Result, Runtime};
use crate::release::{CompileError, Target};

/// How long a container with no health check of its own must stay up before
/// it counts as healthy.
const STEADY: Duration = Duration::from_secs(5);

pub struct Docker {
    stage: Stage,
    /// The routed containers as `running` last saw them, for the probe.
    routed: RefCell<Vec<Container>>,
    /// What `docker compose config --hash` says a release's services should
    /// be, kept until the stage's variables change.
    hashes: RefCell<BTreeMap<Sha, (Option<SystemTime>, Hashes)>>,
}

type Hashes = BTreeMap<String, String>;

/// One container of the stage, as `docker inspect` describes it.
#[derive(Clone, Debug)]
struct Container {
    service: String,
    /// Set on routed services.
    release: Option<Sha>,
    job: bool,
    /// Compose's hash of the service definition the container was made from.
    hash: String,
    status: String,
    restarting: bool,
    exit_code: i64,
    started: Option<Time>,
    /// Docker's own verdict, when the service declares a health check.
    health: Option<String>,
}

impl Container {
    fn read(inspected: &Value) -> Option<Container> {
        let text = |pointer: &str| inspected.pointer(pointer).and_then(Value::as_str);
        let label = |name: &str| text(&format!("/Config/Labels/{name}"));
        Some(Container {
            service: label("com.docker.compose.service")?.to_owned(),
            release: label(RELEASE_LABEL).map(Sha::new),
            job: label(JOB_LABEL).is_some(),
            hash: label("com.docker.compose.config-hash")?.to_owned(),
            status: text("/State/Status")?.to_owned(),
            restarting: inspected.pointer("/State/Restarting")?.as_bool()?,
            exit_code: inspected.pointer("/State/ExitCode")?.as_i64()?,
            started: text("/State/StartedAt").and_then(host::parse_time),
            health: text("/State/Health/Status").map(str::to_owned),
        })
    }

    /// Up, or about to be. A restart loop counts as down.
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
            // No health check declared: staying up is the check.
            None => match self.started {
                Some(started) if self.status == "running" && now >= started.plus(STEADY) => {
                    Health::Passing
                }
                _ => Health::Unknown,
            },
        }
    }
}

/// The container of `service` that was made from the definition `hashes`
/// expects, when there is one.
fn find<'a>(among: &[&'a Container], service: &str, hashes: &Hashes) -> Option<&'a Container> {
    among
        .iter()
        .find(|c| c.service == service && hashes.get(service) == Some(&c.hash))
        .copied()
}

/// A set of containers judged as one: down if any is down, healthy only if
/// all are.
fn judge<'a>(containers: impl IntoIterator<Item = &'a Container>) -> (RunState, Health, Time) {
    let now = host::now();
    let mut state = RunState::Running;
    let mut health = Health::Passing;
    let mut started = Time(0);
    for container in containers {
        if !container.up() {
            state = RunState::Exited;
        }
        health = match (health, container.health(now)) {
            (Health::Failing, _) | (_, Health::Failing) => Health::Failing,
            (Health::Unknown, _) | (_, Health::Unknown) => Health::Unknown,
            (Health::Passing, Health::Passing) => Health::Passing,
        };
        started = started.max(container.started.unwrap_or(Time(0)));
    }
    (state, health, started)
}

impl Docker {
    pub fn new(stage: Stage) -> Result<Self> {
        io("creating the stage folder", fs::create_dir_all(&stage.root))?;
        Ok(Docker {
            stage,
            routed: RefCell::default(),
            hashes: RefCell::default(),
        })
    }

    fn target(&self, sha: &Sha) -> Result<Target> {
        self.stage.target(sha).map_err(refused)
    }

    fn compose(&self, project: &str, dir: &Path, args: &[&str]) -> Result<String> {
        let env = self.stage.env_file().map(|file| path(&file));
        let mut all = vec!["compose", "-p", project];
        if let Some(env) = &env {
            all.extend(["--env-file", env]);
        }
        all.extend(args);
        run("docker", &all, dir)
    }

    /// Every container of this stage, routed and in-place alike.
    fn containers(&self) -> Result<Vec<Container>> {
        let root = &self.stage.root;
        let app = format!("label={APP_LABEL}={}", self.stage.app);
        let stage = format!("label={STAGE_LABEL}={}", self.stage.stage);
        let listed = run(
            "docker",
            &["ps", "-aq", "--filter", &app, "--filter", &stage],
            root,
        )?;
        let ids: Vec<&str> = listed.split_whitespace().collect();
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let mut args = vec!["inspect"];
        args.extend(ids);
        // A container can vanish between the two commands. That is a reason
        // to look again, not a failure of anything.
        let inspected = run("docker", &args, root).map_err(|e| match e {
            PortError::Failed(detail) => PortError::Unavailable(detail),
            other => other,
        })?;
        let inspected: Vec<Value> = serde_json::from_str(&inspected)
            .map_err(|e| PortError::Unavailable(format!("`docker inspect` is unreadable: {e}")))?;
        Ok(inspected.iter().filter_map(Container::read).collect())
    }

    fn halves(&self, sha: &Sha) -> Result<Halves> {
        let file = self.stage.release(sha).join(COMPOSE_FILE);
        let text = io("reading a release", fs::read_to_string(file))?;
        let file: Value = serde_json::from_str(&text).map_err(|e| refused(not_json(e)))?;
        halves(&file).map_err(refused)
    }

    /// The hash each service of a release would get in the lasting project.
    fn hashes(&self, sha: &Sha) -> Result<Hashes> {
        let stamp = self
            .stage
            .env_file()
            .and_then(|file| fs::metadata(file).ok()?.modified().ok());
        if let Some((cached, hashes)) = self.hashes.borrow().get(sha)
            && *cached == stamp
        {
            return Ok(hashes.clone());
        }
        let printed = self.compose(
            &lasting_project(&self.target(sha)?),
            &self.stage.release(sha),
            &["-f", COMPOSE_FILE, "config", "--hash", "*"],
        )?;
        let hashes: Hashes = printed
            .lines()
            .filter_map(|line| line.split_once(' '))
            .map(|(service, hash)| (service.to_owned(), hash.trim().to_owned()))
            .collect();
        self.hashes
            .borrow_mut()
            .insert(sha.clone(), (stamp, hashes.clone()));
        Ok(hashes)
    }

    /// Create what the Compose file declares as external.
    fn prepare(&self, target: &Target, volumes: &[String]) -> Result<()> {
        let root = &self.stage.root;
        let ensure = |kind: &str, name: &str| match run("docker", &[kind, "inspect", name], root) {
            Ok(_) => Ok(()),
            Err(PortError::Failed(_)) => run("docker", &[kind, "create", name], root).map(drop),
            Err(unavailable) => Err(unavailable),
        };
        ensure("network", &network(target))?;
        volumes.iter().try_for_each(|name| ensure("volume", name))
    }
}

impl Runtime for Docker {
    /// Check out the commit, compile its release folder and build its images.
    /// The folder appears under `releases/` only once all of that worked.
    fn build(&self, sha: &Sha) -> Result<()> {
        let stage = &self.stage;
        let target = self.target(sha)?;
        let source = stage.source(sha);
        if !source.is_dir() {
            checkout(&stage.repo, sha, &source)?;
        }

        let config = self.compose(
            &lasting_project(&target),
            &source,
            &["config", "--no-interpolate", "--format", "json"],
        )?;
        let config: Value = serde_json::from_str(&config).map_err(|e| refused(not_json(e)))?;
        let caddyfile = fs::read_to_string(source.join(CADDYFILE)).ok();
        let source = Source {
            compose: &config,
            caddyfile: caddyfile.as_deref(),
        };
        let compiled = compile(target.clone(), &source).map_err(refused)?;

        let partial = stage.releases().join(format!(".{sha}.partial"));
        let _ = fs::remove_dir_all(&partial);
        for file in &compiled.files {
            let to = partial.join(&file.path);
            let folder = to.parent().expect("a file has a folder");
            io("writing a release", fs::create_dir_all(folder))?;
            io("writing a release", fs::write(&to, &file.contents))?;
        }
        self.compose(
            &release_project(&target),
            &partial,
            &["-f", COMPOSE_FILE, "build"],
        )?;
        io(
            "finishing a release",
            fs::rename(&partial, stage.release(sha)),
        )
    }

    fn built(&self) -> Result<BTreeSet<Sha>> {
        let Ok(entries) = fs::read_dir(self.stage.releases()) else {
            return Ok(BTreeSet::new());
        };
        Ok(entries
            .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
            .filter(|name| !name.starts_with('.'))
            .map(Sha::new)
            .collect())
    }

    fn start(&self, sha: &Sha) -> Result<()> {
        let target = self.target(sha)?;
        let halves = self.halves(sha)?;
        self.prepare(&target, &[])?;
        let mut args = vec!["-f", COMPOSE_FILE, "up", "-d", "--no-deps", "--no-build"];
        args.extend(halves.routed.iter().map(String::as_str));
        self.compose(&release_project(&target), &self.stage.release(sha), &args)
            .map(drop)
    }

    fn stop(&self, sha: &Sha) -> Result<()> {
        let project = release_project(&self.target(sha)?);
        self.compose(&project, &self.stage.root, &["down"])
            .map(drop)
    }

    fn running(&self) -> Result<BTreeMap<Sha, Instance>> {
        let mut routed = self.containers()?;
        routed.retain(|container| container.release.is_some());
        let releases: BTreeSet<Sha> = routed.iter().filter_map(|c| c.release.clone()).collect();
        let instances = releases
            .into_iter()
            .map(|sha| {
                let own = routed.iter().filter(|c| c.release.as_ref() == Some(&sha));
                let (state, _, started) = judge(own);
                (sha, Instance { started, state })
            })
            .collect();
        *self.routed.borrow_mut() = routed;
        Ok(instances)
    }

    fn replace(&self, sha: &Sha, jobs: Jobs) -> Result<()> {
        let target = self.target(sha)?;
        let halves = self.halves(sha)?;
        self.prepare(&target, &halves.volumes)?;

        let mut services: Vec<&str> = halves.in_place.iter().map(String::as_str).collect();
        // Putting back a release that passed must not run its migrations
        // again, nor wait on them: hence no jobs and no dependencies.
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
        let project = lasting_project(&target);
        if services.is_empty() {
            // `up` with no services named would start every service.
            return self
                .compose(&project, &self.stage.root, &["down", "--remove-orphans"])
                .map(drop);
        }
        args.extend(services);
        self.compose(&project, &self.stage.release(sha), &args)
            .map(drop)
    }

    fn in_place(&self, releases: &BTreeSet<Sha>) -> Result<InPlace> {
        let mut lasting = self.containers()?;
        lasting.retain(|container| container.release.is_none());
        let (jobs, services): (Vec<_>, Vec<_>) = lasting.iter().partition(|c| c.job);
        let mut matches = BTreeSet::new();
        let mut job_states = BTreeMap::new();
        for sha in releases {
            // A release that is not built yet matches nothing.
            if !self.stage.release(sha).is_dir() {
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

            let own_jobs: Option<Vec<&Container>> = halves
                .jobs
                .iter()
                .map(|job| find(&jobs, job, &hashes))
                .collect();
            if let Some(own_jobs) = own_jobs {
                let failed = |job: &&Container| !job.up() && job.exit_code != 0;
                let state = if own_jobs.iter().any(failed) {
                    JobState::Failed
                } else if own_jobs.iter().any(|job| job.up() || job.restarting) {
                    JobState::Running
                } else {
                    JobState::Done
                };
                job_states.insert(sha.clone(), state);
            }
        }

        let (state, health, started) = judge(services.iter().copied());
        let latest_job = jobs.iter().filter_map(|job| job.started).max();
        Ok(InPlace {
            matches,
            jobs: job_states,
            started: started.max(latest_job.unwrap_or(Time(0))),
            state,
            health,
        })
    }
}

/// The health gate reads what Docker itself reports: the service's own
/// health check when it declares one, staying up when it does not.
impl Probe for Docker {
    fn health(&self, sha: &Sha) -> Health {
        let routed = self.routed.borrow();
        let own = routed.iter().filter(|c| c.release.as_ref() == Some(sha));
        let mut own = own.peekable();
        if own.peek().is_none() {
            return Health::Unknown;
        }
        judge(own).1
    }
}

/// A release the compiler will not take is the release's own doing.
fn refused(error: CompileError) -> PortError {
    PortError::Failed(error.to_string())
}

fn not_json(error: serde_json::Error) -> CompileError {
    CompileError::Malformed(format!("Compose did not print valid JSON: {error}"))
}
