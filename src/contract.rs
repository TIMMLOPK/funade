use serde::Serialize;

use crate::engine::Outcome;
use crate::model::{Health, Log, ObservedState, Policy, Reason, Role, RunState, Sha, Time, Verdict};
use crate::ports::PortError;
use crate::reconcile::next;
use crate::release::CompileError;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Hint {
    pub cmd: String,
    pub reason: String,
}

#[derive(Debug, Serialize)]
pub struct Reply<T> {
    pub ok: bool,
    #[serde(flatten)]
    pub body: T,
    pub next: Vec<Hint>,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Code {
    BuildFailed,
    StartFailed,
    HealthFailed,
    SoakFailed,
    Stalled,
    Unavailable,
    Invalid,
    Refused,
    NotConfigured,
}

impl Code {
    pub const ALL: [Code; 9] = [
        Code::BuildFailed,
        Code::StartFailed,
        Code::HealthFailed,
        Code::SoakFailed,
        Code::Stalled,
        Code::Unavailable,
        Code::Invalid,
        Code::Refused,
        Code::NotConfigured,
    ];
}

impl From<Reason> for Code {
    fn from(reason: Reason) -> Self {
        match reason {
            Reason::BuildFailed => Code::BuildFailed,
            Reason::StartFailed => Code::StartFailed,
            Reason::HealthFailed => Code::HealthFailed,
            Reason::SoakFailed => Code::SoakFailed,
        }
    }
}

#[derive(Debug, Serialize)]
pub struct Failure {
    pub code: Code,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sha: Option<Sha>,
    pub live: Option<Sha>,
    pub detail: String,
}

impl Failure {
    pub fn hints(&self) -> Vec<Hint> {
        let logs = |flag: &str| match &self.sha {
            Some(sha) => format!("funade logs --release {sha} {flag}"),
            None => format!("funade logs {flag}"),
        };
        let hint = |cmd: String, reason: &str| Hint {
            cmd,
            reason: reason.into(),
        };
        let status = |reason: &str| hint("funade status".into(), reason);
        match self.code {
            Code::BuildFailed => vec![hint(logs("--build"), "read the build error")],
            Code::StartFailed => vec![hint(logs("--errors"), "see why it exited")],
            Code::HealthFailed => vec![
                hint(logs("--errors"), "see why the health check never passed"),
                status("check your visitors are still on the previous version"),
            ],
            Code::SoakFailed => vec![
                hint(logs("--errors"), "see what broke after it went live"),
                status("check your visitors are back on the previous version"),
            ],
            Code::Stalled => vec![status("see which service is unhealthy")],
            Code::Unavailable => vec![status("check again once Docker and Caddy are running")],
            Code::Invalid => vec![hint(
                "funade plan".into(),
                "check the fix compiles before deploying it",
            )],
            Code::Refused => vec![status("see which releases are on the server")],
            Code::NotConfigured => vec![status("check again once the config file is fixed")],
        }
    }

    pub fn reply(self) -> Reply<Failure> {
        Reply {
            ok: false,
            next: self.hints(),
            body: self,
        }
    }
}

impl Failure {
    pub fn refused(detail: impl Into<String>) -> Self {
        Failure {
            code: Code::Refused,
            sha: None,
            live: None,
            detail: detail.into(),
        }
    }

