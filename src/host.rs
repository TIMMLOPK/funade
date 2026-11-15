//! The server itself: where a stage keeps its files, how commands are run,
//! the clock, and the verdicts on disk.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::Rc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::adapters::caddy::Caddy;
use crate::adapters::docker::Docker;
use crate::model::{Sha, Time, Verdict};
use crate::ports::{Clock, Ledger, PortError, Ports, Result};
use crate::release::{CompileError, Target};

/// One stage of one app on this server, and where its files live.
///
/// ```text
/// <root>/src/<sha>/        the repository at that commit
/// <root>/releases/<sha>/   the compiled release folder
/// <root>/verdicts/<sha>    one verdict per release
/// <root>/env               variables for the Compose file, when present
/// ```
#[derive(Clone, Debug)]
pub struct Stage {
    pub app: String,
    pub stage: String,
    pub root: PathBuf,
    /// A git repository on this server that has the commits to deploy.
    pub repo: PathBuf,
    pub proxy: Proxy,
}

/// The Caddy that fronts every stage on this server. It runs in a container
/// with `dir` mounted as its config folder.
#[derive(Clone, Debug)]
pub struct Proxy {
    pub dir: PathBuf,
    pub container: String,
}

impl Stage {
    pub fn target(&self, sha: &Sha) -> std::result::Result<Target, CompileError> {
        Target::new(&self.app, &self.stage, sha.clone())
    }

    pub fn releases(&self) -> PathBuf {
        self.root.join("releases")
    }

    pub fn release(&self, sha: &Sha) -> PathBuf {
        self.releases().join(sha.as_str())
    }

    pub fn source(&self, sha: &Sha) -> PathBuf {
        self.root.join("src").join(sha.as_str())
    }

    /// Variables for `${NAME}` in the Compose file, when the stage has any.
    pub fn env_file(&self) -> Option<PathBuf> {
        Some(self.root.join("env")).filter(|path| path.is_file())
    }
}

/// The real server: Docker, Caddy, verdict files and the system clock.
pub fn ports(stage: Stage) -> Result<Ports> {
    let docker = Rc::new(Docker::new(stage.clone())?);
    Ok(Ports {
        runtime: Box::new(docker.clone()),
        probe: Box::new(docker),
        router: Box::new(Caddy::new(stage.clone())),
        ledger: Box::new(Verdicts::new(&stage)),
        clock: Box::new(SystemClock),
    })
}

