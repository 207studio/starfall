use std::fs::{File, OpenOptions, TryLockError};
use std::io;
use std::path::{Path, PathBuf};

#[derive(Debug)]
pub struct InstanceLock {
    _held: File,
}

impl InstanceLock {
    pub fn acquire(path: &Path) -> io::Result<Option<Self>> {
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(path)?;
        match file.try_lock() {
            Ok(()) => Ok(Some(Self { _held: file })),
            Err(TryLockError::WouldBlock) => Ok(None),
            Err(TryLockError::Error(err)) => Err(err),
        }
    }
}

pub fn default_lock_path(mode: &str) -> PathBuf {
    let user: String = ["USER", "USERNAME"]
        .iter()
        .find_map(|key| std::env::var(key).ok())
        .unwrap_or_default()
        .chars()
        .filter(|c| c.is_alphanumeric())
        .collect();
    std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|dir| dir.is_dir())
        .unwrap_or_else(std::env::temp_dir)
        .join(format!("starfall-hud-{mode}-{user}.lock"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_one_hud_holds_the_lock_and_it_is_free_again_after_exit() {
        let path = std::env::temp_dir().join(format!(
            "starfall-hud-lock-test-{}.lock",
            std::process::id()
        ));
        let first = InstanceLock::acquire(&path).unwrap();
        assert!(first.is_some());
        assert!(InstanceLock::acquire(&path).unwrap().is_none());
        drop(first);
        assert!(InstanceLock::acquire(&path).unwrap().is_some());
        let _ = std::fs::remove_file(&path);
    }
}
