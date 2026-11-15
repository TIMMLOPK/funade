//! Turn the repository at one commit into a folder of plain files.
//!
//! The same input always gives the same bytes, so a plan is a text diff
//! between two folders. Nothing in the folder needs Funade to run.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use crate::adapters::{caddy, docker};
use crate::release::{CompileError, File, Release, Rollout, Target, classify};

pub const RUN_FILE: &str = "RUN.md";

/// The repository's files at one commit.
pub struct Source<'a> {
    /// The output of `docker compose config`, as the Docker adapter asks for it.
    pub compose: &'a Value,
    /// The repository's Caddyfile. Without one, nothing takes traffic.
    pub caddyfile: Option<&'a str>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Compiled {
    pub release: Release,
    /// The release folder, sorted by path.
    pub files: Vec<File>,
}

pub fn compile(target: Target, source: &Source) -> Result<Compiled, CompileError> {
    let routed = source.caddyfile.map(caddy::routed).unwrap_or_default();
    let release = classify(target, docker::facts(source.compose)?, &routed)?;

    let runtime = docker::emit(source.compose, &release)?;
    let upstreams: BTreeMap<String, String> = release
        .rolling(Rollout::Beside)
        .filter_map(|s| Some((s.name.clone(), s.port?)))
        .map(|(name, port)| {
            let address = docker::address(&release.target, &name, port);
            (name, address)
        })
        .collect();
    let router = source
        .caddyfile
        .map(|caddyfile| caddy::emit(caddyfile, &upstreams))
        .unwrap_or_default();

    let run = File {
        path: RUN_FILE.into(),
        contents: run_file(
            &release,
            &docker::variables(source.compose),
            &runtime.by_hand,
            &router.by_hand,
        ),
    };
    let mut files: Vec<File> = runtime.files.into_iter().chain(router.files).collect();
    files.push(run);
    files.sort();

    let paths: BTreeSet<&str> = files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(paths.len(), files.len(), "two adapters wrote the same file");
    Ok(Compiled { release, files })
}

fn run_file(release: &Release, variables: &[String], start: &[String], route: &[String]) -> String {
    let block =
        |commands: &[String]| -> String { commands.iter().map(|c| format!("    {c}\n")).collect() };
    let mut text = format!(
        "# Run release {} by hand\n\n\
         Funade wrote the files in this folder and is not needed to run them.\n\
         Run these commands from this folder.\n",
        release.target.sha().short()
    );
    if !variables.is_empty() {
        text += &format!(
            "\nThe Compose file reads these variables from the environment:\n\n{}",
            block(variables)
        );
    }
    text += &format!("\nStart it:\n\n{}", block(start));
    if !route.is_empty() {
        text += &format!("\nSend traffic to it:\n\n{}", block(route));
    }
    text
}
