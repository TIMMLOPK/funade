use std::path::Path;
use std::process::ExitCode;

use clap::Parser;

use funade::cli::{Cli, Command};
use funade::command::{self, Output};
use funade::config::Config;
use funade::contract::Failure;
use funade::daemon;
use funade::init::{self, Setup};
use funade::scenario;

fn main() -> ExitCode {
    let cli = Cli::parse();
    let output = run(&cli).unwrap_or_else(Output::from);
    println!("{}", output.json);
    if output.ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

fn run(cli: &Cli) -> Result<Output, Failure> {
    if let Some(world) = std::env::var_os(scenario::VARIABLE) {
        let line: Vec<String> = std::env::args().skip(1).collect();
        return Ok(scenario::run(
            Path::new(&world),
            &cli.command,
            line.join(" "),
        ));
    }
    if let Command::Init { app, branch, repo } = &cli.command {
        let setup = Setup::new(app, cli.stage.as_deref(), branch, repo.as_deref());
        return Ok(init::run_on(&setup, &init::Server)?.into());
    }
    let config = Config::load()?;
    let here = Path::new(".");
    if matches!(cli.command, Command::Daemon) {
        let named: Vec<&str> = match &cli.stage {
            Some(stage) => vec![stage],
            None => config.stages.keys().map(String::as_str).collect(),
        };
        let stages: Result<Vec<_>, _> = named
            .into_iter()
            .map(|name| config.stage(Some(name), here))
            .collect();
        daemon::run(&stages?, config.policy(), config.fetch_every());
        return Err(Failure::refused("the daemon stopped"));
    }
    let stage = config.stage(cli.stage.as_deref(), here)?;
    Ok(command::run(&cli.command, &stage, config.policy()))
}
