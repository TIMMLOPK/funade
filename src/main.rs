use std::path::Path;
use std::process::ExitCode;

use clap::Parser;

use funade::add::{self, Request, Terminal};
use funade::cli::{Cli, Command};
use funade::command::{self, Output};
use funade::config::{Config, current_branch};
use funade::contract::Failure;
use funade::daemon;
use funade::init::{self, Setup};
use funade::release::validate_name;
use funade::remote;
use funade::scenario;
use funade::servers;
use funade::text;

fn main() -> ExitCode {
    let cli = Cli::parse();
    let output = run(&cli).unwrap_or_else(Output::from);
    if cli.json {
        println!("{}", output.json);
    } else {
        println!("{}", text::render(&cli.command, &output.json));
    }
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
    if let Command::Init { app, .. } = &cli.command {
        validate_name("app", app)?;
        if let Some(stage) = &cli.stage {
            validate_name("stage", stage)?;
        }
    }
    let here = Path::new(".");
    if let Command::Add {
        item,
        domain,
        service,
        folder,
        yes,
        dry_run,
    } = &cli.command
    {
        if cli.server.is_some() || cli.stage.is_some() {
            return Err(Failure::refused(
                "`add` writes files into this repository on your machine; leave out --server and --stage",
            ));
        }
        let request = Request {
            item: item.clone(),
            domain: domain.clone(),
            service: service.clone(),
            folder: folder.clone(),
            yes: *yes,
            dry_run: *dry_run,
        };
        let mut terminal = Terminal {
            interactive: remote::interactive(),
        };
        return Ok(add::run_in(&request, here, &mut terminal));
    }
    if matches!(cli.command, Command::Servers) {
        return Ok(servers::run(cli, here, !cli.json));
    }
    let interactive = remote::interactive();
    match remote::resolve_target(cli, here, interactive) {
        Ok(Some(target)) => return Ok(remote::forward(cli, &target, here, interactive)),
        Ok(None) => {}
        Err(output) => return Ok(output),
    }
    if let Command::Init { app, branch, repo } = &cli.command {
        let setup = Setup::new(app, cli.stage.as_deref(), branch, repo.as_deref());
        return Ok(init::run_on(&setup, &init::Server)?.into());
    }
    let config = Config::load()?;
    if matches!(cli.command, Command::Daemon) {
        let named: Vec<&str> = match &cli.stage {
            Some(stage) => vec![stage],
            None => config.stages.keys().map(String::as_str).collect(),
        };
        let stages: Result<Vec<_>, _> = named
            .into_iter()
            .map(|name| config.stage(Some(name), None))
            .collect();
        daemon::run(&stages?, config.policy(), config.fetch_every());
        return Err(Failure::refused("the daemon stopped"));
    }
    let branch = cli.caller_branch.clone().or_else(|| current_branch(here));
    let stage = config.stage(cli.stage.as_deref(), branch.as_deref())?;
    Ok(command::run(&cli.command, &stage, config.policy()))
}
