//! Comandos de projetos: listar, importar, editar, remover e ignorar.
//! Tudo fica em `projects.toml`. Nas pastas dos projetos, só o `.env` muda, e só
//! quando a pessoa confirma a troca de endereços antigos.

use larafim_core::t;
use std::path::PathBuf;

use larafim_core::projects::{detect_any, docroot_options};
use larafim_core::envfile;
use larafim_core::{ProjectConfig, ProjectsFile, ProjectsOverview};
use serde::Serialize;
use tauri::{AppHandle, Emitter, State};

use crate::AppState;

type CmdResult<T> = Result<T, String>;

fn roots(state: &AppState) -> CmdResult<Vec<PathBuf>> {
    Ok(state.config.lock().map_err(|e| e.to_string())?.roots.clone())
}

fn overview(state: &AppState) -> CmdResult<ProjectsOverview> {
    let roots = roots(state)?;
    let store = state.projects.lock().map_err(|e| e.to_string())?;
    Ok(store.overview(&roots))
}

/// Aplica uma mudança no cadastro, grava em disco e avisa as janelas.
/// Se gravar falhar, o cadastro em memória volta ao que era.
fn change(
    app: &AppHandle,
    state: &AppState,
    f: impl FnOnce(&mut ProjectsFile, &[PathBuf]) -> larafim_core::Result<()>,
) -> CmdResult<ProjectsOverview> {
    let roots = roots(state)?;
    {
        let mut store = state.projects.lock().map_err(|e| e.to_string())?;
        let backup = store.clone();
        let result = f(&mut store, &roots).and_then(|_| store.save(&state.paths.projects_file()));
        if let Err(e) = result {
            *store = backup;
            return Err(e.to_string());
        }
    }
    let data = overview(state)?;
    let _ = app.emit("projects-changed", &data);
    Ok(data)
}

/// Lista detectados + importados. Só lê arquivos; não liga nada.
#[tauri::command]
pub async fn list_projects(state: State<'_, AppState>) -> CmdResult<ProjectsOverview> {
    // A varredura toca o disco: roda fora da thread da interface.
    let state = state.inner();
    let roots = roots(state)?;
    let store = state.projects.lock().map_err(|e| e.to_string())?.clone();
    tauri::async_runtime::spawn_blocking(move || store.overview(&roots))
        .await
        .map_err(|e| e.to_string())
}

/// Define os domínios extras (aliases) do projeto e atualiza rotas e hosts.
#[tauri::command]
pub fn set_project_aliases(
    app: AppHandle,
    state: State<'_, AppState>,
    path: PathBuf,
    aliases: Vec<String>,
) -> CmdResult<ProjectsOverview> {
    let tld = state.config.lock().map_err(|e| e.to_string())?.tld.clone();
    let data = change(&app, &state, |store, _| store.set_aliases(&path, &aliases, &tld))?;
    crate::server::after_change(&app, true);
    Ok(data)
}

/// Endereços de antes da troca de sufixo → os de agora, de todos os projetos
/// (um projeto pode chamar outro) e dos serviços. Vazio se nunca trocou.
fn host_renames(state: &AppState) -> CmdResult<Vec<(String, String)>> {
    let (old, new) = {
        let c = state.config.lock().map_err(|e| e.to_string())?;
        match &c.previous_tld {
            Some(old) if !old.is_empty() && *old != c.tld => (old.clone(), c.tld.clone()),
            _ => return Ok(Vec::new()),
        }
    };
    let store = state.projects.lock().map_err(|e| e.to_string())?;
    let suffix = format!(".{old}");
    Ok(store
        .projects
        .iter()
        .flat_map(|p| std::iter::once(format!("{}{suffix}", p.domain)).chain(p.alias_hosts(&old)))
        .chain(["db", "mail", "s3"].map(|s| format!("{s}{suffix}")))
        .filter_map(|from| from.strip_suffix(&suffix).map(|name| format!("{name}.{new}")).map(|to| (from, to)))
        .collect())
}

fn old_host_changes(state: &AppState, path: &std::path::Path) -> CmdResult<Vec<envfile::EnvChange>> {
    let renames = host_renames(state)?;
    let imported = state.projects.lock().map_err(|e| e.to_string())?.find(path).is_some();
    if renames.is_empty() || !imported || !envfile::env_path(path).is_file() {
        return Ok(Vec::new());
    }
    let text = envfile::read_project(path).map_err(|e| e.to_string())?;
    Ok(envfile::host_changes(&text, &renames))
}

