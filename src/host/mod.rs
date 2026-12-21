pub mod fs;
pub mod process;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::adapters::caddy::{
    self, Caddy, CaddyCompiler, CaddyConfig, CaddyTransport, CaddyValidator,
};
use crate::adapters::docker::{self, Docker, DockerCompiler, DockerConfig, ImageBuilder};
use crate::compile::{Compiled, compile};
use crate::model::{Sha, Time, Verdict};
use crate::ports::{Clock, Ledger, PortError, Ports, Result};
use crate::release::{CompileError, Target};
use crate::store::{Checkout, Compiler, Layout, ReleaseStore, SavedLogs};

pub const EDGE_NETWORK: &str = "funade-edge";

#[derive(Clone, Debug)]
pub struct Stage {
    pub app: String,
    pub stage: String,
    pub root: PathBuf,
    pub repo: PathBuf,
    pub branch: String,
    pub remote: Option<String>,
    pub proxy: Proxy,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Proxy {
    pub dir: PathBuf,
    pub container: String,
    #[serde(default = "edge_network")]
    pub network: String,
}

fn edge_network() -> String {
    EDGE_NETWORK.into()
}

impl Stage {
    pub fn target(&self, sha: &Sha) -> std::result::Result<Target, CompileError> {
        Target::new(&self.app, &self.stage, sha.clone())
    }

    pub fn layout(&self) -> Layout {
        Layout::new(&self.root)
    }

    pub fn env_file(&self) -> PathBuf {
        self.root.join("env")
    }

    fn docker(&self) -> DockerConfig {
        DockerConfig {
            app: self.app.clone(),
            stage: self.stage.clone(),
            workdir: self.root.clone(),
            releases: self.layout().releases(),
            env_file: self.env_file(),
            edge_network: self.proxy.network.clone(),
        }
    }

