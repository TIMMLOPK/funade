use std::fs::{self, OpenOptions};
use std::io::{self, BufRead, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command as Process, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};

use serde::Serialize;

use crate::host::fs::remove_file_if_present;
use crate::remote::host_of;

const MOST_LISTED: usize = 9;
const TRIES: usize = 3;
static TRIALS: AtomicU32 = AtomicU32::new(0);

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Resolved {
    pub host: String,
    pub user: String,
    pub port: String,
    pub keys: Vec<String>,
}

pub trait Ssh {
    fn resolve(&self, dest: &str) -> Option<Resolved>;
    fn logs_in(&self, dest: &str, key: &Path) -> bool;
}

pub struct SystemSsh;

impl Ssh for SystemSsh {
    fn resolve(&self, dest: &str) -> Option<Resolved> {
        let ran = Process::new("ssh")
            .args(["-G", "--", dest])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .ok()
            .filter(|ran| ran.status.success())?;
        let text = String::from_utf8_lossy(&ran.stdout);
        let values = |name: &str| {
            text.lines()
                .filter_map(|line| line.strip_prefix(name)?.strip_prefix(' '))
                .map(str::to_owned)
                .collect::<Vec<_>>()
        };
        let value = |name: &str| values(name).into_iter().next();
        let home = std::env::var_os("HOME").map(PathBuf::from);
        let keys = values("identityfile")
            .into_iter()
            .filter(|key| match (key.strip_prefix("~/"), &home) {
                (Some(rest), Some(home)) => home.join(rest).is_file(),
                _ => Path::new(key).is_file(),
            })
            .collect();
        Some(Resolved {
            host: value("hostname")?,
            user: value("user")?,
            port: value("port").unwrap_or_else(|| "22".into()),
            keys,
        })
    }

    fn logs_in(&self, dest: &str, key: &Path) -> bool {
        Process::new("ssh")
            .arg("-i")
            .arg(key)
            .args(["-o", "IdentitiesOnly=yes", "-o", "ConnectTimeout=15"])
            .args(["--", dest, "true"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
    }
}

pub struct Rescue<'a> {
    pub home: &'a Path,
    pub ssh: &'a dyn Ssh,
    pub input: &'a mut dyn BufRead,
    pub out: &'a mut dyn Write,
}

struct Plan {
    alias: String,
    key: PathBuf,
    store: Store,
    block: String,
}

enum Store {
    InPlace,
    Protect,
    Copy(PathBuf),
}

impl Rescue<'_> {
    pub fn run(mut self, dest: &str, name: &str) -> Option<String> {
        let resolved = self.ssh.resolve(dest)?;
        if !resolved.host.eq_ignore_ascii_case(host_of(dest)) {
            self.say(&format!(
                "\n`{dest}` is a Host entry in ~/.ssh/config, and the server refused the keys it names. \
                 Add the server's key file to that entry as `IdentityFile`, then run init again."
            ));
            return None;
        }
        self.say(
            "\nThe server didn't accept any of your SSH keys.\n\
             If you log in with Termius or a similar app, the key is stored in that app. \
             Point Funade at the key file: the .pem your cloud provider gave you, or one exported from the app.",
        );
        let key = self.pick(dest)?;
        let plan = self.plan(&resolved, key, name)?;
        self.say(&format!(
            "\nThat key works. With your OK, Funade will:\n{}",
            plan.steps(self.home)
        ));
        if !self.agree("Go ahead? [Y/n] ") {
            self.say(&format!(
                "Nothing was changed. Run init again with --server {} once ~/.ssh/config has that entry.",
                plan.alias
            ));
            return None;
        }
        match plan.apply(self.home) {
            Ok(()) => {
                self.say(&format!(
                    "Done. Funade, git and Terminal now reach the server as `{}`.\n",
                    plan.alias
                ));
                Some(plan.alias)
            }
            Err(error) => {
                self.say(&format!("Setting up ~/.ssh failed: {error}"));
                None
            }
        }
    }