/// Linhas do `.env` do projeto que ainda usam o endereço antigo. Só lê.
#[tauri::command]
pub async fn project_old_hosts_preview(state: State<'_, AppState>, path: PathBuf) -> CmdResult<Vec<envfile::DiffLine>> {
    let changes = old_host_changes(&state, &path)?;
    if changes.is_empty() {
        return Ok(Vec::new());
    }
    envfile::preview(&path, &changes).map_err(|e| e.to_string())
}

/// Troca os endereços antigos no `.env` (com cópia), depois da confirmação.
#[tauri::command]
pub async fn project_old_hosts_apply(app: AppHandle, state: State<'_, AppState>, path: PathBuf) -> CmdResult<()> {
    let guard = crate::project_env::lock(&path).await?;
    let changes = old_host_changes(&state, guard.path())?;
    if !changes.is_empty() {
        envfile::write(guard.path(), &changes).map_err(|e| e.to_string())?;
        crate::tools::env_changed(&app, guard.path());
        tracing::info!(path = %path.display(), "endereços antigos trocados no .env");
    }
    Ok(())
}

#[tauri::command]
pub fn import_project(app: AppHandle, state: State<'_, AppState>, path: PathBuf) -> CmdResult<ProjectsOverview> {
    change(&app, &state, |store, _| store.import(&path).map(|domain| tracing::info!(domain, "projeto importado")))
}

#[tauri::command]
pub fn import_all(app: AppHandle, state: State<'_, AppState>) -> CmdResult<ProjectsOverview> {
    change(&app, &state, |store, roots| {
        let new: Vec<PathBuf> = store
            .views(roots)
            .into_iter()
            .filter(|v| v.status == larafim_core::ProjectStatus::New)
            .map(|v| v.path)
            .collect();
        for path in new {
            store.import(&path)?;
        }
        Ok(())
    })
}

#[tauri::command]
pub fn save_project(app: AppHandle, state: State<'_, AppState>, config: ProjectConfig) -> CmdResult<ProjectsOverview> {
    let mut config = config;
    let data = change(&app, &state, |store, _| {
        let existing = store.find(&config.path);
        config.online = existing.is_some_and(|p| p.online);
        config.database = existing.and_then(|p| p.database.clone());
        config.db_version = existing.and_then(|p| p.db_version.clone());
        config.db_port = existing.and_then(|p| p.db_port);
        config.mail = existing.and_then(|p| p.mail.clone());
        config.storage = existing.and_then(|p| p.storage.clone());
        config.workers = existing.map(|p| p.workers.clone()).unwrap_or_default();
        config.reverb_port = existing.and_then(|p| p.reverb_port);
        config.queues = existing.map(|p| p.queues.clone()).unwrap_or_default();
        config.queue_connection = existing.and_then(|p| p.queue_connection.clone());
        config.queue_redis_env = existing.and_then(|p| p.queue_redis_env.clone());
        config.redis_db = existing.and_then(|p| p.redis_db);
        config.docker = existing.and_then(|p| p.docker.clone());
        // A interface ainda não edita aliases: preserve os do projects.toml.
        if config.aliases.is_empty() {
            config.aliases = existing.map(|p| p.aliases.clone()).unwrap_or_default();
        }
        store.upsert(config)
    })?;
    crate::server::after_change(&app, true);
    Ok(data)
}

pub(crate) fn add_project(app: &AppHandle, state: &AppState, config: ProjectConfig) -> CmdResult<ProjectsOverview> {
    let data = change(app, state, |store, _| {
        let canonical = config.path.canonicalize().map_err(|error| larafim_core::Error::io(&config.path, error))?;
        if store.projects.iter().any(|project| {
            larafim_core::store::same_path(&project.path, &config.path)
                || project.path.canonicalize().is_ok_and(|path| larafim_core::store::same_path(&path, &canonical))
        }) {
            return Err(larafim_core::Error::Invalid(t!("projeto já cadastrado")));
        }
        store.upsert(config)
    })?;
    crate::server::after_change(app, true);
    Ok(data)
}

pub(crate) fn patch_project(
    app: &AppHandle, state: &AppState, path: &std::path::Path,
    patch: impl FnOnce(&mut ProjectConfig) -> larafim_core::Result<()>,
) -> CmdResult<ProjectsOverview> {
    let data = change(app, state, |store, _| {
        let mut config = store.find(path).cloned()
            .ok_or_else(|| larafim_core::Error::Invalid(t!("projeto não encontrado")))?;
        patch(&mut config)?;
        store.upsert(config)
    })?;
    crate::server::after_change(app, true);
    Ok(data)
}

