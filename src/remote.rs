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
use crate::key::{KeySetup, SystemSsh};
use crate::release::validate_name;

pub const SETTING: &str = "funade.server";
pub const DEFAULT_STAGE: &str = "prod";
pub const VARIABLE: &str = "FUNADE_SERVER";
pub const REMOTE: &str = "funade";
pub const INSTALL_FAILED: i32 = 97;
const UNREACHABLE: i32 = 255;
const EXAMPLE_SERVER: &str = "user@host";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Server(String);

impl Server {
    pub fn parse(text: &str) -> Result<Server, String> {
        let text = text.trim();
        let invalid = |reason: &str| {
            Err(format!(
                "`{text}` is not an SSH address: {reason}; use a format like root@203.0.113.7, \
                 ssh://deploy@example.com:2222, or a Host alias from ~/.ssh/config"
            ))
        };
        let (has_scheme, rest) = match text.strip_prefix("ssh://") {
            Some(rest) => (true, rest),
            None => (false, text),
        };
        let is_allowed = |c: char| {
            c.is_ascii_alphanumeric() || "@.-_".contains(c) || (has_scheme && ":[]".contains(c))
        };
        if rest.is_empty() {
            return invalid("it is empty");
        }
        if rest.len() > 255 {
            return invalid("it is too long");
        }
        if !rest.chars().all(is_allowed) {
            return invalid("it may contain only letters, digits, @ . - _, and : [ ] after ssh://");
        }
        let (user, host) = match rest.split_once('@') {
            Some((user, host)) => (Some(user), host),
            None => (None, rest),
        };
        if user.is_some_and(|user| user.is_empty() || user.starts_with('-')) {
            return invalid("the user name before @ is empty or starts with a dash");
        }
        if host.is_empty() || host.starts_with('-') || host.contains('@') {
            return invalid("the host after @ is empty, starts with a dash, or contains another @");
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
    EnvVar,
    GitConfig,
    Prompt,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteTarget {
    pub server: Server,
    pub source: Source,
    pub stage: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StageServer {
    pub server: Option<String>,
    pub branch: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SavedServers {
    pub default_server: Option<String>,
    pub stages: BTreeMap<String, StageServer>,
}

pub fn stage_key(stage: &str, field: &str) -> String {
    format!("funade.{stage}.{field}")
}

pub fn load_saved_servers(dir: &Path) -> SavedServers {
    let mut saved = SavedServers::default();
    let Ok(text) = run(
        "git",
        &["config", "--local", "--get-regexp", r"^funade\."],
        dir,
    ) else {
        return saved;
    };
    for line in text.lines() {
        let Some((key, value)) = line.split_once(' ') else {
            continue;
        };
        let value = Some(value.trim().to_owned()).filter(|value| !value.is_empty());
        if key == SETTING {
            saved.default_server = value;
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
        let entry = saved.stages.entry(stage.to_owned()).or_default();
        match field {
            "server" => entry.server = value,
            "branch" => entry.branch = value,
            _ => {}
        }
    }
    saved.stages.retain(|_, entry| entry.server.is_some());
    saved
}

impl SavedServers {
    pub fn select_stage(&self, explicit: Option<&str>, branch: Option<&str>) -> Option<String> {
        if let Some(stage) = explicit {
            return Some(stage.to_owned());
        }
        let matching = branch.and_then(|branch| {
            self.stages
                .iter()
                .find(|(_, entry)| entry.branch.as_deref() == Some(branch))
        });
        if let Some((stage, _)) = matching {
            return Some(stage.clone());
        }
        let mut stages = self.stages.keys();
        match (stages.next(), stages.next()) {
            (Some(only), None) => Some(only.clone()),
            _ => None,
        }
    }

    pub fn server_for(&self, stage: Option<&str>) -> Option<(String, String)> {
        let stage_server = stage.and_then(|stage| {
            let server = self.stages.get(stage)?.server.clone()?;
            Some((server, stage_key(stage, "server")))
        });
        stage_server.or_else(|| Some((self.default_server.clone()?, SETTING.to_owned())))
    }
}

pub fn interactive() -> bool {
    io::stdin().is_terminal() && io::stderr().is_terminal()
}

pub fn resolve_target(
    cli: &Cli,
    dir: &Path,
    interactive: bool,
) -> Result<Option<RemoteTarget>, Output> {
    let target = |server: Server, source, stage: Option<String>| {
        Ok(Some(RemoteTarget {
            server,
            source,
            stage,
        }))
    };
    let invalid = |problem: String| Err(Output::from(Failure::refused(problem)));
    if let Some(text) = &cli.server {
        return match Server::parse(text) {
            Ok(server) => target(server, Source::Flag, None),
            Err(problem) => invalid(problem),
        };
    }
    if let Some(text) = env::var(VARIABLE)
        .ok()
        .filter(|text| !text.trim().is_empty())
    {
        return match Server::parse(&text) {
            Ok(server) => target(server, Source::EnvVar, None),
            Err(problem) => invalid(format!("{VARIABLE} is set, but {problem}")),
        };
    }
    if Config::file().exists() {
        return Ok(None);
    }
    let is_init = matches!(cli.command, Command::Init { .. });
    let saved = load_saved_servers(dir);
    let explicit_stage = match (is_init, cli.stage.as_deref()) {
        (true, named) => Some(named.unwrap_or(DEFAULT_STAGE)),
        (false, named) => named,
    };
    let branch = current_branch(dir);
    let stage = saved.select_stage(explicit_stage, branch.as_deref());
    if let Some((text, key)) = saved.server_for(stage.as_deref()) {
        return match Server::parse(&text) {
            Ok(server) => target(server, Source::GitConfig, stage),
            Err(problem) => invalid(format!(
                "the git setting {key} in this repository is invalid: {problem}"
            )),
        };
    }
    if stage.is_none() && saved.stages.len() > 1 {
        return Err(ambiguous_stage_error(&saved, branch.as_deref()));
    }
    if is_init && env::consts::OS == "linux" && !interactive {
        return Ok(None);
    }
    if interactive && let Some(server) = prompt_server(is_init, stage.as_deref()) {
        return target(server, Source::Prompt, stage);
    }
    if is_init && env::consts::OS == "linux" {
        return Ok(None);
    }
    Err(missing_server_error(cli, stage.as_deref()))
}

fn ambiguous_stage_error(saved: &SavedServers, branch: Option<&str>) -> Output {
    let context = branch.map_or_else(
        || "this checkout is not on any branch".to_owned(),
        |branch| format!("no saved stage follows the branch `{branch}`"),
    );
    let stages: Vec<String> = saved
        .stages
        .iter()
        .map(|(stage, entry)| match &entry.branch {
            Some(branch) => format!("{stage} follows {branch}"),
            None => stage.clone(),
        })
        .collect();
    let next = saved
        .stages
        .iter()
        .map(|(stage, entry)| {
            hint(
                format!("funade status --stage {stage}"),
                &format!(
                    "target {stage} on {}",
                    entry.server.as_deref().unwrap_or_default()
                ),
            )
        })
        .collect();
    failed(
        Failure::refused(format!(
            "{context} ({}); specify a stage with --stage",
            stages.join(", ")
        )),
        next,
    )
}

fn prompt_server(is_init: bool, stage: Option<&str>) -> Option<Server> {
    let mut err = io::stderr();
    let local_note = if is_init && env::consts::OS == "linux" {
        " Leave empty to set up this machine."
    } else {
        ""
    };
    let label = stage.map_or_else(
        || "this app".to_owned(),
        |stage| format!("stage `{stage}`"),
    );
    let _ = writeln!(
        err,
        "Which server runs {label}? Enter its SSH address (e.g. root@203.0.113.7 \
         or a Host alias from ~/.ssh/config).{local_note}"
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

fn missing_server_error(cli: &Cli, stage: Option<&str>) -> Output {
    let app = match &cli.command {
        Command::Init { app, .. } => app.clone(),
        _ => "<app>".into(),
    };
    let (scope, flag) = match stage {
        Some(stage) => (format!("stage `{stage}`"), format!(" --stage {stage}")),
        None => ("this repository".to_owned(), String::new()),
    };
    let failure = Failure::not_configured(format!(
        "no server is configured for {scope}, and this machine is not a Funade server \
         ({} not found); pass the server's SSH address with --server",
        Config::file().display()
    ));
    let next = vec![
        hint(
            format!("funade init {app}{flag} --server {EXAMPLE_SERVER}"),
            "set up the server over SSH and save it for this repository",
        ),
        hint(
            format!("funade status{flag} --server {EXAMPLE_SERVER}"),
            "connect to a server that is already set up",
        ),
    ];
    failed(failure, next)
}

pub fn forward(cli: &Cli, target: &RemoteTarget, dir: &Path, interactive: bool) -> Output {
    match &cli.command {
        Command::Daemon => Failure::refused(
            "the daemon runs on the server as a service; `funade init` starts it there",
        )
        .into(),
        Command::Init { branch, .. } => {
            forward_init(cli, target, dir, interactive, branch).unwrap_or_else(|output| output)
        }
        _ => {
            let args = forwarded_args(cli, target.stage.as_deref(), current_branch(dir));
            match exec_remote(&target.server, &remote_command(&args), interactive) {
                Ok(output) => {
                    if target.source == Source::Prompt {
                        let key = target
                            .stage
                            .as_deref()
                            .map_or_else(|| SETTING.to_owned(), |stage| stage_key(stage, "server"));
                        let _ = set_git_config(&key, target.server.as_str(), dir);
                    }
                    output
                }
                Err(output) => output,
            }
        }
    }
}

pub fn forwarded_args(cli: &Cli, picked: Option<&str>, branch: Option<String>) -> Vec<String> {
    let is_init = matches!(cli.command, Command::Init { .. });
    let mut args: Vec<String> = Vec::new();
    let mut push_flag = |name: &str, value: &str| {
        args.push(format!("--{name}"));
        args.push(value.to_owned());
    };
    match (cli.stage.as_deref(), picked, is_init) {
        (Some(stage), _, _) | (None, Some(stage), false) => push_flag("stage", stage),
        (None, _, true) => {}
        (None, None, false) => {
            if let Some(branch) = branch {
                push_flag("caller-branch", &branch);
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

pub fn remote_command(args: &[String]) -> String {
    format!("{AS_ROOT}; {}", invocation(args))
}

pub fn install_and_run_command(args: &[String]) -> String {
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
    let expected = quote(&format!("funade {version}"));
    let version_check = if pin.is_empty() {
        String::new()
    } else {
        format!(" || [ \"$({binary} --version 2>/dev/null)\" != {expected} ]")
    };
    format!(
        "{AS_ROOT}; if [ ! -x {binary} ]{version_check}; then \
         installer=$(mktemp) || exit {INSTALL_FAILED}; \
         curl -fsSL --proto '=https' --tlsv1.2 -o \"$installer\" {url} >&2 \
         && as_root env FUNADE_VERSION={pin} sh \"$installer\" >&2; \
         installed=$?; rm -f \"$installer\"; [ $installed -eq 0 ] || exit {INSTALL_FAILED}; fi; {}",
        invocation(args),
        url = quote(&url),
        pin = quote(&pin),
    )
}

struct SshOutput {
    stdout: String,
    stderr: String,
    code: Option<i32>,
}

fn run_ssh(server: &Server, script: &str, interactive: bool) -> Result<SshOutput, Output> {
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
    let stderr_pipe = child.stderr.take().expect("stderr is piped");
    let echo = thread::spawn(move || tee(stderr_pipe, interactive));
    let output = child.wait_with_output().map_err(no_ssh)?;
    Ok(SshOutput {
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: echo.join().unwrap_or_default(),
        code: output.status.code(),
    })
}

fn tee(mut from: impl Read, show: bool) -> String {
    let mut collected = Vec::new();
    let mut chunk = [0; 4096];
    loop {
        match from.read(&mut chunk) {
            Ok(0) => break,
            Ok(read) => {
                if show {
                    let _ = io::stderr().write_all(&chunk[..read]);
                }
                collected.extend_from_slice(&chunk[..read]);
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => break,
        }
    }
    String::from_utf8_lossy(&collected).into_owned()
}

fn exec_remote(server: &Server, script: &str, interactive: bool) -> Result<Output, Output> {
    let ssh_output = run_ssh(server, script, interactive)?;
    parse_reply(server, &ssh_output, interactive).map(|(ok, json)| Output { ok, json })
}

fn parse_reply(
    server: &Server,
    ssh_output: &SshOutput,
    interactive: bool,
) -> Result<(bool, String), Output> {
    if ssh_output.code == Some(UNREACHABLE) {
        return Err(ssh_error(server, &ssh_output.stderr, interactive));
    }
    let reply = ssh_output.stdout.trim();
    if let Ok(Value::Object(fields)) = serde_json::from_str::<Value>(reply)
        && let Some(Value::Bool(ok)) = fields.get("ok")
    {
        return Ok((*ok, reply.to_owned()));
    }
    Err(invalid_reply_error(server, ssh_output, interactive))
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
    let output = Process::new("ssh")
        .args(["-o", "BatchMode=yes", "-o", "ConnectTimeout=10"])
        .args(["--", dest, "true"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .output();
    match output {
        Ok(output) if output.status.success() => (Login::Ok, String::new()),
        Ok(output) => {
            let stderr = String::from_utf8_lossy(&output.stderr);
            (Login::from_stderr(&stderr), last_lines(&stderr))
        }
        Err(error) => (Login::Unreachable, format!("`ssh` could not run: {error}")),
    }
}

fn ssh_error(server: &Server, stderr: &str, interactive: bool) -> Output {
    let dest = server.as_str();
    let login_hint = hint(
        format!("ssh {dest}"),
        "log in manually to diagnose the connection; Funade uses your existing SSH configuration",
    );
    let (reason, next) = match Login::from_stderr(stderr) {
        Login::HostKeyChanged => (
            "the server's host key changed since you last connected; this can indicate an attack, so nothing was sent. Verify the new key before trusting it",
            vec![hint(
                format!("ssh-keygen -R {}", host_of(dest)),
                "remove the old host key only after confirming the server changed",
            )],
        ),
        Login::HostKeyUnknown => (
            "this machine has never seen the server's host key, and Funade never skips host key verification",
            vec![hint(
                format!("ssh {dest}"),
                "connect once, verify the fingerprint, and accept it, then re-run the command",
            )],
        ),
        Login::Refused => (
            "the server refused every SSH key that `ssh` on this machine offered; apps like Termius keep their own keys, which `ssh` cannot use, and Funade authenticates only with keys, never a password",
            vec![
                hint(
                    format!("ssh -i <key-file> {dest}"),
                    "cloud servers such as EC2 require their assigned key pair; test with that key file, then add it as IdentityFile in ~/.ssh/config",
                ),
                hint(
                    format!("ssh-copy-id {dest}"),
                    "install your public key on the server if you can log in another way",
                ),
            ],
        ),
        Login::Ok | Login::Unreachable => (
            "the server could not be reached over SSH",
            vec![login_hint],
        ),
    };
    failed(
        unavailable(format!(
            "{reason}:\n{}",
            format_ssh_stderr(stderr, interactive)
        )),
        next,
    )
}

fn format_ssh_stderr(stderr: &str, interactive: bool) -> String {
    if interactive {
        "ssh output shown above".to_owned()
    } else {
        last_lines(stderr)
    }
}

fn invalid_reply_error(server: &Server, ssh_output: &SshOutput, interactive: bool) -> Output {
    let dest = server.as_str();
    let stderr_summary = format_ssh_stderr(&ssh_output.stderr, interactive);
    if ssh_output.code == Some(INSTALL_FAILED) {
        return failed(
            unavailable(format!(
                "installing funade on {dest} failed; the server needs curl and access to github.com:\n{stderr_summary}"
            )),
            vec![hint(
                format!("ssh {dest}"),
                "connect to the server and inspect the failure",
            )],
        );
    }
    if ssh_output.stderr.contains("sudo:") {
        return failed(
            Failure::refused(format!(
                "funade runs as root on the server, and sudo prompted for a password, which Funade never sends:\n{stderr_summary}"
            )),
            vec![hint(
                format!("funade status --server root@{}", host_of(dest)),
                "log in as root instead, or configure passwordless sudo for this user",
            )],
        );
    }
    if ssh_output.code == Some(127) {
        return failed(
            Failure::not_configured(format!("funade is not installed on {dest}:\n{stderr_summary}")),
            vec![hint(
                format!("funade init <app> --server {dest}"),
                "install funade on the server and initialize it",
            )],
        );
    }
    failed(
        unavailable(format!(
            "funade on {dest} returned an invalid reply; it may be an older version:\n{stderr_summary}"
        )),
        vec![hint(
            format!("funade init <app> --server {dest}"),
            "re-run init to install or update funade on the server",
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

fn forward_init(
    cli: &Cli,
    target: &RemoteTarget,
    dir: &Path,
    interactive: bool,
    branch: &str,
) -> Result<Output, Output> {
    if run("git", &["rev-parse", "--show-toplevel"], dir).is_err() {
        return Err(Failure::refused(
            "run init inside the app's git repository so funade can save the server for it",
        )
        .into());
    }
    let command = install_and_run_command(&forwarded_args(cli, None, None));
    let mut server = target.server.clone();
    let mut ssh_output = run_ssh(&server, &command, interactive)?;
    if interactive
        && is_key_refused(&ssh_output)
        && let Some(alias) = setup_ssh_key(cli, target)
    {
        server = alias;
        ssh_output = run_ssh(&server, &command, interactive)?;
    }
    let (ok, json) = parse_reply(&server, &ssh_output, interactive)?;
    if !ok {
        return Ok(Output { ok, json });
    }
    let mut reply: Value = serde_json::from_str(&json).expect("reply was validated as JSON");
    let Some(repo) = reply["steps"]
        .as_array()
        .and_then(|steps| steps.iter().find(|step| step["what"] == "repo"))
        .and_then(|step| step["at"].as_str())
        .filter(|repo| repo.starts_with('/'))
        .map(str::to_owned)
    else {
        return Err(failed(
            unavailable(format!(
                "{} answered init without naming its git repository; it may run an older funade, so nothing was saved locally",
                server.as_str()
            )),
            vec![hint(
                format!("ssh {}", server.as_str()),
                "check the installed version of funade on the server",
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
    let server_change = set_git_config(&server_key, server.as_str(), dir)?;
    let branch_change = set_git_config(&stage_key(&stage, "branch"), &branch, dir)?;
    let setting_change = match (server_change, branch_change) {
        ("kept", "kept") => "kept",
        ("created", _) => "created",
        _ => "updated",
    };
    let url = server.git_url(&repo);
    let mut next = Vec::new();
    let (remote, remote_change) = add_remote(&stage, &url, dir, &mut next)?;
    let auto_filled = add::fill_missing(&add::root_of(dir), &mut || add::prompt_domain(interactive));
    next.extend(auto_filled.next);
    if let Some(steps) = reply["steps"].as_array_mut() {
        steps.push(json!({"what": "server setting", "at": format!(".git/config {server_key}"), "change": setting_change}));
        steps.push(json!({"what": "git remote", "at": format!("{remote} {url}"), "change": remote_change}));
        steps.extend(auto_filled.steps);
    }
    next.push(hint(
        format!("git push {remote} {branch}"),
        "push to trigger the first deploy",
    ));
    let status_cmd = if load_saved_servers(dir).stages.len() > 1 {
        format!("funade status --stage {stage}")
    } else {
        "funade status".into()
    };
    next.push(hint(status_cmd, "check whether the first deploy went live"));
    reply["next"] = serde_json::to_value(next).expect("hints serialization failed");
    Ok(Output {
        ok: true,
        json: serde_json::to_string_pretty(&reply).expect("reply serialization failed"),
    })
}

fn is_key_refused(ssh_output: &SshOutput) -> bool {
    ssh_output.code == Some(UNREACHABLE) && ssh_output.stderr.contains("Permission denied")
}

fn setup_ssh_key(cli: &Cli, target: &RemoteTarget) -> Option<Server> {
    let Command::Init { app, .. } = &cli.command else {
        return None;
    };
    let stage = target
        .stage
        .as_deref()
        .or(cli.stage.as_deref())
        .unwrap_or(DEFAULT_STAGE);
    let home = PathBuf::from(env::var_os("HOME")?);
    let alias = KeySetup {
        home: &home,
        ssh: &SystemSsh,
        input: &mut io::stdin().lock(),
        out: &mut io::stderr(),
    }
    .run(target.server.as_str(), &format!("funade-{app}-{stage}"))?;
    Server::parse(&alias).ok()
}

fn add_remote(
    stage: &str,
    url: &str,
    dir: &Path,
    next: &mut Vec<Hint>,
) -> Result<(String, &'static str), Output> {
    let names = [REMOTE.to_owned(), format!("{REMOTE}-{stage}")];
    let mut existing_urls = Vec::new();
    for name in &names {
        match run("git", &["remote", "get-url", name], dir) {
            Ok(existing) if existing.trim() == url => return Ok((name.clone(), "kept")),
            Ok(existing) => existing_urls.push(existing.trim().to_owned()),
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
            "the git remote `{name}` points to {}, not this server; update it if that URL is outdated",
            existing_urls[1]
        ),
    ));
    Ok((name, "kept"))
}

fn set_git_config(key: &str, value: &str, dir: &Path) -> Result<&'static str, Output> {
    let existing = run("git", &["config", "--local", "--get", key], dir)
        .ok()
        .map(|val| val.trim().to_owned());
    if existing.as_deref() == Some(value) {
        return Ok("kept");
    }
    run("git", &["config", "--local", key, value], dir).map_err(|error| {
        Output::from(Failure::refused(format!(
            "the server answered, but saving it in .git/config failed: {error}"
        )))
    })?;
    Ok(if existing.is_some() {
        "updated"
    } else {
        "created"
    })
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

    fn parse_output(output: &Output) -> Value {
        serde_json::from_str(&output.json).unwrap()
    }

    #[test]
    fn ssh_error_reports_refused_key_in_interactive_mode() {
        let server = Server::parse("ec2-user@h").unwrap();
        let stderr = "Warning: Permanently added 'h' (ED25519) to the list of known hosts.\n\
                      ec2-user@h: Permission denied (publickey,gssapi-keyex,gssapi-with-mic).\n";

        let reply = parse_output(&ssh_error(&server, stderr, true));

        assert_eq!(reply["code"], "unavailable");
        let detail = reply["detail"].as_str().unwrap();
        assert!(detail.contains("refused every SSH key"), "{detail}");
        assert!(detail.ends_with("ssh output shown above"), "{detail}");
        assert!(!detail.contains("Permission denied"), "{detail}");
        assert_eq!(reply["next"][0]["cmd"], "ssh -i <key-file> ec2-user@h");
        assert_eq!(reply["next"][1]["cmd"], "ssh-copy-id ec2-user@h");
    }

    #[test]
    fn tee_preserves_all_bytes() {
        let text = "line one\nline two\n".repeat(1000);

        assert_eq!(tee(text.as_bytes(), false), text);
    }
}