    fn pick(&mut self, dest: &str) -> Option<PathBuf> {
        let listed = candidates(self.home);
        if !listed.is_empty() {
            let lines: Vec<String> = listed
                .iter()
                .enumerate()
                .map(|(at, path)| format!("  {}) {}", at + 1, shown(path, self.home)))
                .collect();
            self.say(&format!("Key files found:\n{}", lines.join("\n")));
        }
        for _ in 0..TRIES {
            let line = self.ask("Key file (number or path, Enter to skip): ")?;
            let Some(path) = chosen(&line, &listed, self.home) else {
                self.say(&format!("There is no file at {}.", line.trim()));
                continue;
            };
            self.say(&format!("Trying {} on {dest}...", shown(&path, self.home)));
            match self.works(dest, &path) {
                Ok(true) => return Some(path),
                Ok(false) => self.say("The server refused that key too."),
                Err(error) => self.say(&format!("Could not read {}: {error}", path.display())),
            }
        }
        None
    }

    fn works(&self, dest: &str, path: &Path) -> io::Result<bool> {
        if protected(path)? {
            return Ok(self.ssh.logs_in(dest, path));
        }
        let trial = std::env::temp_dir().join(format!(
            "funade-key-{}-{}",
            std::process::id(),
            TRIALS.fetch_add(1, Ordering::Relaxed)
        ));
        remove_file_if_present(&trial)?;
        private_copy(path, &trial)?;
        let works = self.ssh.logs_in(dest, &trial);
        fs::remove_file(&trial)?;
        Ok(works)
    }

    fn plan(&mut self, resolved: &Resolved, key: PathBuf, name: &str) -> Option<Plan> {
        let dir = self.home.join(".ssh");
        let taken = fs::read_to_string(dir.join("config")).unwrap_or_default();
        let alias = (1..)
            .map(|n| {
                if n == 1 {
                    name.to_owned()
                } else {
                    format!("{name}-{n}")
                }
            })
            .find(|alias| {
                !names_host(&taken, alias) && !dir.join(format!("{alias}.pem")).exists()
            })?;
        let store = if !key.starts_with(&dir) {
            Store::Copy(dir.join(format!("{alias}.pem")))
        } else if protected(&key).ok()? {
            Store::InPlace
        } else {
            Store::Protect
        };
        let kept = match &store {
            Store::Copy(to) => to.clone(),
            _ => key.clone(),
        };
        let port = if resolved.port == "22" {
            String::new()
        } else {
            format!("  Port {}\n", resolved.port)
        };
        let block = format!(
            "Host {alias}\n  HostName {}\n  User {}\n{port}  IdentityFile {}\n  IdentitiesOnly yes\n",
            resolved.host,
            resolved.user,
            config_path(&kept, self.home),
        );
        Some(Plan {
            alias,
            key,
            store,
            block,
        })
    }

    fn agree(&mut self, prompt: &str) -> bool {
        self.ask(prompt)
            .is_some_and(|line| matches!(line.trim().to_lowercase().as_str(), "" | "y" | "yes"))
    }

    fn ask(&mut self, prompt: &str) -> Option<String> {
        let _ = write!(self.out, "{prompt}");
        let _ = self.out.flush();
        let mut line = String::new();
        match self.input.read_line(&mut line) {
            Ok(0) | Err(_) => None,
            Ok(_) => Some(line),
        }
    }

    fn say(&mut self, text: &str) {
        let _ = writeln!(self.out, "{text}");
    }
}

impl Plan {
    fn steps(&self, home: &Path) -> String {
        let key = shown(&self.key, home);
        let first = match &self.store {
            Store::Copy(to) => format!(
                "  copy {key} to {}, readable only by you\n",
                shown(to, home)
            ),
            Store::Protect => format!("  make {key} readable only by you\n"),
            Store::InPlace => String::new(),
        };
        format!("{first}  add this to ~/.ssh/config:\n\n{}", self.block)
    }

    fn apply(&self, home: &Path) -> io::Result<()> {
        let dir = home.join(".ssh");
        if !dir.exists() {
            fs::create_dir_all(&dir)?;
            fs::set_permissions(&dir, fs::Permissions::from_mode(0o700))?;
        }
        match &self.store {
            Store::Copy(to) => {
                private_copy(&self.key, to)?;
            }
            Store::Protect => fs::set_permissions(&self.key, fs::Permissions::from_mode(0o600))?,
            Store::InPlace => {}
        }
        let config = dir.join("config");
        let had = fs::read_to_string(&config).unwrap_or_default();
        let gap = match had.as_str() {
            "" => "",
            text if text.ends_with("\n\n") => "",
            text if text.ends_with('\n') => "\n",
            _ => "\n\n",
        };
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .mode(0o600)
            .open(&config)?;
        write!(file, "{gap}{}", self.block)
    }
}

