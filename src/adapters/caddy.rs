//! Caddy.
//!
//! The Caddyfile in the repository is yours. It says which services take
//! traffic by importing a snippet for each one:
//!
//! ```text
//! example.com {
//!     import funade/web.caddy
//! }
//! ```
//!
//! Funade writes only those snippets. A release folder holds the Caddyfile
//! and its snippets together, so the folder is a complete Caddy config.

mod router;

use std::collections::{BTreeMap, BTreeSet};

pub use router::Caddy;

use crate::release::{Emitted, File};

pub const CADDYFILE: &str = "Caddyfile";

/// The folder, beside the Caddyfile, that holds the snippets.
pub const SNIPPETS: &str = "funade";

fn snippet(service: &str) -> String {
    format!("funade/{service}.caddy")
}

/// The services the Caddyfile routes to.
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

/// `upstreams` maps each routed service to the address of this release's copy.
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
