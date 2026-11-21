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
use crate::host::{self, Stage, checkout, failed, io, path, run, transcript};
use crate::model::{Health, InPlace, Instance, JobState, Jobs, Log, RunState, Sha, Time};
use crate::ports::{PortError, Probe, Result, Runtime};
use crate::release::{CompileError, Target};

const STEADY: Duration = Duration::from_secs(5);

const KEPT: &str = "1000";

pub struct Docker {
    stage: Stage,
    routed: RefCell<Vec<Container>>,
    hashes: RefCell<BTreeMap<Sha, (Option<SystemTime>, Hashes)>>,
}

type Hashes = BTreeMap<String, String>;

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

impl Container {
    fn read(inspected: &Value) -> Option<Container> {
        let text = |pointer: &str| inspected.pointer(pointer).and_then(Value::as_str);
        let label = |name: &str| text(&format!("/Config/Labels/{name}"));
        Some(Container {
            name: text("/Name")?.trim_start_matches('/').to_owned(),
            image: text("/Config/Image")?.to_owned(),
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

fn find<'a>(among: &[&'a Container], service: &str, hashes: &Hashes) -> Option<&'a Container> {
    among
        .iter()
        .find(|c| c.service == service && hashes.get(service) == Some(&c.hash))
        .copied()
}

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

    fn owner(&self, container: &Container) -> Option<Sha> {
        let built = format!("{}-{}:", self.stage.app, container.service);
        container.image.strip_prefix(&built).map(Sha::new)
    }

    fn printed(&self, container: &Container) -> Result<Vec<String>> {
        let args = ["logs", "--tail", KEPT, &container.name];
        let (printed, worked) = transcript("docker", &args, &self.stage.root)?;
        if !worked {
            return Err(failed(&format!("docker {}", args.join(" ")), &printed));
        }
        Ok(printed.lines().map(str::to_owned).collect())
    }

    fn keep(&self, sha: &Sha, container: &Container) {
        let Ok(lines) = self.printed(container) else {
            return;
        };
        let folder = self.stage.logs(sha);
        let _ = fs::create_dir_all(&folder);
        let file = folder.join(format!("{}.log", container.service));
        let _ = fs::write(file, lines.join("\n") + "\n");
    }

    fn build_release(&self, sha: &Sha, printed: &mut String) -> Result<()> {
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

        let project = release_project(&target);
        let env = stage.env_file().map(|file| path(&file));
        let mut args = vec!["compose", "-p", &project];
        if let Some(env) = &env {
            args.extend(["--env-file", env]);
        }
        args.extend(["--progress", "plain", "-f", COMPOSE_FILE, "build"]);
        let (output, worked) = transcript("docker", &args, &partial)?;
        printed.push_str(&output);
        if !worked {
            return Err(failed(&format!("docker {}", args.join(" ")), &output));
        }
        io(
            "finishing a release",
            fs::rename(&partial, stage.release(sha)),
        )
    }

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
    fn build(&self, sha: &Sha) -> Result<()> {
        let mut printed = String::new();
        let result = self.build_release(sha, &mut printed);
        if let Err(error) = &result {
            printed.push_str(&format!("{error}\n"));
        }
        let file = self.stage.build_log(sha);
        let _ = fs::create_dir_all(file.parent().expect("a build log has a folder"));
        let _ = fs::write(file, printed);
        result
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
        for container in self.containers()? {
            if container.release.as_ref() == Some(sha) {
                self.keep(sha, &container);
            }
        }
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
        for container in self.containers()? {
            match self.owner(&container) {
                Some(owner) if container.release.is_none() && owner != *sha => {
                    self.keep(&owner, &container)
                }
                _ => {}
            }
        }

        let project = lasting_project(&target);
        if services.is_empty() {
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

    fn logs(&self, sha: &Sha) -> Result<Vec<Log>> {
        let shared = self.in_place(&BTreeSet::from([sha.clone()]))?;
        let shared = shared.matches.contains(sha);
        let mut logs: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for container in self.containers()? {
            let own = match (&container.release, self.owner(&container)) {
                (Some(release), _) => release == sha,
                (None, Some(owner)) => owner == *sha,
                (None, None) => shared,
            };
            if own {
                logs.insert(container.service.clone(), self.printed(&container)?);
            }
        }
        let kept = fs::read_dir(self.stage.logs(sha)).ok();
        for file in kept.into_iter().flatten().filter_map(|entry| entry.ok()) {
            let file = file.path();
            let service = file.file_stem().and_then(|name| name.to_str());
            let Some(service) = service.filter(|service| !logs.contains_key(*service)) else {
                continue;
            };
            let text = io("reading kept logs", fs::read_to_string(&file))?;
            logs.insert(
                service.to_owned(),
                text.lines().map(str::to_owned).collect(),
            );
        }
        Ok(logs
            .into_iter()
            .map(|(service, lines)| Log { service, lines })
            .collect())
    }

    fn build_log(&self, sha: &Sha) -> Result<Vec<String>> {
        let printed = fs::read_to_string(self.stage.build_log(sha)).unwrap_or_default();
        Ok(printed.lines().map(str::to_owned).collect())
    }
}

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

fn refused(error: CompileError) -> PortError {
    PortError::Failed(error.to_string())
}

fn not_json(error: serde_json::Error) -> CompileError {
    CompileError::Malformed(format!("Compose did not print valid JSON: {error}"))
}
