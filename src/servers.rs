use std::path::Path;
use std::thread;

use serde::Serialize;

use crate::cli::Cli;
use crate::command::Output;
use crate::config::current_branch;
use crate::contract::{Failure, Hint, Reply};
use crate::key::{Ssh, SshHostConfig, SystemSsh};
use crate::remote::{Login, SETTING, check_login, host_of, load_saved_servers, stage_key};

pub const EVERY_STAGE: &str = "*";

#[derive(Debug, Serialize)]
pub struct ServerList {
    pub stages: Vec<ServerStatus>,
}

#[derive(Clone, Debug, Serialize)]
pub struct ServerStatus {
    pub stage: String,
    pub server: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    pub current: bool,
    pub ssh: Option<SshHostConfig>,
    pub login: Login,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub error: String,
}

struct StageTarget {
    stage: String,
    server: String,
    branch: Option<String>,
    key: String,
}

pub fn run(cli: &Cli, dir: &Path, table: bool) -> Output {
    match list(cli, dir) {
        Ok(reply) if table => Output {
            ok: reply.ok,
            json: render(&reply),
        },
        Ok(reply) => reply.into(),
        Err(reply) => reply.into(),
    }
}

fn list(cli: &Cli, dir: &Path) -> Result<Reply<ServerList>, Reply<Failure>> {
    if cli.server.is_some() {
        return Err(failed(
            Failure::refused(
                "`servers` lists the servers saved for this repository; omit --server",
            ),
            vec![hint("funade servers", "list all saved servers")],
        ));
    }
    let saved = load_saved_servers(dir);
    let mut targets: Vec<StageTarget> = saved
        .stages
        .iter()
        .filter_map(|(stage, entry)| {
            Some(StageTarget {
                stage: stage.clone(),
                server: entry.server.clone()?,
                branch: entry.branch.clone(),
                key: stage_key(stage, "server"),
            })
        })
        .collect();
    if let Some(server) = &saved.default_server {
        targets.push(StageTarget {
            stage: EVERY_STAGE.into(),
            server: server.clone(),
            branch: None,
            key: SETTING.into(),
        });
    }
    if targets.is_empty() {
        return Err(failed(
            Failure::not_configured("no server is saved for this repository"),
            vec![hint(
                "funade init <app> --server user@host",
                "set up a server and save it for this repository",
            )],
        ));
    }
    if let Some(stage) = &cli.stage {
        targets.retain(|target| &target.stage == stage);
        if targets.is_empty() {
            return Err(failed(
                Failure::refused(format!("no server is saved for stage `{stage}`")),
                vec![hint("funade servers", "list all saved servers")],
            ));
        }
    }
    let current_key = saved
        .server_for(
            saved
                .select_stage(None, current_branch(dir).as_deref())
                .as_deref(),
        )
        .map(|(_, key)| key);
    let stages: Vec<ServerStatus> = thread::scope(|scope| {
        let checks: Vec<_> = targets
            .iter()
            .map(|target| {
                let current = current_key.as_deref() == Some(target.key.as_str());
                scope.spawn(move || {
                    let (login, error) = check_login(&target.server);
                    ServerStatus {
                        stage: target.stage.clone(),
                        server: target.server.clone(),
                        branch: target.branch.clone(),
                        current,
                        ssh: SystemSsh.resolve(&target.server),
                        login,
                        error,
                    }
                })
            })
            .collect();
        checks
            .into_iter()
            .map(|check| check.join().expect("login check thread panicked"))
            .collect()
    });
    let next = build_hints(&stages);
    Ok(Reply {
        ok: stages.iter().all(|row| row.login == Login::Ok),
        body: ServerList { stages },
        next,
    })
}

fn build_hints(rows: &[ServerStatus]) -> Vec<Hint> {
    let mut next: Vec<Hint> = rows
        .iter()
        .filter_map(|row| {
            let stage_flag = if row.stage == EVERY_STAGE {
                String::new()
            } else {
                format!(" --stage {}", row.stage)
            };
            let server = &row.server;
            Some(match row.login {
                Login::Ok => return None,
                Login::Refused => hint(
                    &format!("funade init <app>{stage_flag}"),
                    &format!(
                        "{server} refused your keys; run init interactively to select and configure the server's key file"
                    ),
                ),
                Login::HostKeyUnknown => hint(
                    &format!("ssh {server}"),
                    "connect once, verify the fingerprint, and accept it",
                ),
                Login::HostKeyChanged => hint(
                    &format!("ssh-keygen -R {}", host_of(server)),
                    &format!(
                        "the host key for {server} changed; remove the old key only after confirming the server changed"
                    ),
                ),
                Login::Unreachable => hint(
                    &format!("ssh {server}"),
                    "verify the server is reachable; if its address changed, update HostName in ~/.ssh/config or re-run init with --server",
                ),
            })
        })
        .collect();
    next.dedup();
    if next.is_empty() {
        next.push(hint(
            "funade status",
            "check what is live on the current stage",
        ));
    }
    next
}

