#![allow(dead_code)]

use std::collections::BTreeSet;

use funade::model::{Jobs, Log, RunState, Sha, Time};
use funade::ports::{LogArchive, PortError, Releases, Router, Runtime};

pub trait RouterBed {
    fn router(&self) -> &dyn Router;
    fn refuse_configs(&self, refuse: bool);
    fn go_down(&self, down: bool);
    fn serving(&self) -> Option<Sha>;
}

pub fn router_contract(bed: &dyn RouterBed, a: &Sha, b: &Sha) {
    let router = bed.router();
    assert_eq!(router.routed(), Ok(None), "a fresh router routes nothing");

    router.route(a).expect("routes a release");
    router
        .route(a)
        .expect("routing the live release again is harmless");
    assert_eq!(router.routed(), Ok(Some(a.clone())));
    assert_eq!(bed.serving(), Some(a.clone()));

    bed.refuse_configs(true);
    let refused = router.route(b).expect_err("a refused config is an error");
    assert!(
        matches!(refused, PortError::Failed(_)),
        "a refused config is the release's fault: {refused}"
    );
    assert_eq!(
        router.routed(),
        Ok(Some(a.clone())),
        "the live release stays"
    );
    assert_eq!(bed.serving(), Some(a.clone()), "live traffic is untouched");
    bed.refuse_configs(false);

    bed.go_down(true);
    let down = router
        .route(b)
        .expect_err("a proxy that is down is an error");
    assert!(
        matches!(down, PortError::Unavailable(_)),
        "a proxy that is down is nobody's fault: {down}"
    );
    assert_eq!(router.routed(), Ok(Some(a.clone())));
    assert_eq!(bed.serving(), Some(a.clone()));
    bed.go_down(false);

    router.route(b).expect("routes once the proxy is back");
    assert_eq!(router.routed(), Ok(Some(b.clone())));
    assert_eq!(bed.serving(), Some(b.clone()));
}

pub fn runtime_contract(runtime: &dyn Runtime, releases: &dyn Releases, sha: &Sha, now: Time) {
    assert!(
        releases.built().unwrap().contains(sha),
        "{sha} is built first"
    );
    runtime.replace(sha, Jobs::Run).expect("replaces in place");
    runtime
        .replace(sha, Jobs::Skip)
        .expect("replacing again is harmless");
    runtime.start(sha).expect("starts beside");
    runtime.start(sha).expect("starting again is harmless");

    let running = runtime.running(now).unwrap();
    let in_place_only = releases
        .in_place_only(&BTreeSet::from([sha.clone()]))
        .unwrap()
        .contains(sha);
    if !in_place_only {
        assert_eq!(running.len(), 1, "one instance per release: {running:?}");
        assert_eq!(running[sha].state, RunState::Running);
    }
    let in_place = runtime
        .in_place(&BTreeSet::from([sha.clone()]), now)
        .unwrap();
    assert!(in_place.matches.contains(sha), "{in_place:?}");

    let before: Vec<String> = services(&runtime.logs(sha).unwrap());
    assert!(!before.is_empty(), "a running release has logs");
    runtime.stop(sha).expect("stops");
    runtime.stop(sha).expect("stopping again is harmless");
    assert!(!runtime.running(now).unwrap().contains_key(sha));
    let after: Vec<String> = services(&runtime.logs(sha).unwrap());
    for service in before.iter().filter(|_| !in_place_only) {
        assert!(
            after.contains(service),
            "the logs of `{service}` outlive its container: {after:?}"
        );
    }
}

pub fn log_archive_contract(archive: &dyn LogArchive, sha: &Sha) {
    assert_eq!(archive.saved(sha), Ok(vec![]), "nothing saved yet");
    let first = Log {
        service: "web".into(),
        lines: vec!["starting".into(), "listening".into()],
    };
    let second = Log {
        service: "web".into(),
        lines: vec!["stopping".into()],
    };
    let worker = Log {
        service: "worker".into(),
        lines: vec!["waiting".into()],
    };
    archive.save(sha, &first).unwrap();
    archive.save(sha, &worker).unwrap();
    assert_eq!(archive.saved(sha), Ok(vec![first, worker.clone()]));
    archive.save(sha, &second).unwrap();
    assert_eq!(
        archive.saved(sha),
        Ok(vec![second, worker]),
        "saving again replaces the whole log"
    );
}

fn services(logs: &[Log]) -> Vec<String> {
    logs.iter().map(|log| log.service.clone()).collect()
}
