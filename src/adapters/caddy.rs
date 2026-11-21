mod router;

use std::collections::{BTreeMap, BTreeSet};

pub use router::Caddy;

use crate::release::{Emitted, File};

pub const CADDYFILE: &str = "Caddyfile";

pub const SNIPPETS: &str = "funade";

fn snippet(service: &str) -> String {
    format!("funade/{service}.caddy")
}

pub fn routed(caddyfile: &str) -> BTreeSet<String> {
    caddyfile
        .lines()
        .filter_map(|line| {
            let mut words = line.split_whitespace();
            let path = match (words.next(), words.next()) {
                (Some("import"), Some(path)) => path,
                _ => return None,
            };
            let name = path.strip_prefix("funade/")?.strip_suffix(".caddy")?;
            Some(name.to_owned())
        })
        .collect()
}

pub fn emit(caddyfile: &str, upstreams: &BTreeMap<String, String>) -> Emitted {
    let mut files = vec![File {
        path: CADDYFILE.into(),
        contents: caddyfile.into(),
    }];
    for (service, address) in upstreams {
        files.push(File {
            path: snippet(service),
            contents: format!("reverse_proxy {address}\n"),
        });
    }
    Emitted {
        files,
        by_hand: vec![format!("caddy reload --config {CADDYFILE}")],
    }
}
