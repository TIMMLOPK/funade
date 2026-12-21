use clap::Parser;
use funade::cli::{Cli, Command};
use funade::text::render;

fn command(line: &str) -> Command {
    Cli::parse_from(line.split_whitespace()).command
}

#[test]
fn a_live_deploy_says_so_and_explains_the_fallback() {
    let reply = r#"{"ok": true, "sha": "3f9a1c0aaaa", "settled": false,
        "next": [{"cmd": "funade status", "reason": "check it later"}]}"#;
    assert_eq!(
        render(&command("funade deploy"), reply),
        "3f9a1c0 is live.\n\
         The previous version keeps running for a few minutes, and Funade switches back to it \
         if this one breaks. You don't need to wait.\n\
         \n\
         Try next:\n  funade status\n    Check it later."
    );
}

#[test]
fn a_failed_deploy_says_visitors_are_still_on_the_old_version() {
    let reply = r#"{"ok": false, "code": "health_failed", "sha": "3f9a1c0aaaa",
        "live": "81c2d4ebbbb", "detail": "the release never passed its health check", "next": []}"#;
    assert_eq!(
        render(&command("funade deploy"), reply),
        "3f9a1c0 started but never passed its health check.\n\
         Your visitors are still on 81c2d4e."
    );
}

#[test]
fn a_refusal_shows_its_detail_as_a_sentence() {
    let reply = r#"{"ok": false, "code": "refused", "live": null,
        "detail": "there is no release `nope` on this server", "next": []}"#;
    assert_eq!(
        render(&command("funade logs --release nope"), reply),
        "Funade didn't do that.\nThere is no release `nope` on this server."
    );
}

#[test]
fn status_lists_each_version_in_words() {
    let reply = r#"{"ok": true, "want": "3f9a1c0aaaa", "pinned": false, "live": "3f9a1c0aaaa",
        "settled": false, "pending": "retire", "in_place": "passing",
        "releases": [
            {"sha": "3f9a1c0aaaa", "role": "live", "health": "passing", "verdict": null},
            {"sha": "81c2d4ebbbb", "role": "previous", "health": "passing", "verdict": "passed"},
            {"sha": "5e0f7aacccc", "role": "failed", "health": "failing", "verdict": {"failed": "health_failed"}}
        ], "next": []}"#;
    assert_eq!(
        render(&command("funade status"), reply),
        "3f9a1c0 is live. That's the newest commit on your branch.\n\
         Right now Funade is stopping the old version (it stays on the server for rollbacks).\n\
         Databases and workers are healthy.\n\
         \n\
         Versions on the server:\n  \
         3f9a1c0  live                  healthy\n  \
         81c2d4e  previous, on standby  healthy    worked\n  \
         5e0f7aa  failed                unhealthy  failed its health check"
    );
}

#[test]
fn anything_that_is_not_a_reply_is_printed_as_it_is() {
    let table = "STAGE  SERVER\nprod   root@203.0.113.7";
    assert_eq!(render(&command("funade servers"), table), table);
}
