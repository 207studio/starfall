use anyhow::{Context, Result};
use serde::{Serialize, de::DeserializeOwned};
use std::{
    fs::{self, File},
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard},
};

pub(crate) trait Persisted: Clone + Default + Serialize + DeserializeOwned {
    fn bound(&mut self);
}

#[derive(Clone, Default)]
pub(crate) struct JsonStore<T> {
    state: Arc<Mutex<T>>,
    path: Option<PathBuf>,
}

impl<T: Persisted> JsonStore<T> {
    pub(crate) fn open(path: PathBuf) -> Result<Self> {
        Ok(Self {
            state: Arc::new(Mutex::new(load(&path)?)),
            path: Some(path),
        })
    }

    pub(crate) fn read(&self) -> MutexGuard<'_, T> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(crate) fn update<R>(&self, change: impl FnOnce(&mut T) -> R) -> Result<R> {
        let mut state = self.read();
        let Some(path) = &self.path else {
            return Ok(change(&mut state));
        };
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .with_context(|| format!("failed to create {}", parent.display()))?;
        }
        let lock_path = sibling(path, "lock");
        let lock = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&lock_path)
            .and_then(|file| file.lock().map(|()| file))
            .with_context(|| format!("failed to lock {}", lock_path.display()))?;
        let mut fresh = load(path)?;
        let out = change(&mut fresh);
        replace(path, &fresh)?;
        *state = fresh;
        drop(lock);
        Ok(out)
    }
}

fn load<T: Persisted>(path: &Path) -> Result<T> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(T::default()),
        Err(error) => {
            return Err(error).with_context(|| format!("failed to read {}", path.display()));
        }
    };
    let mut value: T = serde_json::from_slice(&bytes)
        .with_context(|| format!("failed to parse {}", path.display()))?;
    value.bound();
    Ok(value)
}

fn sibling(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(".");
    name.push(suffix);
    name.into()
}

fn replace<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    let bytes = serde_json::to_vec_pretty(value)?;
    let tmp = sibling(path, &format!("tmp.{}", sf_protocol::new_id()));
    let written = File::create_new(&tmp)
        .and_then(|mut file| {
            file.write_all(&bytes)?;
            file.sync_all()
        })
        .and_then(|()| fs::rename(&tmp, path));
    if written.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    written.with_context(|| format!("failed to persist {}", path.display()))
}
