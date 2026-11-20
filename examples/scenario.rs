//! Set up an agent scenario, or score one an agent has finished.
//!
//!     cargo run --example scenario -- new broken-release /tmp/run1
//!     cargo run --example scenario -- score /tmp/run1/world.json answer.txt
//!
//! `new` prints the task to give the agent, the repository to start it in
//! and the value of `FUNADE_WORLD` that makes `funade` talk to the scenario.
//! `score` takes the file holding what the agent said when it finished.

use std::path::Path;
use std::{env, fs};

use funade::contract::Failure;
use funade::scenario::{NAMES, Scenario, VARIABLE, task};
use serde_json::{Value, json};

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let printed = match args.as_slice() {
        ["new", name, dir] => new(name, Path::new(dir)),
        ["score", world, rest @ ..] => score(Path::new(world), rest.first().copied()),
        _ => Err(Failure::refused(format!(
            "usage: scenario new <name> <dir> | scenario score <world.json> [answer.txt]; \
             the scenarios are: {}",
            NAMES.join(", ")
        ))),
    };
    match printed {
        Ok(value) => println!("{value:#}"),
        Err(failure) => {
            eprintln!("{}", failure.detail);
            std::process::exit(1);
        }
    }
}

fn new(name: &str, dir: &Path) -> Result<Value, Failure> {
    let world = Scenario::create(name, dir)?;
    Ok(json!({
        "scenario": name,
        "task": task(name),
        "repo": dir.join("repo"),
        "env": {VARIABLE: world},
    }))
}

fn score(world: &Path, answer: Option<&str>) -> Result<Value, Failure> {
    let answer = answer.map(fs::read_to_string).transpose();
    let answer = answer.map_err(|e| Failure::refused(format!("the answer cannot be read: {e}")))?;
    let score = Scenario::load(world)?.score(world, &answer.unwrap_or_default())?;
    Ok(serde_json::to_value(score).expect("a score serialises"))
}
