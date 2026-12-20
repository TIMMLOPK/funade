use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use funade::adapters::caddy::CaddyCompiler;
use funade::adapters::docker::DockerCompiler;
use funade::compile::{Compiled, compile};
use funade::model::Sha;
use funade::release::{CompileError, Rollout, Target};
use serde_json::{Value, json};

const EDGE: &str = "funade-edge";

fn target() -> Target {
    let sha = Sha::new("3f9a1c0d2b4e5f60718293a4b5c6d7e8f9012345");
    Target::new("shop", "prod", sha).unwrap()
}

fn compile_source(compose: &Value, caddyfile: Option<&str>) -> Result<Compiled, CompileError> {
    let caddyfile = caddyfile.map(str::to_owned);
    let runtime = DockerCompiler::new(EDGE);
    compile(target(), &runtime, compose, &CaddyCompiler, &caddyfile)
}

fn read_folder(root: &Path) -> BTreeMap<String, String> {
    fn walk(root: &Path, dir: &Path, into: &mut BTreeMap<String, String>) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for entry in entries {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(root, &path, into);
            } else {
                let name = path
                    .strip_prefix(root)
                    .unwrap()
                    .to_str()
                    .unwrap()
                    .to_owned();
                into.insert(name, fs::read_to_string(&path).unwrap());
            }
        }
    }
    let mut files = BTreeMap::new();
    walk(root, root, &mut files);
    files
}

#[test]
fn every_case_compiles_to_its_expected_folder() {
    let golden = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden");
    let mut cases: Vec<_> = fs::read_dir(&golden)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    cases.sort();
    assert!(!cases.is_empty());

    for case in cases {
        let name = case.file_name().unwrap().to_str().unwrap().to_owned();
        let compose: Value =
            serde_json::from_str(&fs::read_to_string(case.join("input/compose.json")).unwrap())
                .unwrap();
        let caddyfile = fs::read_to_string(case.join("input/Caddyfile")).ok();

        let compiled = compile_source(&compose, caddyfile.as_deref())
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        let again = compile_source(&compose, caddyfile.as_deref()).unwrap();
        assert_eq!(compiled, again, "{name}: two runs differ");
        let actual: BTreeMap<String, String> = compiled
            .files
            .into_iter()
            .map(|f| (f.path, f.contents))
            .collect();

        let expected = case.join("expected");
        if std::env::var_os("BLESS").is_some() {
            if expected.exists() {
                fs::remove_dir_all(&expected).unwrap();
            }
            for (path, contents) in &actual {
                let path = expected.join(path);
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(path, contents).unwrap();
            }
        }
        let expected = read_folder(&expected);
        assert_eq!(
            actual.keys().collect::<Vec<_>>(),
            expected.keys().collect::<Vec<_>>(),
            "{name}: the set of files changed"
        );
        for (path, contents) in &actual {
            assert_eq!(contents, &expected[path], "{name}: {path} changed");
        }
    }
}

fn compile_with(compose: Value, caddyfile: &str) -> Result<(), CompileError> {
    compile_source(&compose, Some(caddyfile)).map(|_| ())
}

fn compose_file(compiled: &Compiled) -> Value {
    let file = compiled
        .files
        .iter()
        .find(|file| file.path == "compose.json")
        .unwrap();
    serde_json::from_str(&file.contents).unwrap()
}

fn app() -> Value {
    json!({"services": {
        "web": {"image": "nginx", "expose": ["80"]},
        "worker": {"image": "busybox"},
        "db": {"image": "postgres", "expose": ["5432"],
               "volumes": [{"type": "volume", "source": "data", "target": "/var/lib/postgresql"}]},
    }, "volumes": {"data": {"name": "shop-prod_data"}}})
}

#[test]
fn routing_to_a_service_that_cannot_take_traffic_is_refused() {
    let route = |service: &str| compile_with(app(), &format!("import funade/{service}.caddy"));
    assert_eq!(route("web"), Ok(()));
    assert_eq!(
        route("api"),
        Err(CompileError::UnknownService("api".into()))
    );
    assert!(matches!(
        route("worker"),
        Err(CompileError::NotRoutable { .. })
    ));
    assert!(matches!(route("db"), Err(CompileError::NotRoutable { .. })));
}

#[test]
fn service_that_others_wait_on_to_finish_is_a_job() {
    let mut compose = app();
    compose["services"]["migrate"] = json!({"image": "busybox", "expose": ["80"]});
    compose["services"]["web"]["depends_on"] = json!({"migrate": {"condition": "service_completed_successfully"}, "db": {"condition": "service_started"}});
    let release = compile_source(&compose, Some("import funade/web.caddy"))
        .unwrap()
        .release;
    let rollout = |name: &str| {
        release
            .services
            .iter()
            .find(|s| s.name == name)
            .unwrap()
            .rollout
    };
    assert_eq!(rollout("migrate"), Rollout::Job);
    assert_eq!(rollout("db"), Rollout::InPlace);
    assert_eq!(rollout("web"), Rollout::Beside);

    assert!(matches!(
        compile_source(&compose, Some("import funade/migrate.caddy")),
        Err(CompileError::NotRoutable { .. })
    ));
}

#[test]
fn imports_that_are_not_funade_snippets_are_ignored() {
    let caddyfile = "import sites/*.caddy\n# import funade/api.caddy\nimport funade/web.caddy\n";
    assert_eq!(compile_with(app(), caddyfile), Ok(()));
}

