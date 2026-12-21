use std::env;
use std::fs;
use std::os::unix::fs::{MetadataExt, lchown};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde::Serialize;
use serde_json::json;

use crate::config::Config;
use crate::contract::{Code, Failure, Hint, Reply};
use crate::host::{Proxy, run};
use crate::model::Sha;
use crate::release::Target;

pub const BINARY: &str = "/usr/local/bin/funade";
pub const UNIT: &str = "/etc/systemd/system/funade.service";
pub const PROXY_DIR: &str = "/etc/funade/proxy";
pub const PROXY_CONTAINER: &str = "funade-caddy";
pub const REPOS: &str = "/srv/git";
pub const NEEDS: [&str; 3] = ["docker", "git", "systemctl"];

#[derive(Clone, Debug)]
pub struct Setup {
    pub app: String,
    pub stage: String,
    pub branch: String,
    pub repo: PathBuf,
    pub config: PathBuf,
    pub proxy: Proxy,
    pub binary: PathBuf,
    pub unit: PathBuf,
    pub owner: Option<Owner>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Owner {
    pub name: String,
    pub uid: u32,
    pub gid: u32,
}

impl Owner {
    pub fn from_sudo(user: Option<&str>, uid: Option<&str>, gid: Option<&str>) -> Option<Owner> {
        let uid: u32 = uid?.trim().parse().ok()?;
        let gid: u32 = gid?.trim().parse().ok()?;
        if uid == 0 {
            return None;
        }
        let name = user
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map_or_else(|| uid.to_string(), str::to_owned);
        Some(Owner { name, uid, gid })
    }

    fn of_sudo() -> Option<Owner> {
        let var = |name: &str| env::var(name).ok();
        Owner::from_sudo(
            var("SUDO_USER").as_deref(),
            var("SUDO_UID").as_deref(),
            var("SUDO_GID").as_deref(),
        )
    }
}

impl Setup {
    pub fn new(app: &str, stage: Option<&str>, branch: &str, repo: Option<&Path>) -> Setup {
        let config = env::var_os(crate::config::VARIABLE).map(PathBuf::from);
        Setup {
            app: app.to_owned(),
            stage: stage.unwrap_or("prod").to_owned(),
            branch: branch.to_owned(),
            repo: repo.map_or_else(
                || Path::new(REPOS).join(format!("{app}.git")),
                Path::to_path_buf,
            ),
            config: config.unwrap_or_else(|| crate::config::DEFAULT.into()),
            proxy: Proxy {
                dir: PROXY_DIR.into(),
                container: PROXY_CONTAINER.into(),
                network: crate::host::EDGE_NETWORK.into(),
            },
            binary: BINARY.into(),
            unit: UNIT.into(),
            owner: Owner::of_sudo(),
        }
    }

    fn service(&self) -> String {
        let name = self.unit.file_name().unwrap_or_default();
        name.to_string_lossy().into_owned()
    }

    fn unit_text(&self) -> String {
        format!(
            "[Unit]\n\
             Description=Funade: keep every stage on what git wants\n\
             After=docker.service network-online.target\n\
             Requires=docker.service\n\
             Wants=network-online.target\n\
             \n\
             [Service]\n\
             Environment=FUNADE_CONFIG={}\n\
             ExecStart={} daemon\n\
             Restart=always\n\
             RestartSec=5\n\
             \n\
             [Install]\n\
             WantedBy=multi-user.target\n",
            self.config.display(),
            self.binary.display()
        )
    }

