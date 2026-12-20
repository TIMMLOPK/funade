use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};

use crate::ports::{PortError, Result};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Output {
    pub line: String,
    pub stdout: String,
    pub stderr: String,
    pub exit_ok: bool,
}

impl Output {
    pub fn detail(&self) -> String {
        failure_detail(&self.line, &self.stderr)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Transcript {
    pub line: String,
    pub text: String,
    pub exit_ok: bool,
}

impl Transcript {
    pub fn detail(&self) -> String {
        failure_detail(&self.line, &self.text)
    }
}

pub fn command_line(program: &str, args: &[&str]) -> String {
    format!("{program} {}", args.join(" "))
}

pub fn output(program: &str, args: &[&str], dir: &Path) -> Result<Output> {
    let line = command_line(program, args);
    let ran = Command::new(program)
        .args(args)
        .current_dir(dir)
        .stdin(Stdio::null())
        .output()
        .map_err(|error| could_not_run(&line, &error))?;
    Ok(Output {
        stdout: String::from_utf8_lossy(&ran.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&ran.stderr).into_owned(),
        exit_ok: ran.status.success(),
        line,
    })
}

pub fn transcript(program: &str, args: &[&str], dir: &Path) -> Result<Transcript> {
    let line = command_line(program, args);
    let could_not = |error: std::io::Error| could_not_run(&line, &error);
    let (mut reader, writer) = std::io::pipe().map_err(could_not)?;
    let mut child = {
        let mut command = Command::new(program);
        command.args(args).current_dir(dir).stdin(Stdio::null());
        command.stdout(writer.try_clone().map_err(could_not)?);
        command.stderr(writer);
        command.spawn().map_err(could_not)?
    };
    let mut printed = Vec::new();
    reader.read_to_end(&mut printed).map_err(could_not)?;
    let status = child.wait().map_err(could_not)?;
    Ok(Transcript {
        text: String::from_utf8_lossy(&printed).into_owned(),
        exit_ok: status.success(),
        line,
    })
}

pub fn failure_detail(line: &str, printed: &str) -> String {
    let tail: Vec<&str> = printed.lines().rev().take(12).collect();
    let tail: Vec<&str> = tail.into_iter().rev().collect();
    format!("`{line}` failed:\n{}", tail.join("\n"))
}

fn could_not_run(line: &str, error: &std::io::Error) -> PortError {
    PortError::Unavailable(format!("`{line}` could not run: {error}"))
}
