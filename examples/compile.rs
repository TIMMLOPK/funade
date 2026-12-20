use std::{env, fs, path::Path};

use funade::adapters::caddy::CaddyCompiler;
use funade::adapters::docker::DockerCompiler;
use funade::compile::compile;
use funade::host::EDGE_NETWORK;
use funade::model::Sha;
use funade::release::Target;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = env::args().skip(1).collect();
    let [app, stage, sha, config, out, rest @ ..] = args.as_slice() else {
        return Err("usage: compile <app> <stage> <sha> <config.json> <out> [Caddyfile]".into());
    };
    let compose = serde_json::from_str(&fs::read_to_string(config)?)?;
    let caddyfile = rest.first().map(fs::read_to_string).transpose()?;
    let target = Target::new(app, stage, Sha::new(sha.as_str()))?;
    let runtime = DockerCompiler::new(EDGE_NETWORK);
    let compiled = compile(target, &runtime, &compose, &CaddyCompiler, &caddyfile)?;
    for file in compiled.files {
        let path = Path::new(out).join(&file.path);
        fs::create_dir_all(path.parent().expect("a file has a folder"))?;
        fs::write(&path, file.contents)?;
        println!("{}", path.display());
    }
    Ok(())
}