pub fn render(reply: &Reply<ServerList>) -> String {
    let header = [
        "", "STAGE", "SERVER", "BRANCH", "HOST", "USER", "KEY", "LOGIN",
    ]
    .map(String::from);
    let mut rows: Vec<[String; 8]> = vec![header];
    for row in &reply.body.stages {
        let (host, user, key) = match &row.ssh {
            Some(ssh) => (
                if ssh.port == "22" {
                    ssh.host.clone()
                } else {
                    format!("{}:{}", ssh.host, ssh.port)
                },
                ssh.user.clone(),
                match ssh.keys.as_slice() {
                    [] => "-".into(),
                    [one] => one.clone(),
                    [first, rest @ ..] => format!("{first} +{}", rest.len()),
                },
            ),
            None => ("?".into(), "?".into(), "?".into()),
        };
        rows.push([
            if row.current { "*" } else { "" }.into(),
            stage_label(row).into(),
            row.server.clone(),
            row.branch.clone().unwrap_or_else(|| "-".into()),
            host,
            user,
            key,
            login_label(row.login).into(),
        ]);
    }
    let widths: Vec<usize> = (0..8)
        .map(|col| {
            rows.iter()
                .map(|row| row[col].chars().count())
                .max()
                .unwrap_or(0)
        })
        .collect();
    let mut lines: Vec<String> = rows
        .iter()
        .map(|row| {
            row.iter()
                .zip(&widths)
                .map(|(cell, width)| format!("{cell:<width$}"))
                .collect::<Vec<_>>()
                .join("  ")
                .trim_end()
                .to_owned()
        })
        .collect();
    let errors: Vec<String> = reply
        .body
        .stages
        .iter()
        .filter(|row| !row.error.is_empty())
        .map(|row| {
            let last_line = row.error.lines().last().unwrap_or_default();
            format!("  {}: {last_line}", stage_label(row))
        })
        .collect();
    if !errors.is_empty() {
        lines.push(String::new());
        lines.push("SSH output:".into());
        lines.extend(errors);
    }
    if !reply.next.is_empty() {
        let width = reply
            .next
            .iter()
            .map(|hint| hint.cmd.chars().count())
            .max()
            .unwrap_or(0);
        lines.push(String::new());
        lines.push("Next:".into());
        lines.extend(
            reply
                .next
                .iter()
                .map(|hint| format!("  {:<width$}  {}", hint.cmd, hint.reason)),
        );
    }
    lines.join("\n")
}

fn stage_label(row: &ServerStatus) -> &str {
    if row.stage == EVERY_STAGE {
        "(default)"
    } else {
        &row.stage
    }
}

fn login_label(login: Login) -> &'static str {
    match login {
        Login::Ok => "ok",
        Login::Refused => "key refused",
        Login::HostKeyUnknown => "unknown host key",
        Login::HostKeyChanged => "HOST KEY CHANGED",
        Login::Unreachable => "unreachable",
    }
}

fn hint(cmd: &str, reason: &str) -> Hint {
    Hint {
        cmd: cmd.into(),
        reason: reason.into(),
    }
}

fn failed(failure: Failure, next: Vec<Hint>) -> Reply<Failure> {
    Reply {
        ok: false,
        body: failure,
        next,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_status(stage: &str, server: &str, login: Login) -> ServerStatus {
        ServerStatus {
            stage: stage.into(),
            server: server.into(),
            branch: Some("main".into()),
            current: stage == "prod",
            ssh: Some(SshHostConfig {
                host: "ec2.example.com".into(),
                user: "ec2-user".into(),
                port: "22".into(),
                keys: vec!["~/.ssh/web.pem".into()],
            }),
            login,
            error: if login == Login::Ok {
                String::new()
            } else {
                "staging: Permission denied (publickey).".into()
            },
        }
    }

    #[test]
    fn render_aligns_table_marks_current_stage_and_includes_hints() {
        let stages = vec![
            sample_status("prod", "web-prod", Login::Ok),
            sample_status("staging", "staging", Login::Refused),
        ];
        let reply = Reply {
            ok: false,
            next: build_hints(&stages),
            body: ServerList { stages },
        };

        let table = render(&reply);

        let lines: Vec<&str> = table.lines().collect();
        assert_eq!(
            lines[0],
            "   STAGE    SERVER    BRANCH  HOST             USER      KEY             LOGIN"
        );
        assert_eq!(
            lines[1],
            "*  prod     web-prod  main    ec2.example.com  ec2-user  ~/.ssh/web.pem  ok"
        );
        assert!(lines[2].ends_with("key refused"), "{table}");
        assert!(
            table.contains("staging: staging: Permission denied"),
            "{table}"
        );
        assert!(
            table.contains("funade init <app> --stage staging  staging refused your keys"),
            "{table}"
        );
    }
}
