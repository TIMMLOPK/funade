use std::fs;
use std::io::ErrorKind;
use std::path::Path;

use super::{CADDYFILE, CaddyClient, CaddyConfig, SNIPPETS};
use crate::host::fs::{copy_dir, remove_dir_if_present, swap_dir, write_atomic};
use crate::model::Sha;
use crate::ports::{Builder, PortError, Result, Router};
use crate::release::Target;

const MARKER: &str = "release";

pub struct Caddy {
    config: CaddyConfig,
    client: CaddyClient,
}

impl Caddy {
    pub fn new(config: CaddyConfig) -> Self {
        Caddy {
            client: config.client(),
            config,
        }
    }

    fn stage_next(&self, to: &Sha) -> Result<()> {
        let next = self.config.staging("next");
        io(
            "clearing the next proxy config",
            remove_dir_if_present(&next),
        )?;
        io("preparing the proxy config", fs::create_dir_all(&next))?;
        copy_proxy_files(&self.config.releases.join(to.as_str()), &next)?;
        io(
            "marking the proxy config",
            write_atomic(&next.join(MARKER), to.as_str()),
        )
    }
}

impl Router for Caddy {
    fn route(&self, to: &Sha) -> Result<()> {
        self.stage_next(to)?;
        self.client.join_edge()?;

        let (next, site, trash) = (
            self.config.staging("next"),
            self.config.site(),
            self.config.staging("previous"),
        );
        io(
            "preparing the proxy config",
            fs::create_dir_all(self.config.sites()),
        )?;
        let swap = io("swapping the proxy config", swap_dir(&next, &site, &trash))?;
        if let Err(reload_error) = self.client.reload() {
            return Err(match swap.undo(&next) {
                Ok(()) => reload_error,
                Err(undo_error) => reload_error.combine(
                    "and the previous proxy config could not be put back",
                    PortError::Unavailable(undo_error.to_string()),
                ),
            });
        }
        io("removing the previous proxy config", swap.finish())
    }

    fn routed(&self) -> Result<Option<Sha>> {
        match fs::read_to_string(self.config.site().join(MARKER)) {
            Ok(sha) => Ok(Some(Sha::new(sha.trim()))),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
            Err(error) => Err(PortError::Unavailable(format!(
                "reading which release takes traffic: {error}"
            ))),
        }
    }
}

pub struct CaddyValidator {
    config: CaddyConfig,
    client: CaddyClient,
}

impl CaddyValidator {
    pub fn new(config: CaddyConfig) -> Self {
        CaddyValidator {
            client: config.client(),
            config,
        }
    }
}

impl Builder for CaddyValidator {
    fn build(&self, _target: &Target, folder: &Path, transcript: &mut String) -> Result<()> {
        if !folder.join(CADDYFILE).is_file() {
            return Ok(());
        }
        let check = self.config.staging("check");
        io("clearing the proxy check", remove_dir_if_present(&check))?;
        copy_proxy_files(folder, &check)?;
        let validated = self.client.validate(&check.join(CADDYFILE));
        let cleared = io("clearing the proxy check", remove_dir_if_present(&check));
        match &validated {
            Ok(()) => transcript.push_str(&format!("{CADDYFILE} is valid\n")),
            Err(error) => transcript.push_str(&format!("{error}\n")),
        }
        validated.and(cleared)
    }
}

fn copy_proxy_files(release: &Path, into: &Path) -> Result<()> {
    io("preparing the proxy config", fs::create_dir_all(into))?;
    let caddyfile = release.join(CADDYFILE);
    if caddyfile.is_file() {
        io(
            "copying the Caddyfile",
            fs::copy(&caddyfile, into.join(CADDYFILE)),
        )?;
    }
    let snippets = release.join(SNIPPETS);
    if snippets.is_dir() {
        io(
            "copying the proxy snippets",
            copy_dir(&snippets, &into.join(SNIPPETS)),
        )?;
    }
    Ok(())
}

fn io<T>(what: &str, result: std::io::Result<T>) -> Result<T> {
    result.map_err(|error| PortError::Unavailable(format!("{what}: {error}")))
}
