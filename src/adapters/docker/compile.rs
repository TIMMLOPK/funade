use std::collections::BTreeSet;

use serde_json::{Map, Value, json};

use super::client::{ComposeFile, ComposeService};
use super::{
    APP_LABEL, COMPOSE_FILE, EDGE_KEY, JOB_LABEL, RELEASE_LABEL, STAGE_LABEL, alias,
    lasting_project, release_project,
};
use crate::release::{
    CompileError, Emitted, Endpoint, File, Release, Rollout, RuntimeCompiler, Service, ServiceFact,
    Target,
};

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Coverage {
    PassThrough,
    Transformed,
    InPlaceOnly,
    Unsupported,
}

pub const TOP_LEVEL_KEYS: &[(&str, Coverage)] = &[
    ("configs", Coverage::PassThrough),
    ("include", Coverage::PassThrough),
    ("jobs", Coverage::Unsupported),
    ("models", Coverage::PassThrough),
    ("name", Coverage::Transformed),
    ("networks", Coverage::Transformed),
    ("secrets", Coverage::PassThrough),
    ("services", Coverage::Transformed),
    ("version", Coverage::PassThrough),
    ("volumes", Coverage::PassThrough),
];

pub const SERVICE_KEYS: &[(&str, Coverage)] = &[
    ("annotations", Coverage::PassThrough),
    ("attach", Coverage::PassThrough),
    ("blkio_config", Coverage::PassThrough),
    ("build", Coverage::Transformed),
    ("cap_add", Coverage::PassThrough),
    ("cap_drop", Coverage::PassThrough),
    ("cgroup", Coverage::PassThrough),
    ("cgroup_parent", Coverage::PassThrough),
    ("command", Coverage::PassThrough),
    ("configs", Coverage::PassThrough),
    ("container_name", Coverage::Transformed),
    ("cpu_count", Coverage::PassThrough),
    ("cpu_percent", Coverage::PassThrough),
    ("cpu_period", Coverage::PassThrough),
    ("cpu_quota", Coverage::PassThrough),
    ("cpu_rt_period", Coverage::PassThrough),
    ("cpu_rt_runtime", Coverage::PassThrough),
    ("cpu_shares", Coverage::PassThrough),
    ("cpus", Coverage::PassThrough),
    ("cpuset", Coverage::PassThrough),
    ("credential_spec", Coverage::PassThrough),
    ("depends_on", Coverage::PassThrough),
    ("deploy", Coverage::PassThrough),
    ("develop", Coverage::PassThrough),
    ("device_cgroup_rules", Coverage::PassThrough),
    ("devices", Coverage::PassThrough),
    ("dns", Coverage::PassThrough),
    ("dns_opt", Coverage::PassThrough),
    ("dns_search", Coverage::PassThrough),
    ("domainname", Coverage::PassThrough),
    ("entrypoint", Coverage::PassThrough),
    ("env_file", Coverage::PassThrough),
    ("environment", Coverage::PassThrough),
    ("expose", Coverage::PassThrough),
    ("extends", Coverage::PassThrough),
    ("external_links", Coverage::PassThrough),
    ("extra_hosts", Coverage::PassThrough),
    ("gpus", Coverage::PassThrough),
    ("group_add", Coverage::PassThrough),
    ("healthcheck", Coverage::PassThrough),
    ("hostname", Coverage::PassThrough),
    ("image", Coverage::Transformed),
    ("init", Coverage::PassThrough),
    ("ipc", Coverage::PassThrough),
    ("isolation", Coverage::PassThrough),
    ("label_file", Coverage::PassThrough),
    ("labels", Coverage::Transformed),
    ("links", Coverage::PassThrough),
    ("logging", Coverage::PassThrough),
    ("mac_address", Coverage::PassThrough),
    ("mem_limit", Coverage::PassThrough),
    ("mem_reservation", Coverage::PassThrough),
    ("mem_swappiness", Coverage::PassThrough),
    ("memswap_limit", Coverage::PassThrough),
    ("models", Coverage::PassThrough),
    ("network_mode", Coverage::InPlaceOnly),
    ("networks", Coverage::Transformed),
    ("oom_kill_disable", Coverage::PassThrough),
    ("oom_score_adj", Coverage::PassThrough),
    ("pid", Coverage::PassThrough),
    ("pids_limit", Coverage::PassThrough),
    ("platform", Coverage::PassThrough),
    ("ports", Coverage::Transformed),
    ("post_start", Coverage::PassThrough),
    ("pre_start", Coverage::PassThrough),
    ("pre_stop", Coverage::PassThrough),
    ("privileged", Coverage::PassThrough),
    ("profiles", Coverage::PassThrough),
    ("provider", Coverage::PassThrough),
    ("pull_policy", Coverage::PassThrough),
    ("pull_refresh_after", Coverage::PassThrough),
    ("read_only", Coverage::PassThrough),
    ("restart", Coverage::PassThrough),
    ("runtime", Coverage::PassThrough),
    ("scale", Coverage::PassThrough),
    ("secrets", Coverage::PassThrough),
    ("security_opt", Coverage::PassThrough),
    ("shm_size", Coverage::PassThrough),
    ("stdin_open", Coverage::PassThrough),
    ("stop_grace_period", Coverage::PassThrough),
    ("stop_signal", Coverage::PassThrough),
    ("storage_opt", Coverage::PassThrough),
    ("sysctls", Coverage::PassThrough),
    ("tmpfs", Coverage::PassThrough),
    ("tty", Coverage::PassThrough),
    ("ulimits", Coverage::PassThrough),
    ("umask", Coverage::PassThrough),
    ("use_api_socket", Coverage::PassThrough),
    ("user", Coverage::PassThrough),
    ("userns_mode", Coverage::PassThrough),
    ("uts", Coverage::PassThrough),
    ("volumes", Coverage::InPlaceOnly),
    ("volumes_from", Coverage::InPlaceOnly),
    ("working_dir", Coverage::PassThrough),
];

