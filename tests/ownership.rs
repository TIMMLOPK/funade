use std::path::Path;
use std::process::Command;

#[test]
fn funade_reads_a_repo_that_another_user_owns() {
    let repo = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("owned-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&repo);
    let git = |args: &[&str]| {
        Command::new("git")
            .args(args)
            .current_dir(&repo)
            .env("GIT_CEILING_DIRECTORIES", env!("CARGO_TARGET_TMPDIR"))
            .output()
            .unwrap()
    };
    std::fs::create_dir_all(&repo).unwrap();
    assert!(git(&["init", "-q", "--bare"]).status.success());

    unsafe { std::env::set_var("GIT_TEST_ASSUME_DIFFERENT_OWNER", "1") };
    let plain = git(&["rev-parse", "--git-dir"]);
    assert!(!plain.status.success());
    assert!(String::from_utf8_lossy(&plain.stderr).contains("dubious ownership"));
    funade::host::git(&repo, &["rev-parse", "--git-dir"]).unwrap();
}
