use std::collections::BTreeSet;

use crate::model::{Action, Jobs, ObservedState, Policy, Reason, Sha, Verdict};
use crate::ports::{PortError, Ports, Result};
use crate::reconcile::next;

pub struct Engine {
    ports: Ports,
    policy: Policy,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Live {
        sha: Sha,
        settled: bool,
    },
    Failed {
        sha: Sha,
        reason: Reason,
        live: Option<Sha>,
    },
    Stalled {
        sha: Sha,
        live: Option<Sha>,
    },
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

    pub fn observe(&self, want: &Sha) -> Result<ObservedState> {
        let Ports {
            releases,
            runtime,
            router,
            ledger,
            clock,
        } = &self.ports;
        let now = clock.now();
        let instances = runtime.running(now)?;
        let routed = router.routed()?;
        let relevant: BTreeSet<Sha> = instances
            .keys()
            .chain(&routed)
            .chain([want])
            .cloned()
            .collect();
        let mut state = ObservedState {
            built: releases.built()?,
            in_place: runtime.in_place(&relevant, now)?,
            instances,
            routed: routed.clone(),
            verdicts: ledger.verdicts()?,
        };
        let candidates: BTreeSet<Sha> = routed.into_iter().chain([want.clone()]).collect();
        state.stand_in_for(&releases.in_place_only(&candidates)?);
        Ok(state)
    }

    pub fn step(&self, want: &Sha) -> Result<Action> {
        let state = self.observe(want)?;
        let action = next(want, &state, self.ports.clock.now(), &self.policy);
        self.apply(&action)?;
        Ok(action)
    }

    pub fn apply(&self, action: &Action) -> Result<()> {
        let Ports {
            releases,
            runtime,
            router,
            ledger,
            ..
        } = &self.ports;
        match action {
            Action::Build(sha) => self.blame(sha, Reason::BuildFailed, releases.build(sha)),
            Action::Start(sha) => self.blame(sha, Reason::StartFailed, runtime.start(sha)),
            Action::Replace(sha, Jobs::Skip) => runtime.replace(sha, Jobs::Skip),
            Action::Replace(sha, Jobs::Run) => {
                self.blame(sha, Reason::StartFailed, runtime.replace(sha, Jobs::Run))
            }
            Action::Admit(sha) => self.blame(sha, Reason::StartFailed, router.route(sha)),
            Action::Confirm(sha) => ledger.record(sha, Verdict::Passed),
            Action::Reject(sha, reason) => ledger.record(sha, Verdict::Failed(*reason)),
            Action::Retire(sha) | Action::Evict(sha) => runtime.stop(sha),
            Action::Nothing => Ok(()),
        }
    }

    fn blame(&self, sha: &Sha, reason: Reason, result: Result<()>) -> Result<()> {
        match result {
            Err(PortError::Failed(_)) => self.ports.ledger.record(sha, Verdict::Failed(reason)),
            other => other,
        }
    }

    pub fn deploy(&self, want: &Sha) -> Result<Outcome> {
        let clock = &self.ports.clock;
        let patience = self.policy.gate_timeout + self.policy.soak;
        let mut idle_since = None;
        loop {
            let state = self.observe(want)?;
            let now = clock.now();
            let action = next(want, &state, now, &self.policy);
            let live = state.routed.clone();

            if live.as_ref() == Some(want) && state.healthy(want) && !state.failed(want) {
                return Ok(Outcome::Live {
                    sha: want.clone(),
                    settled: state.passed(want),
                });
            }
            if action != Action::Nothing {
                idle_since = None;
                self.apply(&action)?;
                continue;
            }
            if let Some(Verdict::Failed(reason)) = state.verdict(want) {
                return Ok(Outcome::Failed {
                    sha: want.clone(),
                    reason,
                    live,
                });
            }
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