/// Tira do Larafim. Os arquivos do projeto não são apagados.
#[tauri::command]
pub fn remove_project(app: AppHandle, state: State<'_, AppState>, path: PathBuf) -> CmdResult<ProjectsOverview> {
    remove_checked(&app, &state, path, |_| Ok(()))
}

pub(crate) fn remove_checked(
    app: &AppHandle, state: &AppState, path: PathBuf,
    check: impl FnOnce(Option<&ProjectConfig>) -> larafim_core::Result<()>,
) -> CmdResult<ProjectsOverview> {
    let data = change(app, state, |store, roots| {
        check(store.find(&path))?;
        store.remove(&path, roots);
        Ok(())
    })?;
    // Projeto fora da lista não pode deixar processos (Vite, filas, Reverb) para trás.
    tauri::Manager::state::<crate::server::ServerState>(app).dev.stop(&crate::server::dev_key(&path));
    crate::tools::stop_workers(app, &path);
    crate::compiled::forget(app, &path);
    crate::server::after_change(app, false);
    Ok(data)
}

#[tauri::command]
pub fn ignore_project(app: AppHandle, state: State<'_, AppState>, path: PathBuf) -> CmdResult<ProjectsOverview> {
    change(&app, &state, |store, _| {
        store.ignore(&path);
        Ok(())
    })
}

#[tauri::command]
pub fn unignore_project(app: AppHandle, state: State<'_, AppState>, path: PathBuf) -> CmdResult<ProjectsOverview> {
    change(&app, &state, |store, _| {
        store.unignore(&path);
        Ok(())
    })
}

/// Para o diálogo de projeto avulso: o que o Larafim entende da pasta.
#[derive(Serialize)]
pub struct FolderProposal {
    config: ProjectConfig,
    view_kind: larafim_core::ProjectKind,
    recognized: bool,
    php_request: Option<String>,
    has_node: bool,
    docroots: Vec<String>,
    already_imported: bool,
}

#[tauri::command]
pub fn inspect_folder(state: State<'_, AppState>, path: PathBuf) -> CmdResult<FolderProposal> {
    let path = larafim_core::projects::project_root(&path);
    let d = detect_any(&path).ok_or_else(|| t!("a pasta {a} não existe", a = path.display()))?;
    let parent = path.parent().map(PathBuf::from).unwrap_or_default();
    let recognized = larafim_core::projects::detect(&path, &parent).is_some();
    let store = state.projects.lock().map_err(|e| e.to_string())?;
    let used: Vec<String> = store.projects.iter().map(|p| p.domain.clone()).collect();
    Ok(FolderProposal {
        config: ProjectConfig {
            path: path.clone(),
            domain: larafim_core::store::unique_domain(&d.domain, &used),
            aliases: Vec::new(),
            php: None,
            docroot: d.docroot.clone(),
            node: d.kind.has_app_server() && d.node_command.is_some(),
            node_command: d.node_command.clone(),
            node_version: None,
            database: None,
            db_version: None,
            db_port: None,
            mail: None,
            storage: None,
            workers: Vec::new(),
            reverb_port: None,
            queues: Vec::new(),
            queue_connection: None,
            queue_redis_env: None,
            redis_db: None,
            docker: None,
            online: false,
        },
        view_kind: d.kind,
        recognized,
        php_request: d.php,
        has_node: d.has_node,
        docroots: docroot_options(&path),
        already_imported: store.find(&path).is_some(),
    })
}

#[tauri::command]
pub fn project_docroots(path: PathBuf) -> Vec<String> {
    docroot_options(&path)
}

/// Pacotes do monorepo do projeto. Só para projetos cadastrados: a interface
/// não escolhe pastas quaisquer para o Larafim varrer.
#[tauri::command]
pub async fn project_workspace(
    state: State<'_, AppState>,
    path: PathBuf,
) -> CmdResult<Option<larafim_core::workspaces::Workspace>> {
    let known = state.projects.lock().map_err(|e| e.to_string())?.find(&path).map(|p| p.path.clone());
    let Some(path) = known else { return Ok(None) };
    tauri::async_runtime::spawn_blocking(move || larafim_core::workspaces::inspect(&path))
        .await
        .map_err(|e| e.to_string())
}
