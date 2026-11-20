//! The command surface. Small on purpose: every command here is a promise.

use clap::{Parser, Subcommand};

#[derive(Debug, Parser)]
#[command(name = "funade", version, about)]
pub struct Cli {
    /// The stage to act on. Defaults to the stage of the current branch.
    #[arg(long, global = true)]
    pub stage: Option<String>,

    #[command(subcommand)]
    pub command: Command,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// What is live, whether it is healthy, and what the engine will do next.
    Status,
    /// The exact changes a deploy would make.
    Plan,
    /// Deploy and wait for the result of the health check.
    Deploy,
    /// Recent logs of the live release.
    Logs {
        /// One service of the app. All services when left out.
        service: Option<String>,
        /// Only lines that look like errors.
        #[arg(long)]
        errors: bool,
        /// The build output instead of the app's output.
        #[arg(long)]
        build: bool,
        /// Logs of this release instead of the live one.
        #[arg(long, value_name = "SHA")]
        release: Option<String>,
    },
    /// Keep every stage on what git wants, for as long as the server is up.
    Daemon,
    /// Go back to an earlier release that passed.
    Rollback {
        /// The release to return to. The previous one when left out.
        #[arg(value_name = "SHA")]
        to: Option<String>,
    },
}

/// Parse a command as it would be typed in a shell, program name included.
pub fn parse(line: &str) -> Result<Cli, clap::Error> {
    Cli::try_parse_from(line.split_whitespace())
}