    pub fn not_configured(detail: impl Into<String>) -> Self {
        Failure {
            code: Code::NotConfigured,
            sha: None,
            live: None,
            detail: detail.into(),
        }
    }
}

impl From<PortError> for Failure {
    fn from(error: PortError) -> Self {
        Failure {
            code: Code::Unavailable,
            sha: None,
            live: None,
            detail: error.to_string(),
        }
    }
}

impl From<CompileError> for Failure {
    fn from(error: CompileError) -> Self {
        Failure {
            code: Code::Invalid,
            sha: None,
            live: None,
            detail: error.to_string(),
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(untagged)]
pub enum Deploy {
    Live { sha: Sha, settled: bool },
    Failed(Failure),
}

pub fn deploy(outcome: Outcome) -> Reply<Deploy> {
    let failure = match outcome {
        Outcome::Live { sha, settled } => {
            let next = if settled {
                vec![]
            } else {
                vec![Hint {
                    cmd: "funade status".into(),
                    reason: "the previous version stays up as a fallback for a few minutes; check it is still healthy after that".into(),
                }]
            };
            return Reply {
                ok: true,
                body: Deploy::Live { sha, settled },
                next,
            };
        }
        Outcome::Failed { sha, reason, live } => Failure {
            code: reason.into(),
            detail: describe(reason).into(),
            sha: Some(sha),
            live,
        },
        Outcome::Stalled { sha, live } => Failure {
            code: Code::Stalled,
            detail: "the rollout stopped moving before the release passed or failed".into(),
            sha: Some(sha),
            live,
        },
    };
    Reply {
        ok: false,
        next: failure.hints(),
        body: Deploy::Failed(failure),
    }
}

fn describe(reason: Reason) -> &'static str {
    match reason {
        Reason::BuildFailed => "the build failed, so nothing was started",
        Reason::StartFailed => "the release could not start or exited straight away",
        Reason::HealthFailed => "the release never passed its health check and took no traffic",
        Reason::SoakFailed => "the release broke after taking traffic",
    }
}

#[derive(Debug, Serialize)]
pub struct Status {
    pub want: Sha,
    pub pinned: bool,
    pub live: Option<Sha>,
    pub settled: bool,
    pub pending: Option<&'static str>,
    pub in_place: Health,
    pub releases: Vec<Release>,
}

#[derive(Debug, Serialize)]
pub struct Release {
    pub sha: Sha,
    pub role: Role,
    pub health: Health,
    pub verdict: Option<Verdict>,
}

pub fn status(
    want: &Sha,
    pinned: bool,
    state: &ObservedState,
    now: Time,
    policy: &Policy,
) -> Reply<Status> {
    let action = next(want, state, now, policy);
    let pending = (action != crate::model::Action::Nothing).then(|| action.verb());
    let live = state.routed.clone();
    let mut shas: Vec<&Sha> = state.instances.keys().chain(&live).collect();
    shas.sort();
    shas.dedup();
    let releases = shas
        .into_iter()
        .filter_map(|sha| {
            Some(Release {
                sha: sha.clone(),
                role: state.role(sha)?,
                health: state.health(sha),
                verdict: state.verdict(sha),
            })
        })
        .collect();
    let next = match state.verdict(want) {
        Some(Verdict::Failed(reason)) => Failure {
            code: reason.into(),
            sha: Some(want.clone()),
            live: live.clone(),
            detail: String::new(),
        }
        .hints(),
        _ => vec![],
    };
    Reply {
        ok: true,
        body: Status {
            settled: pending.is_none() && live.as_ref() == Some(want) && state.passed(want),
            want: want.clone(),
            pinned,
            live,
            pending,
            in_place: match state.in_place.state {
                RunState::Running => state.in_place.health,
                RunState::Exited => Health::Failing,
            },
            releases,
        },
        next,
    }
}

#[derive(Debug, Serialize)]
pub struct Logs {
    pub release: Sha,
    pub logs: Vec<Log>,
}

pub const SHOWN: usize = 100;

pub fn logs(
    release: &Sha,
    mut logs: Vec<Log>,
    service: Option<&str>,
    errors: bool,
) -> Result<Reply<Logs>, Failure> {
    let refuse = |detail: String| Failure {
        sha: Some(release.clone()),
        ..Failure::refused(detail)
    };
    if logs.is_empty() {
        return Err(refuse(format!(
            "nothing that release {release} printed is on this server"
        )));
    }
    if let Some(service) = service {
        let names: Vec<&str> = logs.iter().map(|log| log.service.as_str()).collect();
        if !names.contains(&service) {
            return Err(refuse(format!(
                "release {release} has no logs for `{service}`; it has them for: {}",
                names.join(", ")
            )));
        }
        logs.retain(|log| log.service == service);
    }
    for log in &mut logs {
        if errors {
            log.lines.retain(|line| looks_like_an_error(line));
        }
        let extra = log.lines.len().saturating_sub(SHOWN);
        log.lines.drain(..extra);
    }
    let nothing = errors && logs.iter().all(|log| log.lines.is_empty());
    let next = if nothing {
        let service = service.map(|s| format!(" {s}")).unwrap_or_default();
        vec![Hint {
            cmd: format!("funade logs{service} --release {release}"),
            reason: "no line looked like an error; read all of them".into(),
        }]
    } else {
        vec![]
    };
    Ok(Reply {
        ok: true,
        body: Logs {
            release: release.clone(),
            logs,
        },
        next,
    })
}

fn looks_like_an_error(line: &str) -> bool {
    const SIGNS: [&str; 10] = [
        "error",
        "exception",
        "panic",
        "fatal",
        "traceback",
        "failed",
        "denied",
        "refused",
        "cannot",
        "killed",
    ];
    let line = line.to_lowercase();
    SIGNS.iter().any(|sign| line.contains(sign))
}
