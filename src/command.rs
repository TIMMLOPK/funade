//! What each command does, given an engine to do it with.

use serde::Serialize;

use crate::cli::Command;
use crate::contract::{self, Failure, Reply};
use crate::engine::Engine;
use crate::host::{self, Stage};
use crate::model::{Log, Policy, Sha, Verdict};

/// A command's reply, and whether it worked.
pub struct Output {
    pub ok: bool,
    /// The reply as JSON, fields in the order the contract lists them.
    pub json: String,
}

impl<T: Serialize> From<Reply<T>> for Output {
    fn from(reply: Reply<T>) -> Self {
        Output {
            ok: reply.ok,
            json: serde_json::to_string_pretty(&reply).expect("a reply serialises"),
        }
    }
}

impl From<Failure> for Output {
    fn from(failure: Failure) -> Self {
        failure.reply().into()
    }
}

/// Run a command against the real server.
pub fn run(command: &Command, stage: &Stage, policy: Policy) -> Output {
    match host::ports(stage.clone()) {
        Ok(ports) => run_on(command, stage, &Engine::new(ports, policy)),
        Err(error) => Failure::from(error).into(),
    }
}

/// Run a command with an engine that is already wired to a server, real or
/// fake. What git wants, the pin and the lock are the stage's either way.
pub fn run_on(command: &Command, stage: &Stage, engine: &Engine) -> Output {
    on_server(command, stage, engine).unwrap_or_else(Output::from)
}

fn on_server(command: &Command, stage: &Stage, engine: &Engine) -> Result<Output, Failure> {
    Ok(match command {
        Command::Status => {
            let want = host::want(stage)?;
            let seen = engine.observe(&want.sha)?;
            let now = engine.ports().clock.now();
            contract::status(&want.sha, want.pinned, &seen, now, engine.policy()).into()
        }
        Command::Plan => {
            return Err(Failure::refused("`plan` is not built yet"));
        }
        // Started from `main`, which gives it every stage.
        Command::Daemon => return Err(Failure::refused("the daemon is not a one-stage command")),
        Command::Deploy => {
            let _held = host::lock(stage)?;
            host::fetch(stage)?;
            let want = host::want(stage)?;
            contract::deploy(engine.deploy(&want.sha)?).into()
        }
        Command::Rollback { to } => {
            let _held = host::lock(stage)?;
            let want = host::want(stage)?;
            let to = rollback_target(engine, to.as_deref())?;
            host::pin(stage, &to, &want.head)?;
            contract::deploy(rollback(engine, &to)?).into()
        }
        Command::Logs {
            service,
            errors,
            build,
            release,
        } => logs(
            engine,
            release.as_deref(),
            service.as_deref(),
            *errors,
            *build,
        )?
        .into(),
    })
}

/// The release a rollback goes to: the one asked for, or the release that
/// was vouched for most recently and is not the one taking traffic.
pub fn rollback_target(engine: &Engine, to: Option<&str>) -> Result<Sha, Failure> {
    let ports = engine.ports();
    let verdicts = ports.ledger.verdicts()?;
    let live = ports.router.routed()?;
    let passed: Vec<Sha> = ports.ledger.history()?;
    let passed: Vec<&Sha> = passed
        .iter()
        .filter(|sha| verdicts.get(sha) == Some(&Verdict::Passed))
        .collect();
    let refuse = |sha: Option<&Sha>, detail: String| Failure {
        sha: sha.cloned(),
        live: live.clone(),
        ..Failure::refused(detail)
    };
    let choices = || {
        let shas: Vec<&str> = passed.iter().rev().map(|sha| sha.as_str()).collect();
        match shas.as_slice() {
            [] => "no release has passed yet".to_owned(),
            shas => format!("the releases that passed are: {}", shas.join(", ")),
        }
    };
    match to {
        Some(asked) => {
            let sha = find(asked, verdicts.keys())
                .map_err(|problem| refuse(None, format!("{problem}; {}", choices())))?;
            if !passed.contains(&&sha) {
                return Err(refuse(
                    Some(&sha),
                    format!("release {sha} did not pass; {}", choices()),
                ));
            }
            Ok(sha)
        }
        None => {
            let earlier = passed.iter().rev().find(|sha| Some(**sha) != live.as_ref());
            let earlier = earlier.ok_or_else(|| {
                refuse(
                    None,
                    "no other release has passed, so there is nothing to go back to".into(),
                )
            })?;
            Ok((*earlier).clone())
        }
    }
}

/// Converge on a release that passed before.
pub fn rollback(engine: &Engine, to: &Sha) -> Result<crate::engine::Outcome, Failure> {
    // Vouching for it again makes it the most recent release that passed,
    // so a later rollback with no release named comes back to it.
    engine.ports().ledger.record(to, Verdict::Passed)?;
    Ok(engine.deploy(to)?)
}

/// The logs of the live release, or of the one asked for.
pub fn logs(
    engine: &Engine,
    release: Option<&str>,
    service: Option<&str>,
    errors: bool,
    build: bool,
) -> Result<Reply<contract::Logs>, Failure> {
    let ports = engine.ports();
    let live = ports.router.routed()?;
    let sha = match release {
        Some(asked) => {
            let mut known = ports.runtime.built()?;
            known.extend(ports.runtime.running()?.into_keys());
            known.extend(ports.ledger.verdicts()?.into_keys());
            find(asked, known.iter()).map_err(|problem| Failure {
                live: live.clone(),
                ..Failure::refused(problem)
            })?
        }
        None => live.clone().ok_or_else(|| {
            Failure::refused("nothing takes traffic yet; name a release with --release")
        })?,
    };
    let printed = if build {
        let lines = ports.runtime.build_log(&sha)?;
        let service = "build".to_owned();
        Vec::from_iter((!lines.is_empty()).then_some(Log { service, lines }))
    } else {
        ports.runtime.logs(&sha)?
    };
    let service = service.filter(|_| !build);
    contract::logs(&sha, printed, service, errors).map_err(|failure| Failure { live, ..failure })
}

/// The release a person means by a full or shortened commit.
fn find<'a>(asked: &str, known: impl Iterator<Item = &'a Sha>) -> Result<Sha, String> {
    let mut matches: Vec<&Sha> = known
        .filter(|sha| sha.as_str().starts_with(asked))
        .collect();
    if let Some(exact) = matches.iter().find(|sha| sha.as_str() == asked) {
        return Ok((*exact).clone());
    }
    match (matches.pop(), matches.is_empty()) {
        (Some(sha), true) => Ok(sha.clone()),
        (Some(_), false) => Err(format!("more than one release starts with `{asked}`")),
        (None, _) => Err(format!("there is no release `{asked}` on this server")),
    }
}
