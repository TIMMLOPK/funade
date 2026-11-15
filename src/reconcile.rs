//! The whole deploy policy, as one pure function.
//!
//! `next` compares what git wants with what was seen on the server and
//! returns a single step. It keeps no state, so a crash needs no resume
//! logic: the loop looks again and carries on.
//!
//! Three promises hold for every input, and `tests/safety.rs` checks them:
//!
//! 1. The release taking traffic is never stopped.
//! 2. Traffic only ever moves to a release that is healthy and has not failed.
//! 3. A release that passed is kept running as the fallback until the release
//!    taking traffic has passed too and is healthy.

use crate::model::{Action, Health, Instance, Policy, Reason, RunState, Seen, Sha, Time, Verdict};

pub fn next(want: &Sha, seen: &Seen, now: Time, policy: &Policy) -> Action {
    let routed = seen.routed.as_ref();

    if let Some(live) = routed {
        // A release that breaks while soaking is failed before anything else,
        // so that it can never be admitted again.
        if seen.verdict(live).is_none() && broken(seen, live) {
            return Action::Reject(live.clone(), Reason::SoakFailed);
        }
        if seen.failed(live)
            && let Some(fallback) = fallback(seen, live)
        {
            return Action::Admit(fallback);
        }
    }

    if routed != Some(want) && seen.healthy(want) && !seen.failed(want) {
        return Action::Admit(want.clone());
    }

    let offline = seen
        .instances
        .iter()
        .filter(|(sha, _)| Some(*sha) != routed);

    for (sha, instance) in offline.clone() {
        if let Some(reason) = gate_failure(sha, instance, want, seen, now, policy) {
            return Action::Reject(sha.clone(), reason);
        }
    }

    if let Some(live) = routed
        && seen.verdict(live).is_none()
        && seen.healthy(live)
        && now >= seen.instances[live].started.plus(policy.soak)
    {
        return Action::Confirm(live.clone());
    }

    let live_is_proven = routed.is_some_and(|live| seen.passed(live) && seen.healthy(live));
    for (sha, instance) in offline {
        match seen.verdict(sha) {
            Some(Verdict::Failed(_)) => return Action::Evict(sha.clone()),
            // A candidate nobody wants any more. It never took traffic.
            None if sha != want => return Action::Retire(sha.clone()),
            Some(Verdict::Passed)
                if instance.state == RunState::Exited || (sha != want && live_is_proven) =>
            {
                return Action::Retire(sha.clone());
            }
            _ => {}
        }
    }

    if seen.failed(want) || seen.instances.contains_key(want) {
        return Action::Nothing;
    }
    if !seen.built.contains(want) {
        return Action::Build(want.clone());
    }
    // One rollout at a time: a new candidate waits until the release taking
    // traffic has a verdict, so the fallback is always a release that passed.
    let live_is_settled = routed.is_none_or(|live| live == want || seen.verdict(live).is_some());
    if live_is_settled {
        return Action::Start(want.clone());
    }
    Action::Nothing
}

/// Whether the release taking traffic has stopped working.
fn broken(seen: &Seen, live: &Sha) -> bool {
    match seen.instances.get(live) {
        None => true,
        Some(instance) => {
            instance.state == RunState::Exited || seen.health(live) == Health::Failing
        }
    }
}

/// The best release to send traffic back to: the most recently started one
/// that passed and is healthy now.
fn fallback(seen: &Seen, live: &Sha) -> Option<Sha> {
    seen.instances
        .iter()
        .filter(|(sha, _)| *sha != live && seen.passed(sha) && seen.healthy(sha))
        .max_by_key(|(_, instance)| instance.started)
        .map(|(sha, _)| sha.clone())
}

/// Whether a release that takes no traffic has failed its way in.
fn gate_failure(
    sha: &Sha,
    instance: &Instance,
    want: &Sha,
    seen: &Seen,
    now: Time,
    policy: &Policy,
) -> Option<Reason> {
    let proven = match seen.verdict(sha) {
        Some(Verdict::Failed(_)) => return None,
        // A fallback is not on trial. Only a rollback target is.
        Some(Verdict::Passed) if sha != want => return None,
        Some(Verdict::Passed) => true,
        None => false,
    };
    if instance.state == RunState::Exited {
        return Some(Reason::StartFailed);
    }
    if now < instance.started.plus(policy.gate_timeout) {
        return None;
    }
    // A release that passed before gets the benefit of the doubt on `Unknown`.
    let timed_out = match seen.health(sha) {
        Health::Passing => false,
        Health::Failing => true,
        Health::Unknown => !proven,
    };
    timed_out.then_some(Reason::HealthFailed)
}
