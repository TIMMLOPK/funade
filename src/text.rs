use serde_json::{Map, Value};

use crate::cli::Command;

pub fn render(command: &Command, json: &str) -> String {
    let Ok(Value::Object(reply)) = serde_json::from_str::<Value>(json) else {
        return json.to_owned();
    };
    let mut lines = if reply.get("ok") == Some(&Value::Bool(false)) {
        render_failure(&reply)
    } else {
        match command {
            Command::Deploy => render_deploy(&reply, false),
            Command::Rollback { .. } => render_deploy(&reply, true),
            Command::Status => render_status(&reply),
            Command::Logs { .. } => render_logs(&reply),
            Command::Init { .. } => render_init(&reply),
            Command::Add { .. } => render_add(&reply),
            _ => return json.to_owned(),
        }
    };
    lines.extend(render_hints(&reply));
    lines.join("\n")
}

fn str_field<'a>(reply: &'a Map<String, Value>, field: &str) -> Option<&'a str> {
    reply.get(field).and_then(Value::as_str)
}

fn short_sha(sha: &str) -> String {
    sha.trim_end_matches('…').chars().take(7).collect()
}

fn capitalize_sentence(text: &str) -> String {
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

fn render_table(rows: &[Vec<String>]) -> Vec<String> {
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

fn render_hints(reply: &Map<String, Value>) -> Vec<String> {
    let hints = reply
        .get("next")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if hints.is_empty() {
        return vec![];
    }
    let mut lines = vec![String::new(), "Next:".to_owned()];
    for hint in &hints {
        let Some(cmd) = hint.get("cmd").and_then(Value::as_str) else {
            continue;
        };
        lines.push(format!("  {cmd}"));
        if let Some(reason) = hint.get("reason").and_then(Value::as_str) {
            lines.push(format!("    {}", capitalize_sentence(reason)));
        }
    }
    lines
}

fn render_failure(reply: &Map<String, Value>) -> Vec<String> {
    let code = str_field(reply, "code").unwrap_or("");
    let sha = str_field(reply, "sha").map(short_sha);
    let release = sha.clone().unwrap_or_else(|| "The release".into());
    let detail = capitalize_sentence(str_field(reply, "detail").unwrap_or(""));
    let headline = match code {
        "build_failed" => format!("Build failed for {release}; nothing was started."),
        "start_failed" => format!("{release} failed to start, or a job exited with an error."),
        "health_failed" => format!("{release} failed its health check."),
        "soak_failed" => format!("{release} failed during soak and traffic was rolled back."),
        "stalled" => format!("Deploy of {release} stalled before completing."),
        "unavailable" => "Required service unavailable.".into(),
        "invalid" => "Invalid configuration.".into(),
        "not_configured" => "Not configured.".into(),
        _ => "Command refused.".into(),
    };
    let is_deploy_failure = matches!(
        code,
        "build_failed" | "start_failed" | "health_failed" | "soak_failed" | "stalled"
    );
    let mut lines = vec![headline];
    if !is_deploy_failure && !detail.is_empty() {
        lines.push(detail);
    }
    if is_deploy_failure {
        lines.push(match str_field(reply, "live") {
            Some(live) if code == "soak_failed" => {
                format!("Traffic is back on {}.", short_sha(live))
            }
            Some(live) => format!("Traffic is still on {}.", short_sha(live)),
            None => "No release is live yet.".into(),
        });
    }
    lines
}

fn render_deploy(reply: &Map<String, Value>, rollback: bool) -> Vec<String> {
    let sha = short_sha(str_field(reply, "sha").unwrap_or("?"));
    let mut lines = vec![if rollback {
        format!("Rolled back to {sha}.")
    } else {
        format!("{sha} is live.")
    }];
    if reply.get("settled") == Some(&Value::Bool(false)) {
        lines.push(
            "The previous release stays running during the soak window for automatic rollback."
                .into(),
        );
    }
    lines
}

fn action_description(verb: &str) -> &'static str {
    match verb {
        "build" => "building the new release",
        "replace" => "updating in-place services",
        "start" => "starting the new release",
        "admit" => "switching traffic to the new release",
        "confirm" => "confirming the new release",
        "reject" => "marking a release as failed",
        "retire" => "retiring the previous release",
        "evict" => "removing a failed release",
        _ => "reconciling",
    }
}

fn render_status(reply: &Map<String, Value>) -> Vec<String> {
    let target = str_field(reply, "want").map(short_sha).unwrap_or_default();
    let pinned = reply.get("pinned") == Some(&Value::Bool(true));
    let mut lines = vec![match str_field(reply, "live").map(short_sha) {
        Some(live) if pinned && live == target => {
            format!("{live} is live (pinned by rollback until a new commit is pushed).")
        }
        Some(live) if pinned => {
            format!("{live} is live; rolling back to pinned release {target}.")
        }
        Some(live) if live == target => {
            format!("{live} is live (matches branch head).")
        }
        Some(live) => format!("{live} is live; branch head is {target}."),
        None if pinned => format!("No release is live; target is pinned release {target}."),
        None => format!("No release is live; branch head is {target}."),
    }];
    if let Some(verb) = str_field(reply, "pending") {
        lines.push(format!("Pending: {}.", action_description(verb)));
    }
    match str_field(reply, "in_place") {
        Some("passing") => lines.push("In-place services are healthy.".into()),
        Some("failing") => lines.push("In-place services are unhealthy.".into()),
        _ => {}
    }
    let releases = reply
        .get("releases")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if !releases.is_empty() {
        lines.push(String::new());
        lines.push("Releases:".into());
        let rows: Vec<Vec<String>> = releases
            .iter()
            .map(|release| {
                let field = |name: &str| release.get(name).and_then(Value::as_str).unwrap_or("");
                let role = field("role");
                let health = match field("health") {
                    "passing" => "healthy",
                    "failing" => "unhealthy",
                    _ => "unknown",
                };
                let verdict = match release.get("verdict") {
                    Some(Value::String(passed)) if passed == "passed" => "passed".to_owned(),
                    Some(Value::Object(failed)) => {
                        match failed.get("failed").and_then(Value::as_str) {
                            Some("build_failed") => "build failed".into(),
                            Some("start_failed") => "start failed".into(),
                            Some("health_failed") => "health check failed".into(),
                            Some("soak_failed") => "soak failed".into(),
                            _ => "failed".into(),
                        }
                    }
                    _ => String::new(),
                };
                vec![
                    short_sha(field("sha")),
                    role.into(),
                    health.into(),
                    verdict,
                ]
            })
            .collect();
        lines.extend(render_table(&rows));
    }
    lines
}

fn render_logs(reply: &Map<String, Value>) -> Vec<String> {
    let release = short_sha(str_field(reply, "release").unwrap_or("?"));
    let mut lines = vec![format!("Logs for {release}:")];
    for log in reply
        .get("logs")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let service = log.get("service").and_then(Value::as_str).unwrap_or("?");
        lines.push(String::new());
        lines.push(format!("── {service} ──"));
        let entries: Vec<&str> = log
            .get("lines")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        if entries.is_empty() {
            lines.push("(no output)".into());
        }
        lines.extend(entries.into_iter().map(str::to_owned));
    }
    lines
}

