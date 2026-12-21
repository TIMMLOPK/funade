use std::collections::BTreeSet;
use std::fs;
use std::io::{self, BufRead, Write};
use std::path::{Component, Path, PathBuf};

use serde::Serialize;
use serde_json::{Value, json};

use crate::command::Output;
use crate::contract::{Code, Failure, Hint, Reply};
use crate::host::run;

include!(concat!(env!("OUT_DIR"), "/registry.rs"));

pub const PROXY: &str = "proxy";
pub const CADDYFILE: &str = "Caddyfile";
pub const COMPOSE_FILES: [&str; 4] = [
    "compose.yaml",
    "compose.yml",
    "docker-compose.yaml",
    "docker-compose.yml",
];
const MAX_BYTES: &str = "1048576";
const NOT_FILES: [&str; 7] = [
    "dependencies",
    "devDependencies",
    "registryDependencies",
    "envVars",
    "css",
    "cssVars",
    "tailwind",
];
const EXAMPLE_DOMAIN: &str = "example.com";

#[derive(Clone, Debug, Default)]
pub struct Request {
    pub item: String,
    pub domain: Option<String>,
    pub service: Option<String>,
    pub folder: Option<String>,
    pub yes: bool,
    pub dry_run: bool,
}

impl Request {
    fn rerun_args(&self) -> String {
        match &self.folder {
            Some(folder) => format!("{} --dir {folder}", self.item),
            None => self.item.clone(),
        }
    }
}

pub trait Confirm {
    fn confirm(&mut self, review: &str) -> Option<bool>;
}

pub struct Terminal {
    pub interactive: bool,
}

impl Confirm for Terminal {
    fn confirm(&mut self, review: &str) -> Option<bool> {
        if !self.interactive {
            return None;
        }
        let mut err = io::stderr();
        write!(err, "{review}Write these files? [y/N] ").ok()?;
        err.flush().ok()?;
        let mut line = String::new();
        io::stdin().lock().read_line(&mut line).ok()?;
        Some(matches!(line.trim(), "y" | "Y" | "yes" | "Yes"))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    BuiltIn(String),
    Url(String),
    File(PathBuf),
}

impl Source {
    fn label(&self) -> String {
        match self {
            Source::BuiltIn(name) => format!("built in: {name}"),
            Source::Url(url) => url.clone(),
            Source::File(path) => path.display().to_string(),
        }
    }

