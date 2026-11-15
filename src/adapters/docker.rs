//! Docker with Compose.
//!
//! Compose parses Compose: the input here is the output of
//! `docker compose -p <app>-<stage> config --no-interpolate --format json`,
//! so Funade never implements the Compose spec and secrets stay as `${NAME}`.
//!
//! The output is one complete Compose file per release, run as two projects:
//! a lasting one for the services replaced in place, and one per release for
//! the services that roll out beside their old copy.

mod runtime;

use std::collections::BTreeSet;

use serde_json::{Map, Value, json};

pub use runtime::Docker;

use crate::release::{CompileError, Emitted, Facts, File, Release, Rollout, Service, Target};

pub const COMPOSE_FILE: &str = "compose.json";

/// On every container: which app and stage it belongs to.
pub const APP_LABEL: &str = "funade.app";
pub const STAGE_LABEL: &str = "funade.stage";
/// On routed services only: the release the container belongs to.
pub const RELEASE_LABEL: &str = "funade.release";
/// On jobs only.
pub const JOB_LABEL: &str = "funade.job";

const COMPLETED: &str = "service_completed_successfully";

/// The project that holds the services replaced in place. It outlives releases.
pub fn lasting_project(target: &Target) -> String {
    format!("{}-{}", target.app(), target.stage())
}

/// The project that holds this release's side-by-side services.
pub fn release_project(target: &Target) -> String {
    format!("{}-{}", lasting_project(target), target.sha().short())
}

/// The network every release of a stage shares with the proxy.
pub fn network(target: &Target) -> String {
    format!("funade-{}", lasting_project(target))
}

/// Where the proxy reaches a side-by-side service of this release.
pub fn address(target: &Target, service: &str, port: u16) -> String {
    format!("{}-{service}-1:{port}", release_project(target))
}

pub fn facts(config: &Value) -> Result<Vec<Facts>, CompileError> {
    let services = services(config)?;
    // Compose's own way of saying "this one is a job": something depends on
    // it with `condition: service_completed_successfully`.
    let awaited: BTreeSet<&str> = services
        .values()
        .filter_map(|service| service.get("depends_on")?.as_object())
        .flatten()
        .filter(|(_, on)| on.get("condition").and_then(Value::as_str) == Some(COMPLETED))
        .map(|(name, _)| name.as_str())
        .collect();
    services
        .iter()
        .map(|(name, service)| {
            Ok(Facts {
                name: name.clone(),
                ports: ports(name, service)?,
                keeps_data: list(service, "volumes").any(keeps_data),
                runs_to_completion: awaited.contains(name.as_str()),
            })
        })
        .collect()
}

pub fn emit(config: &Value, release: &Release) -> Result<Emitted, CompileError> {
    let target = &release.target;
    let mut file = config.as_object().ok_or_else(not_compose)?.clone();
    let mut by_hand = vec![format!("docker network create {}", network(target))];

    // The project name comes from the command line, so one file serves both projects.
    file.remove("name");

    if let Some(extra) = networks(&file).find(|name| *name != "default") {
        return Err(CompileError::Unsupported(format!(
            "the network `{extra}`; only the default network is handled"
        )));
    }
    file.insert(
        "networks".into(),
        json!({"default": {"name": network(target), "external": true}}),
    );

    // Volumes belong to the stage, not to a release, so no project owns them.
    if let Some(volumes) = file.get_mut("volumes").and_then(Value::as_object_mut) {
        for (key, volume) in volumes {
            let name = match volume.get("name").and_then(Value::as_str) {
                Some(name) => name.to_owned(),
                None => format!("{}_{key}", lasting_project(target)),
            };
            by_hand.push(format!("docker volume create {name}"));
            *volume = json!({"name": name, "external": true});
        }
    }

    let all = file
        .get_mut("services")
        .and_then(Value::as_object_mut)
        .ok_or_else(not_compose)?;
    for service in &release.services {
        let entry = all
            .get_mut(&service.name)
            .and_then(Value::as_object_mut)
            .ok_or_else(not_compose)?;
        label(entry, target, service.rollout)?;
        if entry.contains_key("build") {
            // A rebuild of the same commit gives a different image, so a
            // release is pinned to the image built for it.
            let image = format!("{}-{}:{}", target.app(), service.name, target.sha());
            entry.insert("image".into(), image.into());
        }
        if service.rollout == Rollout::Beside {
            // Either of these would stop a second copy from starting.
            entry.remove("ports");
            entry.remove("container_name");
        }
    }

    // Starting an in-place service starts what it depends on, in the lasting
    // project. A routed service must never end up there.
    let routed = names(release.routed());
    for service in release.in_place() {
        let on = all[&service.name]
            .get("depends_on")
            .and_then(Value::as_object);
        if let Some(dep) = on
            .into_iter()
            .flatten()
            .map(|(d, _)| d)
            .find(|d| routed.contains(&d.as_str()))
        {
            return Err(CompileError::Unsupported(format!(
                "`{}` depends on `{dep}`, which takes traffic and is replaced on a different schedule",
                service.name
            )));
        }
    }

    let up = |project: String, flags: &str, services: Vec<&str>| {
        (!services.is_empty()).then(|| {
            format!(
                "docker compose -p {project} -f {COMPOSE_FILE} up -d{flags} {}",
                services.join(" ")
            )
        })
    };
    by_hand.extend(up(lasting_project(target), "", names(release.in_place())));
    by_hand.extend(up(
        release_project(target),
        " --no-deps",
        names(release.routed()),
    ));

    let mut contents = serde_json::to_string_pretty(&file).expect("JSON values serialise");
    contents.push('\n');
    Ok(Emitted {
        files: vec![File {
            path: COMPOSE_FILE.into(),
            contents,
        }],
        by_hand,
    })
}