/// Run a command to the end and return what it printed.
///
/// A command that ran and failed is the caller's problem to interpret. A
/// command that could not reach Docker is `Unavailable`.
pub fn run(program: &str, args: &[&str], dir: &Path) -> Result<String> {
    let line = || format!("{program} {}", args.join(" "));
    let output = Command::new(program)
        .args(args)
        .current_dir(dir)
        .output()
        .map_err(|e| PortError::Unavailable(format!("`{}` could not run: {e}", line())))?;
    if output.status.success() {
        return Ok(String::from_utf8_lossy(&output.stdout).into_owned());
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    let tail: Vec<&str> = stderr.lines().rev().take(12).collect();
    let tail: Vec<&str> = tail.into_iter().rev().collect();
    let detail = format!("`{}` failed:\n{}", line(), tail.join("\n"));
    if stderr.contains("Cannot connect to the Docker daemon") {
        Err(PortError::Unavailable(detail))
    } else {
        Err(PortError::Failed(detail))
    }
}

/// A file-system step failing is the server's fault, never a release's.
pub fn io<T>(what: &str, result: std::io::Result<T>) -> Result<T> {
    result.map_err(|e| PortError::Unavailable(format!("{what}: {e}")))
}

/// Unpack the repository at one commit into `into`.
pub fn checkout(repo: &Path, sha: &Sha, into: &Path) -> Result<()> {
    let parent = into.parent().expect("a checkout has a parent folder");
    io("creating the checkout folder", fs::create_dir_all(parent))?;
    let partial = parent.join(format!(".{sha}.partial"));
    let archive = parent.join(format!(".{sha}.tar"));
    let _ = fs::remove_dir_all(&partial);
    io("creating the checkout folder", fs::create_dir_all(&partial))?;

    let (archive_path, partial_path) = (path(&archive), path(&partial));
    let unpacked = run(
        "git",
        &["archive", "--format=tar", "-o", &archive_path, sha.as_str()],
        repo,
    )
    .and_then(|_| run("tar", &["-xf", &archive_path, "-C", &partial_path], parent));
    let _ = fs::remove_file(&archive);
    unpacked?;
    io("finishing the checkout", fs::rename(&partial, into))
}

pub fn path(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

pub fn now() -> Time {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    Time(since.map(|d| d.as_secs()).unwrap_or(0))
}

/// Seconds since the epoch for a timestamp like `2026-11-15T09:13:11.0698Z`,
/// which is how Docker prints them. `None` for anything else, including
/// Docker's zero time for a container that never started.
pub fn parse_time(stamp: &str) -> Option<Time> {
    let number = |range: std::ops::Range<usize>| stamp.get(range)?.parse::<i64>().ok();
    let (year, month, day) = (number(0..4)?, number(5..7)?, number(8..10)?);
    let (hour, minute, second) = (number(11..13)?, number(14..16)?, number(17..19)?);
    if year < 1970 || !stamp.ends_with('Z') {
        return None;
    }
    // Days from the civil date, after Howard Hinnant's algorithm.
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let year_of_era = y.rem_euclid(400);
    let shifted_month = (month + 9) % 12;
    let day_of_year = (153 * shifted_month + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    let days = era * 146_097 + day_of_era - 719_468;
    u64::try_from(days * 86_400 + hour * 3_600 + minute * 60 + second)
        .ok()
        .map(Time)
}

pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> Time {
        now()
    }

    fn sleep(&self, d: Duration) {
        std::thread::sleep(d);
    }
}

/// Verdicts as one small file per release. Together they are the deploy
/// history, and the only thing the engine remembers.
pub struct Verdicts {
    dir: PathBuf,
}

#[derive(Serialize, Deserialize)]
struct Record {
    verdict: Verdict,
    at: Time,
}

impl Verdicts {
    pub fn new(stage: &Stage) -> Self {
        Verdicts {
            dir: stage.root.join("verdicts"),
        }
    }
}

impl Ledger for Verdicts {
    fn verdicts(&self) -> Result<BTreeMap<Sha, Verdict>> {
        let Ok(entries) = fs::read_dir(&self.dir) else {
            return Ok(BTreeMap::new());
        };
        let mut verdicts = BTreeMap::new();
        for entry in entries {
            let file = io("listing verdicts", entry)?.path();
            let Some(name) = file.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if name.starts_with('.') {
                continue;
            }
            let text = io("reading a verdict", fs::read_to_string(&file))?;
            let record: Record = serde_json::from_str(&text).map_err(|e| {
                PortError::Unavailable(format!("the verdict {} is unreadable: {e}", file.display()))
            })?;
            verdicts.insert(Sha::new(name), record.verdict);
        }
        Ok(verdicts)
    }

    fn record(&self, sha: &Sha, verdict: Verdict) -> Result<()> {
        io(
            "creating the verdicts folder",
            fs::create_dir_all(&self.dir),
        )?;
        let record = Record { verdict, at: now() };
        let text = serde_json::to_string(&record).expect("a verdict serialises");
        // Written beside the target and renamed, so a crash never leaves half a verdict.
        let partial = self.dir.join(format!(".{sha}"));
        io("writing a verdict", fs::write(&partial, text))?;
        io(
            "writing a verdict",
            fs::rename(&partial, self.dir.join(sha.as_str())),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn docker_timestamps_parse_to_epoch_seconds() {
        assert_eq!(parse_time("1970-01-01T00:00:00Z"), Some(Time(0)));
        assert_eq!(
            parse_time("2026-11-15T09:13:11.069823011Z"),
            Some(Time(1_794_733_991))
        );
        assert_eq!(
            parse_time("2024-02-29T12:00:00Z"),
            Some(Time(1_709_208_000))
        );
        assert_eq!(parse_time("0001-01-01T00:00:00Z"), None);
        assert_eq!(parse_time("soon"), None);
    }
}
