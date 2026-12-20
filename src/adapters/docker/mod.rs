mod client;
mod compile;
mod runtime;

use std::path::PathBuf;

use serde_json::Value;

pub use client::{DockerClient, classify, parse_time};
pub use compile::{Coverage, DockerCompiler, SERVICE_KEYS, TOP_LEVEL_KEYS, coverage};
pub use runtime::{Docker, ImageBuilder};

use crate::ports::Result;
use crate::release::Target;

pub const COMPOSE_FILE: &str = "compose.json";

pub const EDGE_KEY: &str = "funade-edge";

pub const APP_LABEL: &str = "funade.app";
pub const STAGE_LABEL: &str = "funade.stage";
pub const RELEASE_LABEL: &str = "funade.release";
pub const JOB_LABEL: &str = "funade.job";

#[derive(Clone, Debug)]
pub struct DockerConfig {
    pub app: String,
    pub stage: String,
    pub workdir: PathBuf,
    pub releases: PathBuf,
    pub env_file: PathBuf,
    pub edge_network: String,
}

impl DockerConfig {
    pub fn client(&self) -> DockerClient {
        DockerClient::new(self.workdir.clone(), self.env_file.clone())
    }
}

pub fn lasting_project(target: &Target) -> String {
    format!("{}-{}", target.app(), target.stage())
}

pub fn release_project(target: &Target) -> String {
    format!("{}-{}", lasting_project(target), target.sha().short())
}

pub fn alias(target: &Target, service: &str) -> String {
    format!("funade-{}-{service}", release_project(target))
}

pub fn load_spec(
    config: &DockerConfig,
    target: &Target,
    source: &std::path::Path,
) -> Result<Value> {
    config
        .client()
        .compose_config(&lasting_project(target), source)
}