#[test]
fn user_networks_pass_through_and_only_routed_services_join_the_edge() {
    let mut compose = app();
    compose["networks"] = json!({
        "default": {"name": "shop-prod_default"},
        "backend": {"name": "shop-prod_backend", "internal": true},
        "outside": {"name": "shared", "external": true},
    });
    compose["services"]["web"]["networks"] =
        json!({"default": null, "backend": {"ipv4_address": "10.5.0.5"}});
    compose["services"]["db"]["networks"] = json!({"backend": null});
    let compiled = compile_source(&compose, Some("import funade/web.caddy")).unwrap();
    let file = compose_file(&compiled);

    let mut networks = compose["networks"].clone();
    networks["funade-edge"] = json!({"name": EDGE, "external": true});
    assert_eq!(file["networks"], networks);
    assert_eq!(
        file["services"]["web"]["networks"],
        json!({
            "default": null,
            "backend": {"ipv4_address": "10.5.0.5"},
            "funade-edge": {"aliases": ["funade-shop-prod-3f9a1c0d2b4e-web"]},
        })
    );
    assert_eq!(file["services"]["db"]["networks"], json!({"backend": null}));
    assert!(file["services"]["worker"].get("networks").is_none());
}

#[test]
fn a_routed_service_without_networks_keeps_the_default_network() {
    let compiled = compile_source(&app(), Some("import funade/web.caddy")).unwrap();
    let web = &compose_file(&compiled)["services"]["web"];
    assert_eq!(
        web["networks"],
        json!({"default": null, "funade-edge": {"aliases": ["funade-shop-prod-3f9a1c0d2b4e-web"]}})
    );
    let snippet = compiled
        .files
        .iter()
        .find(|file| file.path == "funade/web.caddy")
        .unwrap();
    assert_eq!(
        snippet.contents,
        "reverse_proxy funade-shop-prod-3f9a1c0d2b4e-web:80\n"
    );
}

#[test]
fn volume_definitions_and_replicas_pass_through() {
    let mut compose = app();
    compose["volumes"] = json!({"data": {
        "name": "shop-prod_data",
        "driver": "local",
        "driver_opts": {"type": "nfs", "o": "addr=10.0.0.1"},
        "labels": {"backup": "nightly"},
    }});
    compose["services"]["web"]["deploy"] = json!({"replicas": 2});
    let compiled = compile_source(&compose, Some("import funade/web.caddy")).unwrap();
    let file = compose_file(&compiled);
    assert_eq!(file["volumes"], compose["volumes"]);
    assert_eq!(file["services"]["web"]["deploy"], json!({"replicas": 2}));
    let run = &compiled.files.iter().find(|f| f.path == "RUN.md").unwrap();
    assert!(
        !run.contents.contains("docker volume create"),
        "{}",
        run.contents
    );
}

#[test]
fn a_service_that_sets_its_network_mode_cannot_take_traffic() {
    let mut compose = app();
    compose["services"]["web"]["network_mode"] = json!("host");
    assert!(matches!(
        compile_with(compose.clone(), "import funade/web.caddy"),
        Err(CompileError::NotRoutable { .. })
    ));
    assert_eq!(compile_with(compose, "# nothing routed"), Ok(()));
}

#[test]
fn a_network_that_clashes_with_the_edge_is_refused() {
    let mut compose = app();
    compose["networks"] = json!({"funade-edge": {}});
    let error = compile_with(compose, "import funade/web.caddy").unwrap_err();
    assert!(matches!(error, CompileError::Unsupported(_)), "{error}");
}

#[test]
fn unsupported_top_level_keys_are_refused() {
    let mut compose = app();
    compose["jobs"] = json!({"nightly": {"image": "busybox", "triggers": []}});
    let error = compile_with(compose, "import funade/web.caddy").unwrap_err();
    assert!(error.to_string().contains("jobs"), "{error}");
}

#[test]
fn an_app_where_nothing_takes_traffic_runs_every_service_in_place() {
    for caddyfile in [Some("# no imports"), None] {
        let compiled = compile_source(&app(), caddyfile).unwrap();
        assert_eq!(compiled.release.routed().count(), 0);
        let manifest = compiled
            .files
            .iter()
            .find(|file| file.path == "release.json")
            .unwrap();
        assert!(
            !manifest.contents.contains("beside"),
            "{}",
            manifest.contents
        );
        let has_caddyfile = compiled.files.iter().any(|file| file.path == "Caddyfile");
        assert_eq!(has_caddyfile, caddyfile.is_some());
    }
}

#[test]
fn in_place_service_that_depends_on_a_routed_one_is_refused() {
    let mut compose = app();
    compose["services"]["worker"]["depends_on"] = json!({"web": {"condition": "service_started"}});
    let error = compile_with(compose, "import funade/web.caddy").unwrap_err();
    assert!(matches!(error, CompileError::Unsupported(_)), "{error}");
}

#[test]
fn error_messages_name_no_tool() {
    let errors = [
        CompileError::UnknownService("api".into()).to_string(),
        compile_with(app(), "import funade/db.caddy")
            .unwrap_err()
            .to_string(),
    ];
    for error in errors {
        let lower = error.to_lowercase();
        for tool in ["caddy", "compose", "docker"] {
            assert!(!lower.contains(tool), "{error}");
        }
    }
}
