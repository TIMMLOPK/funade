use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use super::{CADDYFILE, CaddyTransport};
use crate::host::process::{self, Output};
use crate::ports::{PortError, Result};

const CONTAINER_CONFIG_DIR: &str = "/etc/caddy";

const UNREACHABLE: [&str; 6] = [
    "Cannot connect to the Docker daemon",
    "Is the docker daemon running",
    "error during connect",
    "No such container",
    "is not running",
    "connection refused",
];

pub fn classify(detail: String, output: &str) -> PortError {
    if UNREACHABLE.iter().any(|sign| output.contains(sign)) {
        PortError::Unavailable(detail)
    } else {
        PortError::Failed(detail)
    }
}

pub fn read_caddyfile(source: &Path) -> Result<Option<String>> {
    match fs::read_to_string(source.join(CADDYFILE)) {
        Ok(text) => Ok(Some(text)),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(PortError::Unavailable(format!(
            "reading the {CADDYFILE}: {error}"
        ))),
    }
}

#[derive(Clone, Debug)]
pub struct CaddyClient {
    proxy_dir: PathBuf,
    transport: CaddyTransport,
}

impl CaddyClient {
    pub fn new(proxy_dir: PathBuf, transport: CaddyTransport) -> Self {
        CaddyClient {
            proxy_dir,
            transport,
        }
    }

    pub fn reload(&self) -> Result<()> {
        let config = self.config_path(&self.proxy_dir.join(CADDYFILE))?;
        self.caddy(&["reload", "--config", &config])
    }

    pub fn validate(&self, caddyfile: &Path) -> Result<()> {
        let config = self.config_path(caddyfile)?;
        self.caddy(&["validate", "--config", &config])
    }

    pub fn join_edge(&self) -> Result<()> {
        let CaddyTransport::Container { name, edge_network } = &self.transport else {
            return Ok(());
        };
        let inspected = self.docker(&["network", "inspect", edge_network])?;
        if !inspected.exit_ok {
            self.checked(self.docker(&["network", "create", edge_network])?)?;
        }
        let format = "{{range $name, $_ := .NetworkSettings.Networks}}{{$name}} {{end}}";
        let joined = self.checked(self.docker(&["inspect", "--format", format, name])?)?;
        if joined
            .split_whitespace()
            .any(|network| network == edge_network)
        {
            return Ok(());
        }
        self.checked(self.docker(&["network", "connect", edge_network, name])?)
            .map(drop)
    }

    fn caddy(&self, args: &[&str]) -> Result<()> {
        let output = match &self.transport {
            CaddyTransport::Host { binary } => {
                let binary = binary.to_string_lossy();
                process::output(&binary, args, &self.proxy_dir)?
            }
            CaddyTransport::Container { name, .. } => {
                let mut line = vec!["exec", name.as_str(), "caddy"];
                line.extend(args);
                self.docker(&line)?
            }
        };
        self.checked(output).map(drop)
    }

    fn docker(&self, args: &[&str]) -> Result<Output> {
        process::output("docker", args, &self.proxy_dir)
    }

    fn checked(&self, output: Output) -> Result<String> {
        if output.exit_ok {
            return Ok(output.stdout);
        }
        let combined = format!("{}{}", output.stdout, output.stderr);
        Err(classify(output.detail(), &combined))
    }

    fn config_path(&self, on_host: &Path) -> Result<String> {
        match &self.transport {
            CaddyTransport::Host { .. } => Ok(on_host.to_string_lossy().into_owned()),
            CaddyTransport::Container { .. } => {
                let inside = on_host.strip_prefix(&self.proxy_dir).map_err(|_| {
                    PortError::Failed(format!(
                        "{} is outside the proxy folder {}",
                        on_host.display(),
                        self.proxy_dir.display()
                    ))
                })?;
                let inside = Path::new(CONTAINER_CONFIG_DIR).join(inside);
                Ok(inside.to_string_lossy().into_owned())
            }
        }
    }
}
