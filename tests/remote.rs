use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};

use clap::Parser;
use funade::cli::{self, Cli};
use funade::remote::{Server, forwarded_args, quote};
use serde_json::{Value, json};

static COUNTER: AtomicU32 = AtomicU32::new(0);

const SSH: &str = r#"#!/bin/sh
if [ "$1" = -G ]; then
  case "$3" in
    *@*) printf 'hostname %s\nuser %s\nport 22\n' "${3#*@}" "${3%@*}" ;;
    *) printf 'hostname %s\nuser me\nport 22\n' "$3" ;;
  esac
  exit 0
fi
printf '%s\n' "$*" >> "$FAKE/ssh.log"
while [ "$1" != "--" ]; do shift; done
shift
printf '%s' "$1" > "$FAKE/dest"
if [ -n "$FAKE_SSH_FAIL" ] && [ "${FAKE_SSH_FAIL_FOR:-$1}" = "$1" ]; then
  printf '%s\n' "$FAKE_SSH_FAIL" >&2; exit 255
fi
shift
script=$(printf '%s' "$1" | sed "s#/usr/local/bin/funade#$FAKE/funade#g")
exec sh -c "$script"
"#;

const SUDO: &str = r#"#!/bin/sh
if [ -n "$FAKE_SUDO_DENIED" ]; then echo "sudo: a password is required" >&2; exit 1; fi
[ "$1" = -n ] && shift
exec "$@"
"#;

const FUNADE: &str = r#"#!/bin/sh
for word in "$@"; do printf '%s\n' "$word"; done > "$FAKE/args"
cat "$FAKE/reply"
exit "${FAKE_EXIT:-0}"
"#;

struct Bed {
    dir: PathBuf,
    repo: PathBuf,
}

