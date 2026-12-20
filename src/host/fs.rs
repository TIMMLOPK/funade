use std::fs;
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};

pub fn write_atomic(path: &Path, contents: impl AsRef<[u8]>) -> io::Result<()> {
    let folder = path.parent().unwrap_or(Path::new("."));
    fs::create_dir_all(folder)?;
    let partial = partial_path(path);
    let mut file = fs::File::create(&partial)?;
    file.write_all(contents.as_ref())?;
    file.sync_all()?;
    drop(file);
    fs::rename(&partial, path)
}

pub fn remove_dir_if_present(path: &Path) -> io::Result<()> {
    match fs::remove_dir_all(path) {
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

pub fn remove_file_if_present(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

pub fn copy_dir(from: &Path, to: &Path) -> io::Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let source = entry.path();
        let destination = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir(&source, &destination)?;
        } else {
            fs::copy(&source, &destination)?;
        }
    }
    Ok(())
}

#[derive(Debug)]
pub struct Swap {
    live: PathBuf,
    trash: PathBuf,
    had_live: bool,
}

pub fn swap_dir(next: &Path, live: &Path, trash: &Path) -> io::Result<Swap> {
    remove_dir_if_present(trash)?;
    let had_live = live.is_dir();
    if had_live {
        fs::rename(live, trash)?;
    }
    if let Err(error) = fs::rename(next, live) {
        if had_live {
            fs::rename(trash, live)?;
        }
        return Err(error);
    }
    Ok(Swap {
        live: live.to_path_buf(),
        trash: trash.to_path_buf(),
        had_live,
    })
}

impl Swap {
    pub fn undo(self, next: &Path) -> io::Result<()> {
        fs::rename(&self.live, next)?;
        if self.had_live {
            fs::rename(&self.trash, &self.live)?;
        }
        Ok(())
    }

    pub fn finish(self) -> io::Result<()> {
        remove_dir_if_present(&self.trash)
    }
}

fn partial_path(path: &Path) -> PathBuf {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    path.with_file_name(format!(".{name}.partial"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("funade-fs-{name}-{}", std::process::id()));
        remove_dir_if_present(&dir).unwrap();
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn folder_with(dir: &Path, text: &str) {
        fs::create_dir_all(dir).unwrap();
        fs::write(dir.join("file"), text).unwrap();
    }

    fn text(dir: &Path) -> String {
        fs::read_to_string(dir.join("file")).unwrap()
    }

    #[test]
    fn write_atomic_replaces_the_whole_file_and_leaves_no_partial() {
        let dir = scratch("write");
        let file = dir.join("deep").join("out.log");
        write_atomic(&file, "first").unwrap();
        write_atomic(&file, "second").unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), "second");
        let names: Vec<_> = fs::read_dir(file.parent().unwrap())
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(names, ["out.log"]);
    }

    #[test]
    fn a_swap_can_be_finished_or_undone() {
        let dir = scratch("swap");
        let (next, live, trash) = (dir.join("next"), dir.join("live"), dir.join("trash"));
        folder_with(&live, "old");
        folder_with(&next, "new");
        let swap = swap_dir(&next, &live, &trash).unwrap();
        assert_eq!(text(&live), "new");
        swap.undo(&next).unwrap();
        assert_eq!(text(&live), "old");
        assert_eq!(text(&next), "new");
        assert!(!trash.exists());

        swap_dir(&next, &live, &trash).unwrap().finish().unwrap();
        assert_eq!(text(&live), "new");
        assert!(!trash.exists());
        assert!(!next.exists());
    }

    #[test]
    fn the_first_swap_has_nothing_to_put_back() {
        let dir = scratch("first");
        let (next, live, trash) = (dir.join("next"), dir.join("live"), dir.join("trash"));
        folder_with(&next, "new");
        swap_dir(&next, &live, &trash).unwrap().undo(&next).unwrap();
        assert!(!live.exists());
        assert_eq!(text(&next), "new");
    }
}
