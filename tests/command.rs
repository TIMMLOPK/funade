#![allow(dead_code)]

use std::path::Path;
use std::process::Command;

/// Run a command that has to work, and return what it printed.
pub fn sh(dir: &Path, program: &str, args: &[&str]) -> String {
    let output = Command::new(program)
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap_or_else(|e| panic!("`{program}` could not run: {e}"));
    assert!(
        output.status.success(),
        "`{program} {}` failed:\n{}",
        args.join(" "),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

/// Run a command whose failure does not matter.
pub fn attempt(program: &str, args: &[&str]) {
    let _ = Command::new(program).args(args).output();
}
