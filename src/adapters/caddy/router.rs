//! Caddy as the engine's router.
//!
//! The proxy's config folder holds one folder per stage, and that folder is
//! a copy of the live release's Caddy files:
//!
//! ```text
//! <proxy>/Caddyfile                  yours; it has `import sites/*/Caddyfile`
//! <proxy>/sites/<app>-<stage>/       the live release's Caddyfile and snippets
//! <proxy>/sites/<app>-<stage>/release   the commit they came from
//! ```
//!
//! Sending traffic to a release is swapping that folder and reloading Caddy.
//! Caddy keeps its old config when it cannot load the new one, and so does
//! the folder.

use std::fs;
use std::path::{Path, PathBuf};

use super::{CADDYFILE, SNIPPETS};
use crate::adapters::docker;
use crate::host::{Stage, io, path, run};
use crate::model::Sha;
use crate::ports::{PortError, Result, Router};

/// The file that says which release a site folder was copied from.
const MARKER: &str = "release";

pub struct Caddy {
    stage: Stage,
}

impl Caddy {
    pub fn new(stage: Stage) -> Self {
        Caddy { stage }
    }

    fn name(&self) -> String {
        format!("{}-{}", self.stage.app, self.stage.stage)
    }

    fn site(&self) -> PathBuf {
        self.stage.proxy.dir.join("sites").join(self.name())
    }

    /// Where the next and the previous site folder wait during a swap. Kept
    /// out of `sites/`, which the proxy's Caddyfile imports wholesale.
    fn waiting(&self, kind: &str) -> PathBuf {
        let name = format!("{}.{kind}", self.name());
        self.stage.proxy.dir.join("swap").join(name)
    }

    fn docker(&self, args: &[&str]) -> Result<String> {
        run("docker", args, &self.stage.proxy.dir)
    }

    /// The proxy can only reach containers on a network it has joined.
    fn join(&self, network: &str) -> Result<()> {
        let container = &self.stage.proxy.container;
        let format = "{{range $name, $_ := .NetworkSettings.Networks}}{{$name}} {{end}}";
        let joined = self.docker(&["inspect", "--format", format, container])?;
        if joined.split_whitespace().any(|name| name == network) {
            return Ok(());
        }
        self.docker(&["network", "connect", network, container])
            .map(drop)
    }

    fn reload(&self) -> Result<()> {
        let container = &self.stage.proxy.container;
        let config = format!("/etc/caddy/{CADDYFILE}");
        self.docker(&["exec", container, "caddy", "reload", "--config", &config])
            .map(drop)
    }
}

impl Router for Caddy {
    fn route(&self, to: &Sha) -> Result<()> {
        let release = self.stage.release(to);
        let target = self
            .stage
            .target(to)
            .map_err(|e| PortError::Failed(e.to_string()))?;
        let (site, next, previous) = (self.site(), self.waiting("next"), self.waiting("previous"));

        let _ = fs::remove_dir_all(&next);
        let _ = fs::remove_dir_all(&previous);
        io("preparing the proxy config", fs::create_dir_all(&next))?;
        io(
            "preparing the proxy config",
            fs::create_dir_all(site.parent().expect("a site has a parent")),
        )?;
        copy(&release.join(CADDYFILE), &next.join(CADDYFILE))?;
        copy_folder(&release.join(SNIPPETS), &next.join(SNIPPETS))?;
        io(
            "preparing the proxy config",
            fs::write(next.join(MARKER), to.as_str()),
        )?;

        self.join(&docker::network(&target))?;

        let had_site = site.is_dir();
        if had_site {
            io("swapping the proxy config", fs::rename(&site, &previous))?;
        }
        io("swapping the proxy config", fs::rename(&next, &site))?;
        if let Err(error) = self.reload() {
            // Caddy is still serving its old config. Put the folder back so
            // the two agree.
            let _ = fs::remove_dir_all(&site);
            if had_site {
                io("restoring the proxy config", fs::rename(&previous, &site))?;
            }
            return Err(error);
        }
        let _ = fs::remove_dir_all(&previous);
        Ok(())
    }

    fn routed(&self) -> Result<Option<Sha>> {
        match fs::read_to_string(self.site().join(MARKER)) {
            Ok(sha) => Ok(Some(Sha::new(sha.trim()))),
            Err(_) => Ok(None),
        }
    }
}

fn copy(from: &Path, to: &Path) -> Result<()> {
    io(&format!("copying {}", path(from)), fs::copy(from, to)).map(drop)
}

fn copy_folder(from: &Path, to: &Path) -> Result<()> {
    io("preparing the proxy config", fs::create_dir_all(to))?;
    let entries = io(&format!("reading {}", path(from)), fs::read_dir(from))?;
    for entry in entries {
        let file = io("reading a snippet", entry)?.path();
        if let Some(name) = file.file_name().filter(|_| file.is_file()) {
            copy(&file, &to.join(name))?;
        }
    }
    Ok(())
}