fn candidates(home: &Path) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = [".ssh", "Downloads"]
        .iter()
        .filter_map(|dir| fs::read_dir(home.join(dir)).ok())
        .flatten()
        .filter_map(|entry| Some(entry.ok()?.path()))
        .filter(|path| path.extension().is_some_and(|extension| extension == "pem"))
        .collect();
    found.sort();
    found.truncate(MOST_LISTED);
    found
}

fn chosen(line: &str, listed: &[PathBuf], home: &Path) -> Option<PathBuf> {
    let text = line.trim().trim_matches(|c| c == '\'' || c == '"');
    if text.is_empty() {
        return None;
    }
    if let Ok(number) = text.parse::<usize>() {
        return listed.get(number.checked_sub(1)?).cloned();
    }
    let path = match text.strip_prefix("~/") {
        Some(rest) => home.join(rest),
        None => PathBuf::from(text),
    };
    path.is_file().then_some(path)
}

fn protected(path: &Path) -> io::Result<bool> {
    Ok(fs::metadata(path)?.permissions().mode() & 0o077 == 0)
}

fn private_copy(from: &Path, to: &Path) -> io::Result<PathBuf> {
    let text = fs::read(from)?;
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(to)?;
    file.write_all(&text)?;
    Ok(to.to_owned())
}

fn names_host(config: &str, alias: &str) -> bool {
    config.lines().any(|line| {
        let mut words = line.split_whitespace();
        words
            .next()
            .is_some_and(|word| word.eq_ignore_ascii_case("host"))
            && words.any(|word| word == alias)
    })
}

fn shown(path: &Path, home: &Path) -> String {
    path.strip_prefix(home).map_or_else(
        |_| path.display().to_string(),
        |rest| format!("~/{}", rest.display()),
    )
}

