use std::fs::{self, OpenOptions};
use std::io::{self, BufRead, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command as Process, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};

use serde::Serialize;

use crate::host::fs::remove_file_if_present;
use crate::remote::host_of;

const MAX_LISTED_KEYS: usize = 9;
const MAX_KEY_ATTEMPTS: usize = 3;
static TRIAL_COUNTER: AtomicU32 = AtomicU32::new(0);

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SshHostConfig {
    pub host: String,
    pub user: String,
    pub port: String,
    pub keys: Vec<String>,
}

pub trait Ssh {
    fn resolve(&self, dest: &str) -> Option<SshHostConfig>;
    fn test_login(&self, dest: &str, key: &Path) -> bool;
}

pub struct SystemSsh;

impl Ssh for SystemSsh {
    fn resolve(&self, dest: &str) -> Option<SshHostConfig> {
        let output = Process::new("ssh")
            .args(["-G", "--", dest])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .ok()
            .filter(|out| out.status.success())?;
        let text = String::from_utf8_lossy(&output.stdout);
        let values = |name: &str| {
            text.lines()
                .filter_map(|line| line.strip_prefix(name)?.strip_prefix(' '))
                .map(str::to_owned)
                .collect::<Vec<_>>()
        };
        let first_value = |name: &str| values(name).into_iter().next();
        let home = std::env::var_os("HOME").map(PathBuf::from);
        let keys = values("identityfile")
            .into_iter()
            .filter(|key| match (key.strip_prefix("~/"), &home) {
                (Some(rest), Some(home)) => home.join(rest).is_file(),
                _ => Path::new(key).is_file(),
            })
            .collect();
        Some(SshHostConfig {
            host: first_value("hostname")?,
            user: first_value("user")?,
            port: first_value("port").unwrap_or_else(|| "22".into()),
            keys,
        })
    }

    fn test_login(&self, dest: &str, key: &Path) -> bool {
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

pub struct KeySetup<'a> {
    pub home: &'a Path,
    pub ssh: &'a dyn Ssh,
    pub input: &'a mut dyn BufRead,
    pub out: &'a mut dyn Write,
}

struct KeyPlan {
    alias: String,
    key: PathBuf,
    storage: KeyStorage,
    config_block: String,
}

enum KeyStorage {
    InPlace,
    ChmodOnly,
    CopyTo(PathBuf),
}

impl KeySetup<'_> {
    pub fn run(mut self, dest: &str, base_alias: &str) -> Option<String> {
        let host_cfg = self.ssh.resolve(dest)?;
        if !host_cfg.host.eq_ignore_ascii_case(host_of(dest)) {
            self.write_line(&format!(
                "\n`{dest}` is a Host entry in ~/.ssh/config, and the server refused its configured keys. \
                 Add the server's key file to that entry as `IdentityFile`, then run init again."
            ));
            return None;
        }
        self.write_line(
            "\nThe server rejected all available SSH keys.\n\
             If you connect with Termius or a similar app, the key is stored inside that app. \
             Point Funade at the key file (such as the .pem file from your cloud provider, or an exported key).",
        );
        let key = self.select_key(dest)?;
        let key_plan = self.build_plan(&host_cfg, key, base_alias)?;
        self.write_line(&format!(
            "\nThat key works. Funade will apply these changes:\n{}",
            key_plan.describe(self.home)
        ));
        if !self.confirm("Continue? [Y/n] ") {
            self.write_line(&format!(
                "No changes made. Run init again with --server {} once ~/.ssh/config has that entry.",
                key_plan.alias
            ));
            return None;
        }
        match key_plan.apply(self.home) {
            Ok(()) => {
                self.write_line(&format!(
                    "Done. Funade, git, and ssh now reach this server as `{}`.\n",
                    key_plan.alias
                ));
                Some(key_plan.alias)
            }
            Err(error) => {
                self.write_line(&format!("Failed to update ~/.ssh: {error}"));
                None
            }
        }
    }

