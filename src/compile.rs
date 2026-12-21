use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::release::{
    CompileError, Endpoint, File, Release, Rollout, RouterCompiler, RuntimeCompiler, Service,
    Target, classify,
};

pub const RUN_FILE: &str = "RUN.md";

pub const RELEASE_FILE: &str = "release.json";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Compiled {
    pub release: Release,
    pub files: Vec<File>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    pub services: Vec<Service>,
}

impl Manifest {
    pub fn in_place_only(&self) -> bool {
        self.services
            .iter()
            .all(|service| service.rollout != Rollout::Beside)
    }
}

pub fn compile<R: RuntimeCompiler, P: RouterCompiler>(
    target: Target,
    runtime: &R,
    runtime_spec: &R::Spec,
    router: &P,
    router_spec: &P::Spec,
) -> Result<Compiled, CompileError> {
    let routed: BTreeSet<String> = router.routed_services(router_spec)?;
    let release = classify(target, runtime.inspect(runtime_spec)?, &routed)?;

    let started = runtime.emit(runtime_spec, &release)?;
    let endpoints: BTreeMap<String, Endpoint> = release
        .routed()
        .filter_map(|service| Some((service.name.as_str(), service.port?)))
        .map(|(name, port)| {
            let endpoint = runtime.endpoint(&release.target, name, port);
            (name.to_owned(), endpoint)
        })
        .collect();
    let routes = router.emit(router_spec, &endpoints)?;

    let run = File {
        path: RUN_FILE.into(),
        contents: run_file(
            &release,
            &runtime.variables(runtime_spec),
            &started.by_hand,
            &routes.by_hand,
        ),
    };
    let mut files: Vec<File> = started.files.into_iter().chain(routes.files).collect();
    files.push(run);
    files.push(manifest_file(&release));
    files.sort();

    let paths: BTreeSet<&str> = files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(paths.len(), files.len(), "two adapters wrote the same file");
    Ok(Compiled { release, files })
}

fn manifest_file(release: &Release) -> File {
    let manifest = Manifest {
        services: release.services.clone(),
    };
    let mut contents = serde_json::to_string_pretty(&manifest).expect("manifest serialization failed");
    contents.push('\n');
    File {
        path: RELEASE_FILE.into(),
        contents,
    }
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
            "\nThese files read these variables from the environment:\n\n{}",
            block(variables)
        );
    }
    text += &format!("\nStart it:\n\n{}", block(start));
    if !route.is_empty() {
        text += &format!("\nSend traffic to it:\n\n{}", block(route));
    }
    text
}
