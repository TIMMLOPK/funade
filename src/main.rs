use std::path::Path;
use std::process::ExitCode;

use clap::Parser;

use funade::cli::Cli;
use funade::command::{self, Output};
use funade::config::Config;

fn main() -> ExitCode {
    let cli = Cli::parse();
    let stage =
        Config::load().and_then(|config| config.stage(cli.stage.as_deref(), Path::new(".")));
    let output = match stage {
        Ok(stage) => command::run(&cli.command, &stage),
        Err(failure) => Output::from(failure),
    };
    println!("{:#}", output.json);
    if output.ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
