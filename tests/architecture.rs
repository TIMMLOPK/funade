use std::fs;
use std::path::{Path, PathBuf};

const CORE: [&str; 7] = [
    "src/model.rs",
    "src/release.rs",
    "src/ports.rs",
    "src/compile.rs",
    "src/engine.rs",
    "src/reconcile.rs",
    "src/store.rs",
];

const TOOLS: [&str; 3] = ["docker", "compose", "caddy"];

const ADAPTER_FILES: [&str; 3] = ["mod.rs", "client.rs", "compile.rs"];

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn rust_files(dir: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            files.extend(rust_files(&path));
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            files.push(path);
        }
    }
    files.sort();
    files
}

fn read(path: &Path) -> String {
    fs::read_to_string(path).unwrap()
}

fn relative(path: &Path) -> String {
    path.strip_prefix(root()).unwrap().display().to_string()
}

#[test]
fn core_has_no_adapter_tool_references() {
    for file in CORE {
        let text = read(&root().join(file)).to_lowercase();
        for tool in TOOLS {
            assert!(!text.contains(tool), "{file} mentions {tool}");
        }
        assert!(
            !text.contains("crate::adapters"),
            "{file} imports an adapter"
        );
    }
}

#[test]
fn adapters_do_not_import_each_other_or_orchestration() {
    let adapters = root().join("src/adapters");
    for adapter in ["docker", "caddy"] {
        let other = if adapter == "docker" {
            "caddy"
        } else {
            "docker"
        };
        for file in rust_files(&adapters.join(adapter)) {
            let text = read(&file);
            let name = relative(&file);
            for forbidden in [
                format!("adapters::{other}"),
                format!("super::super::{other}"),
                "crate::compile".into(),
                "crate::store".into(),
                "crate::engine".into(),
                "crate::config".into(),
            ] {
                assert!(!text.contains(&forbidden), "{name} uses {forbidden}");
            }
            for line in text.lines().filter(|line| line.contains("crate::host")) {
                assert!(
                    line.contains("crate::host::fs") || line.contains("crate::host::process"),
                    "{name} reaches into the composition root: {line}"
                );
            }
        }
    }
}

#[test]
fn only_composition_root_wires_adapters() {
    let allowed = [root().join("src/host/mod.rs"), root().join("src/lib.rs")];
    for file in rust_files(&root().join("src")) {
        if file.starts_with(root().join("src/adapters")) || allowed.contains(&file) {
            continue;
        }
        assert!(
            !read(&file).contains("adapters::"),
            "{} wires an adapter; only src/host does",
            relative(&file)
        );
    }
}

#[test]
fn adapters_follow_standard_file_layout() {
    let expected = [("docker", "runtime.rs"), ("caddy", "router.rs")];
    for (adapter, execution) in expected {
        let dir = root().join("src/adapters").join(adapter);
        let mut files: Vec<String> = fs::read_dir(&dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        files.sort();
        let mut wanted: Vec<String> = ADAPTER_FILES
            .iter()
            .map(|file| (*file).to_owned())
            .chain([execution.to_owned()])
            .collect();
        wanted.sort();
        assert_eq!(files, wanted, "src/adapters/{adapter}");
    }
}

#[test]
fn fs_io_errors_are_not_discarded() {
    for file in rust_files(&root().join("src")) {
        for line in read(&file).lines() {
            assert!(
                !(line.contains("let _ =") && line.contains("fs::")),
                "{} drops a filesystem error: {}",
                relative(&file),
                line.trim()
            );
        }
    }
}