    fn config_text(&self) -> String {
        let config = json!({
            "app": self.app,
            "repo": self.repo,
            "proxy": {"dir": self.proxy.dir, "container": self.proxy.container},
            "stages": {self.stage.clone(): {"branch": self.branch}},
        });
        serde_json::to_string_pretty(&config).expect("a config serialises") + "\n"
    }
}

pub trait System {
    fn has(&self, program: &str) -> bool;
    fn current_exe(&self) -> Result<PathBuf, Failure>;
    fn container_exists(&self, name: &str) -> Result<bool, Failure>;
    fn start_proxy(&self, proxy: &Proxy) -> Result<(), Failure>;
    fn systemctl(&self, args: &[&str]) -> Result<(), Failure>;
    fn address(&self) -> String;
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Change {
    Created,
    Updated,
    Kept,
}

#[derive(Debug, Serialize)]
pub struct Done {
    pub what: &'static str,
    pub at: String,
    pub change: Change,
}

#[derive(Debug, Serialize)]
pub struct Initialised {
    pub app: String,
    pub stage: String,
    pub branch: String,
    pub steps: Vec<Done>,
}

pub fn run_on(setup: &Setup, system: &dyn System) -> Result<Reply<Initialised>, Failure> {
    let missing: Vec<&str> = NEEDS.into_iter().filter(|p| !system.has(p)).collect();
    if !missing.is_empty() {
        return Err(unavailable(format!(
            "init needs {} on this server; install {} first",
            NEEDS.join(", "),
            missing.join(" and ")
        )));
    }
    Target::new(&setup.app, &setup.stage, Sha::new("0"))?;
    let config_change = check_config(setup)?;

    let mut steps = Vec::new();
    let mut done = |what, at: &Path, change| {
        steps.push(Done {
            what,
            at: at.display().to_string(),
            change,
        });
        change
    };

    let binary = install_binary(setup, system)?;
    let binary = done("binary", &setup.binary, binary);
    let repo = make_repo(setup)?;
    done("repo", &setup.repo, repo);
    if let Some(owner) = &setup.owner {
        let change = own(&setup.repo, owner)?;
        let at = PathBuf::from(format!("{} {}", setup.repo.display(), owner.name));
        done("repo owner", &at, change);
    }
    let config = match config_change {
        Change::Kept => Change::Kept,
        _ => put(&setup.config, &setup.config_text())?,
    };
    let config = done("config", &setup.config, config);
    let caddyfile = setup.proxy.dir.join("Caddyfile");
    let proxy_file = if caddyfile.exists() {
        Change::Kept
    } else {
        put(&caddyfile, "import sites/*/Caddyfile\n")?
    };
    make_dir(&setup.proxy.dir.join("sites"))?;
    done("proxy config", &caddyfile, proxy_file);
    let container = if system.container_exists(&setup.proxy.container)? {
        Change::Kept
    } else {
        system.start_proxy(&setup.proxy)?;
        Change::Created
    };
    done("proxy", Path::new(&setup.proxy.container), container);
    let unit = put(&setup.unit, &setup.unit_text())?;
    done("daemon unit", &setup.unit, unit);

    let service = setup.service();
    if unit != Change::Kept {
        system.systemctl(&["daemon-reload"])?;
    }
    system.systemctl(&["enable", &service])?;
    let daemon = if [binary, config, unit].iter().any(|c| *c != Change::Kept) {
        system.systemctl(&["restart", &service])?;
        if unit == Change::Created {
            Change::Created
        } else {
            Change::Updated
        }
    } else {
        system.systemctl(&["start", &service])?;
        Change::Kept
    };
    done("daemon", Path::new(&service), daemon);

    let remote = format!("{}:{}", system.address(), setup.repo.display());
    let hint = |cmd: String, reason: &str| Hint {
        cmd,
        reason: reason.into(),
    };
    Ok(Reply {
        ok: true,
        body: Initialised {
            app: setup.app.clone(),
            stage: setup.stage.clone(),
            branch: setup.branch.clone(),
            steps,
        },
        next: vec![
            hint(
                format!("git remote add funade {remote}"),
                "run in the app's repository on your machine",
            ),
            hint(
                format!("git push funade {}", setup.branch),
                "the daemon deploys the pushed head",
            ),
            hint(
                "funade status".into(),
                "see the verdict of the first deploy",
            ),
        ],
    })
}

fn check_config(setup: &Setup) -> Result<Change, Failure> {
    if !setup.config.exists() {
        return Ok(Change::Created);
    }
    let config = Config::read(&setup.config)?;
    let path = setup.config.display();
    if config.app != setup.app {
        return Err(Failure::refused(format!(
            "{path} is set up for the app `{}`; one server runs one app",
            config.app
        )));
    }
    match config.stages.get(&setup.stage) {
        Some(follows) if follows.branch == setup.branch => Ok(Change::Kept),
        Some(follows) => Err(Failure::refused(format!(
            "the stage `{}` already follows the branch `{}` in {path}; edit the file to change it",
            setup.stage, follows.branch
        ))),
        None => Err(Failure::refused(format!(
            "{path} has no stage `{}`; its stages are: {}",
            setup.stage,
            config.stages.keys().cloned().collect::<Vec<_>>().join(", ")
        ))),
    }
}

fn install_binary(setup: &Setup, system: &dyn System) -> Result<Change, Failure> {
    let source = system.current_exe()?;
    if fs::canonicalize(&source).ok() == fs::canonicalize(&setup.binary).ok() {
        return Ok(Change::Kept);
    }
    let bytes = fs::read(&source).map_err(|e| io(&source, e))?;
    let change = put_bytes(&setup.binary, &bytes)?;
    set_executable(&setup.binary)?;
    Ok(change)
}

fn make_repo(setup: &Setup) -> Result<Change, Failure> {
    let repo = &setup.repo;
    if repo.exists() {
        return match crate::host::git(repo, &["rev-parse", "--git-dir"]) {
            Ok(_) => Ok(Change::Kept),
            Err(_) => Err(Failure::refused(format!(
                "{} exists and is not a git repository",
                repo.display()
            ))),
        };
    }
    let parent = repo.parent().unwrap_or(Path::new("/"));
    make_dir(parent)?;
    let path = repo.to_string_lossy();
    let head = format!("--initial-branch={}", setup.branch);
    run("git", &["init", "--quiet", "--bare", &head, &path], parent)?;
    Ok(Change::Created)
}

pub fn own(path: &Path, owner: &Owner) -> Result<Change, Failure> {
    let mut changed = false;
    let mut pending = vec![path.to_path_buf()];
    while let Some(path) = pending.pop() {
        let meta = fs::symlink_metadata(&path).map_err(|e| io(&path, e))?;
        if meta.uid() != owner.uid || meta.gid() != owner.gid {
            lchown(&path, Some(owner.uid), Some(owner.gid)).map_err(|e| io(&path, e))?;
            changed = true;
        }
        if meta.is_dir() {
            for entry in fs::read_dir(&path).map_err(|e| io(&path, e))? {
                pending.push(entry.map_err(|e| io(&path, e))?.path());
            }
        }
    }
    Ok(if changed {
        Change::Updated
    } else {
        Change::Kept
    })
}

fn put(path: &Path, text: &str) -> Result<Change, Failure> {
    put_bytes(path, text.as_bytes())
}

fn put_bytes(path: &Path, bytes: &[u8]) -> Result<Change, Failure> {
    let change = match fs::read(path) {
        Ok(old) if old == bytes => return Ok(Change::Kept),
        Ok(_) => Change::Updated,
        Err(_) => Change::Created,
    };
    if let Some(parent) = path.parent() {
        make_dir(parent)?;
    }
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let fresh = path.with_file_name(format!(".{name}.new"));
    fs::write(&fresh, bytes).map_err(|e| io(&fresh, e))?;
    fs::rename(&fresh, path).map_err(|e| io(path, e))?;
    Ok(change)
}

fn make_dir(dir: &Path) -> Result<(), Failure> {
    fs::create_dir_all(dir).map_err(|e| io(dir, e))
}

#[cfg(unix)]
fn set_executable(path: &Path) -> Result<(), Failure> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).map_err(|e| io(path, e))
}