fn write_program(path: &Path, text: &str) {
    fs::write(path, text).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

fn git(dir: &Path, args: &[&str]) -> String {
    let ceiling = dir.parent().unwrap();
    let out = Command::new("git")
        .args(args)
        .current_dir(dir)
        .env("GIT_CEILING_DIRECTORIES", ceiling)
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {out:?}");
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

impl Bed {
    fn new() -> Bed {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("remote-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let repo = dir.join("app");
        fs::create_dir_all(dir.join("bin")).unwrap();
        fs::create_dir_all(&repo).unwrap();
        write_program(&dir.join("bin/ssh"), SSH);
        write_program(&dir.join("bin/sudo"), SUDO);
        write_program(&dir.join("funade"), FUNADE);
        git(&repo, &["init", "--quiet", "--initial-branch=main"]);
        let bed = Bed { dir, repo };
        bed.reply(&json!({"ok": true, "live": null}));
        bed
    }

    fn reply(&self, reply: &Value) {
        fs::write(self.dir.join("reply"), reply.to_string()).unwrap();
    }

    fn funade(&self, args: &[&str], env: &[(&str, &str)]) -> (bool, Value) {
        let path = format!(
            "{}:{}",
            self.dir.join("bin").display(),
            std::env::var("PATH").unwrap()
        );
        let mut command = Command::new(env!("CARGO_BIN_EXE_funade"));
        command
            .args(args)
            .current_dir(&self.repo)
            .env("PATH", path)
            .env("FAKE", &self.dir)
            .env("FUNADE_JSON", "1")
            .env("FUNADE_CONFIG", self.dir.join("no-config.json"))
            .env("GIT_CEILING_DIRECTORIES", &self.dir)
            .env_remove("FUNADE_SERVER")
            .env_remove("FUNADE_WORLD")
            .stdin(Stdio::null());
        for (key, value) in env {
            command.env(key, value);
        }
        let out = command.output().unwrap();
        let text = String::from_utf8(out.stdout).unwrap();
        let reply = serde_json::from_str(&text)
            .unwrap_or_else(|e| panic!("not one JSON object ({e}): {text}"));
        (out.status.success(), reply)
    }

    fn read(&self, name: &str) -> Option<String> {
        fs::read_to_string(self.dir.join(name)).ok()
    }

    fn args(&self) -> Vec<String> {
        self.read("args")
            .unwrap_or_default()
            .lines()
            .map(str::to_owned)
            .collect()
    }

    fn ssh_ran(&self) -> bool {
        self.read("ssh.log").is_some()
    }
}

#[test]
fn a_command_runs_on_the_server_named_by_the_flag_for_the_current_branch() {
    let bed = Bed::new();
    let reply = json!({"ok": true, "live": "3f9a1c0", "next": []});
    bed.reply(&reply);

    let (ok, got) = bed.funade(&["status", "--server", "root@203.0.113.7"], &[]);

    assert!(ok);
    assert_eq!(got, reply);
    assert_eq!(bed.read("dest").unwrap(), "root@203.0.113.7");
    assert_eq!(bed.args(), ["--caller-branch", "main", "status"]);
}

#[test]
fn the_server_reply_decides_the_exit_code() {
    let bed = Bed::new();
    bed.reply(&json!({"ok": false, "code": "health_failed"}));

    let (ok, got) = bed.funade(&["deploy", "--server", "h"], &[("FAKE_EXIT", "1")]);

    assert!(!ok);
    assert_eq!(got["code"], "health_failed");
}

#[test]
fn the_remembered_server_is_used_and_the_flag_and_variable_win_over_it() {
    let bed = Bed::new();
    git(&bed.repo, &["config", "funade.server", "deploy@remembered"]);

    bed.funade(&["logs", "--errors", "web"], &[]);
    assert_eq!(bed.read("dest").unwrap(), "deploy@remembered");
    assert_eq!(
        bed.args(),
        ["--caller-branch", "main", "logs", "--errors", "--", "web"]
    );

    bed.funade(&["status"], &[("FUNADE_SERVER", "deploy@variable")]);
    assert_eq!(bed.read("dest").unwrap(), "deploy@variable");

    bed.funade(
        &["status", "--server", "deploy@flag"],
        &[("FUNADE_SERVER", "x")],
    );
    assert_eq!(bed.read("dest").unwrap(), "deploy@flag");
}

#[test]
fn a_named_stage_is_passed_instead_of_the_branch() {
    let bed = Bed::new();

    bed.funade(
        &["rollback", "3f9a", "--stage", "staging", "--server", "h"],
        &[],
    );

    assert_eq!(bed.args(), ["--stage", "staging", "rollback", "--", "3f9a"]);
}

#[test]
fn arguments_reach_the_server_word_for_word_and_are_never_run_by_its_shell() {
    let bed = Bed::new();
    let nasty = "it's $(touch pwned) `touch pwned2`; touch pwned3";

    bed.funade(&["logs", "--server", "h", "--", nasty], &[]);

    assert_eq!(bed.args().last().unwrap(), nasty);
    for file in ["pwned", "pwned2", "pwned3"] {
        assert!(!bed.dir.join(file).exists() && !bed.repo.join(file).exists());
    }
}

#[test]
fn an_address_that_ssh_could_read_as_an_option_is_refused_before_ssh_runs() {
    let bed = Bed::new();
    for server in [
        "-oProxyCommand=touch pwned",
        "root@-oProxyCommand=x",
        "root@host;touch pwned",
        "root@host touch",
        "a@b@c",
        "host:/path",
        "",
    ] {
        let (ok, got) = bed.funade(&["status", &format!("--server={server}")], &[]);
        assert!(!ok, "{server}");
        assert_eq!(got["code"], "refused", "{server}");
    }
    let (ok, got) = bed.funade(&["status"], &[("FUNADE_SERVER", "-oX=y")]);
    assert!(!ok);
    assert!(got["detail"].as_str().unwrap().contains("FUNADE_SERVER"));

    git(&bed.repo, &["config", "funade.server", "-oProxyCommand=x"]);
    let (ok, got) = bed.funade(&["status"], &[]);
    assert!(!ok);
    assert!(got["detail"].as_str().unwrap().contains("funade.server"));
    assert!(!bed.ssh_ran());
}

#[test]
fn ssh_never_prompts_and_never_skips_the_host_key_check() {
    let bed = Bed::new();

    bed.funade(&["status", "--server", "h"], &[]);

    let line = bed.read("ssh.log").unwrap();
    assert!(line.starts_with("-o BatchMode=yes "), "{line}");
    assert!(!line.contains("StrictHostKeyChecking"), "{line}");
    assert!(line.contains(" -- h "), "{line}");
}

#[test]
fn an_unknown_host_key_stops_and_says_how_a_person_checks_it() {
    let bed = Bed::new();

    let (ok, got) = bed.funade(
        &["status", "--server", "root@h"],
        &[("FAKE_SSH_FAIL", "Host key verification failed.")],
    );

    assert!(!ok);
    assert_eq!(got["code"], "unavailable");
    assert_eq!(got["next"][0]["cmd"], "ssh root@h");
    assert!(got["detail"].as_str().unwrap().contains("never skips"));
}

#[test]
fn a_refused_key_says_how_to_log_in_with_the_right_one() {
    let bed = Bed::new();

    let (ok, got) = bed.funade(
        &["status", "--server", "ec2-user@h"],
        &[(
            "FAKE_SSH_FAIL",
            "ec2-user@h: Permission denied (publickey,gssapi-keyex,gssapi-with-mic).",
        )],
    );

    assert!(!ok);
    assert_eq!(got["code"], "unavailable");
    let detail = got["detail"].as_str().unwrap();
    assert!(detail.contains("refused every SSH key"), "{detail}");
    assert!(detail.contains("Permission denied (publickey"), "{detail}");
    assert_eq!(got["next"][0]["cmd"], "ssh -i <key-file> ec2-user@h");
    assert_eq!(got["next"][1]["cmd"], "ssh-copy-id ec2-user@h");
}

#[test]
fn a_changed_host_key_is_treated_as_a_possible_attack() {
    let bed = Bed::new();

    let (_, got) = bed.funade(
        &["status", "--server", "ssh://root@h:2222"],
        &[(
            "FAKE_SSH_FAIL",
            "@ WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED! @",
        )],
    );

    assert!(got["detail"].as_str().unwrap().contains("attack"));
    assert_eq!(got["next"][0]["cmd"], "ssh-keygen -R h");
}

#[test]
fn sudo_that_wants_a_password_is_refused_not_answered() {
    let bed = Bed::new();

    let (ok, got) = bed.funade(
        &["status", "--server", "deploy@h"],
        &[("FAKE_SUDO_DENIED", "1")],
    );

    assert!(!ok);
    assert_eq!(got["code"], "refused");
    assert_eq!(got["next"][0]["cmd"], "funade status --server root@h");
}

#[test]
fn no_server_and_no_config_says_how_to_name_one() {
    let bed = Bed::new();

    let (ok, got) = bed.funade(&["status"], &[]);

    assert!(!ok);
    assert_eq!(got["code"], "not_configured");
    for hint in got["next"].as_array().unwrap() {
        let cmd = hint["cmd"].as_str().unwrap();
        assert!(cmd.contains("--server"), "{cmd}");
        cli::parse(cmd).unwrap();
    }
    assert!(!bed.ssh_ran());
}

#[test]
fn the_daemon_is_refused_from_another_machine() {
    let bed = Bed::new();

    let (ok, got) = bed.funade(&["daemon", "--server", "h"], &[]);

    assert!(!ok);
    assert_eq!(got["code"], "refused");
    assert!(!bed.ssh_ran());
}

fn init_reply() -> Value {
    init_reply_for("prod", "main")
}

fn init_reply_for(stage: &str, branch: &str) -> Value {
    json!({
        "ok": true,
        "app": "shop",
        "stage": stage,
        "branch": branch,
        "steps": [
            {"what": "binary", "at": "/usr/local/bin/funade", "change": "kept"},
            {"what": "repo", "at": "/srv/git/shop.git", "change": "created"},
        ],
        "next": [{"cmd": "git remote add funade root@ip-10-0-0-1:/srv/git/shop.git", "reason": "x"}],
    })
}

#[test]
fn init_sets_up_the_server_then_remembers_it_and_adds_the_git_remote() {
    let bed = Bed::new();
    bed.reply(&init_reply());

    let (ok, got) = bed.funade(&["init", "shop", "--server", "deploy@203.0.113.7"], &[]);

    assert!(ok, "{got}");
    assert_eq!(bed.args(), ["init", "shop", "--branch", "main"]);
    assert_eq!(
        git(&bed.repo, &["config", "--local", "funade.prod.server"]),
        "deploy@203.0.113.7"
    );
    assert_eq!(
        git(&bed.repo, &["config", "--local", "funade.prod.branch"]),
        "main"
    );
    assert_eq!(
        git(&bed.repo, &["remote", "get-url", "funade"]),
        "deploy@203.0.113.7:/srv/git/shop.git"
    );
    let steps = got["steps"].as_array().unwrap();
    assert_eq!(steps[2]["what"], "server setting");
    assert_eq!(steps[2]["change"], "created");
    assert_eq!(steps[3]["change"], "created");
    let next: Vec<&str> = got["next"]
        .as_array()
        .unwrap()
        .iter()
        .map(|hint| hint["cmd"].as_str().unwrap())
        .collect();
    assert_eq!(
        next,
        [
            "funade add <stack>",
            "git push funade main",
            "funade status"
        ]
    );

    let (_, got) = bed.funade(&["init", "shop"], &[]);
    assert_eq!(bed.read("dest").unwrap(), "deploy@203.0.113.7");
    assert_eq!(got["steps"][2]["change"], "kept");
    assert_eq!(got["steps"][3]["change"], "kept");
}

#[test]
fn init_takes_a_stage_named_remote_when_funade_points_elsewhere() {
    let bed = Bed::new();
    bed.reply(&init_reply());
    git(
        &bed.repo,
        &["remote", "add", "funade", "old@host:/srv/git/shop.git"],
    );

    let (ok, got) = bed.funade(&["init", "shop", "--server", "ssh://deploy@h:2222"], &[]);

    assert!(ok);
    assert_eq!(
        git(&bed.repo, &["remote", "get-url", "funade"]),
        "old@host:/srv/git/shop.git"
    );
    assert_eq!(
        git(&bed.repo, &["remote", "get-url", "funade-prod"]),
        "ssh://deploy@h:2222/srv/git/shop.git"
    );
    assert_eq!(got["next"][1]["cmd"], "git push funade-prod main");
}

#[test]
fn init_leaves_remotes_that_point_elsewhere_and_says_how_to_change_them() {
    let bed = Bed::new();
    bed.reply(&init_reply());
    git(&bed.repo, &["remote", "add", "funade", "a@x:/r.git"]);
    git(&bed.repo, &["remote", "add", "funade-prod", "b@y:/r.git"]);

    let (ok, got) = bed.funade(&["init", "shop", "--server", "deploy@h"], &[]);

    assert!(ok);
    assert_eq!(
        git(&bed.repo, &["remote", "get-url", "funade-prod"]),
        "b@y:/r.git"
    );
    assert_eq!(
        got["next"][0]["cmd"],
        "git remote set-url funade-prod deploy@h:/srv/git/shop.git"
    );
}

#[test]
fn init_installs_funade_on_a_server_that_lacks_it() {
    let bed = Bed::new();
    bed.reply(&init_reply());
    fs::rename(bed.dir.join("funade"), bed.dir.join("funade.later")).unwrap();
    let curl = r#"#!/bin/sh
printf '%s\n' "$*" > "$FAKE/curl.log"
while [ $# -gt 0 ]; do [ "$1" = -o ] && out="$2"; shift; done
echo 'mv "$FAKE/funade.later" "$FAKE/funade"' > "$out"
"#;
    write_program(&bed.dir.join("bin/curl"), curl);

    let (ok, got) = bed.funade(&["init", "shop", "--server", "root@h"], &[]);

    assert!(ok, "{got}");
    assert!(bed.read("curl.log").unwrap().contains("install.sh"));
    assert_eq!(bed.args(), ["init", "shop", "--branch", "main"]);
}

#[test]
fn a_failed_install_is_reported_and_nothing_is_remembered() {
    let bed = Bed::new();
    fs::remove_file(bed.dir.join("funade")).unwrap();
    write_program(
        &bed.dir.join("bin/curl"),
        "#!/bin/sh\necho 'curl: (6) Could not resolve host' >&2\nexit 6\n",
    );

    let (ok, got) = bed.funade(&["init", "shop", "--server", "root@h"], &[]);

    assert!(!ok);
    assert!(
        got["detail"]
            .as_str()
            .unwrap()
            .contains("installing funade")
    );
    assert!(
        got["detail"]
            .as_str()
            .unwrap()
            .contains("Could not resolve")
    );
    let out = Command::new("git")
        .args(["config", "--local", "--get-regexp", r"^funade\."])
        .current_dir(&bed.repo)
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(!bed.args().contains(&"init".to_owned()));
}

#[test]
fn init_outside_a_git_repository_is_refused_before_ssh_runs() {
    let bed = Bed::new();
    fs::remove_dir_all(bed.repo.join(".git")).unwrap();

    let (ok, got) = bed.funade(&["init", "shop", "--server", "root@h"], &[]);

    assert!(!ok);
    assert_eq!(got["code"], "refused");
    assert!(!bed.ssh_ran());
}

#[test]
fn every_command_survives_the_trip_to_the_server() {
    for line in [
        "funade status",
        "funade plan --stage staging",
        "funade deploy",
        "funade logs",
        "funade logs web --errors --build --release 3f9a",
        "funade rollback",
        "funade rollback 3f9a --stage prod",
        "funade init shop --branch trunk --repo /srv/git/x.git --stage prod",
    ] {
        let sent = cli::parse(&format!("{line} --server h")).unwrap();
        let args = forwarded_args(&sent, None, None);
        let got = Cli::try_parse_from(std::iter::once("funade".to_owned()).chain(args)).unwrap();
        assert_eq!(format!("{:?}", got.command), format!("{:?}", sent.command));
        assert_eq!(got.stage, sent.stage, "{line}");
        assert_eq!(got.server, None, "{line}");
    }
}

#[test]
fn quoting_keeps_every_word_whole() {
    assert_eq!(quote("plain"), "'plain'");
    assert_eq!(quote("it's"), r"'it'\''s'");
}

#[test]
fn ssh_addresses_become_git_urls() {
    let scp = Server::parse("deploy@203.0.113.7").unwrap();
    assert_eq!(
        scp.git_url("/srv/git/a.git"),
        "deploy@203.0.113.7:/srv/git/a.git"
    );
    let url = Server::parse("ssh://deploy@[2001:db8::1]:2222").unwrap();
    assert_eq!(
        url.git_url("/srv/git/a.git"),
        "ssh://deploy@[2001:db8::1]:2222/srv/git/a.git"
    );
    assert!(Server::parse("my-server").is_ok());
}

#[test]
fn an_init_reply_without_a_repository_remembers_nothing() {
    let bed = Bed::new();

    let (ok, got) = bed.funade(&["init", "shop", "--server", "root@h"], &[]);

    assert!(!ok);
    assert_eq!(got["code"], "unavailable");
    let remotes = git(&bed.repo, &["remote"]);
    assert!(remotes.is_empty(), "{remotes}");
}

fn on_branch(bed: &Bed, branch: &str) {
    git(
        &bed.repo,
        &["symbolic-ref", "HEAD", &format!("refs/heads/{branch}")],
    );
}

fn ssh_calls(bed: &Bed) -> usize {
    bed.read("ssh.log").unwrap_or_default().lines().count()
}

#[test]
fn each_stage_reaches_its_own_server_and_follows_the_branch_checked_out() {
    let bed = Bed::new();
    bed.reply(&init_reply_for("prod", "main"));
    bed.funade(&["init", "shop", "--server", "root@prod-host"], &[]);
    bed.reply(&init_reply_for("staging", "develop"));

    let (ok, got) = bed.funade(
        &[
            "init",
            "shop",
            "--stage",
            "staging",
            "--branch",
            "develop",
            "--server",
            "root@staging-host",
        ],
        &[],
    );

    assert!(ok, "{got}");
    assert_eq!(
        bed.args(),
        ["--stage", "staging", "init", "shop", "--branch", "develop"]
    );
    assert_eq!(
        git(&bed.repo, &["remote", "get-url", "funade"]),
        "root@prod-host:/srv/git/shop.git"
    );
    assert_eq!(
        git(&bed.repo, &["remote", "get-url", "funade-staging"]),
        "root@staging-host:/srv/git/shop.git"
    );
    assert_eq!(got["next"][1]["cmd"], "git push funade-staging develop");
    assert_eq!(got["next"][2]["cmd"], "funade status --stage staging");

    bed.reply(&json!({"ok": true}));
    bed.funade(&["status"], &[]);
    assert_eq!(bed.read("dest").unwrap(), "root@prod-host");
    assert_eq!(bed.args(), ["--stage", "prod", "status"]);

    on_branch(&bed, "develop");
    bed.funade(&["deploy"], &[]);
    assert_eq!(bed.read("dest").unwrap(), "root@staging-host");
    assert_eq!(bed.args(), ["--stage", "staging", "deploy"]);

    bed.funade(&["logs", "--stage", "prod"], &[]);
    assert_eq!(bed.read("dest").unwrap(), "root@prod-host");
    assert_eq!(bed.args(), ["--stage", "prod", "logs"]);
}

#[test]
fn a_branch_no_stage_follows_is_refused_instead_of_guessing_a_server() {
    let bed = Bed::new();
    git(&bed.repo, &["config", "funade.prod.server", "root@a"]);
    git(&bed.repo, &["config", "funade.prod.branch", "main"]);
    git(&bed.repo, &["config", "funade.staging.server", "root@b"]);
    git(&bed.repo, &["config", "funade.staging.branch", "develop"]);
    on_branch(&bed, "feature-x");

    let (ok, got) = bed.funade(&["deploy"], &[]);

    assert!(!ok);
    assert_eq!(got["code"], "refused");
    assert!(got["detail"].as_str().unwrap().contains("feature-x"));
    let next: Vec<&str> = got["next"]
        .as_array()
        .unwrap()
        .iter()
        .map(|hint| hint["cmd"].as_str().unwrap())
        .collect();
    assert_eq!(
        next,
        [
            "funade status --stage prod",
            "funade status --stage staging"
        ]
    );
    assert_eq!(ssh_calls(&bed), 0);

    bed.funade(&["deploy", "--server", "root@c"], &[]);
    assert_eq!(bed.read("dest").unwrap(), "root@c");
    assert_eq!(bed.args(), ["--caller-branch", "feature-x", "deploy"]);
}

#[test]
fn one_remembered_stage_serves_every_branch() {
    let bed = Bed::new();
    git(&bed.repo, &["config", "funade.prod.server", "root@a"]);
    git(&bed.repo, &["config", "funade.prod.branch", "main"]);
    on_branch(&bed, "feature-x");

    bed.funade(&["status"], &[]);

    assert_eq!(bed.read("dest").unwrap(), "root@a");
    assert_eq!(bed.args(), ["--stage", "prod", "status"]);
}

#[test]
fn the_server_for_every_stage_covers_a_stage_with_none_of_its_own() {
    let bed = Bed::new();
    git(&bed.repo, &["config", "funade.server", "root@every"]);
    git(&bed.repo, &["config", "funade.prod.server", "root@a"]);

    bed.funade(&["status", "--stage", "qa"], &[]);
    assert_eq!(bed.read("dest").unwrap(), "root@every");

    bed.funade(&["status", "--stage", "prod"], &[]);
    assert_eq!(bed.read("dest").unwrap(), "root@a");
}

#[test]
fn an_unknown_stage_with_no_server_says_how_to_set_one_up_for_it() {
    let bed = Bed::new();
    git(&bed.repo, &["config", "funade.prod.server", "root@a"]);

    let (ok, got) = bed.funade(&["status", "--stage", "qa"], &[]);

    assert!(!ok);
    assert_eq!(got["code"], "not_configured");
    let cmd = got["next"][0]["cmd"].as_str().unwrap();
    assert_eq!(cmd, "funade init <app> --stage qa --server user@host");
    cli::parse(cmd).unwrap();
}

fn remember(bed: &Bed, stage: &str, server: &str, branch: &str) {
    git(
        &bed.repo,
        &["config", &format!("funade.{stage}.server"), server],
    );
    git(
        &bed.repo,
        &["config", &format!("funade.{stage}.branch"), branch],
    );
}

#[test]
fn servers_lists_each_stage_with_how_ssh_reaches_it() {
    let bed = Bed::new();
    on_branch(&bed, "develop");
    remember(&bed, "prod", "ec2-user@h1", "main");
    remember(&bed, "staging", "root@h2", "develop");

    let (ok, got) = bed.funade(&["servers"], &[]);

    assert!(ok, "{got}");
    let stages = got["stages"].as_array().unwrap();
    assert_eq!(stages.len(), 2);
    assert_eq!(stages[0]["stage"], "prod");
    assert_eq!(stages[0]["server"], "ec2-user@h1");
    assert_eq!(stages[0]["branch"], "main");
    assert_eq!(stages[0]["current"], false);
    assert_eq!(stages[0]["ssh"]["host"], "h1");
    assert_eq!(stages[0]["ssh"]["user"], "ec2-user");
    assert_eq!(stages[0]["login"], "ok");
    assert_eq!(stages[1]["stage"], "staging");
    assert_eq!(stages[1]["current"], true);
    assert_eq!(got["next"][0]["cmd"], "funade status");
}

#[test]
fn servers_fails_when_a_login_fails_and_says_how_to_fix_it() {
    let bed = Bed::new();
    remember(&bed, "prod", "ec2-user@h1", "main");
    remember(&bed, "staging", "root@h2", "develop");

    let (ok, got) = bed.funade(
        &["servers"],
        &[
            ("FAKE_SSH_FAIL", "root@h2: Permission denied (publickey)."),
            ("FAKE_SSH_FAIL_FOR", "root@h2"),
        ],
    );

    assert!(!ok);
    assert_eq!(got["stages"][0]["login"], "ok");
    assert_eq!(got["stages"][1]["login"], "refused");
    assert!(
        got["stages"][1]["error"]
            .as_str()
            .unwrap()
            .contains("Permission denied")
    );
    assert_eq!(got["next"][0]["cmd"], "funade init <app> --stage staging");
}

#[test]
fn servers_shows_the_server_for_every_stage_and_one_stage_on_request() {
    let bed = Bed::new();
    remember(&bed, "prod", "ec2-user@h1", "main");
    git(&bed.repo, &["config", "funade.server", "root@h3"]);

    let (_, all) = bed.funade(&["servers"], &[]);
    let (_, one) = bed.funade(&["servers", "--stage", "prod"], &[]);
    let (ok, unknown) = bed.funade(&["servers", "--stage", "qa"], &[]);

    assert_eq!(all["stages"][1]["stage"], "*");
    assert_eq!(all["stages"][1]["server"], "root@h3");
    assert_eq!(one["stages"].as_array().unwrap().len(), 1);
    assert!(!ok);
    assert_eq!(unknown["code"], "refused");
}

#[test]
fn servers_with_nothing_remembered_says_how_to_set_one_up() {
    let bed = Bed::new();

    let (ok, got) = bed.funade(&["servers"], &[]);

    assert!(!ok);
    assert_eq!(got["code"], "not_configured");
    assert_eq!(
        got["next"][0]["cmd"],
        "funade init <app> --server user@host"
    );
    assert!(!bed.ssh_ran());
}

#[test]
fn servers_never_runs_on_a_server_named_by_the_flag() {
    let bed = Bed::new();

    let (ok, got) = bed.funade(&["servers", "--server", "root@h"], &[]);

    assert!(!ok);
    assert_eq!(got["code"], "refused");
    assert!(!bed.ssh_ran());
}
