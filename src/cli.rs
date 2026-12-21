use clap::{Parser, Subcommand};

#[derive(Debug, Parser)]
#[command(name = "funade", version, about)]
pub struct Cli {
    #[arg(
        long,
        global = true,
        help = "The stage to act on. Defaults to the stage of the current branch"
    )]
    pub stage: Option<String>,

    #[arg(
        long,
        global = true,
        value_name = "USER@HOST",
        help = "The server to act on over SSH. Defaults to FUNADE_SERVER, then this machine when it is a Funade server, then the server remembered for this repository"
    )]
    pub server: Option<String>,

    #[arg(
        long,
        global = true,
        env = "FUNADE_JSON",
        action = clap::ArgAction::SetTrue,
        value_parser = clap::builder::BoolishValueParser::new(),
        help = "Print the reply as one JSON object instead of sentences, for scripts and agents"
    )]
    pub json: bool,

    #[arg(long, global = true, hide = true, value_name = "BRANCH")]
    pub caller_branch: Option<String>,

    #[command(subcommand)]
    pub command: Command,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    #[command(
        about = "Set up this server for an app: its git repository, the proxy and the daemon. Run as root; safe to run again"
    )]
    Init {
        #[arg(help = "The app's name: lowercase letters, digits and dashes")]
        app: String,
        #[arg(help = "The branch the stage deploys", long, default_value = "main")]
        branch: String,
        #[arg(
            help = "Where the app's git repository lives. Defaults to /srv/git/<app>.git",
            long,
            value_name = "PATH"
        )]
        repo: Option<std::path::PathBuf>,
    },
    #[command(about = "What is live, whether it is healthy, and what the engine will do next")]
    Status,
    #[command(about = "The exact changes a deploy would make")]
    Plan,
    #[command(about = "Deploy and wait for the result of the health check")]
    Deploy,
    #[command(about = "Recent logs of the live release")]
    Logs {
        #[arg(help = "One service of the app. All services when left out")]
        service: Option<String>,
        #[arg(help = "Only lines that look like errors", long)]
        errors: bool,
        #[arg(help = "The build output instead of the app's output", long)]
        build: bool,
        #[arg(
            help = "Logs of this release instead of the live one",
            long,
            value_name = "SHA"
        )]
        release: Option<String>,
    },
    #[command(
        about = "The server of each stage of this repository, how ssh reaches it, and whether logging in works"
    )]
    Servers,
    #[command(
        about = "Copy the files of a registry item into this repository: a built-in stack, `proxy` for a Caddyfile, a URL, a path to an item's JSON, or @namespace/name. Nothing from the item runs, and no file is overwritten"
    )]
    Add {
        #[arg(
            help = "static, node, python, go, rust, worker, proxy, https://…/item.json, ./item.json or @namespace/name"
        )]
        item: String,
        #[arg(
            long,
            help = "With `proxy`: the domain that serves the app, or :80 for plain HTTP"
        )]
        domain: Option<String>,
        #[arg(
            long,
            help = "With `proxy`: the Compose service to route. Found from compose.yaml when left out"
        )]
        service: Option<String>,
        #[arg(
            long = "dir",
            value_name = "FOLDER",
            help = "Put the item's files in this folder of the repository, for an app in a subfolder. Compose files stay at the root and build from the folder"
        )]
        folder: Option<String>,
        #[arg(
            long,
            help = "Write an item that is not built in without asking; only once a person has read it"
        )]
        yes: bool,
        #[arg(
            long,
            help = "Write nothing; show every file, its content and any flagged setting"
        )]
        dry_run: bool,
    },
    #[command(about = "Keep every stage on what git wants, for as long as the server is up")]
    Daemon,
    #[command(about = "Go back to an earlier release that passed")]
    Rollback {
        #[arg(
            help = "The release to return to. The previous one when left out",
            value_name = "SHA"
        )]
        to: Option<String>,
    },
}

pub fn parse(line: &str) -> Result<Cli, clap::Error> {
    Cli::try_parse_from(line.split_whitespace())
}
