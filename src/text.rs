use serde_json::{Map, Value};

use crate::cli::Command;

pub fn render(command: &Command, json: &str) -> String {
    let Ok(Value::Object(reply)) = serde_json::from_str::<Value>(json) else {
        return json.to_owned();
    };
    let mut out = if reply.get("ok") == Some(&Value::Bool(false)) {
        failure(&reply)
    } else {
        match command {
            Command::Deploy => deployed(&reply, false),
            Command::Rollback { .. } => deployed(&reply, true),
            Command::Status => status(&reply),
            Command::Logs { .. } => logs(&reply),
            Command::Init { .. } => init(&reply),
            Command::Add { .. } => added(&reply),
            _ => return json.to_owned(),
        }
    };
    out.extend(next(&reply));
    out.join("\n")
}

fn text<'a>(reply: &'a Map<String, Value>, field: &str) -> Option<&'a str> {
    reply.get(field).and_then(Value::as_str)
}

fn short(sha: &str) -> String {
    sha.trim_end_matches('…').chars().take(7).collect()
}

fn sentence(text: &str) -> String {
    let text = text.trim();
    let mut chars = text.chars();
    let Some(first) = chars.next() else {
        return String::new();
    };
    let mut out: String = first.to_uppercase().chain(chars).collect();
    if !out.ends_with(['.', '!', '?', ':']) && !out.contains('\n') {
        out.push('.');
    }
    out
}

fn table(rows: &[Vec<String>]) -> Vec<String> {
    let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
    let widths: Vec<usize> = (0..columns)
        .map(|i| {
            rows.iter()
                .filter_map(|row| row.get(i))
                .map(|cell| cell.chars().count())
                .max()
                .unwrap_or(0)
        })
        .collect();
    rows.iter()
        .map(|row| {
            let cells: Vec<String> = row
                .iter()
                .enumerate()
                .map(|(i, cell)| format!("{cell:<width$}", width = widths[i]))
                .collect();
            format!("  {}", cells.join("  ").trim_end())
        })
        .collect()
}

fn next(reply: &Map<String, Value>) -> Vec<String> {
    let hints = reply
        .get("next")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if hints.is_empty() {
        return vec![];
    }
    let mut out = vec![String::new(), "Try next:".to_owned()];
    for hint in &hints {
        let Some(cmd) = hint.get("cmd").and_then(Value::as_str) else {
            continue;
        };
        out.push(format!("  {cmd}"));
        if let Some(reason) = hint.get("reason").and_then(Value::as_str) {
            out.push(format!("    {}", sentence(reason)));
        }
    }
    out
}

fn failure(reply: &Map<String, Value>) -> Vec<String> {
    let code = text(reply, "code").unwrap_or("");
    let sha = text(reply, "sha").map(short);
    let release = sha.clone().unwrap_or_else(|| "The new version".into());
    let detail = sentence(text(reply, "detail").unwrap_or(""));
    let headline = match code {
        "build_failed" => format!("The build of {release} failed, so nothing was started."),
        "start_failed" => {
            format!("{release} didn't start, or one of its jobs exited with an error.")
        }
        "health_failed" => format!("{release} started but never passed its health check."),
        "soak_failed" => {
            format!("{release} went live but broke soon after, so visitors were moved back.")
        }
        "stalled" => format!("The deploy of {release} stopped before it finished."),
        "unavailable" => "Funade couldn't reach something it needs.".into(),
        "invalid" => "Funade can't deploy this: the app's files have a problem.".into(),
        "not_configured" => "Funade isn't set up for this yet.".into(),
        _ => "Funade didn't do that.".into(),
    };
    let deploying = matches!(
        code,
        "build_failed" | "start_failed" | "health_failed" | "soak_failed" | "stalled"
    );
    let mut out = vec![headline];
    if !deploying && !detail.is_empty() {
        out.push(detail);
    }
    if deploying {
        out.push(match text(reply, "live") {
            Some(live) if code == "soak_failed" => {
                format!("Your visitors are back on {}.", short(live))
            }
            Some(live) => format!("Your visitors are still on {}.", short(live)),
            None => "No version is live yet, so nothing changed for visitors.".into(),
        });
    }
    out
}

fn deployed(reply: &Map<String, Value>, rollback: bool) -> Vec<String> {
    let sha = short(text(reply, "sha").unwrap_or("?"));
    let mut out = vec![if rollback {
        format!("Rolled back. {sha} is live.")
    } else {
        format!("{sha} is live.")
    }];
    if reply.get("settled") == Some(&Value::Bool(false)) {
        out.push(
            "The previous version keeps running for a few minutes, and Funade switches back to it \
             if this one breaks. You don't need to wait."
                .into(),
        );
    }
    out
}

fn doing(verb: &str) -> &'static str {
    match verb {
        "build" => "building the new version",
        "replace" => "restarting databases and workers for the new version",
        "start" => "starting the new version",
        "admit" => "about to send visitors to the new version",
        "confirm" => "marking the new version as good",
        "reject" => "marking a version as failed",
        "retire" => "stopping the old version (it stays on the server for rollbacks)",
        "evict" => "removing a failed version",
        _ => "working",
    }
}