    fn caddy(&self) -> CaddyConfig {
        CaddyConfig {
            site: format!("{}-{}", self.app, self.stage),
            proxy_dir: self.proxy.dir.clone(),
            releases: self.layout().releases(),
            transport: CaddyTransport::Container {
                name: self.proxy.container.clone(),
                edge_network: self.proxy.network.clone(),
            },
        }
    }
}

pub fn ports(stage: Stage) -> Result<Ports> {
    io(
        "creating the stage folder",
        std::fs::create_dir_all(&stage.root),
    )?;
    let layout = stage.layout();
    let (docker, caddy) = (stage.docker(), stage.caddy());
    let releases = ReleaseStore::new(
        &stage.app,
        &stage.stage,
        layout.clone(),
        Box::new(Git {
            repo: stage.repo.clone(),
        }),
        Box::new(StageCompiler {
            docker: docker.clone(),
            edge_network: stage.proxy.network.clone(),
        }),
        vec![
            Box::new(ImageBuilder::new(&docker)),
            Box::new(CaddyValidator::new(caddy.clone())),
        ],
    );
    Ok(Ports {
        releases: Box::new(releases),
        runtime: Box::new(Docker::new(docker, Box::new(SavedLogs::new(layout)))),
        router: Box::new(Caddy::new(caddy)),
        ledger: Box::new(Verdicts::new(&stage)),
        clock: Box::new(SystemClock),
    })
}

struct StageCompiler {
    docker: DockerConfig,
    edge_network: String,
}

impl Compiler for StageCompiler {
    fn compile(&self, target: Target, source: &Path) -> Result<Compiled> {
        let compose = docker::load_spec(&self.docker, &target, source)?;
        let caddyfile = caddy::read_caddyfile(source)?;
        let runtime = DockerCompiler::new(&self.edge_network);
        compile(target, &runtime, &compose, &CaddyCompiler, &caddyfile)
            .map_err(|error| PortError::Failed(error.to_string()))
    }
}

struct Git {
    repo: PathBuf,
}

impl Checkout for Git {
    fn checkout(&self, sha: &Sha, into: &Path) -> Result<()> {
        checkout(&self.repo, sha, into)
    }
}

pub fn git(repo: &Path, args: &[&str]) -> Result<String> {
    let mut all = vec!["-c", "safe.directory=*"];
    all.extend_from_slice(args);
    run("git", &all, repo)
}

pub fn run(program: &str, args: &[&str], dir: &Path) -> Result<String> {
    let output = process::output(program, args, dir)?;
    if output.exit_ok {
        return Ok(output.stdout);
    }
    Err(PortError::Failed(output.detail()))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DesiredHead {
    pub sha: Sha,
    pub head: Sha,
    pub pinned: bool,
}

#[derive(Serialize, Deserialize)]
struct Pin {
    sha: Sha,
    head: Sha,
}

fn head_ref(stage: &Stage) -> String {
    match &stage.remote {
        Some(_) => format!("refs/funade/{}", stage.branch),
        None => format!("refs/heads/{}", stage.branch),
    }
}

pub fn fetch(stage: &Stage) -> Result<()> {
    let Some(remote) = &stage.remote else {
        return Ok(());
    };
    let refspec = format!("+refs/heads/{}:{}", stage.branch, head_ref(stage));
    git(&stage.repo, &["fetch", "--quiet", remote, &refspec])
        .map(drop)
        .map_err(|error| match error {
            PortError::Failed(detail) => PortError::Unavailable(detail),
            other => other,
        })
}

pub fn lock(stage: &Stage) -> Result<std::fs::File> {
    io(
        "creating the stage folder",
        std::fs::create_dir_all(&stage.root),
    )?;
    let file = io(
        "opening the stage lock",
        std::fs::File::create(stage.root.join("lock")),
    )?;
    io("waiting for the stage lock", file.lock())?;
    Ok(file)
}

fn pin_file(stage: &Stage) -> PathBuf {
    stage.root.join("pin")
}

pub fn want(stage: &Stage) -> Result<DesiredHead> {
    let commit = format!("{}^{{commit}}", head_ref(stage));
    let head = git(&stage.repo, &["rev-parse", "--verify", "--quiet", &commit]).map_err(|_| {
        let repo = stage.repo.display();
        PortError::Unavailable(match &stage.remote {
            Some(remote) => format!(
                "the branch `{}` has not been fetched from `{remote}` into {repo} yet",
                stage.branch
            ),
            None => format!("the branch `{}` is not in {repo}", stage.branch),
        })
    })?;
    let head = Sha::new(head.trim());
    let pin = std::fs::read_to_string(pin_file(stage)).ok();
    let pin = pin.and_then(|text| serde_json::from_str::<Pin>(&text).ok());
    Ok(match pin {
        Some(pin) if pin.head == head && pin.sha != head => DesiredHead {
            sha: pin.sha,
            head,
            pinned: true,
        },
        _ => DesiredHead {
            sha: head.clone(),
            head,
            pinned: false,
        },
    })
}

pub fn pin(stage: &Stage, sha: &Sha, head: &Sha) -> Result<()> {
    let pin = Pin {
        sha: sha.clone(),
        head: head.clone(),
    };
    let text = serde_json::to_string(&pin).expect("pin serialization failed");
    io("writing the pin", fs::write_atomic(&pin_file(stage), text))
}

pub fn io<T>(what: &str, result: std::io::Result<T>) -> Result<T> {
    result.map_err(|e| PortError::Unavailable(format!("{what}: {e}")))
}

pub fn checkout(repo: &Path, sha: &Sha, into: &Path) -> Result<()> {
    let parent = into.parent().expect("a checkout has a parent folder");
    io(
        "creating the checkout folder",
        std::fs::create_dir_all(parent),
    )?;
    let partial = parent.join(format!(".{sha}.partial"));
    let archive = parent.join(format!(".{sha}.tar"));
    io(
        "clearing an unfinished checkout",
        fs::remove_dir_if_present(&partial),
    )?;
    io(
        "creating the checkout folder",
        std::fs::create_dir_all(&partial),
    )?;

    let (archive_path, partial_path) = (path(&archive), path(&partial));
    let unpacked = git(
        repo,
        &["archive", "--format=tar", "-o", &archive_path, sha.as_str()],
    )
    .and_then(|_| run("tar", &["-xf", &archive_path, "-C", &partial_path], parent));
    let cleaned = io(
        "removing the checkout archive",
        fs::remove_file_if_present(&archive),
    );
    unpacked?;
    cleaned?;
    io("finishing the checkout", std::fs::rename(&partial, into))
}

pub fn path(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

pub fn now() -> Time {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    Time(since.map(|d| d.as_secs()).unwrap_or(0))
}

pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> Time {
        now()
    }

    fn sleep(&self, d: Duration) {
        std::thread::sleep(d);
    }
}

pub struct Verdicts {
    dir: PathBuf,
}

#[derive(Serialize, Deserialize)]
struct Record {
    verdict: Verdict,
    at: Time,
}

impl Verdicts {
    pub fn new(stage: &Stage) -> Self {
        Verdicts {
            dir: stage.root.join("verdicts"),
        }
    }

    fn records(&self) -> Result<Vec<(Sha, Record)>> {
        let Ok(entries) = std::fs::read_dir(&self.dir) else {
            return Ok(Vec::new());
        };
        let mut records = Vec::new();
        for entry in entries {
            let file = io("listing verdicts", entry)?.path();
            let Some(name) = file.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if name.starts_with('.') {
                continue;
            }
            let text = io("reading a verdict", std::fs::read_to_string(&file))?;
            let record: Record = serde_json::from_str(&text).map_err(|e| {
                PortError::Unavailable(format!("the verdict {} is unreadable: {e}", file.display()))
            })?;
            records.push((Sha::new(name), record));
        }
        Ok(records)
    }
}

impl Ledger for Verdicts {
    fn verdicts(&self) -> Result<BTreeMap<Sha, Verdict>> {
        let records = self.records()?.into_iter();
        Ok(records.map(|(sha, record)| (sha, record.verdict)).collect())
    }

    fn history(&self) -> Result<Vec<Sha>> {
        let mut records = self.records()?;
        records.sort_by(|(a, first), (b, second)| (first.at, a).cmp(&(second.at, b)));
        Ok(records.into_iter().map(|(sha, _)| sha).collect())
    }

    fn record(&self, sha: &Sha, verdict: Verdict) -> Result<()> {
        let record = Record { verdict, at: now() };
        let text = serde_json::to_string(&record).expect("verdict serialization failed");
        io(
            "writing a verdict",
            fs::write_atomic(&self.dir.join(sha.as_str()), text),
        )
    }
}