    fn select_key(&mut self, dest: &str) -> Option<PathBuf> {
        let key_files = find_candidate_keys(self.home);
        if !key_files.is_empty() {
            let lines: Vec<String> = key_files
                .iter()
                .enumerate()
                .map(|(idx, path)| format!("  {}) {}", idx + 1, display_path(path, self.home)))
                .collect();
            self.write_line(&format!("Key files found:\n{}", lines.join("\n")));
        }
        for _ in 0..MAX_KEY_ATTEMPTS {
            let line = self.prompt("Key file (number or path, Enter to skip): ")?;
            let Some(path) = parse_selection(&line, &key_files, self.home) else {
                self.write_line(&format!("No file found at {}.", line.trim()));
                continue;
            };
            self.write_line(&format!(
                "Testing {} on {dest}...",
                display_path(&path, self.home)
            ));
            match self.test_key(dest, &path) {
                Ok(true) => return Some(path),
                Ok(false) => self.write_line("The server refused that key as well."),
                Err(error) => self.write_line(&format!("Could not read {}: {error}", path.display())),
            }
        }
        None
    }

    fn test_key(&self, dest: &str, path: &Path) -> io::Result<bool> {
        if is_private_mode(path)? {
            return Ok(self.ssh.test_login(dest, path));
        }
        let temp_key = std::env::temp_dir().join(format!(
            "funade-key-{}-{}",
            std::process::id(),
            TRIAL_COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        remove_file_if_present(&temp_key)?;
        copy_private_file(path, &temp_key)?;
        let accepted = self.ssh.test_login(dest, &temp_key);
        fs::remove_file(&temp_key)?;
        Ok(accepted)
    }

    fn build_plan(&mut self, host_cfg: &SshHostConfig, key: PathBuf, base_alias: &str) -> Option<KeyPlan> {
        let ssh_dir = self.home.join(".ssh");
        let existing_config = fs::read_to_string(ssh_dir.join("config")).unwrap_or_default();
        let alias = (1..)
            .map(|n| {
                if n == 1 {
                    base_alias.to_owned()
                } else {
                    format!("{base_alias}-{n}")
                }
            })
            .find(|alias| {
                !config_has_host(&existing_config, alias)
                    && !ssh_dir.join(format!("{alias}.pem")).exists()
            })?;
        let storage = if !key.starts_with(&ssh_dir) {
            KeyStorage::CopyTo(ssh_dir.join(format!("{alias}.pem")))
        } else if is_private_mode(&key).ok()? {
            KeyStorage::InPlace
        } else {
            KeyStorage::ChmodOnly
        };
        let target_key = match &storage {
            KeyStorage::CopyTo(to) => to.clone(),
            _ => key.clone(),
        };
        let port_line = if host_cfg.port == "22" {
            String::new()
        } else {
            format!("  Port {}\n", host_cfg.port)
        };
        let config_block = format!(
            "Host {alias}\n  HostName {}\n  User {}\n{port_line}  IdentityFile {}\n  IdentitiesOnly yes\n",
            host_cfg.host,
            host_cfg.user,
            ssh_config_path(&target_key, self.home),
        );
        Some(KeyPlan {
            alias,
            key,
            storage,
            config_block,
        })
    }

    fn confirm(&mut self, prompt: &str) -> bool {
        self.prompt(prompt)
            .is_some_and(|line| matches!(line.trim().to_lowercase().as_str(), "" | "y" | "yes"))
    }

    fn prompt(&mut self, prompt: &str) -> Option<String> {
        let _ = write!(self.out, "{prompt}");
        let _ = self.out.flush();
        let mut line = String::new();
        match self.input.read_line(&mut line) {
            Ok(0) | Err(_) => None,
            Ok(_) => Some(line),
        }
    }

    fn write_line(&mut self, text: &str) {
        let _ = writeln!(self.out, "{text}");
    }
}

impl KeyPlan {
    fn describe(&self, home: &Path) -> String {
        let key = display_path(&self.key, home);
        let first = match &self.storage {
            KeyStorage::CopyTo(to) => format!(
                "  copy {key} to {} (mode 0600)\n",
                display_path(to, home)
            ),
            KeyStorage::ChmodOnly => format!("  set permissions on {key} to 0600\n"),
            KeyStorage::InPlace => String::new(),
        };
        format!(
            "{first}  append to ~/.ssh/config:\n\n{}",
            self.config_block
        )
    }

    fn apply(&self, home: &Path) -> io::Result<()> {
        let ssh_dir = home.join(".ssh");
        if !ssh_dir.exists() {
            fs::create_dir_all(&ssh_dir)?;
            fs::set_permissions(&ssh_dir, fs::Permissions::from_mode(0o700))?;
        }
        match &self.storage {
            KeyStorage::CopyTo(to) => {
                copy_private_file(&self.key, to)?;
            }
            KeyStorage::ChmodOnly => {
                fs::set_permissions(&self.key, fs::Permissions::from_mode(0o600))?
            }
            KeyStorage::InPlace => {}
        }
        let config_path = ssh_dir.join("config");
        let existing = fs::read_to_string(&config_path).unwrap_or_default();
        let separator = match existing.as_str() {
            "" => "",
            text if text.ends_with("\n\n") => "",
            text if text.ends_with('\n') => "\n",
            _ => "\n\n",
        };
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .mode(0o600)
            .open(&config_path)?;
        write!(file, "{separator}{}", self.config_block)
    }
}

fn find_candidate_keys(home: &Path) -> Vec<PathBuf> {
    let mut keys: Vec<PathBuf> = [".ssh", "Downloads"]
        .iter()
        .filter_map(|dir| fs::read_dir(home.join(dir)).ok())
        .flatten()
        .filter_map(|entry| Some(entry.ok()?.path()))
        .filter(|path| path.extension().is_some_and(|ext| ext == "pem"))
        .collect();
    keys.sort();
    keys.truncate(MAX_LISTED_KEYS);
    keys
}

fn parse_selection(line: &str, listed: &[PathBuf], home: &Path) -> Option<PathBuf> {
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

fn is_private_mode(path: &Path) -> io::Result<bool> {
    Ok(fs::metadata(path)?.permissions().mode() & 0o077 == 0)
}

fn copy_private_file(from: &Path, to: &Path) -> io::Result<PathBuf> {
    let bytes = fs::read(from)?;
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(to)?;
    file.write_all(&bytes)?;
    Ok(to.to_owned())
}

fn config_has_host(config: &str, alias: &str) -> bool {
    config.lines().any(|line| {
        let mut words = line.split_whitespace();
        words
            .next()
            .is_some_and(|word| word.eq_ignore_ascii_case("host"))
            && words.any(|word| word == alias)
    })
}

fn display_path(path: &Path, home: &Path) -> String {
    path.strip_prefix(home).map_or_else(
        |_| path.display().to_string(),
        |rest| format!("~/{}", rest.display()),
    )
}

fn ssh_config_path(path: &Path, home: &Path) -> String {
    let text = display_path(path, home);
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

    static TEST_HOME_COUNTER: AtomicU32 = AtomicU32::new(0);

    struct FakeSsh {
        tried: RefCell<Vec<PathBuf>>,
    }

    impl Ssh for FakeSsh {
        fn resolve(&self, dest: &str) -> Option<SshHostConfig> {
            let host = if dest == "prod" {
                "203.0.113.7"
            } else {
                host_of(dest)
            };
            Some(SshHostConfig {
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

        fn test_login(&self, _dest: &str, key: &Path) -> bool {
            self.tried.borrow_mut().push(key.to_owned());
            is_private_mode(key).unwrap() && fs::read_to_string(key).unwrap() == "good"
        }
    }

    struct SetupOutcome {
        alias: Option<String>,
        output: String,
        tried: Vec<PathBuf>,
    }

    fn temp_home() -> PathBuf {
        let home = std::env::temp_dir().join(format!(
            "funade-home-{}-{}",
            std::process::id(),
            TEST_HOME_COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        crate::host::fs::remove_dir_if_present(&home).unwrap();
        fs::create_dir_all(&home).unwrap();
        home
    }

    fn write_key(home: &Path, rel_path: &str, content: &str, mode: u32) -> PathBuf {
        let path = home.join(rel_path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, content).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(mode)).unwrap();
        path
    }

    fn run_setup(home: &Path, dest: &str, input: &str) -> SetupOutcome {
        let ssh = FakeSsh {
            tried: RefCell::new(Vec::new()),
        };
        let mut out = Vec::new();
        let alias = KeySetup {
            home,
            ssh: &ssh,
            input: &mut input.as_bytes(),
            out: &mut out,
        }
        .run(dest, "funade-web-prod");
        SetupOutcome {
            alias,
            output: String::from_utf8(out).unwrap(),
            tried: ssh.tried.into_inner(),
        }
    }

    fn read_ssh_config(home: &Path) -> Option<String> {
        fs::read_to_string(home.join(".ssh/config")).ok()
    }

    fn file_mode(path: &Path) -> u32 {
        fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    #[test]
    fn key_setup_copies_downloaded_key_and_writes_alias() {
        let home = temp_home();
        let downloaded = write_key(&home, "Downloads/aws.pem", "good", 0o644);

        let result = run_setup(&home, "ec2-user@EC2.example.com", "1\n\n");

        assert_eq!(
            result.alias.as_deref(),
            Some("funade-web-prod"),
            "{}",
            result.output
        );
        assert!(
            result.output.contains("1) ~/Downloads/aws.pem"),
            "{}",
            result.output
        );
        assert!(result.output.contains("Termius"), "{}", result.output);
        let stored_key = home.join(".ssh/funade-web-prod.pem");
        assert_eq!(fs::read_to_string(&stored_key).unwrap(), "good");
        assert_eq!(file_mode(&stored_key), 0o600);
        assert_eq!(file_mode(&home.join(".ssh/config")), 0o600);
        assert_eq!(file_mode(&downloaded), 0o644);
        assert_eq!(
            read_ssh_config(&home).unwrap(),
            "Host funade-web-prod\n  HostName ec2.example.com\n  User ec2-user\n  \
             IdentityFile ~/.ssh/funade-web-prod.pem\n  IdentitiesOnly yes\n"
        );
        assert_eq!(result.tried.len(), 1);
        assert!(!result.tried[0].exists(), "temp trial copy should be removed");
    }

    #[test]
    fn key_setup_retries_on_refused_key_and_exits_cleanly() {
        let home = temp_home();
        write_key(&home, "Downloads/old.pem", "bad", 0o600);

        let result = run_setup(&home, "ec2-user@h", "1\n/nowhere.pem\n\n");

        assert_eq!(result.alias, None);
        assert!(
            result.output.contains("refused that key"),
            "{}",
            result.output
        );
        assert!(
            result.output.contains("No file found at /nowhere.pem"),
            "{}",
            result.output
        );
        assert!(!home.join(".ssh").exists());
    }

    #[test]
    fn key_setup_declining_confirmation_makes_no_changes() {
        let home = temp_home();
        write_key(&home, "Downloads/aws.pem", "good", 0o644);

        let result = run_setup(&home, "ec2-user@h", "1\nn\n");

        assert_eq!(result.alias, None);
        assert!(
            result.output.contains("No changes made"),
            "{}",
            result.output
        );
        assert!(!home.join(".ssh").exists());
    }

    #[test]
    fn key_setup_increments_existing_alias_and_preserves_config() {
        let home = temp_home();
        write_key(
            &home,
            ".ssh/config",
            "Host funade-web-prod\n  HostName old",
            0o600,
        );
        write_key(&home, "keys/aws.pem", "good", 0o600);

        let result = run_setup(&home, "ssh://ec2-user@h:2222", "~/keys/aws.pem\ny\n");

        assert_eq!(
            result.alias.as_deref(),
            Some("funade-web-prod-2"),
            "{}",
            result.output
        );
        let text = read_ssh_config(&home).unwrap();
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
    fn key_setup_keeps_existing_ssh_dir_key_in_place() {
        let home = temp_home();
        let loose = write_key(&home, ".ssh/id work.pem", "good", 0o644);

        let result = run_setup(&home, "ec2-user@h", "1\n\n");

        assert_eq!(
            result.alias.as_deref(),
            Some("funade-web-prod"),
            "{}",
            result.output
        );
        assert!(
            result
                .output
                .contains("set permissions on ~/.ssh/id work.pem to 0600"),
            "{}",
            result.output
        );
        assert_eq!(file_mode(&loose), 0o600);
        assert!(!home.join(".ssh/funade-web-prod.pem").exists());
        assert!(
            read_ssh_config(&home)
                .unwrap()
                .contains("IdentityFile \"~/.ssh/id work.pem\""),
            "{:?}",
            read_ssh_config(&home)
        );
    }

    #[test]
    fn key_setup_does_not_overwrite_user_host_alias() {
        let home = temp_home();
        write_key(&home, "Downloads/aws.pem", "good", 0o644);

        let result = run_setup(&home, "prod", "1\n\n");

        assert_eq!(result.alias, None);
        assert!(
            result.output.contains("`prod` is a Host entry"),
            "{}",
            result.output
        );
        assert!(result.tried.is_empty());
        assert!(!home.join(".ssh").exists());
    }
}
