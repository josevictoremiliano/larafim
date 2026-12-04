//! Serializa alterações do `.env` de um projeto dentro do Larafim.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, Weak};

use larafim_core::{store::same_path, t};
use tokio::sync::{Mutex as AsyncMutex, OwnedMutexGuard};

type ProjectLocks = Vec<(PathBuf, Weak<AsyncMutex<()>>)>;
static LOCKS: Mutex<ProjectLocks> = Mutex::new(Vec::new());

pub(crate) struct ProjectEnvGuard {
    path: PathBuf,
    _guard: OwnedMutexGuard<()>,
}

impl ProjectEnvGuard {
    pub(crate) fn path(&self) -> &Path {
        &self.path
    }
}

fn project_lock(path: &Path) -> Result<Arc<AsyncMutex<()>>, String> {
    let canonical = path.canonicalize().map_err(|_| t!("projeto não encontrado"))?;
    if !canonical.is_dir() {
        return Err(t!("projeto não encontrado"));
    }

    let mut locks = LOCKS.lock().unwrap();
    locks.retain(|(_, lock)| lock.strong_count() != 0);
    if let Some(lock) = locks.iter().find_map(|(path, lock)| {
        same_path(path, &canonical).then(|| lock.upgrade()).flatten()
    }) {
        return Ok(lock);
    }

    let lock = Arc::new(AsyncMutex::new(()));
    locks.push((canonical, Arc::downgrade(&lock)));
    Ok(lock)
}

/// A chave canônica agrupa aliases. O handler mantém o caminho que o app cadastrou.
pub(crate) async fn lock(path: &Path) -> Result<ProjectEnvGuard, String> {
    let guard = project_lock(path)?.lock_owned().await;
    Ok(ProjectEnvGuard { path: path.to_path_buf(), _guard: guard })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aliases_share_a_lock_and_other_projects_proceed() {
        tauri::async_runtime::block_on(async {
            let path = Path::new(env!("CARGO_MANIFEST_DIR"));
            let alias = path.join(".");
            let guard = lock(path).await.unwrap();
            assert_eq!(guard.path(), path);
            assert!(project_lock(&alias).unwrap().try_lock_owned().is_err());
            assert!(project_lock(path.parent().unwrap()).unwrap().try_lock_owned().is_ok());
            assert!(project_lock(&path.join("Cargo.toml")).is_err());
            drop(guard);
            assert!(project_lock(&alias).unwrap().try_lock_owned().is_ok());
        });
    }
}
