//! What a stage wants, read from real git repositories.

mod command;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use command::sh;
use funade::host::{self, Proxy, Stage};
use funade::model::Sha;

static COUNTER: AtomicU32 = AtomicU32::new(0);

/// A fresh folder for one test.
fn folder() -> PathBuf {
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let name = format!("git-{}-{n}", std::process::id());
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// A repository with one commit on `main`.
fn repository(dir: &Path) -> Sha {
    fs::create_dir_all(dir).unwrap();
    sh(dir, "git", &["init", "-q", "-b", "main"]);
    sh(dir, "git", &["config", "user.name", "funade test"]);
    sh(dir, "git", &["config", "user.email", "test@funade.invalid"]);
    commit(dir, "first")
}

fn commit(dir: &Path, message: &str) -> Sha {
    sh(
        dir,
        "git",
        &["commit", "-q", "--allow-empty", "-m", message],
    );
    Sha::new(sh(dir, "git", &["rev-parse", "HEAD"]))
}

fn stage(dir: &Path, repo: PathBuf, remote: Option<&str>) -> Stage {
    Stage {
        app: "shop".into(),
        stage: "prod".into(),
        root: dir.join("root"),
        repo,
        branch: "main".into(),
        remote: remote.map(str::to_owned),
        proxy: Proxy {
            dir: dir.join("proxy"),
            container: "unused".into(),
        },
    }
}

#[test]
fn stage_wants_the_head_of_its_branch_as_soon_as_it_is_pushed() {
    let dir = folder();
    let first = repository(&dir.join("repo"));
    let stage = stage(&dir, dir.join("repo"), None);

    assert_eq!(host::want(&stage).unwrap().sha, first);
    let second = commit(&stage.repo, "second");
    // No fetch is needed: the commits are already in the repository.
    host::fetch(&stage).unwrap();
    assert_eq!(host::want(&stage).unwrap().sha, second);
}

#[test]
fn fetching_follows_a_remote_without_touching_the_repositorys_branches() {
    let dir = folder();
    let origin = dir.join("origin");
    let first = repository(&origin);
    // A bare clone does not follow its origin's branches by itself.
    let server = dir.join("server.git");
    sh(
        &dir,
        "git",
        &["clone", "-q", "--bare", "origin", "server.git"],
    );
    let stage = stage(&dir, server.clone(), Some("origin"));

    // Nothing is known until the first fetch, and the error says why.
    let error = host::want(&stage).unwrap_err().to_string();
    assert!(
        error.contains("has not been fetched from `origin`"),
        "{error}"
    );
    host::fetch(&stage).unwrap();
    assert_eq!(host::want(&stage).unwrap().sha, first);

    let second = commit(&origin, "second");
    assert_eq!(host::want(&stage).unwrap().sha, first);
    host::fetch(&stage).unwrap();
    assert_eq!(host::want(&stage).unwrap().sha, second);
    assert_eq!(sh(&server, "git", &["rev-parse", "main"]), first.as_str());
}

#[test]
fn unreachable_remote_is_unavailable_and_the_last_head_still_stands() {
    let dir = folder();
    let origin = dir.join("origin");
    let first = repository(&origin);
    sh(
        &dir,
        "git",
        &["clone", "-q", "--bare", "origin", "server.git"],
    );
    let stage = stage(&dir, dir.join("server.git"), Some("origin"));
    host::fetch(&stage).unwrap();

    fs::remove_dir_all(&origin).unwrap();
    let error = host::fetch(&stage).unwrap_err();
    assert!(matches!(error, funade::ports::PortError::Unavailable(_)));
    assert_eq!(host::want(&stage).unwrap().sha, first);
}

#[test]
fn pin_holds_until_the_branch_head_moves() {
    let dir = folder();
    let first = repository(&dir.join("repo"));
    let stage = stage(&dir, dir.join("repo"), None);
    let second = commit(&stage.repo, "second");

    host::pin(&stage, &first, &second).unwrap();
    let want = host::want(&stage).unwrap();
    assert_eq!((want.sha, want.head, want.pinned), (first, second, true));

    let third = commit(&stage.repo, "third");
    let want = host::want(&stage).unwrap();
    assert_eq!((want.sha, want.pinned), (third, false));
}

#[test]
fn stage_is_held_by_one_holder_at_a_time() {
    let dir = folder();
    repository(&dir.join("repo"));
    let stage = stage(&dir, dir.join("repo"), None);

    let held = host::lock(&stage).unwrap();
    let waiting = {
        let stage = stage.clone();
        std::thread::spawn(move || host::lock(&stage).map(drop).is_ok())
    };
    std::thread::sleep(std::time::Duration::from_millis(200));
    assert!(!waiting.is_finished(), "a second holder got in");
    drop(held);
    assert!(waiting.join().unwrap());
}
