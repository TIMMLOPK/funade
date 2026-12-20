mod client;
mod compile;
mod router;

use std::path::PathBuf;

pub use client::{CaddyClient, classify, read_caddyfile};
pub use compile::CaddyCompiler;
pub use router::{Caddy, CaddyValidator};

pub const CADDYFILE: &str = "Caddyfile";

pub const SNIPPETS: &str = "funade";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CaddyTransport {
    Host { binary: PathBuf },
    Container { name: String, edge_network: String },
}

#[derive(Clone, Debug)]
pub struct CaddyConfig {
    pub site: String,
    pub proxy_dir: PathBuf,
    pub releases: PathBuf,
    pub transport: CaddyTransport,
}

impl CaddyConfig {
    pub fn client(&self) -> CaddyClient {
        CaddyClient::new(self.proxy_dir.clone(), self.transport.clone())
    }

    fn sites(&self) -> PathBuf {
        self.proxy_dir.join("sites")
    }

    fn site(&self) -> PathBuf {
        self.sites().join(&self.site)
    }

    fn staging(&self, kind: &str) -> PathBuf {
        let name = format!("{}.{kind}", self.site);
        self.proxy_dir.join("swap").join(name)
    }
}
