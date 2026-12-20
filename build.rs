use std::env;
use std::fs;
use std::path::Path;

use serde_json::{Value, json};

fn main() {
    println!("cargo:rerun-if-changed=registry");
    let index: Value = serde_json::from_str(
        &fs::read_to_string("registry/registry.json").expect("registry/registry.json is readable"),
    )
    .expect("registry/registry.json is JSON");
    let mut entries = String::new();
    for item in index["items"].as_array().expect("the registry lists items") {
        let mut item = item.clone();
        for file in item["files"].as_array_mut().expect("an item lists files") {
            let path = file["path"].as_str().expect("a file has a path").to_owned();
            println!("cargo:rerun-if-changed={path}");
            let content = fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
            file["content"] = json!(content);
        }
        item["$schema"] = json!("https://ui.shadcn.com/schema/registry-item.json");
        let name = item["name"]
            .as_str()
            .expect("an item has a name")
            .to_owned();
        let text = serde_json::to_string_pretty(&item).expect("an item serialises");
        entries.push_str(&format!("    ({name:?}, {text:?}),\n"));
    }
    let out = Path::new(&env::var("OUT_DIR").expect("cargo sets OUT_DIR")).join("registry.rs");
    fs::write(
        out,
        format!("pub const BUILT_IN: &[(&str, &str)] = &[\n{entries}];\n"),
    )
    .expect("the embedded registry is written");
}
