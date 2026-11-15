//! Compile a release folder from files on disk.
//!
//!     docker compose -p shop-prod config --no-interpolate --format json > config.json
//!     cargo run --example compile -- shop prod <sha> config.json out/ [Caddyfile]

use std::{env, fs, path::Path};

use funade::compile::{Source, compile};
use funade::model::Sha;
use funade::release::Target;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = env::args().skip(1).collect();
    let [app, stage, sha, config, out, rest @ ..] = args.as_slice() else {
        return Err("usage: compile <app> <stage> <sha> <config.json> <out> [Caddyfile]".into());
    };
    let compose = serde_json::from_str(&fs::read_to_string(config)?)?;
    let caddyfile = rest.first().map(fs::read_to_string).transpose()?;
    let source = Source {
        compose: &compose,
        caddyfile: caddyfile.as_deref(),
    };
    let target = Target::new(app, stage, Sha::new(sha.as_str()))?;
    for file in compile(target, &source)?.files {
        let path = Path::new(out).join(&file.path);
        fs::create_dir_all(path.parent().expect("a file has a folder"))?;
        fs::write(&path, file.contents)?;
        println!("{}", path.display());
    }
    Ok(())
}
