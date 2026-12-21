use std::path::Path;
use std::thread;

use serde::Serialize;

use crate::cli::Cli;
use crate::command::Output;
use crate::config::current_branch;
use crate::contract::{Failure, Hint, Reply};
use crate::key::{Resolved, Ssh, SystemSsh};
use crate::remote::{Login, SETTING, check_login, host_of, remembered, stage_key};

pub const EVERY_STAGE: &str = "*";

#[derive(Debug, Serialize)]
pub struct Listing {
    pub stages: Vec<Row>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Row {
    pub stage: String,
    pub server: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    pub current: bool,
    pub ssh: Option<Resolved>,
    pub login: Login,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub error: String,
}

struct Wanted {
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

fn list(cli: &Cli, dir: &Path) -> Result<Reply<Listing>, Reply<Failure>> {
    if cli.server.is_some() {
        return Err(failed(
            Failure::refused(
                "`servers` lists the servers remembered for this repository; leave out --server",
            ),
            vec![hint("funade servers", "list every remembered server")],
        ));
    }
    let remembered = remembered(dir);
    let mut wanted: Vec<Wanted> = remembered
        .stages
        .iter()
        .filter_map(|(stage, entry)| {
            Some(Wanted {
                stage: stage.clone(),
                server: entry.server.clone()?,
                branch: entry.branch.clone(),
                key: stage_key(stage, "server"),
            })
        })
        .collect();
    if let Some(server) = &remembered.every_stage {
        wanted.push(Wanted {
            stage: EVERY_STAGE.into(),
            server: server.clone(),
            branch: None,
            key: SETTING.into(),
        });
    }
    if wanted.is_empty() {
        return Err(failed(
            Failure::not_configured("no server is remembered for this repository"),
            vec![hint(
                "funade init <app> --server user@host",
                "set up a server and remember it for this repository",
            )],
        ));
    }
    if let Some(stage) = &cli.stage {
        wanted.retain(|wanted| &wanted.stage == stage);
        if wanted.is_empty() {
            return Err(failed(
                Failure::refused(format!("no server is remembered for the stage `{stage}`")),
                vec![hint("funade servers", "list every remembered server")],
            ));
        }
    }
    let current = remembered
        .server_for(
            remembered
                .pick(None, current_branch(dir).as_deref())
                .as_deref(),
        )
        .map(|(_, key)| key);
    let stages: Vec<Row> = thread::scope(|scope| {
        let checks: Vec<_> = wanted
            .iter()
            .map(|wanted| {
                let current = current.as_deref() == Some(wanted.key.as_str());
                scope.spawn(move || {
                    let (login, error) = check_login(&wanted.server);
                    Row {
                        stage: wanted.stage.clone(),
                        server: wanted.server.clone(),
                        branch: wanted.branch.clone(),
                        current,
                        ssh: SystemSsh.resolve(&wanted.server),
                        login,
                        error,
                    }
                })
            })
            .collect();
        checks
            .into_iter()
            .map(|check| check.join().expect("a login check finishes"))
            .collect()
    });
    let next = fixes(&stages);
    Ok(Reply {
        ok: stages.iter().all(|row| row.login == Login::Ok),
        body: Listing { stages },
        next,
    })
}

fn fixes(rows: &[Row]) -> Vec<Hint> {
    let mut next: Vec<Hint> = rows
        .iter()
        .filter_map(|row| {
            let stage = if row.stage == EVERY_STAGE {
                String::new()
            } else {
                format!(" --stage {}", row.stage)
            };
            let server = &row.server;
            Some(match row.login {
                Login::Ok => return None,
                Login::Refused => hint(
                    &format!("funade init <app>{stage}"),
                    &format!(
                        "{server} refused your keys; in a terminal, init asks for the server's key file and sets it up"
                    ),
                ),
                Login::HostKeyUnknown => hint(
                    &format!("ssh {server}"),
                    "connect once, check the fingerprint and accept it",
                ),
                Login::HostKeyChanged => hint(
                    &format!("ssh-keygen -R {}", host_of(server)),
                    &format!(
                        "the host key of {server} changed; remove the old key only after confirming the server really changed"
                    ),
                ),
                Login::Unreachable => hint(
                    &format!("ssh {server}"),
                    "check the server is up; if its address changed, fix HostName in ~/.ssh/config or run init again with --server",
                ),
            })
        })
        .collect();
    next.dedup();
    if next.is_empty() {
        next.push(hint(
            "funade status",
            "see what is live on the current stage",
        ));
    }
    next
}

pub fn render(reply: &Reply<Listing>) -> String {
    let header = [
        "", "STAGE", "SERVER", "BRANCH", "HOST", "USER", "KEY", "LOGIN",
    ]
    .map(String::from);
    let mut lines: Vec<[String; 8]> = vec![header];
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
        lines.push([
            if row.current { "*" } else { "" }.into(),
            label(row).into(),
            row.server.clone(),
            row.branch.clone().unwrap_or_else(|| "-".into()),
            host,
            user,
            key,
            login_word(row.login).into(),
        ]);
    }
    let widths: Vec<usize> = (0..8)
        .map(|at| {
            lines
                .iter()
                .map(|line| line[at].chars().count())
                .max()
                .unwrap_or(0)
        })
        .collect();
    let mut text: Vec<String> = lines
        .iter()
        .map(|line| {
            line.iter()
                .zip(&widths)
                .map(|(cell, width)| format!("{cell:<width$}"))
                .collect::<Vec<_>>()
                .join("  ")
                .trim_end()
                .to_owned()
        })
        .collect();
    let problems: Vec<String> = reply
        .body
        .stages
        .iter()
        .filter(|row| !row.error.is_empty())
        .map(|row| {
            let said = row.error.lines().last().unwrap_or_default();
            format!("  {}: {said}", label(row))
        })
        .collect();
    if !problems.is_empty() {
        text.push(String::new());
        text.push("ssh said:".into());
        text.extend(problems);
    }
    if !reply.next.is_empty() {
        let width = reply
            .next
            .iter()
            .map(|hint| hint.cmd.chars().count())
            .max()
            .unwrap_or(0);
        text.push(String::new());
        text.push("Next:".into());
        text.extend(
            reply
                .next
                .iter()
                .map(|hint| format!("  {:<width$}  {}", hint.cmd, hint.reason)),
        );
    }
    text.join("\n")
}

fn label(row: &Row) -> &str {
    if row.stage == EVERY_STAGE {
        "(others)"
    } else {
        &row.stage
    }
}

fn login_word(login: Login) -> &'static str {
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

    fn row(stage: &str, server: &str, login: Login) -> Row {
        Row {
            stage: stage.into(),
            server: server.into(),
            branch: Some("main".into()),
            current: stage == "prod",
            ssh: Some(Resolved {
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
    fn a_table_lines_up_marks_the_current_stage_and_ends_with_the_fix() {
        let stages = vec![
            row("prod", "web-prod", Login::Ok),
            row("staging", "staging", Login::Refused),
        ];
        let reply = Reply {
            ok: false,
            next: fixes(&stages),
            body: Listing { stages },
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
