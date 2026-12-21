use crate::model::{
    Action, Health, Instance, JobState, Jobs, ObservedState, Policy, Reason, RunState, Sha, Time,
    Verdict,
};

pub fn next(want: &Sha, state: &ObservedState, now: Time, policy: &Policy) -> Action {
    let routed = state.routed.as_ref();

    if let Some(live) = routed {
        if state.verdict(live).is_none()
            && (is_broken(state, live) || in_place_failure(live, state, now, policy).is_some())
        {
            return Action::Reject(live.clone(), Reason::SoakFailed);
        }
        if state.failed(live)
            && let Some(fallback) = fallback_candidate(state, live)
        {
            return Action::Admit(fallback);
        }
    }

    if routed != Some(want)
        && state.healthy(want)
        && !state.failed(want)
        && (state.passed(want) || state.in_place_ready(want))
    {
        return Action::Admit(want.clone());
    }

    let offline = state
        .instances
        .iter()
        .filter(|(sha, _)| Some(*sha) != routed);

    for (sha, instance) in offline.clone() {
        if let Some(reason) = gate_failure(sha, instance, want, state, now, policy) {
            return Action::Reject(sha.clone(), reason);
        }
    }
    if routed != Some(want)
        && !state.failed(want)
        && let Some(reason) = in_place_failure(want, state, now, policy)
    {
        return Action::Reject(want.clone(), reason);
    }

    if let Some(live) = routed
        && state.verdict(live).is_none()
        && state.healthy(live)
        && now >= state.instances[live].started.plus(policy.soak)
        && !(state.changed_in_place(live) && state.in_place.health != Health::Passing)
    {
        return Action::Confirm(live.clone());
    }

    let live_is_proven = routed.is_some_and(|live| state.passed(live) && state.healthy(live));
    for (sha, instance) in offline {
        match state.verdict(sha) {
            Some(Verdict::Failed(_)) => return Action::Evict(sha.clone()),
            None if sha != want => return Action::Retire(sha.clone()),
            Some(Verdict::Passed)
                if instance.state == RunState::Exited || (sha != want && live_is_proven) =>
            {
                return Action::Retire(sha.clone());
            }
            _ => {}
        }
    }

    let deploying = !state.failed(want);
    let fallen_back_to = routed.filter(|live| !state.failed(live));
    let Some(target) = (if deploying {
        Some(want)
    } else {
        fallen_back_to
    }) else {
        return Action::Nothing;
    };
    let started = state.instances.contains_key(target);
    if deploying && !started && !state.built.contains(want) {
        return Action::Build(want.clone());
    }
    let live_is_settled = routed.is_none_or(|live| live == target || state.verdict(live).is_some());
    if !live_is_settled {
        return Action::Nothing;
    }
    if !state.in_place_is(target) {
        if !state.built.contains(target) {
            return Action::Nothing;
        }
        let jobs = if state.passed(target) {
            Jobs::Skip
        } else {
            Jobs::Run
        };
        return Action::Replace(target.clone(), jobs);
    }
    if deploying && !started && state.in_place_ready(want) {
        return Action::Start(want.clone());
    }
    Action::Nothing
}

fn is_broken(state: &ObservedState, live: &Sha) -> bool {
    match state.instances.get(live) {
        None => true,
        Some(instance) => {
            instance.state == RunState::Exited || state.health(live) == Health::Failing
        }
    }
}

fn fallback_candidate(state: &ObservedState, live: &Sha) -> Option<Sha> {
    state
        .instances
        .iter()
        .filter(|(sha, _)| *sha != live && state.passed(sha) && state.healthy(sha))
        .max_by_key(|(_, instance)| instance.started)
        .map(|(sha, _)| sha.clone())
}

fn gate_failure(
    sha: &Sha,
    instance: &Instance,
    want: &Sha,
    state: &ObservedState,
    now: Time,
    policy: &Policy,
) -> Option<Reason> {
    let proven = match state.verdict(sha) {
        Some(Verdict::Failed(_)) => return None,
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
    let timed_out = match state.health(sha) {
        Health::Passing => false,
        Health::Failing => true,
        Health::Unknown => !proven,
    };
    timed_out.then_some(Reason::HealthFailed)
}

fn in_place_failure(
    sha: &Sha,
    state: &ObservedState,
    now: Time,
    policy: &Policy,
) -> Option<Reason> {
    let services = &state.in_place;
    if !state.changed_in_place(sha) {
        return None;
    }
    let job = services.jobs.get(sha).filter(|_| !state.passed(sha));
    if services.state == RunState::Exited || job == Some(&JobState::Failed) {
        return Some(Reason::StartFailed);
    }
    let late = now >= services.started.plus(policy.gate_timeout);
    match services.health {
        Health::Failing => Some(Reason::HealthFailed),
        Health::Unknown => late.then_some(Reason::HealthFailed),
        Health::Passing => {
            (late && job == Some(&JobState::Running)).then_some(Reason::HealthFailed)
        }
    }
}
