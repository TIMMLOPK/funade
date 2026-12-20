use std::collections::BTreeSet;
use std::path::Path;

use funade::adapters::caddy::CaddyCompiler;
use funade::adapters::docker::{Coverage, DockerCompiler, SERVICE_KEYS, TOP_LEVEL_KEYS};
use funade::compile::compile;
use funade::model::Sha;
use funade::release::{CompileError, Target};
use serde_json::{Value, json};

const SCHEMA: &str = "tests/compose_spec/compose-spec.json";

const SCHEMA_SOURCE: &str = "compose-spec/compose-go v2.17.0, schema/compose-spec.json";

const SERVICE_PARTS: [&str; 3] = ["service", "container_spec", "workload_spec"];

fn schema() -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(SCHEMA);
    let text = std::fs::read_to_string(&path).unwrap();
    serde_json::from_str(&text).unwrap()
}

fn keys(object: &Value) -> BTreeSet<String> {
    object
        .as_object()
        .unwrap_or_else(|| panic!("the schema from {SCHEMA_SOURCE} changed shape"))
        .keys()
        .cloned()
        .collect()
}

fn classified(table: &[(&str, Coverage)]) -> BTreeSet<String> {
    table.iter().map(|(key, _)| (*key).to_owned()).collect()
}

fn assert_same(kind: &str, in_schema: &BTreeSet<String>, in_table: &BTreeSet<String>) {
    let unclassified: Vec<_> = in_schema.difference(in_table).collect();
    let stale: Vec<_> = in_table.difference(in_schema).collect();
    assert!(
        unclassified.is_empty(),
        "{kind} keys in {SCHEMA_SOURCE} that the Docker adapter does not classify: {unclassified:?}"
    );
    assert!(
        stale.is_empty(),
        "{kind} keys the Docker adapter classifies that {SCHEMA_SOURCE} does not have: {stale:?}"
    );
}

#[test]
fn every_top_level_key_of_the_compose_spec_is_classified() {
    let schema = schema();
    assert_same(
        "top-level",
        &keys(&schema["properties"]),
        &classified(TOP_LEVEL_KEYS),
    );
}

#[test]
fn every_service_key_of_the_compose_spec_is_classified() {
    let schema = schema();
    let definitions = &schema["$defs"];
    let service = &definitions["service"];
    let parts: Vec<&str> = service["allOf"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|part| part["$ref"].as_str()?.strip_prefix("#/$defs/"))
        .chain(["service"])
        .collect();
    assert_eq!(
        parts.iter().copied().collect::<BTreeSet<_>>(),
        BTreeSet::from(SERVICE_PARTS),
        "a service is built from different parts in {SCHEMA_SOURCE}"
    );
    let in_schema: BTreeSet<String> = parts
        .iter()
        .flat_map(|part| keys(&definitions[*part]["properties"]))
        .collect();
    assert_same("service", &in_schema, &classified(SERVICE_KEYS));
}

#[test]
fn the_tables_are_sorted_and_have_no_duplicates() {
    for table in [TOP_LEVEL_KEYS, SERVICE_KEYS] {
        let names: Vec<&str> = table.iter().map(|(key, _)| *key).collect();
        let mut sorted = names.clone();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(names, sorted);
    }
}

fn compiled(compose: &Value, caddyfile: &str) -> Result<(), CompileError> {
    let target = Target::new("shop", "prod", Sha::new("3f9a1c0d2b4e5f60")).unwrap();
    let caddyfile = Some(caddyfile.to_owned());
    let runtime = DockerCompiler::new("funade-edge");
    compile(target, &runtime, compose, &CaddyCompiler, &caddyfile).map(drop)
}

fn with_key(table: &str, key: &str, value: Value) -> Value {
    let mut compose = json!({"services": {
        "web": {"image": "nginx", "expose": ["80"]},
        "db": {"image": "postgres"},
    }});
    match table {
        "service" => compose["services"]["web"][key] = value,
        _ => compose[key] = value,
    }
    compose
}

fn sample(key: &str) -> Value {
    match key {
        "network_mode" => json!("host"),
        "volumes" => json!([{"type": "volume", "source": "data", "target": "/data"}]),
        "volumes_from" => json!(["db"]),
        "jobs" => json!({"nightly": {"image": "busybox", "triggers": []}}),
        other => panic!("no sample value for `{other}`; add one so its coverage is enforced"),
    }
}

#[test]
fn in_place_only_service_keys_refuse_traffic_and_still_run_in_place() {
    let in_place_only = SERVICE_KEYS
        .iter()
        .filter(|(_, coverage)| *coverage == Coverage::InPlaceOnly);
    for (key, _) in in_place_only {
        let compose = with_key("service", key, sample(key));
        assert!(
            matches!(
                compiled(&compose, "import funade/web.caddy"),
                Err(CompileError::NotRoutable { .. })
            ),
            "a routed service with `{key}` was accepted"
        );
        assert_eq!(compiled(&compose, "# nothing routed"), Ok(()), "`{key}`");
    }
}

#[test]
fn unsupported_keys_are_refused() {
    let tables = [("top-level", TOP_LEVEL_KEYS), ("service", SERVICE_KEYS)];
    for (table, keys) in tables {
        let unsupported = keys
            .iter()
            .filter(|(_, coverage)| *coverage == Coverage::Unsupported);
        for (key, _) in unsupported {
            let compose = with_key(table, key, sample(key));
            assert!(
                matches!(
                    compiled(&compose, "# nothing routed"),
                    Err(CompileError::Unsupported(_))
                ),
                "the {table} key `{key}` was accepted"
            );
        }
    }
}