/// The services of an emitted Compose file, by how they roll out.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Halves {
    pub routed: Vec<String>,
    pub in_place: Vec<String>,
    pub jobs: Vec<String>,
    /// The volumes the file expects to exist.
    pub volumes: Vec<String>,
}

/// Read back what `emit` decided. The file is the only record of it.
pub fn halves(file: &Value) -> Result<Halves, CompileError> {
    let mut halves = Halves::default();
    for (name, service) in services(file)? {
        let has = |label: &str| service.pointer(&format!("/labels/{label}")).is_some();
        let half = if has(RELEASE_LABEL) {
            &mut halves.routed
        } else if has(JOB_LABEL) {
            &mut halves.jobs
        } else {
            &mut halves.in_place
        };
        half.push(name.clone());
    }
    let volumes = file.get("volumes").and_then(Value::as_object);
    for volume in volumes.into_iter().flatten().map(|(_, v)| v) {
        let name = volume.get("name").and_then(Value::as_str);
        halves
            .volumes
            .push(name.ok_or_else(not_compose)?.to_owned());
    }
    Ok(halves)
}

/// The variables the file leaves for the environment to fill in, sorted.
pub fn variables(config: &Value) -> Vec<String> {
    let text = config.to_string();
    let mut names: Vec<String> = text
        .match_indices("${")
        .filter(|(at, _)| !text[..*at].ends_with('$'))
        .map(|(at, _)| {
            text[at + 2..]
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                .collect()
        })
        .filter(|name: &String| !name.is_empty())
        .collect();
    names.sort();
    names.dedup();
    names
}

fn names<'a>(services: impl Iterator<Item = &'a Service>) -> Vec<&'a str> {
    services.map(|s| s.name.as_str()).collect()
}

fn label(
    service: &mut Map<String, Value>,
    target: &Target,
    rollout: Rollout,
) -> Result<(), CompileError> {
    let labels = service.entry("labels").or_insert_with(|| json!({}));
    let labels = labels.as_object_mut().ok_or_else(not_compose)?;
    labels.insert(APP_LABEL.into(), target.app().into());
    labels.insert(STAGE_LABEL.into(), target.stage().into());
    // Compose recreates a container when its definition changes. A service
    // replaced in place carries no release label, so a deploy that does not
    // touch it leaves it running.
    match rollout {
        Rollout::Beside => labels.insert(RELEASE_LABEL.into(), target.sha().as_str().into()),
        Rollout::Job => labels.insert(JOB_LABEL.into(), "true".into()),
        Rollout::InPlace => None,
    };
    Ok(())
}

fn services(config: &Value) -> Result<&Map<String, Value>, CompileError> {
    config
        .get("services")
        .and_then(Value::as_object)
        .ok_or_else(not_compose)
}

fn networks(file: &Map<String, Value>) -> impl Iterator<Item = &str> {
    let declared = file.get("networks").and_then(Value::as_object);
    declared
        .into_iter()
        .flatten()
        .map(|(name, _)| name.as_str())
}

fn list<'a>(service: &'a Value, key: &str) -> impl Iterator<Item = &'a Value> {
    service
        .get(key)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
}

/// Published ports first, then ports that are only exposed.
fn ports(name: &str, service: &Value) -> Result<Vec<u16>, CompileError> {
    let published = list(service, "ports").map(|port| port.get("target").unwrap_or(port));
    published
        .chain(list(service, "expose"))
        .map(|port| {
            let number = match port {
                Value::Number(n) => n.as_u64(),
                Value::String(s) => s.parse().ok(),
                _ => None,
            };
            number.and_then(|n| u16::try_from(n).ok()).ok_or_else(|| {
                CompileError::Unsupported(format!("the port `{port}` of service `{name}`"))
            })
        })
        .collect()
}

/// A named volume or a writable folder of the server. A read-only mount is
/// configuration, and two copies can share it.
fn keeps_data(volume: &Value) -> bool {
    let read_only = volume.get("read_only").and_then(Value::as_bool) == Some(true);
    match volume.get("type").and_then(Value::as_str) {
        Some("volume") => true,
        Some("bind") => !read_only,
        _ => false,
    }
}

fn not_compose() -> CompileError {
    CompileError::Malformed("the input is not the output of `docker compose config`".into())
}