    fn trusted(&self) -> bool {
        matches!(self, Source::BuiltIn(_))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub name: String,
    pub files: Vec<File>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct File {
    pub target: String,
    pub content: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Flag {
    pub target: String,
    pub line: usize,
    pub what: String,
}

#[derive(Debug, Serialize)]
pub struct FileOutcome {
    pub target: String,
    pub change: &'static str,
    pub bytes: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct AddResult {
    pub item: String,
    pub source: String,
    pub files: Vec<FileOutcome>,
    pub flags: Vec<Flag>,
}

pub fn names() -> Vec<&'static str> {
    BUILT_IN.iter().map(|(name, _)| *name).collect()
}

pub fn built_in(name: &str) -> Option<Item> {
    let (_, text) = BUILT_IN.iter().find(|(known, _)| *known == name)?;
    Some(parse(text).expect("a built-in item is valid"))
}

pub fn root_of(dir: &Path) -> PathBuf {
    run("git", &["rev-parse", "--show-toplevel"], dir)
        .ok()
        .map(|top| PathBuf::from(top.trim()))
        .filter(|top| !top.as_os_str().is_empty())
        .unwrap_or_else(|| dir.to_path_buf())
}

pub fn run_in(request: &Request, dir: &Path, confirm: &mut dyn Confirm) -> Output {
    let root = root_of(dir);
    let result = if request.item == PROXY {
        proxy(request, &root)
    } else {
        add(request, dir, &root, confirm)
    };
    match result {
        Ok(reply) => reply.into(),
        Err(output) => output,
    }
}

fn add(
    request: &Request,
    dir: &Path,
    root: &Path,
    confirm: &mut dyn Confirm,
) -> Result<Reply<AddResult>, Output> {
    if request.domain.is_some() || request.service.is_some() {
        return Err(refused(
            "--domain and --service go with `funade add proxy`",
            vec![hint(
                &format!("funade add {PROXY} --domain {EXAMPLE_DOMAIN}"),
                "write the Caddyfile once the app files are in place",
            )],
        ));
    }
    let source = resolve(&request.item, dir, root)?;
    let text = load(&source)?;
    let item = parse(&text).map_err(|problem| {
        failed(
            Failure {
                code: Code::Invalid,
                ..Failure::refused(format!(
                    "{} is not a valid registry item: {problem}",
                    source.label()
                ))
            },
            vec![hint(
                &format!("funade add {}", names().join("|")),
                "add a built-in item instead",
            )],
        )
    })?;
    let item = match &request.folder {
        Some(folder) => into_folder(item, &validate_dir(folder, root)?),
        None => item,
    };
    let detected_flags = scan_flags(&item);
    let writes = plan_writes(&item, root)?;
    let label = source.label();
    if request.dry_run {
        return Ok(build_reply(
            &item,
            &request.rerun_args(),
            label,
            writes,
            detected_flags,
            true,
            root,
        ));
    }
    if !source.trusted() && !request.yes {
        let summary = format_review(&item, &label, &writes, &detected_flags);
        match confirm.confirm(&summary) {
            Some(true) => {}
            Some(false) => {
                return Err(refused(
                    "nothing was written: confirmation declined",
                    vec![],
                ));
            }
            None => {
                let rerun = format!("funade add {}", request.rerun_args());
                return Err(refused(
                    format!(
                        "{label} is not a built-in item and requires confirmation; nothing was written"
                    ),
                    vec![
                        hint(
                            &format!("{rerun} --dry-run"),
                            "inspect every file and flagged setting before writing",
                        ),
                        hint(
                            &format!("{rerun} --yes"),
                            "write the files after reviewing them",
                        ),
                    ],
                ));
            }
        }
    }
    apply_writes(&writes, root)?;
    Ok(build_reply(
        &item,
        &request.rerun_args(),
        label,
        writes,
        detected_flags,
        false,
        root,
    ))
}

fn validate_dir(folder: &str, root: &Path) -> Result<String, Output> {
    let folder = safe_target(folder).map_err(|reason| refused(format!("--dir: {reason}"), vec![]))?;
    if !root.join(&folder).is_dir() {
        return Err(refused(
            format!(
                "--dir: folder `{folder}` does not exist in this repository; pass the folder containing the app code"
            ),
            vec![],
        ));
    }
    Ok(folder)
}

pub fn into_folder(item: Item, folder: &str) -> Item {
    let files = item
        .files
        .into_iter()
        .map(|file| {
            if is_compose(&file.target) && !file.target.contains('/') {
                File {
                    content: rebase(&file.content, folder),
                    target: file.target,
                }
            } else {
                File {
                    target: format!("{folder}/{}", file.target),
                    content: file.content,
                }
            }
        })
        .collect();
    Item {
        name: item.name,
        files,
    }
}

pub fn rebase(compose: &str, folder: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    for line in compose.lines() {
        let body = line.trim_start();
        let indent = &line[..line.len() - body.len()];
        let moved = ["build:", "context:"].iter().find_map(|key| {
            let value = body.strip_prefix(key)?.trim();
            let value = value.trim_matches(|c| c == '"' || c == '\'');
            let rest = match value {
                "." | "./" => String::new(),
                _ => format!("/{}", value.strip_prefix("./")?.trim_end_matches('/')),
            };
            Some(format!("{indent}{key} ./{folder}{rest}"))
        });
        out.push(moved.unwrap_or_else(|| line.to_owned()));
    }
    let mut text = out.join("\n");
    if compose.ends_with('\n') {
        text.push('\n');
    }
    text
}

pub fn resolve(item: &str, dir: &Path, root: &Path) -> Result<Source, Output> {
    if let Some(rest) = item.strip_prefix('@') {
        return namespaced(item, rest, root);
    }
    if item.starts_with("https://") {
        return Ok(Source::Url(item.to_owned()));
    }
    if item.contains("://") {
        return Err(refused(
            format!("`{item}` is not fetched: funade fetches items over https only"),
            vec![],
        ));
    }
    if item.contains('/') || item.ends_with(".json") || item.starts_with('.') {
        let path = if dir == Path::new(".") {
            PathBuf::from(item)
        } else {
            dir.join(item)
        };
        return Ok(Source::File(path));
    }
    if built_in(item).is_some() {
        return Ok(Source::BuiltIn(item.to_owned()));
    }
    Err(refused(
        format!(
            "there is no built-in item `{item}`; the built-in items are: {}, and `{PROXY}` writes a Caddyfile",
            names().join(", ")
        ),
        names()
            .into_iter()
            .map(|name| hint(&format!("funade add {name}"), &built_in_description(name)))
            .collect(),
    ))
}

fn built_in_description(name: &str) -> String {
    BUILT_IN
        .iter()
        .find(|(known, _)| *known == name)
        .and_then(|(_, text)| serde_json::from_str::<Value>(text).ok())
        .and_then(|item| item["description"].as_str().map(str::to_owned))
        .unwrap_or_default()
}

fn namespaced(item: &str, rest: &str, root: &Path) -> Result<Source, Output> {
    let Some((namespace, name)) = rest
        .split_once('/')
        .filter(|(ns, name)| !ns.is_empty() && !name.is_empty())
    else {
        return Err(refused(
            format!("`{item}` is not a namespaced item; write it like @acme/laravel"),
            vec![],
        ));
    };
    let file = root.join("components.json");
    let missing = |why: String| {
        refused(
            format!("funade cannot find the registry `@{namespace}`: {why}"),
            vec![hint(
                "funade add https://example.com/r/<name>.json",
                "add the item by its URL instead",
            )],
        )
    };
    let text = fs::read_to_string(&file).map_err(|_| {
        missing(format!(
            "there is no {} with a `registries` map",
            file.display()
        ))
    })?;
    let config: Value = serde_json::from_str(&text)
        .map_err(|e| missing(format!("{} is not JSON: {e}", file.display())))?;
    let key = format!("@{namespace}");
    let entry = &config["registries"][&key];
    let Some(template) = entry.as_str() else {
        let why = if entry.is_null() {
            format!("{} maps no registry `{key}`", file.display())
        } else {
            format!(
                "{} maps `{key}` to an object; funade reads only a URL string like \"https://example.com/r/{{name}}.json\"",
                file.display()
            )
        };
        return Err(missing(why));
    };
    if !template.contains("{name}") {
        return Err(missing(format!(
            "the URL for `{key}` in {} has no {{name}} to fill in",
            file.display()
        )));
    }
    let resolved = template.replace("{name}", name);
    if resolved.starts_with('@') {
        return Err(missing(format!("`{key}` maps to another namespace")));
    }
    resolve(&resolved, root, root)
}

fn load(source: &Source) -> Result<String, Output> {
    match source {
        Source::BuiltIn(name) => Ok(BUILT_IN
            .iter()
            .find(|(known, _)| known == name)
            .map(|(_, text)| (*text).to_owned())
            .expect("a resolved built-in item exists")),
        Source::File(path) => fs::read_to_string(path)
            .map_err(|e| refused(format!("{} cannot be read: {e}", path.display()), vec![])),
        Source::Url(url) => run(
            "curl",
            &[
                "--fail",
                "--silent",
                "--show-error",
                "--location",
                "--proto",
                "=https",
                "--proto-redir",
                "=https",
                "--max-time",
                "30",
                "--max-filesize",
                MAX_BYTES,
                "--",
                url,
            ],
            Path::new("."),
        )
        .map_err(|error| {
            failed(
                Failure {
                    code: Code::Unavailable,
                    ..Failure::refused(format!("fetching {url} failed: {error}"))
                },
                vec![hint(
                    &format!("curl -fsSL {url}"),
                    "check that the URL serves the item's JSON",
                )],
            )
        }),
    }
}

pub fn parse(text: &str) -> Result<Item, String> {
    let item: Value = serde_json::from_str(text).map_err(|e| format!("it is not JSON: {e}"))?;
    if !item.is_object() {
        return Err("it is not a JSON object".into());
    }
    for field in NOT_FILES {
        let value = &item[field];
        let empty = match value {
            Value::Null => true,
            Value::Array(list) => list.is_empty(),
            Value::Object(map) => map.is_empty(),
            _ => false,
        };
        if !empty {
            return Err(format!(
                "it sets `{field}`, and funade only writes files; it never installs or changes anything else"
            ));
        }
    }
    let name = item["name"].as_str().unwrap_or("item").to_owned();
    let files = item["files"]
        .as_array()
        .filter(|files| !files.is_empty())
        .ok_or("it lists no files")?;
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for file in files {
        let path = file["path"].as_str().unwrap_or("a file");
        let kind = file["type"].as_str().unwrap_or("");
        if kind != "registry:file" {
            return Err(format!(
                "{path} has type `{kind}`; funade adds only files of type `registry:file`"
            ));
        }
        let target = file["target"]
            .as_str()
            .ok_or_else(|| format!("{path} has no `target`"))?;
        let target = safe_target(target).map_err(|why| format!("{path}: {why}"))?;
        let content = file["content"]
            .as_str()
            .ok_or_else(|| format!("{path} has no `content`"))?;
        if !seen.insert(target.clone()) {
            return Err(format!("two files target {target}"));
        }
        out.push(File {
            target,
            content: content.to_owned(),
        });
    }
    Ok(Item { name, files: out })
}

pub fn safe_target(target: &str) -> Result<String, String> {
    let trimmed = target.strip_prefix("~/").unwrap_or(target);
    let wrong = |why: &str| Err(format!("the target `{target}` {why}"));
    if trimmed.is_empty() || trimmed.contains('\\') || trimmed.contains('\0') {
        return wrong("is empty or holds a backslash");
    }
    let mut parts = Vec::new();
    for component in Path::new(trimmed).components() {
        match component {
            Component::Normal(part) => {
                let part = part.to_string_lossy();
                if part == ".git" {
                    return wrong("lands inside .git");
                }
                parts.push(part.into_owned());
            }
            Component::CurDir => {}
            Component::ParentDir => return wrong("climbs out of the repository with .."),
            Component::RootDir | Component::Prefix(_) => return wrong("is an absolute path"),
        }
    }
    if parts.is_empty() {
        return wrong("names no file");
    }
    Ok(parts.join("/"))
}

pub fn is_compose(target: &str) -> bool {
    let name = target.rsplit('/').next().unwrap_or(target);
    COMPOSE_FILES.contains(&name)
}

pub fn scan_flags(item: &Item) -> Vec<Flag> {
    let mut found = Vec::new();
    for file in item.files.iter().filter(|file| is_compose(&file.target)) {
        for (index, line) in file.content.lines().enumerate() {
            if let Some(what) = detect_risky_setting(line) {
                found.push(Flag {
                    target: file.target.clone(),
                    line: index + 1,
                    what,
                });
            }
        }
    }
    found
}

fn detect_risky_setting(line: &str) -> Option<String> {
    let text = line.split(" #").next().unwrap_or(line).trim();
    let unquote = |value: &str| {
        value
            .trim()
            .trim_matches(|c| c == '"' || c == '\'')
            .to_owned()
    };
    if let Some((key, value)) = text.split_once(':') {
        let key = key.trim().trim_start_matches("- ");
        let value = unquote(value);
        match (key, value.as_str()) {
            ("privileged", "true") => {
                return Some("runs a container privileged, with full access to the server".into());
            }
            ("network_mode" | "pid" | "ipc" | "userns_mode" | "cgroup", "host") => {
                let what = match key {
                    "network_mode" => "network",
                    "pid" => "processes",
                    "ipc" => "shared memory",
                    "userns_mode" => "user namespace",
                    _ => "cgroup",
                };
                return Some(format!(
                    "gives a container the server's own {what} ({key}: host)"
                ));
            }
            ("cap_add", _) => return Some("adds Linux capabilities to a container".into()),
            ("devices", _) => return Some("passes server devices into a container".into()),
            ("security_opt", _) => return Some("changes a container's security profile".into()),
            ("source", path) if host_path(path) => {
                return Some(format!("mounts the server path {path} into a container"));
            }
            _ => {}
        }
    }
    if text.contains("docker.sock") {
        return Some(
            "mounts the Docker socket, which controls every container on the server".into(),
        );
    }
    if let Some(entry) = text.strip_prefix("- ") {
        let entry = unquote(entry);
        if let Some((path, _)) = entry.split_once(':')
            && host_path(path)
        {
            return Some(format!("mounts the server path {path} into a container"));
        }
    }
    None
}

fn host_path(path: &str) -> bool {
    path.starts_with('/')
        || path.starts_with('~')
        || path.starts_with("..")
        || path.starts_with('$')
}

#[derive(Debug)]
pub struct PlannedWrite {
    pub target: String,
    pub content: String,
    pub same: bool,
}

fn plan_writes(item: &Item, root: &Path) -> Result<Vec<PlannedWrite>, Output> {
    let mut writes = Vec::new();
    let mut conflicts = Vec::new();
    for file in &item.files {
        let path = root.join(&file.target);
        let same = match fs::read_to_string(&path) {
            Ok(existing) if existing == file.content => true,
            Ok(_) => {
                conflicts.push(file.target.clone());
                continue;
            }
            Err(_) if path.exists() => {
                conflicts.push(file.target.clone());
                continue;
            }
            Err(_) => false,
        };
        writes.push(PlannedWrite {
            target: file.target.clone(),
            content: file.content.clone(),
            same,
        });
    }
    if conflicts.is_empty() {
        return Ok(writes);
    }
    Err(refused(
        format!(
            "nothing was written: {} already exist{} with different content, and funade never overwrites existing files",
            conflicts.join(", "),
            if conflicts.len() == 1 { "s" } else { "" }
        ),
        vec![hint(
            &format!("git mv {} {}.old", conflicts[0], conflicts[0]),
            "move the existing file aside, add the item, then merge your changes back",
        )],
    ))
}

fn apply_writes(writes: &[PlannedWrite], root: &Path) -> Result<(), Output> {
    for step in writes.iter().filter(|step| !step.same) {
        let path = root.join(&step.target);
        let wrote = path
            .parent()
            .map_or(Ok(()), fs::create_dir_all)
            .and_then(|()| fs::write(&path, &step.content));
        if let Err(error) = wrote {
            return Err(refused(
                format!("writing {} failed: {error}", path.display()),
                vec![],
            ));
        }
    }
    Ok(())
}

fn format_review(item: &Item, label: &str, writes: &[PlannedWrite], flags: &[Flag]) -> String {
    let mut text = format!("{} from {label} would write:\n", item.name);
    for step in writes {
        let note = if step.same {
            "already exists, unchanged"
        } else {
            "new"
        };
        text.push_str(&format!(
            "  {}  ({} bytes, {note})\n",
            step.target,
            step.content.len()
        ));
    }
    if !flags.is_empty() {
        text.push_str("Review these settings before confirming:\n");
        for flag in flags {
            text.push_str(&format!("  {}:{}  {}\n", flag.target, flag.line, flag.what));
        }
    }
    text.push_str("Nothing from the item runs. Inspect the full files with --dry-run.\n");
    text
}

fn build_reply(
    item: &Item,
    rerun: &str,
    source: String,
    writes: Vec<PlannedWrite>,
    flags: Vec<Flag>,
    dry_run: bool,
    root: &Path,
) -> Reply<AddResult> {
    let created: Vec<String> = writes
        .iter()
        .filter(|step| !step.same)
        .map(|step| step.target.clone())
        .collect();
    let routed = writes.iter().any(|step| is_compose(&step.target));
    let files = writes
        .into_iter()
        .map(|step| FileOutcome {
            change: match (step.same, dry_run) {
                (true, _) => "kept",
                (false, true) => "would create",
                (false, false) => "created",
            },
            bytes: step.content.len(),
            content: dry_run.then_some(step.content),
            target: step.target,
        })
        .collect();
    let mut next = Vec::new();
    if dry_run {
        next.push(hint(
            &format!(
                "funade add {rerun}{}",
                if source.starts_with("built in") {
                    ""
                } else {
                    " --yes"
                }
            ),
            "write these files after reviewing them",
        ));
    } else {
        if routed && !root.join(CADDYFILE).exists() {
            next.push(hint(
                &format!("funade add {PROXY} --domain {EXAMPLE_DOMAIN}"),
                "route a domain to the web service (its DNS must point at the server)",
            ));
        }
        if !created.is_empty() {
            next.push(commit_hint(&created));
        }
    }
    Reply {
        ok: true,
        body: AddResult {
            item: item.name.clone(),
            source,
            files,
            flags,
        },
        next,
    }
}

pub fn commit_hint(created: &[String]) -> Hint {
    hint(
        &format!(
            "git add {} && git commit -m \"Add deploy files\"",
            created.join(" ")
        ),
        "commit the new files; the server deploys only what is committed and pushed",
    )
}

pub fn compose_file(root: &Path) -> Option<String> {
    COMPOSE_FILES
        .iter()
        .find(|name| root.join(name).is_file())
        .map(|name| (*name).to_owned())
}

pub fn routed_services(compose: &str) -> Vec<String> {
    let mut services = Vec::new();
    let mut inside = false;
    let mut indent: Option<usize> = None;
    let mut current: Option<(String, bool)> = None;
    for line in compose.lines() {
        let text = line.split(" #").next().unwrap_or(line);
        if text.trim().is_empty() || text.trim_start().starts_with('#') {
            continue;
        }
        let depth = text.len() - text.trim_start().len();
        if depth == 0 {
            if let Some((name, true)) = current.take() {
                services.push(name);
            }
            inside = text.trim_end() == "services:";
            indent = None;
            continue;
        }
        if !inside {
            continue;
        }
        let level = *indent.get_or_insert(depth);
        if depth == level {
            if let Some((name, true)) = current.take() {
                services.push(name);
            }
            let name = text
                .trim()
                .trim_end_matches(':')
                .trim_matches(|c| c == '"' || c == '\'');
            current = Some((name.to_owned(), false));
        } else if depth > level
            && let Some((_, routed)) = current.as_mut()
        {
            let key = text.trim();
            if key.starts_with("expose:") || key.starts_with("ports:") {
                *routed = true;
            }
        }
    }
    if let Some((name, true)) = current {
        services.push(name);
    }
    services
}

pub fn valid_domain(domain: &str) -> bool {
    if let Some(port) = domain.strip_prefix(':') {
        return !port.is_empty() && port.len() <= 5 && port.chars().all(|c| c.is_ascii_digit());
    }
    let host = domain.strip_prefix("*.").unwrap_or(domain);
    !host.is_empty()
        && host.len() <= 253
        && host.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        })
}

pub fn caddyfile(domain: &str, service: &str) -> String {
    format!("{domain} {{\n    encode gzip zstd\n    import funade/{service}.caddy\n}}\n")
}

fn proxy(request: &Request, root: &Path) -> Result<Reply<AddResult>, Output> {
    if request.folder.is_some() {
        return Err(refused(
            "--dir goes with an item; the Caddyfile always sits at the root of the repository",
            vec![],
        ));
    }
    let domain_hint = hint(
        &format!("funade add {PROXY} --domain {EXAMPLE_DOMAIN}"),
        "specify the domain for this app (its DNS must point at the server)",
    );
    let Some(domain) = request.domain.as_deref().map(str::to_lowercase) else {
        return Err(refused(
            "specify the domain for this app with --domain",
            vec![domain_hint],
        ));
    };
    if !valid_domain(&domain) {
        return Err(refused(
            format!(
                "`{domain}` is not a valid domain; use a format like app.example.com, or :80 for plain HTTP"
            ),
            vec![domain_hint],
        ));
    }
    let service = match &request.service {
        Some(service) => {
            if service.is_empty()
                || !service
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
            {
                return Err(refused(
                    format!("`{service}` is not a Compose service name"),
                    vec![],
                ));
            }
            service.clone()
        }
        None => routed_service(root, &domain)?,
    };
    let item = Item {
        name: PROXY.into(),
        files: vec![File {
            target: CADDYFILE.into(),
            content: caddyfile(&domain, &service),
        }],
    };
    let writes = plan_writes(&item, root)?;
    if !request.dry_run {
        apply_writes(&writes, root)?;
    }
    let rerun = match &request.domain {
        Some(domain) => format!("{PROXY} --domain {domain}"),
        None => PROXY.into(),
    };
    Ok(build_reply(
        &item,
        &rerun,
        "built in: proxy".into(),
        writes,
        vec![],
        request.dry_run,
        root,
    ))
}

fn routed_service(root: &Path, domain: &str) -> Result<String, Output> {
    let Some(name) = compose_file(root) else {
        return Err(refused(
            "there is no compose.yaml yet, so there is no service to route",
            names()
                .into_iter()
                .take(5)
                .map(|item| hint(&format!("funade add {item}"), &built_in_description(item)))
                .collect(),
        ));
    };
    let text = fs::read_to_string(root.join(&name))
        .map_err(|e| refused(format!("{name} cannot be read: {e}"), vec![]))?;
    let mut services = routed_services(&text);
    match services.len() {
        1 => Ok(services.remove(0)),
        0 => Err(refused(
            format!(
                "no service in {name} lists `expose` or `ports`, so funade cannot tell which one serves the web; name it with --service"
            ),
            vec![hint(
                &format!("funade add {PROXY} --domain {domain} --service web"),
                "route the domain to the service that serves HTTP",
            )],
        )),
        _ => Err(refused(
            format!(
                "{name} has more than one service with a port ({}); name the one that serves {domain} with --service",
                services.join(", ")
            ),
            services
                .iter()
                .map(|service| {
                    hint(
                        &format!("funade add {PROXY} --domain {domain} --service {service}"),
                        &format!("route {domain} to {service}"),
                    )
                })
                .collect(),
        )),
    }
}

pub fn detect(root: &Path) -> Vec<&'static str> {
    let has = |name: &str| root.join(name).is_file();
    let mut found = Vec::new();
    if has("package.json") {
        let package: Value = fs::read_to_string(root.join("package.json"))
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or(Value::Null);
        let depends = |name: &str| {
            ["dependencies", "devDependencies"]
                .iter()
                .any(|field| package[field].get(name).is_some())
        };
        let starts = package["scripts"].get("start").is_some();
        let builds_static = depends("astro") || depends("vite");
        found.push(if builds_static && !starts {
            "static"
        } else {
            "node"
        });
    }
    if has("pyproject.toml") || has("requirements.txt") {
        found.push("python");
    }
    if has("go.mod") {
        found.push("go");
    }
    if has("Cargo.toml") {
        found.push("rust");
    }
    found
}

pub struct AutoFillResult {
    pub steps: Vec<Value>,
    pub next: Vec<Hint>,
}

pub fn fill_missing(root: &Path, domain: &mut dyn FnMut() -> Option<String>) -> AutoFillResult {
    let mut result = AutoFillResult {
        steps: Vec::new(),
        next: Vec::new(),
    };
    let mut created = Vec::new();
    let step =
        |what: &str, at: &str, change: &str| json!({"what": what, "at": at, "change": change});
    if compose_file(root).is_none() {
        match detect(root).as_slice() {
            [name] => {
                let item = built_in(name).expect("a detected item is built in");
                for file in &item.files {
                    let path = root.join(&file.target);
                    if path.exists() {
                        result.steps.push(step("app files", &file.target, "kept"));
                        continue;
                    }
                    let wrote = path
                        .parent()
                        .map_or(Ok(()), fs::create_dir_all)
                        .and_then(|()| fs::write(&path, &file.content));
                    match wrote {
                        Ok(()) => {
                            result
                                .steps
                                .push(step("app files", &file.target, "created"));
                            created.push(file.target.clone());
                        }
                        Err(error) => result.next.push(hint(
                            &format!("funade add {name}"),
                            &format!("writing {} failed ({error}); try again", file.target),
                        )),
                    }
                }
            }
            [] => result.next.push(hint(
                "funade add <stack>",
                &format!(
                    "write the Dockerfile and compose.yaml before pushing; available stacks: {}",
                    names().join(", ")
                ),
            )),
            detected => result.next.extend(detected.iter().map(|name| {
                hint(
                    &format!("funade add {name}"),
                    &format!(
                        "write the Dockerfile and compose.yaml before pushing: {}",
                        built_in_description(name)
                    ),
                )
            })),
        }
    }
    if compose_file(root).is_some() && !root.join(CADDYFILE).exists() {
        let routed = compose_file(root)
            .and_then(|name| fs::read_to_string(root.join(name)).ok())
            .map(|text| routed_services(&text))
            .unwrap_or_default();
        let selected_domain = match routed.as_slice() {
            [_] => domain().filter(|domain| valid_domain(domain)),
            _ => None,
        };
        match (routed.as_slice(), selected_domain) {
            ([service], Some(domain)) => {
                match fs::write(root.join(CADDYFILE), caddyfile(&domain, service)) {
                    Ok(()) => {
                        result.steps.push(step("proxy", CADDYFILE, "created"));
                        created.push(CADDYFILE.into());
                    }
                    Err(error) => result.next.push(hint(
                        &format!("funade add {PROXY} --domain {domain}"),
                        &format!("writing the Caddyfile failed ({error}); try again"),
                    )),
                }
            }
            ([], _) => {}
            _ => result.next.push(hint(
                &format!("funade add {PROXY} --domain {EXAMPLE_DOMAIN}"),
                "route a domain to the web service (its DNS must point at the server)",
            )),
        }
    }
    if !created.is_empty() {
        result.next.push(commit_hint(&created));
    }
    result
}

pub fn prompt_domain(interactive: bool) -> Option<String> {
    if !interactive {
        return None;
    }
    let mut err = io::stderr();
    writeln!(
        err,
        "Which domain serves this app? Its DNS must point at the server. Leave it empty to skip."
    )
    .ok()?;
    for _ in 0..3 {
        write!(err, "domain: ").ok()?;
        err.flush().ok()?;
        let mut line = String::new();
        io::stdin().lock().read_line(&mut line).ok()?;
        let domain = line.trim().to_lowercase();
        if domain.is_empty() {
            return None;
        }
        if valid_domain(&domain) {
            return Some(domain);
        }
        writeln!(
            err,
            "`{domain}` is not a domain; write it like app.example.com"
        )
        .ok()?;
    }
    None
}

fn hint(cmd: &str, reason: &str) -> Hint {
    Hint {
        cmd: cmd.into(),
        reason: reason.into(),
    }
}

fn failed(failure: Failure, next: Vec<Hint>) -> Output {
    Reply {
        ok: false,
        body: failure,
        next,
    }
    .into()
}

fn refused(detail: impl Into<String>, next: Vec<Hint>) -> Output {
    failed(Failure::refused(detail), next)
}
