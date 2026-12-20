mod common;
mod conformance;

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use common::sha;
use conformance::{RouterBed, log_archive_contract, router_contract, runtime_contract};
use funade::adapters::caddy::{Caddy, CaddyConfig, CaddyTransport, CaddyValidator};
use funade::compile::{Compiled, compile};
use funade::model::Sha;
use funade::ports::{Builder, Clock, PortError, Releases, Result, Router};
use funade::release::{
    CompileError, Emitted, Endpoint, File, Release, RouterCompiler, RuntimeCompiler, ServiceFact,
    Target,
};
use funade::sim::{Behaviour, Sim};
use funade::store::{Checkout, Compiler, Layout, ReleaseStore, SavedLogs};

fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("conformance-{name}"));
    if dir.exists() {
        fs::remove_dir_all(&dir).unwrap();
    }
    fs::create_dir_all(&dir).unwrap();
    dir
}

struct SimRouter {
    sim: Sim,
    refused: Vec<Sha>,
}

impl RouterBed for SimRouter {
    fn router(&self) -> &dyn Router {
        &self.sim
    }

    fn refuse_configs(&self, refuse: bool) {
        for sha in &self.refused {
            let behaviour = if refuse {
                Behaviour::RouteFails
            } else {
                Behaviour::Healthy
            };
            self.sim.script(sha, behaviour);
        }
    }

    fn go_down(&self, down: bool) {
        self.sim.world().router_down = down;
    }

    fn serving(&self) -> Option<Sha> {
        self.sim.world().routed.clone()
    }
}

#[test]
fn the_simulated_router_meets_the_router_contract() {
    let (a, b) = (sha("a"), sha("b"));
    let bed = SimRouter {
        sim: Sim::new(),
        refused: vec![b.clone()],
    };
    router_contract(&bed, &a, &b);
}

const FAKE_CADDY: &str = r#"#!/bin/sh
here=$(dirname "$0")
echo "$@" >> "$here/calls"
if [ -f "$here/down" ]; then
  echo 'Error: sending configuration to instance: dial tcp [::1]:2019: connect: connection refused' >&2
  exit 1
fi
if [ -f "$here/refuse" ]; then
  echo 'Error: adapting config using caddyfile: unrecognized directive: reverse_prox' >&2
  exit 1
fi
exit 0
"#;

struct CaddyBed {
    dir: PathBuf,
    caddy: Caddy,
}

impl CaddyBed {
    fn new(name: &str, releases: &[&Sha]) -> CaddyBed {
        let dir = scratch(name);
        let bin = dir.join("bin");
        fs::create_dir_all(&bin).unwrap();
        let binary = bin.join("caddy");
        fs::write(&binary, FAKE_CADDY).unwrap();
        set_executable(&binary);

        let proxy = dir.join("proxy");
        fs::create_dir_all(&proxy).unwrap();
        fs::write(proxy.join("Caddyfile"), "import sites/*/Caddyfile\n").unwrap();
        for sha in releases {
            let release = dir.join("releases").join(sha.as_str());
            fs::create_dir_all(release.join("funade")).unwrap();
            let caddyfile = format!("# release {sha}\n:80 {{\n\timport funade/web.caddy\n}}\n");
            fs::write(release.join("Caddyfile"), caddyfile).unwrap();
            fs::write(
                release.join("funade/web.caddy"),
                format!("reverse_proxy funade-shop-prod-{sha}-web:3000\n"),
            )
            .unwrap();
        }
        let caddy = Caddy::new(CaddyBed::config(&dir));
        CaddyBed { dir, caddy }
    }

    fn config(dir: &Path) -> CaddyConfig {
        CaddyConfig {
            site: "shop-prod".into(),
            proxy_dir: dir.join("proxy"),
            releases: dir.join("releases"),
            transport: CaddyTransport::Host {
                binary: dir.join("bin/caddy"),
            },
        }
    }

    fn flag(&self, name: &str, on: bool) {
        let flag = self.dir.join("bin").join(name);
        if on {
            fs::write(flag, "").unwrap();
        } else if flag.exists() {
            fs::remove_file(flag).unwrap();
        }
    }

    fn calls(&self) -> Vec<String> {
        let calls = fs::read_to_string(self.dir.join("bin/calls")).unwrap_or_default();
        calls.lines().map(str::to_owned).collect()
    }
}

impl RouterBed for CaddyBed {
    fn router(&self) -> &dyn Router {
        &self.caddy
    }

    fn refuse_configs(&self, refuse: bool) {
        self.flag("refuse", refuse);
    }

    fn go_down(&self, down: bool) {
        self.flag("down", down);
    }