fn change_label(change: &str) -> &str {
    match change {
        "created" => "Created",
        "updated" => "Updated",
        "kept" => "Unchanged",
        "would create" => "Would create",
        other => other,
    }
}

fn render_init(reply: &Map<String, Value>) -> Vec<String> {
    let app = str_field(reply, "app").unwrap_or("app");
    let stage = str_field(reply, "stage").unwrap_or("prod");
    let branch = str_field(reply, "branch").unwrap_or("main");
    let mut lines = vec![format!(
        "Initialized {app} (stage `{stage}`, branch `{branch}`)."
    )];
    let rows: Vec<Vec<String>> = reply
        .get("steps")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|step| {
            let field = |name: &str| step.get(name).and_then(Value::as_str).unwrap_or("");
            vec![
                change_label(field("change")).to_owned(),
                field("what").to_owned(),
                field("at").to_owned(),
            ]
        })
        .collect();
    if !rows.is_empty() {
        lines.push(String::new());
        lines.extend(render_table(&rows));
    }
    lines
}

fn render_add(reply: &Map<String, Value>) -> Vec<String> {
    let item = str_field(reply, "item").unwrap_or("item");
    let files: Vec<&Value> = reply
        .get("files")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .collect();
    let dry_run = files.iter().any(|file| file.get("content").is_some());
    let mut lines = vec![if dry_run {
        format!("Dry run for `funade add {item}` (no files written):")
    } else {
        format!("Added {item}.")
    }];
    if let Some(source) = str_field(reply, "source") {
        lines.push(format!("Source: {source}"));
    }
    lines.push(String::new());
    let rows: Vec<Vec<String>> = files
        .iter()
        .map(|file| {
            let field = |name: &str| file.get(name).and_then(Value::as_str).unwrap_or("");
            vec![
                change_label(field("change")).to_owned(),
                field("target").to_owned(),
            ]
        })
        .collect();
    lines.extend(render_table(&rows));
    if dry_run {
        for file in &files {
            let target = file.get("target").and_then(Value::as_str).unwrap_or("?");
            let content = file.get("content").and_then(Value::as_str).unwrap_or("");
            lines.push(String::new());
            lines.push(format!("── {target} ──"));
            lines.push(content.trim_end().to_owned());
        }
    }
    let flags: Vec<&Value> = reply
        .get("flags")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .collect();
    if !flags.is_empty() {
        lines.push(String::new());
        lines.push("Review these privileged settings before deploying:".into());
        let rows: Vec<Vec<String>> = flags
            .iter()
            .map(|flag| {
                let target = flag.get("target").and_then(Value::as_str).unwrap_or("?");
                let line = flag.get("line").and_then(Value::as_u64).unwrap_or(0);
                let what = flag.get("what").and_then(Value::as_str).unwrap_or("");
                vec![format!("{target}:{line}"), what.to_owned()]
            })
            .collect();
        lines.extend(render_table(&rows));
    }
    lines
}