pub fn coverage(table: &[(&str, Coverage)], key: &str) -> Coverage {
    let found = table.iter().find(|(name, _)| *name == key);
    found.map_or(Coverage::PassThrough, |(_, coverage)| *coverage)
}

#[derive(Clone, Debug)]
pub struct DockerCompiler {
    pub edge_network: String,
}

impl DockerCompiler {
    pub fn new(edge_network: impl Into<String>) -> Self {
        DockerCompiler {
            edge_network: edge_network.into(),
        }
    }
}

impl RuntimeCompiler for DockerCompiler {
    type Spec = Value;

    fn inspect(&self, spec: &Value) -> Result<Vec<ServiceFact>, CompileError> {
        let file = parse(spec)?;
        let awaited: BTreeSet<&str> = file
            .services
            .values()
            .flat_map(|service| service.depends_on.awaited_to_complete())
            .collect();
        file.services
            .iter()
            .map(|(name, service)| {
                Ok(ServiceFact {
                    name: name.clone(),
                    ports: ports(name, service)?,
                    runs_to_completion: awaited.contains(name.as_str()),
                    single_copy: single_copy(service),
                })
            })
            .collect()
    }

    fn emit(&self, spec: &Value, release: &Release) -> Result<Emitted, CompileError> {
        let target = &release.target;
        let typed = parse(spec)?;
        let mut file = spec.as_object().ok_or_else(not_compose)?.clone();
        refuse_unsupported(&file)?;
        file.remove("name");
        self.declare_edge(&mut file)?;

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
                let image = format!("{}-{}:{}", target.app(), service.name, target.sha());
                entry.insert("image".into(), image.into());
            }
            if service.rollout == Rollout::Beside {
                entry.remove("ports");
                entry.remove("container_name");
                attach_edge(entry, &alias(target, &service.name))?;
            }
        }
        refuse_in_place_waiting_on_routed(&typed, release)?;

        let mut by_hand = vec![format!("docker network create {}", self.edge_network)];
        by_hand.extend(up_command(
            &lasting_project(target),
            "",
            &names(release.in_place()),
        ));
        by_hand.extend(up_command(
            &release_project(target),
            " --no-deps",
            &names(release.routed()),
        ));

        let mut contents = serde_json::to_string_pretty(&file).expect("JSON serialization failed");
        contents.push('\n');
        Ok(Emitted {
            files: vec![File {
                path: COMPOSE_FILE.into(),
                contents,
            }],
            by_hand,
        })
    }

    fn endpoint(&self, target: &Target, service: &str, port: u16) -> Endpoint {
        Endpoint {
            host: alias(target, service),
            port,
        }
    }

    fn variables(&self, spec: &Value) -> Vec<String> {
        let text = spec.to_string();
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
}