    fn serving(&self) -> Option<Sha> {
        let site = self.dir.join("proxy/sites/shop-prod/Caddyfile");
        let caddyfile = fs::read_to_string(site).ok()?;
        let first = caddyfile.lines().next()?;
        first.strip_prefix("# release ").map(Sha::new)
    }
}

#[cfg(unix)]
fn set_executable(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

#[test]
fn the_caddy_router_meets_the_router_contract() {
    let (a, b) = (sha("a"), sha("b"));
    let bed = CaddyBed::new("caddy-router", &[&a, &b]);
    router_contract(&bed, &a, &b);

    let reloads = bed.calls();
    let config = bed.dir.join("proxy/Caddyfile");
    assert!(
        reloads
            .iter()
            .all(|call| *call == format!("reload --config {}", config.display())),
        "{reloads:?}"
    );
    let swap = bed.dir.join("proxy/swap");
    let left: Vec<_> = fs::read_dir(swap).unwrap().collect();
    assert!(left.is_empty(), "the swap leaves nothing behind: {left:?}");
}

#[test]
fn a_release_without_a_caddyfile_routes_to_an_empty_site() {
    let a = sha("a");
    let bed = CaddyBed::new("caddy-empty", &[]);
    fs::create_dir_all(bed.dir.join("releases/a")).unwrap();
    bed.caddy.route(&a).unwrap();
    assert_eq!(bed.caddy.routed(), Ok(Some(a)));
    assert!(!bed.dir.join("proxy/sites/shop-prod/Caddyfile").exists());
}

#[test]
fn caddy_validates_a_release_at_build_time() {
    let a = sha("a");
    let bed = CaddyBed::new("caddy-validate", &[&a]);
    let validator = CaddyValidator::new(CaddyBed::config(&bed.dir));
    let target = Target::new("shop", "prod", a.clone()).unwrap();
    let release = bed.dir.join("releases/a");

    let mut transcript = String::new();
    validator.build(&target, &release, &mut transcript).unwrap();
    assert!(transcript.contains("valid"), "{transcript}");
    let check = bed.dir.join("proxy/swap/shop-prod.check/Caddyfile");
    assert_eq!(
        bed.calls(),
        [format!("validate --config {}", check.display())]
    );

    bed.refuse_configs(true);
    let mut transcript = String::new();
    let error = validator
        .build(&target, &release, &mut transcript)
        .unwrap_err();
    assert!(matches!(error, PortError::Failed(_)), "{error}");
    assert!(
        transcript.contains("unrecognized directive"),
        "{transcript}"
    );
    assert!(!check.exists(), "the check folder is cleared");

    let empty = bed.dir.join("releases/none");
    fs::create_dir_all(&empty).unwrap();
    assert_eq!(validator.build(&target, &empty, &mut String::new()), Ok(()));
}

#[test]
fn saved_logs_meet_the_log_archive_contract() {
    let archive = SavedLogs::new(Layout::new(scratch("saved-logs")));
    log_archive_contract(&archive, &sha("a"));
}

#[test]
fn the_simulated_runtime_meets_the_runtime_contract() {
    let sim = Sim::new();
    let a = sha("a");
    sim.build(&a).unwrap();
    runtime_contract(&sim, &sim, &a, sim.now());

    let in_place_only = Sim::new();
    in_place_only.world().in_place_only.insert(a.clone());
    in_place_only.build(&a).unwrap();
    runtime_contract(&in_place_only, &in_place_only, &a, in_place_only.now());
}

struct Listed;

impl RuntimeCompiler for Listed {
    type Spec = BTreeMap<String, u16>;

    fn inspect(&self, spec: &Self::Spec) -> std::result::Result<Vec<ServiceFact>, CompileError> {
        Ok(spec
            .iter()
            .map(|(name, port)| ServiceFact {
                name: name.clone(),
                ports: vec![*port],
                runs_to_completion: false,
                single_copy: None,
            })
            .collect())
    }

    fn emit(
        &self,
        spec: &Self::Spec,
        _release: &Release,
    ) -> std::result::Result<Emitted, CompileError> {
        let names: Vec<&str> = spec.keys().map(String::as_str).collect();
        Ok(Emitted {
            files: vec![File {
                path: "services.txt".into(),
                contents: names.join("\n"),
            }],
            by_hand: vec!["start everything".into()],
        })
    }

    fn endpoint(&self, _target: &Target, service: &str, port: u16) -> Endpoint {
        Endpoint {
            host: service.into(),
            port,
        }
    }

    fn variables(&self, _spec: &Self::Spec) -> Vec<String> {
        Vec::new()
    }
}

struct Routes;

impl RouterCompiler for Routes {
    type Spec = BTreeSet<String>;

    fn routed_services(
        &self,
        spec: &Self::Spec,
    ) -> std::result::Result<BTreeSet<String>, CompileError> {
        Ok(spec.clone())
    }

    fn emit(
        &self,
        _spec: &Self::Spec,
        endpoints: &BTreeMap<String, Endpoint>,
    ) -> std::result::Result<Emitted, CompileError> {
        let lines: Vec<String> = endpoints.values().map(Endpoint::to_string).collect();
        Ok(Emitted {
            files: vec![File {
                path: "routes.txt".into(),
                contents: lines.join("\n"),
            }],
            by_hand: Vec::new(),
        })
    }
}

#[derive(Default)]
struct Plan {
    routed: RefCell<BTreeSet<String>>,
    unknown_route: Cell<bool>,
    checkouts: Cell<usize>,
}

struct PlanCheckout(Rc<Plan>);

impl Checkout for PlanCheckout {
    fn checkout(&self, _sha: &Sha, into: &Path) -> Result<()> {
        self.0.checkouts.set(self.0.checkouts.get() + 1);
        fs::create_dir_all(into).map_err(|e| PortError::Unavailable(e.to_string()))
    }
}

struct PlanCompiler(Rc<Plan>);

impl Compiler for PlanCompiler {
    fn compile(&self, target: Target, _source: &Path) -> Result<Compiled> {
        let services = BTreeMap::from([("web".to_owned(), 3000), ("worker".to_owned(), 9000)]);
        let mut routed = self.0.routed.borrow().clone();
        if self.0.unknown_route.get() {
            routed.insert("api".into());
        }
        compile(target, &Listed, &services, &Routes, &routed)
            .map_err(|error| PortError::Failed(error.to_string()))
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Outcome {
    Builds,
    Fails,
    Unreachable,
}

struct ScriptedBuilder(Rc<Cell<Outcome>>);

impl Builder for ScriptedBuilder {
    fn build(&self, _target: &Target, folder: &Path, transcript: &mut String) -> Result<()> {
        assert!(folder.join("release.json").is_file(), "built after writing");
        transcript.push_str("step 1/1\n");
        match self.0.get() {
            Outcome::Builds => Ok(()),
            Outcome::Fails => Err(PortError::Failed("step 1/1 exited with 2".into())),
            Outcome::Unreachable => Err(PortError::Unavailable("the builder is down".into())),
        }
    }
}

#[test]
fn the_release_store_builds_compiles_and_keeps_build_logs() {
    let root = scratch("store");
    let plan = Rc::new(Plan::default());
    plan.routed.borrow_mut().insert("web".into());
    let outcome = Rc::new(Cell::new(Outcome::Fails));
    let layout = Layout::new(&root);
    let store = ReleaseStore::new(
        "shop",
        "prod",
        layout.clone(),
        Box::new(PlanCheckout(plan.clone())),
        Box::new(PlanCompiler(plan.clone())),
        vec![Box::new(ScriptedBuilder(outcome.clone()))],
    );
    let (a, b, c) = (sha("a"), sha("b"), sha("c"));

    let failed = store.build(&a).unwrap_err();
    assert!(matches!(failed, PortError::Failed(_)), "{failed}");
    assert_eq!(store.built(), Ok(BTreeSet::new()));
    let log = store.build_log(&a).unwrap();
    assert_eq!(log[0], "step 1/1");
    assert!(log[1].contains("exited with 2"), "{log:?}");

    outcome.set(Outcome::Unreachable);
    let down = store.build(&a).unwrap_err();
    assert!(matches!(down, PortError::Unavailable(_)), "{down}");

    outcome.set(Outcome::Builds);
    store.build(&a).unwrap();
    assert_eq!(store.built(), Ok(BTreeSet::from([a.clone()])));
    assert_eq!(plan.checkouts.get(), 1, "the source is checked out once");
    let release = layout.release(&a);
    for file in ["RUN.md", "release.json", "routes.txt", "services.txt"] {
        assert!(release.join(file).is_file(), "{file}");
    }
    assert_eq!(
        fs::read_to_string(release.join("routes.txt")).unwrap(),
        "web:3000"
    );
    assert_eq!(store.build_log(&a).unwrap(), ["step 1/1"]);

    plan.routed.borrow_mut().clear();
    store.build(&b).unwrap();
    let all = BTreeSet::from([a.clone(), b.clone(), c.clone()]);
    assert_eq!(store.in_place_only(&all), Ok(BTreeSet::from([b])));

    plan.unknown_route.set(true);
    let invalid = store.build(&c).unwrap_err();
    assert!(matches!(invalid, PortError::Failed(_)), "{invalid}");
    assert!(store.build_log(&c).unwrap()[0].contains("api"));
    assert_eq!(store.build_log(&sha("never")), Ok(vec![]));
}
