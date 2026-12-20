use std::collections::BTreeSet;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use crate::compile::{Compiled, Manifest, RELEASE_FILE};
use crate::host::fs::{remove_dir_if_present, write_atomic};
use crate::model::{Log, Sha};
use crate::ports::{Builder, LogArchive, PortError, Releases, Result};
use crate::release::{CompileError, Target};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layout {
    root: PathBuf,
}

impl Layout {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Layout { root: root.into() }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn releases(&self) -> PathBuf {
        self.root.join("releases")
    }

    pub fn release(&self, sha: &Sha) -> PathBuf {
        self.releases().join(sha.as_str())
    }

    pub fn partial_release(&self, sha: &Sha) -> PathBuf {
        self.releases().join(format!(".{sha}.partial"))
    }

    pub fn source(&self, sha: &Sha) -> PathBuf {
        self.root.join("src").join(sha.as_str())
    }

    pub fn build_log(&self, sha: &Sha) -> PathBuf {
        self.root.join("builds").join(format!("{sha}.log"))
    }

    pub fn saved_logs(&self, sha: &Sha) -> PathBuf {
        self.root.join("logs").join(sha.as_str())
    }
}

pub trait Checkout {
    fn checkout(&self, sha: &Sha, into: &Path) -> Result<()>;
}

pub trait Compiler {
    fn compile(&self, target: Target, source: &Path) -> Result<Compiled>;
}

pub struct ReleaseStore {
    app: String,
    stage: String,
    layout: Layout,
    checkout: Box<dyn Checkout>,
    compiler: Box<dyn Compiler>,
    builders: Vec<Box<dyn Builder>>,
}

impl ReleaseStore {
    pub fn new(
        app: &str,
        stage: &str,
        layout: Layout,
        checkout: Box<dyn Checkout>,
        compiler: Box<dyn Compiler>,
        builders: Vec<Box<dyn Builder>>,
    ) -> Self {
        ReleaseStore {
            app: app.to_owned(),
            stage: stage.to_owned(),
            layout,
            checkout,
            compiler,
            builders,
        }
    }

    fn target(&self, sha: &Sha) -> Result<Target> {
        Target::new(&self.app, &self.stage, sha.clone()).map_err(refused)
    }

    fn assemble(&self, sha: &Sha, transcript: &mut String) -> Result<()> {
        let target = self.target(sha)?;
        let source = self.layout.source(sha);
        if !source.is_dir() {
            self.checkout.checkout(sha, &source)?;
        }
        let compiled = self.compiler.compile(target.clone(), &source)?;

        let partial = self.layout.partial_release(sha);
        io(
            "clearing an unfinished release",
            remove_dir_if_present(&partial),
        )?;
        for file in &compiled.files {
            let path = partial.join(&file.path);
            io("writing a release", write_atomic(&path, &file.contents))?;
        }
        for builder in &self.builders {
            builder.build(&target, &partial, transcript)?;
        }
        io(
            "finishing a release",
            fs::rename(&partial, self.layout.release(sha)),
        )
    }

    fn manifest(&self, sha: &Sha) -> Result<Option<Manifest>> {
        let file = self.layout.release(sha).join(RELEASE_FILE);
        let text = match fs::read_to_string(&file) {
            Ok(text) => text,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(io_error("reading a release", error)),
        };
        serde_json::from_str(&text).map(Some).map_err(|error| {
            PortError::Failed(format!(
                "the release {} is unreadable: {error}",
                file.display()
            ))
        })
    }
}

impl Releases for ReleaseStore {
    fn build(&self, sha: &Sha) -> Result<()> {
        let mut transcript = String::new();
        let assembled = self.assemble(sha, &mut transcript);
        if let Err(error) = &assembled {
            transcript.push_str(&format!("{error}\n"));
        }
        let logged = io(
            "writing the build log",
            write_atomic(&self.layout.build_log(sha), &transcript),
        );
        match (assembled, logged) {
            (Ok(()), logged) => logged,
            (Err(error), Ok(())) => Err(error),
            (Err(error), Err(not_logged)) => {
                Err(error.combine("and the build log was lost", not_logged))
            }
        }
    }

    fn built(&self) -> Result<BTreeSet<Sha>> {
        let entries = match fs::read_dir(self.layout.releases()) {
            Ok(entries) => entries,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(BTreeSet::new()),
            Err(error) => return Err(io_error("listing releases", error)),
        };
        let mut built = BTreeSet::new();
        for entry in entries {
            let name = io("listing releases", entry)?.file_name();
            let name = name.to_string_lossy();
            if !name.starts_with('.') {
                built.insert(Sha::new(name.into_owned()));
            }
        }
        Ok(built)
    }

    fn build_log(&self, sha: &Sha) -> Result<Vec<String>> {
        match fs::read_to_string(self.layout.build_log(sha)) {
            Ok(text) => Ok(text.lines().map(str::to_owned).collect()),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(Vec::new()),
            Err(error) => Err(io_error("reading the build log", error)),
        }
    }

    fn in_place_only(&self, shas: &BTreeSet<Sha>) -> Result<BTreeSet<Sha>> {
        let mut found = BTreeSet::new();
        for sha in shas {
            if self
                .manifest(sha)?
                .is_some_and(|manifest| manifest.in_place_only())
            {
                found.insert(sha.clone());
            }
        }
        Ok(found)
    }
}

#[derive(Clone, Debug)]
pub struct SavedLogs {
    layout: Layout,
}

impl SavedLogs {
    pub fn new(layout: Layout) -> Self {
        SavedLogs { layout }
    }
}

impl LogArchive for SavedLogs {
    fn save(&self, sha: &Sha, log: &Log) -> Result<()> {
        let file = self
            .layout
            .saved_logs(sha)
            .join(format!("{}.log", log.service));
        let mut text = log.lines.join("\n");
        text.push('\n');
        io("saving logs", write_atomic(&file, text))
    }

    fn saved(&self, sha: &Sha) -> Result<Vec<Log>> {
        let entries = match fs::read_dir(self.layout.saved_logs(sha)) {
            Ok(entries) => entries,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(io_error("reading saved logs", error)),
        };
        let mut logs = Vec::new();
        for entry in entries {
            let file = io("reading saved logs", entry)?.path();
            let is_log = file.extension().is_some_and(|extension| extension == "log");
            let service = file.file_stem().and_then(|stem| stem.to_str());
            let Some(service) = service.filter(|_| is_log) else {
                continue;
            };
            let text = io("reading saved logs", fs::read_to_string(&file))?;
            logs.push(Log {
                service: service.to_owned(),
                lines: text.lines().map(str::to_owned).collect(),
            });
        }
        logs.sort_by(|a, b| a.service.cmp(&b.service));
        Ok(logs)
    }
}

fn refused(error: CompileError) -> PortError {
    PortError::Failed(error.to_string())
}

fn io<T>(what: &str, result: std::io::Result<T>) -> Result<T> {
    result.map_err(|error| io_error(what, error))
}

fn io_error(what: &str, error: std::io::Error) -> PortError {
    PortError::Unavailable(format!("{what}: {error}"))
}
