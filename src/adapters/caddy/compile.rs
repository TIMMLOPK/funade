use std::collections::{BTreeMap, BTreeSet};

use super::{CADDYFILE, SNIPPETS};
use crate::release::{CompileError, Emitted, Endpoint, File, RouterCompiler};

#[derive(Clone, Copy, Debug, Default)]
pub struct CaddyCompiler;

impl RouterCompiler for CaddyCompiler {
    type Spec = Option<String>;

    fn routed_services(&self, spec: &Option<String>) -> Result<BTreeSet<String>, CompileError> {
        let Some(caddyfile) = spec else {
            return Ok(BTreeSet::new());
        };
        Ok(caddyfile.lines().filter_map(imported_service).collect())
    }

    fn emit(
        &self,
        spec: &Option<String>,
        endpoints: &BTreeMap<String, Endpoint>,
    ) -> Result<Emitted, CompileError> {
        let Some(caddyfile) = spec else {
            return Ok(Emitted::default());
        };
        let mut files = vec![File {
            path: CADDYFILE.into(),
            contents: caddyfile.clone(),
        }];
        for (service, endpoint) in endpoints {
            files.push(File {
                path: snippet(service),
                contents: format!("reverse_proxy {endpoint}\n"),
            });
        }
        Ok(Emitted {
            files,
            by_hand: vec![format!("caddy reload --config {CADDYFILE}")],
        })
    }
}

fn imported_service(line: &str) -> Option<String> {
    let mut words = line.split_whitespace();
    let path = match (words.next(), words.next()) {
        (Some("import"), Some(path)) => path,
        _ => return None,
    };
    let prefix = format!("{SNIPPETS}/");
    let name = path.strip_prefix(&prefix)?.strip_suffix(".caddy")?;
    Some(name.to_owned())
}

fn snippet(service: &str) -> String {
    format!("{SNIPPETS}/{service}.caddy")
}
