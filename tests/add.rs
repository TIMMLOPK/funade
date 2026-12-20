use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};

use funade::add::{
    self, Confirm, Request, built_in, detect, fill_missing, names, parse, routed_services,
    safe_target, valid_domain,
};
use serde_json::{Value, json};

static COUNTER: AtomicU32 = AtomicU32::new(0);

fn repo() -> PathBuf {
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir =
        Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("add-{}-{n}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let init = Command::new("git")
        .args(["init", "-q"])
        .current_dir(&dir)
        .status()
        .unwrap();
    assert!(init.success());
    dir
}

struct Answer(Option<bool>, Vec<String>);

impl Confirm for Answer {
    fn confirm(&mut self, review: &str) -> Option<bool> {
        self.1.push(review.to_owned());
        self.0
    }
}

fn add(dir: &Path, request: Request, answer: &mut Answer) -> (bool, Value) {
    let output = add::run_in(&request, dir, answer);
    (output.ok, serde_json::from_str(&output.json).unwrap())
}

fn asked(item: &str) -> Request {
    Request {
        item: item.into(),
        ..Request::default()
    }
}

fn item(files: Value) -> String {
    json!({"name": "thing", "type": "registry:item", "files": files}).to_string()
}

fn file(target: &str, content: &str) -> Value {
    json!({"path": "x", "type": "registry:file", "target": target, "content": content})
}

#[test]
fn every_built_in_item_parses_and_writes_a_compose_file() {
    assert_eq!(
        names(),
        ["static", "node", "python", "go", "rust", "worker"]
    );
    for name in names() {
        let item = built_in(name).unwrap();
        assert!(
            item.files.iter().any(|file| file.target == "compose.yaml"),
            "{name}"
        );
        assert!(add::flags(&item).is_empty(), "{name} flags itself");
    }
}

#[test]
fn a_built_in_item_is_written_without_asking_and_again_is_kept() {
    let dir = repo();
    let mut answer = Answer(None, vec![]);
    let (ok, reply) = add(&dir, asked("static"), &mut answer);
    assert!(ok, "{reply}");
    assert!(answer.1.is_empty());
    assert_eq!(reply["files"][0]["change"], "created");
    assert_eq!(
        fs::read_to_string(dir.join("compose.yaml")).unwrap(),
        built_in("static").unwrap().files[1].content
    );
    assert_eq!(
        reply["next"][0]["cmd"],
        "funade add proxy --domain example.com"
    );

    let (ok, reply) = add(&dir, asked("static"), &mut answer);
    assert!(ok);
    assert_eq!(reply["files"][0]["change"], "kept");
}

#[test]
fn an_existing_file_with_other_content_is_never_overwritten() {
    let dir = repo();
    fs::write(dir.join("Dockerfile"), "FROM mine").unwrap();
    let (ok, reply) = add(&dir, asked("go"), &mut Answer(None, vec![]));
    assert!(!ok);
    assert!(
        reply["detail"]
            .as_str()
            .unwrap()
            .contains("Dockerfile already exists")
    );
    assert_eq!(
        fs::read_to_string(dir.join("Dockerfile")).unwrap(),
        "FROM mine"
    );
    assert!(!dir.join("compose.yaml").exists());
}

#[test]
fn an_outside_item_needs_a_yes_and_an_agent_is_pointed_at_dry_run() {
    let dir = repo();
    fs::write(
        dir.join("item.json"),
        item(json!([file("compose.yaml", "services: {}\n")])),
    )
    .unwrap();

    let (ok, reply) = add(&dir, asked("./item.json"), &mut Answer(None, vec![]));
    assert!(!ok);
    assert_eq!(reply["next"][0]["cmd"], "funade add ./item.json --dry-run");
    assert_eq!(reply["next"][1]["cmd"], "funade add ./item.json --yes");
    assert!(!dir.join("compose.yaml").exists());

    let (ok, _) = add(&dir, asked("./item.json"), &mut Answer(Some(false), vec![]));
    assert!(!ok);
    assert!(!dir.join("compose.yaml").exists());

    let mut yes = Answer(Some(true), vec![]);
    let (ok, reply) = add(&dir, asked("./item.json"), &mut yes);
    assert!(ok, "{reply}");
    assert!(yes.1[0].contains("compose.yaml"));
    assert!(dir.join("compose.yaml").exists());
}

#[test]
fn dry_run_writes_nothing_and_shows_content_and_flags() {
    let dir = repo();
    let compose = "services:\n  a:\n    privileged: true\n    volumes:\n      - /var/run/docker.sock:/var/run/docker.sock\n      - /etc:/etc\n      - ./data:/data\n";
    fs::write(
        dir.join("item.json"),
        item(json!([file("compose.yaml", compose)])),
    )
    .unwrap();
    let request = Request {
        dry_run: true,
        ..asked("./item.json")
    };
    let (ok, reply) = add(&dir, request, &mut Answer(None, vec![]));
    assert!(ok);
    assert!(!dir.join("compose.yaml").exists());
    assert_eq!(reply["files"][0]["change"], "would create");
    assert_eq!(reply["files"][0]["content"], compose);
    let lines: Vec<u64> = reply["flags"]
        .as_array()
        .unwrap()
        .iter()
        .map(|flag| flag["line"].as_u64().unwrap())
        .collect();
    assert_eq!(lines, [3, 5, 6]);
}

#[test]
fn unsafe_targets_are_refused() {
    for target in [
        "../x",
        "/etc/passwd",
        ".git/hooks/pre-commit",
        "a/.git/config",
        "",
        "a\\b",
    ] {
        assert!(safe_target(target).is_err(), "{target}");
    }
    assert_eq!(safe_target("~/compose.yaml").unwrap(), "compose.yaml");
    assert_eq!(
        safe_target("./deploy/Dockerfile").unwrap(),
        "deploy/Dockerfile"
    );
}

#[test]
fn an_item_that_would_do_more_than_write_files_is_refused() {
    let mut with_deps: Value = serde_json::from_str(&item(json!([file("a", "")]))).unwrap();
    with_deps["dependencies"] = json!(["left-pad"]);
    assert!(
        parse(&with_deps.to_string())
            .unwrap_err()
            .contains("dependencies")
    );

    let component = json!({"name": "button", "files": [{"path": "b.tsx", "type": "registry:ui", "content": ""}]});
    assert!(
        parse(&component.to_string())
            .unwrap_err()
            .contains("registry:ui")
    );

    assert!(
        parse(&item(json!([file("a", ""), file("./a", "")])))
            .unwrap_err()
            .contains("two files")
    );
    assert!(parse(&item(json!([]))).is_err());
    assert!(parse("[]").is_err());
}

#[test]
fn a_namespace_comes_from_components_json() {
    let dir = repo();
    fs::create_dir_all(dir.join("r")).unwrap();
    fs::write(
        dir.join("r/web.json"),
        item(json!([file("compose.yaml", "services: {}\n")])),
    )
    .unwrap();
    fs::write(
        dir.join("components.json"),
        json!({"registries": {"@acme": "./r/{name}.json", "@obj": {"url": "x"}}}).to_string(),
    )
    .unwrap();
    let (ok, reply) = add(
        &dir,
        Request {
            yes: true,
            ..asked("@acme/web")
        },
        &mut Answer(None, vec![]),
    );
    assert!(ok, "{reply}");
    assert!(dir.join("compose.yaml").exists());

    let (ok, reply) = add(&dir, asked("@nobody/web"), &mut Answer(None, vec![]));
    assert!(!ok);
    assert!(
        reply["detail"]
            .as_str()
            .unwrap()
            .contains("maps no registry `@nobody`")
    );
    let (ok, reply) = add(&dir, asked("@obj/web"), &mut Answer(None, vec![]));
    assert!(!ok);
    assert!(reply["detail"].as_str().unwrap().contains("to an object"));
}

#[test]
fn only_https_urls_are_fetched() {
    let dir = repo();
    let (ok, reply) = add(
        &dir,
        asked("http://example.com/item.json"),
        &mut Answer(None, vec![]),
    );
    assert!(!ok);
    assert!(reply["detail"].as_str().unwrap().contains("https only"));
}

#[test]
fn proxy_routes_the_one_service_with_a_port() {
    let dir = repo();
    let (ok, reply) = add(
        &dir,
        Request {
            domain: Some("x.dev".into()),
            ..asked("proxy")
        },
        &mut Answer(None, vec![]),
    );
    assert!(!ok);
    assert_eq!(reply["next"][0]["cmd"], "funade add static");

    add(&dir, asked("python"), &mut Answer(None, vec![]));
    let request = Request {
        domain: Some("API.Example.com".into()),
        ..asked("proxy")
    };
    let (ok, reply) = add(&dir, request, &mut Answer(None, vec![]));
    assert!(ok, "{reply}");
    assert_eq!(
        fs::read_to_string(dir.join("Caddyfile")).unwrap(),
        "api.example.com {\n    encode gzip zstd\n    import funade/web.caddy\n}\n"
    );

    let (ok, _) = add(&dir, asked("proxy"), &mut Answer(None, vec![]));
    assert!(!ok);
    let request = Request {
        domain: Some("bad domain".into()),
        ..asked("proxy")
    };
    assert!(!add(&dir, request, &mut Answer(None, vec![])).0);
}

#[test]
fn routed_services_reads_the_services_block() {
    let compose = "name: x\nservices:\n  db:\n    image: postgres\n  web:\n    build: .\n    ports:\n      - \"80:80\"\n  api:\n    expose: [\"8080\"]\nvolumes:\n  data:\n    expose: wrong\n";
    assert_eq!(routed_services(compose), ["web", "api"]);
    assert!(routed_services("services:\n    worker:\n        build: .\n").is_empty());
}

#[test]
fn domains_are_checked() {
    for good in [
        "example.com",
        "a-b.example.co",
        ":80",
        "*.example.com",
        "localhost",
    ] {
        assert!(valid_domain(good), "{good}");
    }
    for bad in [
        "",
        "exa mple.com",
        "-a.com",
        "a..com",
        ":",
        ":http",
        "a.com/x",
        "a.com {",
    ] {
        assert!(!valid_domain(bad), "{bad}");
    }
}

#[test]
fn the_stack_is_detected_from_its_marker_files() {
    let dir = repo();
    assert!(detect(&dir).is_empty());
    fs::write(
        dir.join("package.json"),
        r#"{"devDependencies":{"astro":"5"}}"#,
    )
    .unwrap();
    assert_eq!(detect(&dir), ["static"]);
    fs::write(
        dir.join("package.json"),
        r#"{"dependencies":{"vite":"5"},"scripts":{"start":"node s"}}"#,
    )
    .unwrap();
    assert_eq!(detect(&dir), ["node"]);
    fs::write(dir.join("go.mod"), "module x").unwrap();
    assert_eq!(detect(&dir), ["node", "go"]);
}

#[test]
fn init_fills_in_what_is_missing_and_asks_for_the_domain() {
    let dir = repo();
    fs::write(dir.join("go.mod"), "module x").unwrap();
    fs::write(dir.join("Dockerfile"), "FROM mine").unwrap();
    let filled = fill_missing(&dir, &mut || Some("go.example.com".into()));
    let changes: Vec<(String, String)> = filled
        .steps
        .iter()
        .map(|step| {
            (
                step["at"].as_str().unwrap().into(),
                step["change"].as_str().unwrap().into(),
            )
        })
        .collect();
    assert_eq!(
        changes,
        [
            ("Dockerfile".into(), "kept".into()),
            ("compose.yaml".into(), "created".into()),
            ("Caddyfile".into(), "created".into()),
        ]
    );
    assert_eq!(
        fs::read_to_string(dir.join("Dockerfile")).unwrap(),
        "FROM mine"
    );
    assert!(
        fs::read_to_string(dir.join("Caddyfile"))
            .unwrap()
            .contains("import funade/api.caddy")
    );
    assert_eq!(
        filled.next.last().unwrap().cmd,
        "git add compose.yaml Caddyfile && git commit -m \"Add deploy files\""
    );

    let filled = fill_missing(&dir, &mut || {
        panic!("nothing is missing, so nothing is asked")
    });
    assert!(filled.steps.is_empty() && filled.next.is_empty());
}

#[test]
fn init_without_a_known_stack_or_domain_only_hints() {
    let dir = repo();
    let filled = fill_missing(&dir, &mut || None);
    assert!(filled.steps.is_empty());
    assert_eq!(filled.next.len(), 1);
    assert_eq!(filled.next[0].cmd, "funade add <stack>");

    fs::write(dir.join("package.json"), "{}").unwrap();
    let filled = fill_missing(&dir, &mut || None);
    assert_eq!(filled.next[0].cmd, "funade add proxy --domain example.com");
    assert!(!dir.join("Caddyfile").exists());
}

#[test]
fn dir_puts_the_files_in_the_folder_and_the_compose_file_at_the_root() {
    let dir = repo();
    fs::create_dir_all(dir.join("site")).unwrap();
    let request = Request {
        folder: Some("./site/".into()),
        ..asked("static")
    };
    let (ok, reply) = add(&dir, request, &mut Answer(None, vec![]));
    assert!(ok, "{reply}");
    let targets: Vec<&str> = reply["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|file| file["target"].as_str().unwrap())
        .collect();
    assert_eq!(
        targets,
        ["site/Dockerfile", "compose.yaml", "site/.dockerignore"]
    );
    let compose = fs::read_to_string(dir.join("compose.yaml")).unwrap();
    assert!(compose.contains("    build: ./site\n"), "{compose}");
    assert!(!dir.join("Dockerfile").exists());
}

#[test]
fn dir_must_be_a_folder_inside_the_repository() {
    let dir = repo();
    for folder in ["../elsewhere", "missing", ".git"] {
        let request = Request {
            folder: Some(folder.into()),
            ..asked("go")
        };
        let (ok, reply) = add(&dir, request, &mut Answer(None, vec![]));
        assert!(!ok, "{folder}");
        assert!(
            reply["detail"].as_str().unwrap().starts_with("--dir"),
            "{reply}"
        );
    }
    let request = Request {
        folder: Some("site".into()),
        domain: Some("x.dev".into()),
        ..asked("proxy")
    };
    assert!(!add(&dir, request, &mut Answer(None, vec![])).0);
}

#[test]
fn rebase_moves_build_contexts_and_nothing_else() {
    let compose = "services:\n  web:\n    build: .\n    volumes:\n      - ./data:/data\n  api:\n    build:\n      context: \"./api/\"\n      dockerfile: Dockerfile\n  db:\n    image: postgres\n";
    assert_eq!(
        add::rebase(compose, "app"),
        "services:\n  web:\n    build: ./app\n    volumes:\n      - ./data:/data\n  api:\n    build:\n      context: ./app/api\n      dockerfile: Dockerfile\n  db:\n    image: postgres\n"
    );
}

#[test]
fn an_outside_item_hint_keeps_the_dir() {
    let dir = repo();
    fs::create_dir_all(dir.join("app")).unwrap();
    fs::write(
        dir.join("item.json"),
        item(json!([file("compose.yaml", "services: {}\n")])),
    )
    .unwrap();
    let request = Request {
        folder: Some("app".into()),
        ..asked("./item.json")
    };
    let (_, reply) = add(&dir, request, &mut Answer(None, vec![]));
    assert_eq!(
        reply["next"][0]["cmd"],
        "funade add ./item.json --dir app --dry-run"
    );
}
