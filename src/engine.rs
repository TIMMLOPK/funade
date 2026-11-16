//! The loop around [`next`]: look, decide, take one step.

use std::collections::BTreeSet;

use crate::model::{Action, Jobs, Policy, Reason, Seen, Sha, Verdict};
use crate::ports::{PortError, Ports, Result};
use crate::reconcile::next;

pub struct Engine {
    ports: Ports,
    policy: Policy,
}

/// How a foreground deploy ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The release passed its health check and takes traffic. `settled` is
    /// false while it is still inside its soak window.
    Live { sha: Sha, settled: bool },
    /// The release failed. `live` is what takes traffic now.
    Failed {
        sha: Sha,
        reason: Reason,
        live: Option<Sha>,
    },
    /// The loop ran out of steps without reaching either result.
    Stalled { sha: Sha, live: Option<Sha> },
}

impl Engine {
    pub fn new(ports: Ports, policy: Policy) -> Self {
        Engine { ports, policy }
    }

    pub fn policy(&self) -> &Policy {
        &self.policy
    }

    pub fn ports(&self) -> &Ports {
        &self.ports
    }

    pub fn observe(&self, want: &Sha) -> Result<Seen> {
        let instances = self.ports.runtime.running()?;
        let health = instances
            .keys()
            .map(|sha| (sha.clone(), self.ports.probe.health(sha)))
            .collect();
        let routed = self.ports.router.routed()?;
        // The releases the loop can act on: the wanted one, the live one and
        // whatever is running.
        let relevant: BTreeSet<Sha> = instances
            .keys()
            .chain(&routed)
            .chain([want])
            .cloned()
            .collect();
        Ok(Seen {
            built: self.ports.runtime.built()?,
            in_place: self.ports.runtime.in_place(&relevant)?,
            instances,
            health,
            routed,
            verdicts: self.ports.ledger.verdicts()?,
        })
    }

    /// Look once and take one step. This is the daemon's whole job.
    pub fn step(&self, want: &Sha) -> Result<Action> {
        let seen = self.observe(want)?;
        let action = next(want, &seen, self.ports.clock.now(), &self.policy);
        self.apply(&action)?;
        Ok(action)
    }

    pub fn apply(&self, action: &Action) -> Result<()> {
        let Ports {
            runtime,
            router,
            ledger,
            ..
        } = &self.ports;
        match action {
            Action::Build(sha) => self.blame(sha, Reason::BuildFailed, runtime.build(sha)),
            Action::Start(sha) => self.blame(sha, Reason::StartFailed, runtime.start(sha)),
            // Putting back a release that passed is not a trial of it.
            Action::Replace(sha, Jobs::Skip) => runtime.replace(sha, Jobs::Skip),
            Action::Replace(sha, Jobs::Run) => {
                self.blame(sha, Reason::StartFailed, runtime.replace(sha, Jobs::Run))
            }
            // A proxy config the proxy refuses is the release's doing.
            Action::Admit(sha) => self.blame(sha, Reason::StartFailed, router.route(sha)),
            Action::Confirm(sha) => ledger.record(sha, Verdict::Passed),
            Action::Reject(sha, reason) => ledger.record(sha, Verdict::Failed(*reason)),
            Action::Retire(sha) | Action::Evict(sha) => runtime.stop(sha),
            Action::Nothing => Ok(()),
        }
    }

    /// A step that failed because of the release is recorded against it, so
    /// the loop does not try it again. An unreachable port is nobody's fault.
    fn blame(&self, sha: &Sha, reason: Reason, result: Result<()>) -> Result<()> {
        match result {
            Err(PortError::Failed(_)) => self.ports.ledger.record(sha, Verdict::Failed(reason)),
            other => other,
        }
    }

    /// Run the loop in the foreground until `want` takes traffic or fails.
    ///
    /// On failure the loop keeps going until the clean-up is finished, so the
    /// server is left tidy with no daemon running. On success it returns as
    /// soon as traffic has moved; the soak window is the daemon's to finish,
    /// or the next command's.
    pub fn deploy(&self, want: &Sha) -> Result<Outcome> {
        let clock = &self.ports.clock;
        let patience = self.policy.gate_timeout + self.policy.soak;
        let mut idle_since = None;
        loop {
            let seen = self.observe(want)?;
            let now = clock.now();
            let action = next(want, &seen, now, &self.policy);
            let live = seen.routed.clone();

            if live.as_ref() == Some(want) && seen.healthy(want) && !seen.failed(want) {
                return Ok(Outcome::Live {
                    sha: want.clone(),
                    settled: seen.passed(want),
                });
            }
            if action != Action::Nothing {
                idle_since = None;
                self.apply(&action)?;
                continue;
            }
            if let Some(Verdict::Failed(reason)) = seen.verdict(want) {
                return Ok(Outcome::Failed {
                    sha: want.clone(),
                    reason,
                    live,
                });
            }
            // Waiting on a health check or a soak window is bounded by the
            // policy. Anything longer is a state the loop cannot leave alone.
            let since = *idle_since.get_or_insert(now);
            if now >= since.plus(patience) {
                return Ok(Outcome::Stalled {
                    sha: want.clone(),
                    live,
                });
            }
            clock.sleep(self.policy.tick);
        }
    }
}
