//! The JSON every command prints.
//!
//! Each reply says whether it worked and what to run next. An agent should
//! never have to guess its next move from an error message.

use serde::Serialize;

use crate::engine::Outcome;
use crate::model::{Health, Log, Policy, Reason, Role, RunState, Seen, Sha, Time, Verdict};
use crate::ports::PortError;
use crate::reconcile::next;
use crate::release::CompileError;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Hint {
    /// A complete Funade command, ready to run.
    pub cmd: String,
    pub why: String,
}

#[derive(Debug, Serialize)]
pub struct Reply<T> {
    pub ok: bool,
    #[serde(flatten)]
    pub body: T,
    pub next: Vec<Hint>,
}

/// Every way a command can fail.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Code {
    BuildFailed,
    StartFailed,
    HealthFailed,
    SoakFailed,
    /// The rollout stopped moving without passing or failing.
    Stalled,
    /// Docker or the proxy could not be reached.
    Unavailable,
    /// The repository's files cannot be turned into a release.
    Invalid,
    /// The command asks for something that is not there: a release that
    /// never passed, a service the release does not have.
    Refused,
    /// This server's Funade config is missing or wrong.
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
    /// The release the failure is about.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sha: Option<Sha>,
    /// The release taking traffic now.
    pub live: Option<Sha>,
    pub detail: String,
}

impl Failure {
    pub fn hints(&self) -> Vec<Hint> {
        let logs = |flag: &str| match &self.sha {
            Some(sha) => format!("funade logs --release {sha} {flag}"),
            None => format!("funade logs {flag}"),
        };
        let hint = |cmd: String, why: &str| Hint {
            cmd,
            why: why.into(),
        };
        let status = |why: &str| hint("funade status".into(), why);
        match self.code {
            Code::BuildFailed => vec![hint(logs("--build"), "read the build error")],
            Code::StartFailed => vec![hint(logs("--errors"), "see why it exited")],
            Code::HealthFailed => vec![
                hint(logs("--errors"), "see why the health check never passed"),
                status("confirm the previous release still takes traffic"),
            ],
            Code::SoakFailed => vec![
                hint(logs("--errors"), "see what broke after it took traffic"),
                status("confirm traffic went back to the previous release"),
            ],
            Code::Stalled => vec![status("see which release or in-place service is unhealthy")],
            Code::Unavailable => vec![status("check again once Docker and the proxy are up")],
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
    Live {
        sha: Sha,
        /// False while the previous release is still kept running as the fallback.
        settled: bool,
    },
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
                    why: "check it settles when the soak window ends".into(),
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
    /// The release the engine is converging on: the branch head, or the
    /// release a rollback asked for.
    pub want: Sha,
    /// True when `want` comes from a rollback. It goes back to the branch
    /// head when the head moves.
    pub pinned: bool,
    /// The release taking traffic.
    pub live: Option<Sha>,
    /// True when what is live is what git wants and nothing is left to do.
    pub settled: bool,
    /// The engine's next step, when it has one.
    pub pending: Option<&'static str>,
    /// The health of the services that are replaced in place: workers,
    /// databases and jobs.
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

pub fn status(want: &Sha, pinned: bool, seen: &Seen, now: Time, policy: &Policy) -> Reply<Status> {
    let action = next(want, seen, now, policy);
    let pending = (action != crate::model::Action::Nothing).then(|| action.verb());
    let live = seen.routed.clone();
    let mut shas: Vec<&Sha> = seen.instances.keys().chain(&live).collect();
    shas.sort();
    shas.dedup();
    let releases = shas
        .into_iter()
        .filter_map(|sha| {
            Some(Release {
                sha: sha.clone(),
                role: seen.role(sha)?,
                health: seen.health(sha),
                verdict: seen.verdict(sha),
            })
        })
        .collect();
    let next = match seen.verdict(want) {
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
            settled: pending.is_none() && live.as_ref() == Some(want) && seen.passed(want),
            want: want.clone(),
            pinned,
            live,
            pending,
            in_place: match seen.in_place.state {
                RunState::Running => seen.in_place.health,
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

/// How many lines of each service a reply carries.
pub const SHOWN: usize = 100;

/// What a release's services printed, cut down to what was asked for.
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
    // A crash does not always say "error". An empty answer points at the
    // full logs instead of leaving the agent to guess.
    let nothing = errors && logs.iter().all(|log| log.lines.is_empty());
    let next = if nothing {
        let service = service.map(|s| format!(" {s}")).unwrap_or_default();
        vec![Hint {
            cmd: format!("funade logs{service} --release {release}"),
            why: "no line looked like an error; read all of them".into(),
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