fn config_path(path: &Path, home: &Path) -> String {
    let text = shown(path, home);
    if text.contains(char::is_whitespace) {
        format!("\"{text}\"")
    } else {
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    static HOMES: AtomicU32 = AtomicU32::new(0);

    struct FakeSsh {
        tried: RefCell<Vec<PathBuf>>,
    }

    impl Ssh for FakeSsh {
        fn resolve(&self, dest: &str) -> Option<Resolved> {
            let host = if dest == "prod" {
                "203.0.113.7"
            } else {
                host_of(dest)
            };
            Some(Resolved {
                host: host.to_lowercase(),
                user: "ec2-user".into(),
                port: if dest.ends_with(":2222") {
                    "2222"
                } else {
                    "22"
                }
                .into(),
                keys: Vec::new(),
            })
        }

        fn logs_in(&self, _dest: &str, key: &Path) -> bool {
            self.tried.borrow_mut().push(key.to_owned());
            protected(key).unwrap() && fs::read_to_string(key).unwrap() == "good"
        }
    }

    struct Run {
        alias: Option<String>,
        said: String,
        tried: Vec<PathBuf>,
    }

    fn home() -> PathBuf {
        let home = std::env::temp_dir().join(format!(
            "funade-home-{}-{}",
            std::process::id(),
            HOMES.fetch_add(1, Ordering::Relaxed)
        ));
        crate::host::fs::remove_dir_if_present(&home).unwrap();
        fs::create_dir_all(&home).unwrap();
        home
    }

    fn key(home: &Path, at: &str, text: &str, mode: u32) -> PathBuf {
        let path = home.join(at);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, text).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(mode)).unwrap();
        path
    }

    fn rescue(home: &Path, dest: &str, typed: &str) -> Run {
        let ssh = FakeSsh {
            tried: RefCell::new(Vec::new()),
        };
        let mut out = Vec::new();
        let alias = Rescue {
            home,
            ssh: &ssh,
            input: &mut typed.as_bytes(),
            out: &mut out,
        }
        .run(dest, "funade-web-prod");
        Run {
            alias,
            said: String::from_utf8(out).unwrap(),
            tried: ssh.tried.into_inner(),
        }
    }

    fn config(home: &Path) -> Option<String> {
        fs::read_to_string(home.join(".ssh/config")).ok()
    }

    fn mode(path: &Path) -> u32 {
        fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    #[test]
    fn a_downloaded_key_is_tried_then_copied_into_ssh_behind_an_alias() {
        let home = home();
        let downloaded = key(&home, "Downloads/aws.pem", "good", 0o644);

        let run = rescue(&home, "ec2-user@EC2.example.com", "1\n\n");

        assert_eq!(
            run.alias.as_deref(),
            Some("funade-web-prod"),
            "{}",
            run.said
        );
        assert!(run.said.contains("1) ~/Downloads/aws.pem"), "{}", run.said);
        assert!(run.said.contains("Termius"), "{}", run.said);
        let kept = home.join(".ssh/funade-web-prod.pem");
        assert_eq!(fs::read_to_string(&kept).unwrap(), "good");
        assert_eq!(mode(&kept), 0o600);
        assert_eq!(mode(&home.join(".ssh/config")), 0o600);
        assert_eq!(mode(&downloaded), 0o644);
        assert_eq!(
            config(&home).unwrap(),
            "Host funade-web-prod\n  HostName ec2.example.com\n  User ec2-user\n  \
             IdentityFile ~/.ssh/funade-web-prod.pem\n  IdentitiesOnly yes\n"
        );
        assert_eq!(run.tried.len(), 1);
        assert!(!run.tried[0].exists(), "the private trial copy is removed");
    }

    #[test]
    fn a_refused_key_asks_again_and_stopping_changes_nothing() {
        let home = home();
        key(&home, "Downloads/old.pem", "bad", 0o600);

        let run = rescue(&home, "ec2-user@h", "1\n/nowhere.pem\n\n");

        assert_eq!(run.alias, None);
        assert!(run.said.contains("refused that key too"), "{}", run.said);
        assert!(run.said.contains("no file at /nowhere.pem"), "{}", run.said);
        assert!(!home.join(".ssh").exists());
    }

    #[test]
    fn saying_no_changes_nothing() {
        let home = home();
        key(&home, "Downloads/aws.pem", "good", 0o644);

        let run = rescue(&home, "ec2-user@h", "1\nn\n");

        assert_eq!(run.alias, None);
        assert!(run.said.contains("Nothing was changed"), "{}", run.said);
        assert!(!home.join(".ssh").exists());
    }

    #[test]
    fn a_taken_alias_gets_a_number_and_the_config_keeps_what_it_had() {
        let home = home();
        key(
            &home,
            ".ssh/config",
            "Host funade-web-prod\n  HostName old",
            0o600,
        );
        key(&home, "keys/aws.pem", "good", 0o600);

        let run = rescue(&home, "ssh://ec2-user@h:2222", "~/keys/aws.pem\ny\n");

        assert_eq!(
            run.alias.as_deref(),
            Some("funade-web-prod-2"),
            "{}",
            run.said
        );
        let text = config(&home).unwrap();
        assert!(
            text.starts_with("Host funade-web-prod\n  HostName old\n\nHost funade-web-prod-2\n"),
            "{text}"
        );
        assert!(text.contains("  Port 2222\n"), "{text}");
        assert!(
            text.contains("IdentityFile ~/.ssh/funade-web-prod-2.pem"),
            "{text}"
        );
    }

    #[test]
    fn a_key_already_in_ssh_stays_where_it_is() {
        let home = home();
        let loose = key(&home, ".ssh/id work.pem", "good", 0o644);

        let run = rescue(&home, "ec2-user@h", "1\n\n");

        assert_eq!(
            run.alias.as_deref(),
            Some("funade-web-prod"),
            "{}",
            run.said
        );
        assert!(
            run.said
                .contains("make ~/.ssh/id work.pem readable only by you"),
            "{}",
            run.said
        );
        assert_eq!(mode(&loose), 0o600);
        assert!(!home.join(".ssh/funade-web-prod.pem").exists());
        assert!(
            config(&home)
                .unwrap()
                .contains("IdentityFile \"~/.ssh/id work.pem\""),
            "{:?}",
            config(&home)
        );
    }

    #[test]
    fn a_host_alias_of_the_person_is_never_rewritten() {
        let home = home();
        key(&home, "Downloads/aws.pem", "good", 0o644);

        let run = rescue(&home, "prod", "1\n\n");

        assert_eq!(run.alias, None);
        assert!(run.said.contains("`prod` is a Host entry"), "{}", run.said);
        assert!(run.tried.is_empty());
        assert!(!home.join(".ssh").exists());
    }
}