#[cfg(not(unix))]
fn set_executable(_: &Path) -> Result<(), Failure> {
    Ok(())
}

fn unavailable(detail: String) -> Failure {
    Failure {
        code: Code::Unavailable,
        sha: None,
        live: None,
        detail,
    }
}

fn io(path: &Path, error: std::io::Error) -> Failure {
    let hint = match error.kind() {
        std::io::ErrorKind::PermissionDenied => "; run init as root",
        _ => "",
    };
    Failure::refused(format!("cannot write {}: {error}{hint}", path.display()))
}

pub struct Server;

impl System for Server {
    fn has(&self, program: &str) -> bool {
        let path = env::var_os("PATH").unwrap_or_default();
        env::split_paths(&path).any(|dir| dir.join(program).is_file())
    }

    fn current_exe(&self) -> Result<PathBuf, Failure> {
        env::current_exe()
            .map_err(|e| Failure::refused(format!("cannot find the running binary: {e}")))
    }

    fn container_exists(&self, name: &str) -> Result<bool, Failure> {
        let status = Command::new("docker")
            .args(["inspect", "--type", "container", name])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map_err(|e| unavailable(format!("`docker inspect` could not run: {e}")))?;
        Ok(status.success())
    }

    fn start_proxy(&self, proxy: &Proxy) -> Result<(), Failure> {
        let mount = format!("{}:/etc/caddy", proxy.dir.display());
        let args = [
            "run",
            "--detach",
            "--name",
            &proxy.container,
            "--restart",
            "unless-stopped",
            "--publish",
            "80:80",
            "--publish",
            "443:443",
            "--publish",
            "443:443/udp",
            "--volume",
            &mount,
            "--volume",
            "funade-caddy-data:/data",
            "caddy:2",
        ];
        run("docker", &args, Path::new("/"))?;
        Ok(())
    }

    fn systemctl(&self, args: &[&str]) -> Result<(), Failure> {
        run("systemctl", args, Path::new("/"))?;
        Ok(())
    }

    fn address(&self) -> String {
        let user = env::var("USER").unwrap_or_else(|_| "root".into());
        let named = |args: &[&str]| {
            let out = run("hostname", args, Path::new("/")).ok()?;
            Some(out.trim().to_owned()).filter(|host| !host.is_empty())
        };
        let host = named(&["-f"]).or_else(|| named(&[]));
        format!("{user}@{}", host.unwrap_or_else(|| "localhost".into()))
    }
}