impl DockerCompiler {
    fn declare_edge(&self, file: &mut Map<String, Value>) -> Result<(), CompileError> {
        let networks = file.entry("networks").or_insert_with(|| json!({}));
        let networks = networks.as_object_mut().ok_or_else(not_compose)?;
        if networks.contains_key(EDGE_KEY) {
            return Err(CompileError::Unsupported(format!(
                "a network named `{EDGE_KEY}`; Funade adds that network itself"
            )));
        }
        networks.insert(
            EDGE_KEY.into(),
            json!({"name": self.edge_network, "external": true}),
        );
        Ok(())
    }
}

fn parse(spec: &Value) -> Result<ComposeFile, CompileError> {
    let services = spec
        .get("services")
        .and_then(Value::as_object)
        .ok_or_else(not_compose)?;
    let mut file = ComposeFile::default();
    for (name, service) in services {
        let typed: ComposeService = serde_json::from_value(service.clone()).map_err(|error| {
            CompileError::Malformed(format!(
                "the service `{name}` is not in the form `docker compose config` prints: {error}"
            ))
        })?;
        file.services.insert(name.clone(), typed);
    }
    Ok(file)
}

fn refuse_unsupported(file: &Map<String, Value>) -> Result<(), CompileError> {
    let unsupported = |table, key: &&String| coverage(table, key) == Coverage::Unsupported;
    if let Some(key) = file.keys().find(|key| unsupported(TOP_LEVEL_KEYS, key)) {
        return Err(CompileError::Unsupported(format!(
            "the top-level key `{key}`"
        )));
    }
    let services = file.get("services").and_then(Value::as_object);
    for (name, service) in services.into_iter().flatten() {
        let keys = service.as_object().into_iter().flat_map(Map::keys);
        if let Some(key) = keys.into_iter().find(|key| unsupported(SERVICE_KEYS, key)) {
            return Err(CompileError::Unsupported(format!(
                "the key `{key}` of service `{name}`"
            )));
        }
    }
    Ok(())
}

fn refuse_in_place_waiting_on_routed(
    file: &ComposeFile,
    release: &Release,
) -> Result<(), CompileError> {
    let routed: BTreeSet<&str> = names(release.routed()).into_iter().collect();
    for service in release.in_place() {
        let Some(typed) = file.services.get(&service.name) else {
            continue;
        };
        let depends_on = typed.depends_on.names();
        if let Some(dependency) = depends_on.iter().find(|name| routed.contains(*name)) {
            return Err(CompileError::Unsupported(format!(
                "`{}` depends on `{dependency}`, which takes traffic and is replaced on a different schedule",
                service.name
            )));
        }
    }
    Ok(())
}

fn attach_edge(service: &mut Map<String, Value>, alias: &str) -> Result<(), CompileError> {
    let networks = service
        .entry("networks")
        .or_insert_with(|| json!({"default": null}));
    if let Value::Array(names) = networks {
        let as_map: Map<String, Value> = names
            .iter()
            .filter_map(Value::as_str)
            .map(|name| (name.to_owned(), Value::Null))
            .collect();
        *networks = Value::Object(as_map);
    }
    let networks = networks.as_object_mut().ok_or_else(not_compose)?;
    networks.insert(EDGE_KEY.into(), json!({"aliases": [alias]}));
    Ok(())
}

fn up_command(project: &str, flags: &str, services: &[&str]) -> Option<String> {
    (!services.is_empty()).then(|| {
        format!(
            "docker compose -p {project} -f {COMPOSE_FILE} up -d{flags} {}",
            services.join(" ")
        )
    })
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
    match rollout {
        Rollout::Beside => labels.insert(RELEASE_LABEL.into(), target.sha().as_str().into()),
        Rollout::Job => labels.insert(JOB_LABEL.into(), "true".into()),
        Rollout::InPlace => None,
    };
    Ok(())
}

fn ports(name: &str, service: &ComposeService) -> Result<Vec<u16>, CompileError> {
    let published = service.ports.iter().map(|port| port.container_port());
    published
        .chain(&service.expose)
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

fn single_copy(service: &ComposeService) -> Option<String> {
    if service.volumes.iter().any(|mount| mount.keeps_data()) {
        return Some("it has a volume, so two copies cannot run side by side".into());
    }
    if service.network_mode.is_some() {
        return Some(
            "it sets `network_mode`, so the proxy cannot reach a second copy of it".into(),
        );
    }
    if !service.volumes_from.is_empty() {
        return Some("it uses `volumes_from`, so two copies cannot run side by side".into());
    }
    None
}

fn not_compose() -> CompileError {
    CompileError::Malformed("the input is not the output of `docker compose config`".into())
}
