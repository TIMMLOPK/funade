use std::collections::BTreeMap;
use std::env;
use std::io::{self, BufRead, IsTerminal, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command as Process, Stdio};
use std::thread;

use serde::Serialize;
use serde_json::{Value, json};

use crate::add;
use crate::cli::{Cli, Command};
use crate::command::Output;
use crate::config::{Config, current_branch};
use crate::contract::{Code, Failure, Hint, Reply};
use crate::host::run;
use crate::init::BINARY;
use crate::key::{Rescue, SystemSsh};
use crate::release::validate_name;

pub const SETTING: &str = "funade.server";
pub const DEFAULT_STAGE: &str = "prod";
pub const VARIABLE: &str = "FUNADE_SERVER";
pub const REMOTE: &str = "funade";
pub const INSTALL_FAILED: i32 = 97;
const UNREACHABLE: i32 = 255;
const EXAMPLE: &str = "user@host";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Server(String);

impl Server {
    pub fn parse(text: &str) -> Result<Server, String> {
        let text = text.trim();
        let wrong = |why: &str| {
            Err(format!(
                "`{text}` is not an SSH address: {why}; write it like root@203.0.113.7, \
                 ssh://deploy@example.com:2222 or a Host alias from ~/.ssh/config"
            ))
        };
        let (scheme, rest) = match text.strip_prefix("ssh://") {
            Some(rest) => (true, rest),
            None => (false, text),
        };
        let allowed = |c: char| {
            c.is_ascii_alphanumeric() || "@.-_".contains(c) || (scheme && ":[]".contains(c))
        };
        if rest.is_empty() {
            return wrong("it is empty");
        }
        if rest.len() > 255 {
            return wrong("it is too long");
        }
        if !rest.chars().all(allowed) {
            return wrong("it may hold only letters, digits and @ . - _, and : [ ] after ssh://");
        }
        let (user, host) = match rest.split_once('@') {
            Some((user, host)) => (Some(user), host),
            None => (None, rest),
        };
        if user.is_some_and(|user| user.is_empty() || user.starts_with('-')) {
            return wrong("the user name before @ is empty or starts with a dash");
        }
        if host.is_empty() || host.starts_with('-') || host.contains('@') {
            return wrong("the host after @ is empty, starts with a dash or holds another @");
        }
        Ok(Server(text.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn git_url(&self, repo: &str) -> String {
        if self.0.starts_with("ssh://") {
            format!("{}{repo}", self.0)
        } else {
            format!("{}:{repo}", self.0)
        }
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Source {
    Flag,
    Variable,
    Setting,
    Asked,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub server: Server,
    pub source: Source,
    pub stage: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Entry {
    pub server: Option<String>,
    pub branch: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Remembered {
    pub every_stage: Option<String>,
    pub stages: BTreeMap<String, Entry>,
}

pub fn stage_key(stage: &str, field: &str) -> String {
    format!("funade.{stage}.{field}")
}

pub fn remembered(dir: &Path) -> Remembered {
    let mut found = Remembered::default();
    let Ok(text) = run(
        "git",
        &["config", "--local", "--get-regexp", r"^funade\."],
        dir,
    ) else {
        return found;
    };
    for line in text.lines() {
        let Some((key, value)) = line.split_once(' ') else {
            continue;
        };
        let value = Some(value.trim().to_owned()).filter(|value| !value.is_empty());
        if key == SETTING {
            found.every_stage = value;
            continue;
        }
        let Some((stage, field)) = key
            .strip_prefix("funade.")
            .and_then(|rest| rest.rsplit_once('.'))
        else {
            continue;
        };
        if validate_name("stage", stage).is_err() {
            continue;
        }
        let entry = found.stages.entry(stage.to_owned()).or_default();
        match field {
            "server" => entry.server = value,
            "branch" => entry.branch = value,
            _ => {}
        }
    }
    found.stages.retain(|_, entry| entry.server.is_some());
    found
}

impl Remembered {
    pub fn pick(&self, named: Option<&str>, branch: Option<&str>) -> Option<String> {
        if let Some(named) = named {
            return Some(named.to_owned());
        }
        let follows = branch.and_then(|branch| {
            self.stages
                .iter()
                .find(|(_, entry)| entry.branch.as_deref() == Some(branch))
        });
        if let Some((stage, _)) = follows {
            return Some(stage.clone());
        }
        let mut stages = self.stages.keys();
        match (stages.next(), stages.next()) {
            (Some(only), None) => Some(only.clone()),
            _ => None,
        }
    }

    pub fn server_for(&self, stage: Option<&str>) -> Option<(String, String)> {
        let own = stage.and_then(|stage| {
            let server = self.stages.get(stage)?.server.clone()?;
            Some((server, stage_key(stage, "server")))
        });
        own.or_else(|| Some((self.every_stage.clone()?, SETTING.to_owned())))
    }
}

pub fn interactive() -> bool {
    io::stdin().is_terminal() && io::stderr().is_terminal()
}

pub fn find(cli: &Cli, dir: &Path, interactive: bool) -> Result<Option<Found>, Output> {
    let found = |server: Server, source, stage: Option<String>| {
        Ok(Some(Found {
            server,
            source,
            stage,
        }))
    };
    let invalid = |problem: String| Err(Output::from(Failure::refused(problem)));
    if let Some(text) = &cli.server {
        return match Server::parse(text) {
            Ok(server) => found(server, Source::Flag, None),
            Err(problem) => invalid(problem),
        };
    }
    if let Some(text) = env::var(VARIABLE)
        .ok()
        .filter(|text| !text.trim().is_empty())
    {
        return match Server::parse(&text) {
            Ok(server) => found(server, Source::Variable, None),
            Err(problem) => invalid(format!("{VARIABLE} is set, but {problem}")),
        };
    }
    if Config::file().exists() {
        return Ok(None);
    }
    let init = matches!(cli.command, Command::Init { .. });
    let remembered = remembered(dir);
    let named = match (init, cli.stage.as_deref()) {
        (true, named) => Some(named.unwrap_or(DEFAULT_STAGE)),
        (false, named) => named,
    };
    let branch = current_branch(dir);
    let stage = remembered.pick(named, branch.as_deref());
    if let Some((text, key)) = remembered.server_for(stage.as_deref()) {
        return match Server::parse(&text) {
            Ok(server) => found(server, Source::Setting, stage),
            Err(problem) => invalid(format!(
                "the git setting {key} of this repository is set, but {problem}"
            )),
        };
    }
    if stage.is_none() && remembered.stages.len() > 1 {
        return Err(which_stage(&remembered, branch.as_deref()));
    }
    if init && env::consts::OS == "linux" && !interactive {
        return Ok(None);
    }
    if interactive && let Some(server) = ask(init, stage.as_deref()) {
        return found(server, Source::Asked, stage);
    }
    if init && env::consts::OS == "linux" {
        return Ok(None);
    }
    Err(no_server(cli, stage.as_deref()))
}

fn which_stage(remembered: &Remembered, branch: Option<&str>) -> Output {
    let on = branch.map_or_else(
        || "this checkout is on no branch".to_owned(),
        |branch| format!("no remembered stage follows the branch `{branch}`"),
    );
    let stages: Vec<String> = remembered
        .stages
        .iter()
        .map(|(stage, entry)| match &entry.branch {
            Some(branch) => format!("{stage} follows {branch}"),
            None => stage.clone(),
        })
        .collect();
    let next = remembered
        .stages
        .iter()
        .map(|(stage, entry)| {
            hint(
                format!("funade status --stage {stage}"),
                &format!(
                    "act on {stage}, on {}",
                    entry.server.as_deref().unwrap_or_default()
                ),
            )
        })
        .collect();
    failed(
        Failure::refused(format!(
            "{on} ({}); say which stage with --stage",
            stages.join(", ")
        )),
        next,
    )
}

fn ask(init: bool, stage: Option<&str>) -> Option<Server> {
    let mut err = io::stderr();
    let here = if init && env::consts::OS == "linux" {
        " Leave it empty to set up this machine."
    } else {
        ""
    };
    let what = stage.map_or_else(
        || "this app".to_owned(),
        |stage| format!("the `{stage}` stage of this app"),
    );
    let _ = writeln!(
        err,
        "Which server runs {what}? Give its SSH address, like root@203.0.113.7 \
         or a Host alias from ~/.ssh/config.{here}"
    );
    let mut lines = io::stdin().lock().lines();
    for _ in 0..3 {
        let _ = write!(err, "server: ");
        let _ = err.flush();
        let line = lines.next()?.ok()?;
        if line.trim().is_empty() {
            return None;
        }
        match Server::parse(&line) {
            Ok(server) => return Some(server),
            Err(problem) => {
                let _ = writeln!(err, "{problem}");
            }
        }
    }
    None
}

fn no_server(cli: &Cli, stage: Option<&str>) -> Output {
    let app = match &cli.command {
        Command::Init { app, .. } => app.clone(),
        _ => "<app>".into(),
    };
    let (what, flag) = match stage {
        Some(stage) => (format!("the stage `{stage}`"), format!(" --stage {stage}")),
        None => ("this repository".to_owned(), String::new()),
    };
    let failure = Failure::not_configured(format!(
        "no server is set for {what}, and this machine is not a Funade server \
         (there is no {}); give the server's SSH address with --server",
        Config::file().display()
    ));
    let next = vec![
        hint(
            format!("funade init {app}{flag} --server {EXAMPLE}"),
            "set up the server over SSH and remember it for this repository; ask the person for the address",
        ),
        hint(
            format!("funade status{flag} --server {EXAMPLE}"),
            "act on a server that is already set up",
        ),
    ];
    failed(failure, next)
}

pub fn forward(cli: &Cli, found: &Found, dir: &Path, interactive: bool) -> Output {
    match &cli.command {
        Command::Daemon => Failure::refused(
            "the daemon runs on the server as a service; `funade init` starts it there",
        )
        .into(),
        Command::Init { branch, .. } => {
            init(cli, found, dir, interactive, branch).unwrap_or_else(|output| output)
        }
        _ => {
            let args = forwarded_args(cli, found.stage.as_deref(), current_branch(dir));
            match call(&found.server, &script(&args), interactive) {
                Ok(output) => {
                    if found.source == Source::Asked {
                        let key = found
                            .stage
                            .as_deref()
                            .map_or_else(|| SETTING.to_owned(), |stage| stage_key(stage, "server"));
                        let _ = put_setting(&key, found.server.as_str(), dir);
                    }
                    output
                }
                Err(output) => output,
            }
        }
    }
}

pub fn forwarded_args(cli: &Cli, picked: Option<&str>, branch: Option<String>) -> Vec<String> {
    let init = matches!(cli.command, Command::Init { .. });
    let mut args: Vec<String> = Vec::new();
    let mut flag = |name: &str, value: &str| {
        args.push(format!("--{name}"));
        args.push(value.to_owned());
    };
    match (cli.stage.as_deref(), picked, init) {
        (Some(stage), _, _) | (None, Some(stage), false) => flag("stage", stage),
        (None, _, true) => {}
        (None, None, false) => {
            if let Some(branch) = branch {
                flag("caller-branch", &branch);
            }
        }
    }
    let mut tail: Vec<String> = Vec::new();
    match &cli.command {
        Command::Init { app, branch, repo } => {
            tail.extend([
                "init".into(),
                app.clone(),
                "--branch".into(),
                branch.clone(),
            ]);
            if let Some(repo) = repo {
                tail.extend(["--repo".into(), repo.display().to_string()]);
            }
        }
        Command::Status => tail.push("status".into()),
        Command::Plan => tail.push("plan".into()),
        Command::Deploy => tail.push("deploy".into()),
        Command::Daemon => tail.push("daemon".into()),
        Command::Servers => tail.push("servers".into()),
        Command::Add { item, .. } => tail.extend(["add".into(), "--".into(), item.clone()]),
        Command::Logs {
            service,
            errors,
            build,
            release,
        } => {
            tail.push("logs".into());
            if *errors {
                tail.push("--errors".into());
            }
            if *build {
                tail.push("--build".into());
            }
            if let Some(release) = release {
                tail.extend(["--release".into(), release.clone()]);
            }
            if let Some(service) = service {
                tail.extend(["--".into(), service.clone()]);
            }
        }
        Command::Rollback { to } => {
            tail.push("rollback".into());
            if let Some(to) = to {
                tail.extend(["--".into(), to.clone()]);
            }
        }
    }
    args.extend(tail);
    args
}

pub fn quote(word: &str) -> String {
    format!("'{}'", word.replace('\'', r"'\''"))
}

const AS_ROOT: &str =
    "as_root() { if [ \"$(id -u)\" -eq 0 ]; then \"$@\"; else sudo -n \"$@\"; fi; }; trap '' HUP";

fn invocation(args: &[String]) -> String {
    let line: Vec<String> = std::iter::once(BINARY)
        .chain(args.iter().map(String::as_str))
        .map(quote)
        .collect();
    format!("as_root env FUNADE_JSON=1 {}", line.join(" "))
}

pub fn script(args: &[String]) -> String {
    format!("{AS_ROOT}; {}", invocation(args))
}

pub fn install_script(args: &[String]) -> String {
    let version = env!("CARGO_PKG_VERSION");
    let (pin, url) = if version == "0.0.0" {
        (
            String::new(),
            "https://github.com/TIMMLOPK/funade/releases/latest/download/install.sh".to_owned(),
        )
    } else {
        (
            format!("v{version}"),
            format!("https://github.com/TIMMLOPK/funade/releases/download/v{version}/install.sh"),
        )
    };
    let binary = quote(BINARY);
    let wanted = quote(&format!("funade {version}"));
    let stale = if pin.is_empty() {
        String::new()
    } else {
        format!(" || [ \"$({binary} --version 2>/dev/null)\" != {wanted} ]")
    };
    format!(
        "{AS_ROOT}; if [ ! -x {binary} ]{stale}; then \
         installer=$(mktemp) || exit {INSTALL_FAILED}; \
         curl -fsSL --proto '=https' --tlsv1.2 -o \"$installer\" {url} >&2 \
         && as_root env FUNADE_VERSION={pin} sh \"$installer\" >&2; \
         installed=$?; rm -f \"$installer\"; [ $installed -eq 0 ] || exit {INSTALL_FAILED}; fi; {}",
        invocation(args),
        url = quote(&url),
        pin = quote(&pin),
    )
}

struct Reached {
    stdout: String,
    stderr: String,
    code: Option<i32>,
}

fn ssh(server: &Server, script: &str, interactive: bool) -> Result<Reached, Output> {
    let mut command = Process::new("ssh");
    if !interactive {
        command.args(["-o", "BatchMode=yes"]);
    }
    command
        .args(["-o", "ConnectTimeout=15", "-o", "ServerAliveInterval=30"])
        .args(["--", server.as_str(), script])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let no_ssh = |error: io::Error| {
        Output::from(unavailable(format!(
            "`ssh` could not run on this machine: {error}; install an OpenSSH client"
        )))
    };
    let mut child = command.spawn().map_err(no_ssh)?;
    let errors = child.stderr.take().expect("stderr is piped");
    let echo = thread::spawn(move || tee(errors, interactive));
    let ran = child.wait_with_output().map_err(no_ssh)?;
    Ok(Reached {
        stdout: String::from_utf8_lossy(&ran.stdout).into_owned(),
        stderr: echo.join().unwrap_or_default(),
        code: ran.status.code(),
    })
}

fn tee(mut from: impl Read, show: bool) -> String {
    let mut seen = Vec::new();
    let mut chunk = [0; 4096];
    loop {
        match from.read(&mut chunk) {
            Ok(0) => break,
            Ok(read) => {
                if show {
                    let _ = io::stderr().write_all(&chunk[..read]);
                }
                seen.extend_from_slice(&chunk[..read]);
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => break,
        }
    }
    String::from_utf8_lossy(&seen).into_owned()
}

fn call(server: &Server, script: &str, interactive: bool) -> Result<Output, Output> {
    let reached = ssh(server, script, interactive)?;
    read(server, &reached, interactive).map(|(ok, json)| Output { ok, json })
}

fn read(server: &Server, reached: &Reached, interactive: bool) -> Result<(bool, String), Output> {
    if reached.code == Some(UNREACHABLE) {
        return Err(unreachable(server, &reached.stderr, interactive));
    }
    let reply = reached.stdout.trim();
    if let Ok(Value::Object(fields)) = serde_json::from_str::<Value>(reply)
        && let Some(Value::Bool(ok)) = fields.get("ok")
    {
        return Ok((*ok, reply.to_owned()));
    }
    Err(no_reply(server, reached, interactive))
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Login {
    Ok,
    Refused,
    HostKeyUnknown,
    HostKeyChanged,
    Unreachable,
}

impl Login {
    pub fn from_stderr(stderr: &str) -> Login {
        if stderr.contains("REMOTE HOST IDENTIFICATION HAS CHANGED") {
            Login::HostKeyChanged
        } else if stderr.contains("Host key verification failed") {
            Login::HostKeyUnknown
        } else if stderr.contains("Permission denied") {
            Login::Refused
        } else {
            Login::Unreachable
        }
    }
}

pub fn check_login(dest: &str) -> (Login, String) {
    let ran = Process::new("ssh")
        .args(["-o", "BatchMode=yes", "-o", "ConnectTimeout=10"])
        .args(["--", dest, "true"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .output();
    match ran {
        Ok(ran) if ran.status.success() => (Login::Ok, String::new()),
        Ok(ran) => {
            let stderr = String::from_utf8_lossy(&ran.stderr);
            (Login::from_stderr(&stderr), last_lines(&stderr))
        }
        Err(error) => (Login::Unreachable, format!("`ssh` could not run: {error}")),
    }
}

fn unreachable(server: &Server, stderr: &str, interactive: bool) -> Output {
    let dest = server.as_str();
    let login = hint(
        format!("ssh {dest}"),
        "a person logs in once by hand to see the problem; Funade only uses the SSH access you already have",
    );
    let (why, next) = match Login::from_stderr(stderr) {
        Login::HostKeyChanged => (
            "the server's host key changed since you last connected; this can be an attack, so nothing was sent. Confirm the new key with whoever runs the server before you trust it",
            vec![hint(
                format!("ssh-keygen -R {}", host_of(dest)),
                "a person removes the old key only after confirming the server really changed",
            )],
        ),
        Login::HostKeyUnknown => (
            "this machine has never seen the server's host key, and Funade never skips that check",
            vec![hint(
                format!("ssh {dest}"),
                "a person connects once, checks the fingerprint and accepts it; then run the command again",
            )],
        ),
        Login::Refused => (
            "the server refused every SSH key that `ssh` on this machine offered; apps like Termius keep their own keys, which `ssh` cannot use, and Funade logs in only with keys, never a password",
            vec![
                hint(
                    format!("ssh -i <key-file> {dest}"),
                    "a cloud server such as EC2 takes only the key pair it was made with: log in with that key file, then name it as IdentityFile for this host in ~/.ssh/config",
                ),
                hint(
                    format!("ssh-copy-id {dest}"),
                    "a person who can already log in another way adds their public key to the server",
                ),
            ],
        ),
        Login::Ok | Login::Unreachable => ("the server could not be reached over SSH", vec![login]),
    };
    failed(
        unavailable(format!("{why}:\n{}", said(stderr, interactive))),
        next,
    )
}

fn said(stderr: &str, interactive: bool) -> String {
    if interactive {
        "ssh's message is above".to_owned()
    } else {
        last_lines(stderr)
    }
}

fn no_reply(server: &Server, reached: &Reached, interactive: bool) -> Output {
    let dest = server.as_str();
    let said = said(&reached.stderr, interactive);
    if reached.code == Some(INSTALL_FAILED) {
        return failed(
            unavailable(format!(
                "installing funade on {dest} failed; the server needs curl and access to github.com:\n{said}"
            )),
            vec![hint(format!("ssh {dest}"), "a person looks at the server")],
        );
    }
    if reached.stderr.contains("sudo:") {
        return failed(
            Failure::refused(format!(
                "funade runs as root on the server, and sudo there asks for a password, which Funade never sends:\n{said}"
            )),
            vec![hint(
                format!("funade status --server root@{}", host_of(dest)),
                "log in as root instead, or allow passwordless sudo for this user",
            )],
        );
    }
    if reached.code == Some(127) {
        return failed(
            Failure::not_configured(format!("funade is not installed on {dest}:\n{said}")),
            vec![hint(
                format!("funade init <app> --server {dest}"),
                "install funade on the server and set it up",
            )],
        );
    }
    failed(
        unavailable(format!(
            "funade on {dest} gave no reply; it may be older than this one:\n{said}"
        )),
        vec![hint(
            format!("funade init <app> --server {dest}"),
            "set the server up again, which installs funade there if it is missing",
        )],
    )
}

pub fn host_of(dest: &str) -> &str {
    let bare = dest.strip_prefix("ssh://").unwrap_or(dest);
    let host = bare.rsplit_once('@').map_or(bare, |(_, host)| host);
    match host.strip_prefix('[') {
        Some(rest) => rest.split(']').next().unwrap_or(rest),
        None => host.split(':').next().unwrap_or(host),
    }
}

fn last_lines(text: &str) -> String {
    let lines: Vec<&str> = text
        .lines()
        .filter(|line| !line.trim().is_empty())
        .collect();
    lines[lines.len().saturating_sub(12)..].join("\n")
}

fn init(
    cli: &Cli,
    found: &Found,
    dir: &Path,
    interactive: bool,
    branch: &str,
) -> Result<Output, Output> {
    if run("git", &["rev-parse", "--show-toplevel"], dir).is_err() {
        return Err(Failure::refused(
            "run init inside the app's git repository, so funade can remember the server for it",
        )
        .into());
    }
    let script = install_script(&forwarded_args(cli, None, None));
    let mut server = found.server.clone();
    let mut reached = ssh(&server, &script, interactive)?;
    if interactive
        && refused_key(&reached)
        && let Some(alias) = rescue_key(cli, found)
    {
        server = alias;
        reached = ssh(&server, &script, interactive)?;
    }
    let (ok, json) = read(&server, &reached, interactive)?;
    if !ok {
        return Ok(Output { ok, json });
    }
    let mut reply: Value = serde_json::from_str(&json).expect("the reply was read as JSON");
    let Some(repo) = reply["steps"]
        .as_array()
        .and_then(|steps| steps.iter().find(|step| step["what"] == "repo"))
        .and_then(|step| step["at"].as_str())
        .filter(|repo| repo.starts_with('/'))
        .map(str::to_owned)
    else {
        return Err(failed(
            unavailable(format!(
                "{} answered init without naming its git repository; it may run an older funade, so nothing was remembered here",
                server.as_str()
            )),
            vec![hint(
                format!("ssh {}", server.as_str()),
                "a person checks the version of funade on the server",
            )],
        ));
    };
    let stage = reply["stage"]
        .as_str()
        .filter(|stage| validate_name("stage", stage).is_ok())
        .map_or_else(
            || cli.stage.clone().unwrap_or_else(|| DEFAULT_STAGE.into()),
            str::to_owned,
        );
    let branch = reply["branch"].as_str().unwrap_or(branch).to_owned();
    let server_key = stage_key(&stage, "server");
    let setting = put_setting(&server_key, server.as_str(), dir)?;
    let branch_setting = put_setting(&stage_key(&stage, "branch"), &branch, dir)?;
    let setting = match (setting, branch_setting) {
        ("kept", "kept") => "kept",
        ("created", _) => "created",
        _ => "updated",
    };
    let url = server.git_url(&repo);
    let mut next = Vec::new();
    let (remote, change) = add_remote(&stage, &url, dir, &mut next)?;
    let filled = add::fill_missing(&add::root_of(dir), &mut || add::ask_domain(interactive));
    next.extend(filled.next);
    if let Some(steps) = reply["steps"].as_array_mut() {
        steps.push(json!({"what": "server setting", "at": format!(".git/config {server_key}"), "change": setting}));
        steps
            .push(json!({"what": "git remote", "at": format!("{remote} {url}"), "change": change}));
        steps.extend(filled.steps);
    }
    next.push(hint(
        format!("git push {remote} {branch}"),
        "the daemon on the server deploys the pushed head",
    ));
    let status = if remembered(dir).stages.len() > 1 {
        format!("funade status --stage {stage}")
    } else {
        "funade status".into()
    };
    next.push(hint(status, "see whether the first deploy went live"));
    reply["next"] = serde_json::to_value(next).expect("hints serialise");
    Ok(Output {
        ok: true,
        json: serde_json::to_string_pretty(&reply).expect("a reply serialises"),
    })
}

fn refused_key(reached: &Reached) -> bool {
    reached.code == Some(UNREACHABLE) && reached.stderr.contains("Permission denied")
}

fn rescue_key(cli: &Cli, found: &Found) -> Option<Server> {
    let Command::Init { app, .. } = &cli.command else {
        return None;
    };
    let stage = found
        .stage
        .as_deref()
        .or(cli.stage.as_deref())
        .unwrap_or(DEFAULT_STAGE);
    let home = PathBuf::from(env::var_os("HOME")?);
    let alias = Rescue {
        home: &home,
        ssh: &SystemSsh,
        input: &mut io::stdin().lock(),
        out: &mut io::stderr(),
    }
    .run(found.server.as_str(), &format!("funade-{app}-{stage}"))?;
    Server::parse(&alias).ok()
}

fn add_remote(
    stage: &str,
    url: &str,
    dir: &Path,
    next: &mut Vec<Hint>,
) -> Result<(String, &'static str), Output> {
    let names = [REMOTE.to_owned(), format!("{REMOTE}-{stage}")];
    let mut taken = Vec::new();
    for name in &names {
        match run("git", &["remote", "get-url", name], dir) {
            Ok(had) if had.trim() == url => return Ok((name.clone(), "kept")),
            Ok(had) => taken.push(had.trim().to_owned()),
            Err(_) => {
                run("git", &["remote", "add", name, url], dir).map_err(|error| {
                    Output::from(Failure::refused(format!(
                        "the server is set up, but adding the git remote {name} failed: {error}"
                    )))
                })?;
                return Ok((name.clone(), "created"));
            }
        }
    }
    let name = names[1].clone();
    next.push(hint(
        format!("git remote set-url {name} {url}"),
        &format!(
            "the git remote `{name}` points at {}, not this server; change it if that is old",
            taken[1]
        ),
    ));
    Ok((name, "kept"))
}

fn put_setting(key: &str, value: &str, dir: &Path) -> Result<&'static str, Output> {
    let had = run("git", &["config", "--local", "--get", key], dir)
        .ok()
        .map(|had| had.trim().to_owned());
    if had.as_deref() == Some(value) {
        return Ok("kept");
    }
    run("git", &["config", "--local", key, value], dir).map_err(|error| {
        Output::from(Failure::refused(format!(
            "the server answered, but remembering it in .git/config failed: {error}"
        )))
    })?;
    Ok(if had.is_some() { "updated" } else { "created" })
}

fn hint(cmd: String, reason: &str) -> Hint {
    Hint {
        cmd,
        reason: reason.into(),
    }
}

fn unavailable(detail: String) -> Failure {
    Failure {
        code: Code::Unavailable,
        sha: None,
        live: None,
        detail,
    }
}

fn failed(failure: Failure, next: Vec<Hint>) -> Output {
    Reply {
        ok: false,
        body: failure,
        next,
    }
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reply(output: &Output) -> Value {
        serde_json::from_str(&output.json).unwrap()
    }

    #[test]
    fn a_refused_key_is_named_even_when_ssh_spoke_to_the_terminal() {
        let server = Server::parse("ec2-user@h").unwrap();
        let stderr = "Warning: Permanently added 'h' (ED25519) to the list of known hosts.\n\
                      ec2-user@h: Permission denied (publickey,gssapi-keyex,gssapi-with-mic).\n";

        let got = reply(&unreachable(&server, stderr, true));

        assert_eq!(got["code"], "unavailable");
        let detail = got["detail"].as_str().unwrap();
        assert!(detail.contains("refused every SSH key"), "{detail}");
        assert!(detail.ends_with("ssh's message is above"), "{detail}");
        assert!(!detail.contains("Permission denied"), "{detail}");
        assert_eq!(got["next"][0]["cmd"], "ssh -i <key-file> ec2-user@h");
        assert_eq!(got["next"][1]["cmd"], "ssh-copy-id ec2-user@h");
    }

    #[test]
    fn tee_keeps_every_byte_it_passes_on() {
        let text = "line one\nline two\n".repeat(1000);

        assert_eq!(tee(text.as_bytes(), false), text);
    }
}
