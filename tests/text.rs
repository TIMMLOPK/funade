use clap::Parser;
use funade::cli::{Cli, Command};
use funade::text::render;

fn command(line: &str) -> Command {
    Cli::parse_from(line.split_whitespace()).command
}

#[test]
fn render_deploy_live_with_soak_window() {
    let reply = r#"{"ok": true, "sha": "3f9a1c0aaaa", "settled": false,
        "next": [{"cmd": "funade status", "reason": "check it later"}]}"#;
    assert_eq!(
        render(&command("funade deploy"), reply),
        "3f9a1c0 is live.\n\
         The previous release stays running during the soak window for automatic rollback.\n\
         \n\
         Next:\n  funade status\n    Check it later."
    );
}

#[test]
fn render_deploy_health_failure() {
    let reply = r#"{"ok": false, "code": "health_failed", "sha": "3f9a1c0aaaa",
        "live": "81c2d4ebbbb", "detail": "the release never passed its health check", "next": []}"#;
    assert_eq!(
        render(&command("funade deploy"), reply),
        "3f9a1c0 failed its health check.\n\
         Traffic is still on 81c2d4e."
    );
}

#[test]
fn render_refused_command() {
    let reply = r#"{"ok": false, "code": "refused", "live": null,
        "detail": "there is no release `nope` on this server", "next": []}"#;
    assert_eq!(
        render(&command("funade logs --release nope"), reply),
        "Command refused.\nThere is no release `nope` on this server."
    );
}

#[test]
fn render_status_table() {
    let reply = r#"{"ok": true, "want": "3f9a1c0aaaa", "pinned": false, "live": "3f9a1c0aaaa",
        "settled": false, "pending": "retire", "in_place": "passing",
        "releases": [
            {"sha": "3f9a1c0aaaa", "role": "live", "health": "passing", "verdict": null},
            {"sha": "81c2d4ebbbb", "role": "previous", "health": "passing", "verdict": "passed"},
            {"sha": "5e0f7aacccc", "role": "failed", "health": "failing", "verdict": {"failed": "health_failed"}}
        ], "next": []}"#;
    assert_eq!(
        render(&command("funade status"), reply),
        "3f9a1c0 is live (matches branch head).\n\
         Pending: retiring the previous release.\n\
         In-place services are healthy.\n\
         \n\
         Releases:\n  \
         3f9a1c0  live      healthy\n  \
         81c2d4e  previous  healthy    passed\n  \
         5e0f7aa  failed    unhealthy  health check failed"
    );
}

#[test]
fn render_status_pinned_in_progress() {
    let reply = r#"{"ok": true, "want": "81c2d4ebbbb", "pinned": true, "live": "3f9a1c0aaaa",
        "settled": false, "pending": "admit", "in_place": "passing",
        "releases": [], "next": []}"#;
    assert_eq!(
        render(&command("funade status"), reply),
        "3f9a1c0 is live; rolling back to pinned release 81c2d4e.\n\
         Pending: switching traffic to the new release.\n\
         In-place services are healthy."
    );
}

#[test]
fn render_logs_output() {
    let reply = r#"{"ok": true, "release": "3f9a1c0aaaa", "logs": [
        {"service": "web", "lines": ["listening on :3000"]},
        {"service": "worker", "lines": []}
    ], "next": []}"#;
    assert_eq!(
        render(&command("funade logs"), reply),
        "Logs for 3f9a1c0:\n\n── web ──\nlistening on :3000\n\n── worker ──\n(no output)"
    );
}

#[test]
fn render_init_steps() {
    let reply = r#"{"ok": true, "app": "shop", "stage": "prod", "branch": "main",
        "steps": [
            {"what": "repo", "at": "/srv/git/shop.git", "change": "created"},
            {"what": "proxy", "at": "funade-caddy", "change": "kept"}
        ], "next": []}"#;
    assert_eq!(
        render(&command("funade init shop"), reply),
        "Initialized shop (stage `prod`, branch `main`).\n\n  Created    repo   /srv/git/shop.git\n  Unchanged  proxy  funade-caddy"
    );
}

#[test]
fn render_add_dry_run_with_flags() {
    let reply = r#"{"ok": true, "item": "custom", "source": "https://example.com/custom.json",
        "files": [
            {"target": "compose.yaml", "change": "would create", "bytes": 20, "content": "privileged: true\n"}
        ],
        "flags": [
            {"target": "compose.yaml", "line": 1, "what": "runs a container privileged, with full access to the server"}
        ], "next": []}"#;
    assert_eq!(
        render(&command("funade add custom --dry-run"), reply),
        "Dry run for `funade add custom` (no files written):\n\
         Source: https://example.com/custom.json\n\
         \n  Would create  compose.yaml\n\
         \n── compose.yaml ──\nprivileged: true\n\
         \nReview these privileged settings before deploying:\n  compose.yaml:1  runs a container privileged, with full access to the server"
    );
}

#[test]
fn render_non_json_passthrough() {
    let table = "STAGE  SERVER\nprod   root@203.0.113.7";
    assert_eq!(render(&command("funade servers"), table), table);
}
