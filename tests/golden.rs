//! Golden files: real input in, expected release folder out.
//!
//! Each folder under `tests/golden` is one case. `input/compose.json` is the
//! untouched output of `docker compose -p shop-prod config --no-interpolate
//! --format json` for `input/source.compose.yaml`, with the checkout path
//! replaced. Add a case for every edge case found in a real Compose file.
//!
//! After a deliberate change, rewrite the expected folders with
//! `BLESS=1 cargo test --test golden` and read the diff.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use funade::compile::{Source, compile};
use funade::model::Sha;
use funade::release::{CompileError, Rollout, Target};
use serde_json::{Value, json};

fn target() -> Target {
    let sha = Sha::new("3f9a1c0d2b4e5f60718293a4b5c6d7e8f9012345");
    Target::new("shop", "prod", sha).unwrap()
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
        let source = Source {
            compose: &compose,
            caddyfile: caddyfile.as_deref(),
        };

        let compiled = compile(target(), &source).unwrap_or_else(|e| panic!("{name}: {e}"));
        let again = compile(target(), &source).unwrap();
        assert_eq!(compiled, again, "{name}: two runs differ");
        let actual: BTreeMap<String, String> = compiled
            .files
            .into_iter()
            .map(|f| (f.path, f.contents))
            .collect();

        let expected = case.join("expected");
        if std::env::var_os("BLESS").is_some() {
            let _ = fs::remove_dir_all(&expected);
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
    let source = Source {
        compose: &compose,
        caddyfile: Some(caddyfile),
    };
    compile(target(), &source).map(|_| ())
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
    let source = Source {
        compose: &compose,
        caddyfile: Some("import funade/web.caddy"),
    };
    let release = compile(target(), &source).unwrap().release;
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

    let routed_job = Source {
        compose: &compose,
        caddyfile: Some("import funade/migrate.caddy"),
    };
    assert!(matches!(
        compile(target(), &routed_job),
        Err(CompileError::NotRoutable { .. })
    ));
}

#[test]
fn imports_that_are_not_funade_snippets_are_ignored() {
    let caddyfile = "import sites/*.caddy\n# import funade/api.caddy\nimport funade/web.caddy\n";
    assert_eq!(compile_with(app(), caddyfile), Ok(()));
}

#[test]
fn custom_networks_are_refused_for_now() {
    let mut compose = app();
    compose["networks"] = json!({"default": {"name": "shop-prod_default"}, "backend": {}});
    let error = compile_with(compose, "import funade/web.caddy").unwrap_err();
    assert!(matches!(error, CompileError::Unsupported(_)), "{error}");
    assert!(error.to_string().contains("backend"), "{error}");
}

#[test]
fn app_where_nothing_takes_traffic_is_refused_for_now() {
    let error = compile_with(app(), "# no imports").unwrap_err();
    assert!(matches!(error, CompileError::Unsupported(_)), "{error}");
    let no_caddyfile = Source {
        compose: &app(),
        caddyfile: None,
    };
    assert!(matches!(
        compile(target(), &no_caddyfile),
        Err(CompileError::Unsupported(_))
    ));
}

#[test]
fn in_place_service_that_depends_on_a_routed_one_is_refused() {
    let mut compose = app();
    compose["services"]["worker"]["depends_on"] = json!({"web": {"condition": "service_started"}});
    let error = compile_with(compose, "import funade/web.caddy").unwrap_err();
    assert!(matches!(error, CompileError::Unsupported(_)), "{error}");
}