fn status(reply: &Map<String, Value>) -> Vec<String> {
    let want = text(reply, "want").map(short).unwrap_or_default();
    let pinned = reply.get("pinned") == Some(&Value::Bool(true));
    let mut out = vec![match text(reply, "live").map(short) {
        Some(live) if pinned && live == want => format!(
            "{live} is live. You rolled back to it, so Funade stays on it until you push a new commit."
        ),
        Some(live) if live == want => {
            format!("{live} is live. That's the newest commit on your branch.")
        }
        Some(live) => format!("{live} is live. The newest commit on your branch is {want}."),
        None => format!("Nothing is live yet. The newest commit on your branch is {want}."),
    }];
    if let Some(verb) = text(reply, "pending") {
        out.push(format!("Right now Funade is {}.", doing(verb)));
    }
    match text(reply, "in_place") {
        Some("passing") => out.push("Databases and workers are healthy.".into()),
        Some("failing") => out.push("A database or worker isn't healthy.".into()),
        _ => {}
    }
    let releases = reply
        .get("releases")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if !releases.is_empty() {
        out.push(String::new());
        out.push("Versions on the server:".into());
        let rows: Vec<Vec<String>> = releases
            .iter()
            .map(|release| {
                let field = |name: &str| release.get(name).and_then(Value::as_str).unwrap_or("");
                let role = match field("role") {
                    "live" => "live",
                    "candidate" => "new, being checked",
                    "previous" => "previous, on standby",
                    "failed" => "failed",
                    other => other,
                };
                let health = match field("health") {
                    "passing" => "healthy",
                    "failing" => "unhealthy",
                    _ => "not checked yet",
                };
                let verdict = match release.get("verdict") {
                    Some(Value::String(passed)) if passed == "passed" => "worked".to_owned(),
                    Some(Value::Object(failed)) => {
                        match failed.get("failed").and_then(Value::as_str) {
                            Some("build_failed") => "failed to build".into(),
                            Some("start_failed") => "failed to start".into(),
                            Some("health_failed") => "failed its health check".into(),
                            Some("soak_failed") => "broke after going live".into(),
                            _ => "failed".into(),
                        }
                    }
                    _ => String::new(),
                };
                vec![short(field("sha")), role.into(), health.into(), verdict]
            })
            .collect();
        out.extend(table(&rows));
    }
    out
}

fn logs(reply: &Map<String, Value>) -> Vec<String> {
    let release = short(text(reply, "release").unwrap_or("?"));
    let mut out = vec![format!("Logs from {release}:")];
    for log in reply
        .get("logs")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let service = log.get("service").and_then(Value::as_str).unwrap_or("?");
        out.push(String::new());
        out.push(format!("── {service} ──"));
        let lines: Vec<&str> = log
            .get("lines")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        if lines.is_empty() {
            out.push("(nothing)".into());
        }
        out.extend(lines.into_iter().map(str::to_owned));
    }
    out
}

fn change_word(change: &str) -> &str {
    match change {
        "created" => "Created",
        "updated" => "Updated",
        "kept" => "Already there",
        "would create" => "Would create",
        other => other,
    }
}

fn init(reply: &Map<String, Value>) -> Vec<String> {
    let app = text(reply, "app").unwrap_or("the app");
    let stage = text(reply, "stage").unwrap_or("prod");
    let branch = text(reply, "branch").unwrap_or("main");
    let mut out = vec![format!(
        "{app} is set up. The {stage} stage deploys the {branch} branch."
    )];
    let rows: Vec<Vec<String>> = reply
        .get("steps")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|step| {
            let field = |name: &str| step.get(name).and_then(Value::as_str).unwrap_or("");
            vec![
                change_word(field("change")).to_owned(),
                field("what").to_owned(),
                field("at").to_owned(),
            ]
        })
        .collect();
    if !rows.is_empty() {
        out.push(String::new());
        out.extend(table(&rows));
    }
    out
}

fn added(reply: &Map<String, Value>) -> Vec<String> {
    let item = text(reply, "item").unwrap_or("the item");
    let files: Vec<&Value> = reply
        .get("files")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .collect();
    let dry_run = files.iter().any(|file| file.get("content").is_some());
    let mut out = vec![if dry_run {
        format!("Here's what `funade add {item}` would write. Nothing was written yet.")
    } else {
        format!("Added {item}.")
    }];
    if let Some(source) = text(reply, "source") {
        out.push(format!("It came from {source}."));
    }
    out.push(String::new());
    let rows: Vec<Vec<String>> = files
        .iter()
        .map(|file| {
            let field = |name: &str| file.get(name).and_then(Value::as_str).unwrap_or("");
            vec![
                change_word(field("change")).to_owned(),
                field("target").to_owned(),
            ]
        })
        .collect();
    out.extend(table(&rows));
    if dry_run {
        for file in &files {
            let target = file.get("target").and_then(Value::as_str).unwrap_or("?");
            let content = file.get("content").and_then(Value::as_str).unwrap_or("");
            out.push(String::new());
            out.push(format!("── {target} ──"));
            out.push(content.trim_end().to_owned());
        }
    }
    let flags: Vec<&Value> = reply
        .get("flags")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .collect();
    if !flags.is_empty() {
        out.push(String::new());
        out.push("Look at these settings before you deploy. They give the app a lot of access to your server:".into());
        let rows: Vec<Vec<String>> = flags
            .iter()
            .map(|flag| {
                let target = flag.get("target").and_then(Value::as_str).unwrap_or("?");
                let line = flag.get("line").and_then(Value::as_u64).unwrap_or(0);
                let what = flag.get("what").and_then(Value::as_str).unwrap_or("");
                vec![format!("{target}:{line}"), what.to_owned()]
            })
            .collect();
        out.extend(table(&rows));
    }
    out
}
