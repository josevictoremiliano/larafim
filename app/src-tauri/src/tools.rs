//! Ferramentas (fase 7): Mailpit, logs do projeto, workers do Laravel,
//! Xdebug e criação de projeto Laravel novo.

use larafim_core::t;
use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use larafim_core::envfile::{self, DiffLine, EnvChange};
use larafim_core::projects::compiled_kind;
use larafim_core::store::same_path;
use larafim_core::{ProjectKind, ProjectView, reverb, safety};
use larafim_mcp::schemars::JsonSchema;
use larafim_runtimes::php::{self as rphp};
use larafim_runtimes::toolchain::Tool;
use larafim_runtimes::{http_client, postgres, tools};
use larafim_server::DevSpec;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};

use crate::AppState;
use crate::server::ServerState;

type CmdResult<T> = Result<T, String>;

pub const MAILPIT_KEY: &str = "service:mailpit";
const MAIL_UI_PORT: u16 = 8025;
pub(crate) const MAIL_SMTP_PORT: u16 = 1025;

#[derive(Default)]
pub struct ToolsState {
    /// Criações de projeto em andamento: chave do processo → dados.
    creating: Mutex<HashMap<String, CreateJob>>,
}

#[derive(Clone)]
struct CreateJob {
    path: PathBuf,
    stack: Stack,
    /// Só nos projetos PHP.
    php: Option<String>,
    database: String,
    /// Chave que a interface acompanha (a da primeira tentativa).
    ui_key: String,
    /// Starter kit: também roda npm install e build.
    with_node: bool,
    /// Já é a nova tentativa automática (só há uma).
    retried: bool,
    /// Já passou do `create-project`: rodando Git, Pest, Boost.
    in_setup: bool,
    /// O processo foi interrompido antes de terminar.
    cancelled: bool,
    /// Etapas extras que faltam, em ordem.
    next: Vec<Stage>,
    /// Número do último processo das etapas extras (para a chave).
    seq: u32,
    /// Uma etapa extra falhou: o projeto existe, mas avisa.
    warning: Option<String>,
}

/// Etapa extra depois do `create-project`, como o `laravel new` faz.
#[derive(Clone, Debug, PartialEq)]
enum Stage {
    /// Comando (texto fixo montado aqui) rodado na pasta do projeto.
    Run(String),
    /// Ajustes do Pest nos starter kits (CI e RefreshDatabase).
    PestKit,
    /// `boost:update` no post-update-cmd do composer.json.
    BoostScript,
}

pub(crate) fn view_of(app: &AppHandle, path: &Path) -> Result<ProjectView, String> {
    crate::server::views(&app.state::<AppState>())
        .into_iter()
        .find(|v| same_path(&v.path, path))
        .ok_or_else(|| t!("projeto não encontrado"))
}

pub(crate) fn notify_projects(app: &AppHandle) {
    let state = app.state::<AppState>();
    let roots = state.config.lock().unwrap().roots.clone();
    let store = state.projects.lock().unwrap();
    let _ = app.emit("projects-changed", serde_json::json!({ "projects": store.views(&roots), "ignored": store.ignored }));
}

pub(crate) fn update_project(app: &AppHandle, path: &Path, f: impl FnOnce(&mut larafim_core::ProjectConfig)) -> Result<(), String> {
    let state = app.state::<AppState>();
    {
        let mut store = state.projects.lock().unwrap();
        let p = store
            .projects
            .iter_mut()
            .find(|p| same_path(&p.path, path))
            .ok_or_else(|| t!("importe o projeto antes"))?;
        f(p);
        store.save(&state.paths.projects_file()).map_err(|e| e.to_string())?;
    }
    notify_projects(app);
    Ok(())
}

// ================= Mailpit =================

#[derive(Serialize)]
pub struct MailpitStatus {
    installed: bool,
    version: Option<String>,
    running: bool,
    ui_url: String,
    smtp: String,
}

pub fn mail_url(app: &AppHandle) -> String {
    let c = app.state::<AppState>().config.lock().unwrap().clone();
    if c.http_port == 80 { format!("http://mail.{}", c.tld) } else { format!("http://mail.{}:{}", c.tld, c.http_port) }
}

pub fn mailpit_running(app: &AppHandle) -> bool {
    app.state::<ServerState>().dev.is_running(MAILPIT_KEY)
}

#[tauri::command]
pub fn mailpit_status(app: AppHandle) -> MailpitStatus {
    let paths = app.state::<AppState>().paths.clone();
    MailpitStatus {
        installed: tools::mailpit_installed(&paths),
        version: std::fs::read_to_string(tools::mailpit_dir(&paths).join("VERSION")).ok().map(|v| v.trim().to_string()),
        running: mailpit_running(&app),
        ui_url: mail_url(&app),
        smtp: format!("127.0.0.1:{MAIL_SMTP_PORT}"),
    }
}

#[tauri::command]
pub async fn mailpit_install(app: AppHandle) -> CmdResult<()> {
    let paths = app.state::<AppState>().paths.clone();
    let client = http_client().map_err(|e| e.to_string())?;
    tools::install_mailpit(&client, &paths).await.map_err(|e| e.to_string())?;
    let _ = app.emit("services-changed", ());
    Ok(())
}

/// Liga o Mailpit (SMTP 1025, caixa de entrada em mail.<domínio>).
pub async fn start_mailpit(app: &AppHandle) -> Result<(), String> {
    if mailpit_running(app) {
        return Ok(());
    }
    let paths = app.state::<AppState>().paths.clone();
    if !tools::mailpit_installed(&paths) {
        let client = http_client().map_err(|e| e.to_string())?;
        tools::install_mailpit(&client, &paths).await.map_err(|e| e.to_string())?;
    }
    for port in [MAIL_UI_PORT, MAIL_SMTP_PORT] {
        if let Err(owner) = larafim_server::port::check_free(port) {
            let who = owner.map(|o| o.name).unwrap_or_else(|| t!("outro programa"));
            return Err(t!("a porta {port} (Mailpit) está ocupada por {who}", port = port, who = who));
        }
    }
    let data = paths.data_dir().join("mailpit");
    std::fs::create_dir_all(&data).map_err(|e| e.to_string())?;
    let exe = tools::mailpit_exe(&paths);
    let command = format!(
        "\"{}\" --listen 127.0.0.1:{MAIL_UI_PORT} --smtp 127.0.0.1:{MAIL_SMTP_PORT} --database \"{}\"",
        exe.display(),
        data.join("mailpit.db").display()
    );
    app.state::<ServerState>()
        .dev
        .start(DevSpec {
            key: MAILPIT_KEY.into(),
            cwd: tools::mailpit_dir(&paths),
            command,
            node_dir: tools::mailpit_dir(&paths),
            env: vec![("PORT".into(), MAIL_UI_PORT.to_string())],
            fixed_port: None,
        })
        .map_err(|e| e.to_string())?;
    crate::server::after_change(app, false);
    let _ = app.emit("services-changed", ());
    Ok(())
}

#[tauri::command]
pub async fn mailpit_start(app: AppHandle) -> CmdResult<()> {
    start_mailpit(&app).await
}

#[tauri::command]
pub async fn mailpit_stop(app: AppHandle) {
    app.state::<ServerState>().dev.stop(MAILPIT_KEY);
    crate::server::after_change(&app, false);
    let _ = app.emit("services-changed", ());
}

#[tauri::command]
pub async fn open_mailpit(app: AppHandle) -> CmdResult<()> {
    use tauri_plugin_opener::OpenerExt;
    start_mailpit(&app).await?;
    crate::server::ensure_hosts(&app).await.map_err(|e| e.message)?;
    crate::server::refresh(&app).await.map_err(|e| e.message)?;
    app.opener().open_url(mail_url(&app), None::<&str>).map_err(|e| e.to_string())
}

pub(crate) fn mail_changes(kind: &str) -> Vec<EnvChange> {
    match kind {
        "mailpit" => vec![
            EnvChange::set("MAIL_MAILER", "smtp"),
            EnvChange::set("MAIL_HOST", "127.0.0.1"),
            EnvChange::set("MAIL_PORT", &MAIL_SMTP_PORT.to_string()),
            EnvChange::set("MAIL_USERNAME", "null"),
            EnvChange::set("MAIL_PASSWORD", "null"),
        ],
        _ => Vec::new(),
    }
}

#[tauri::command]
pub fn project_mail_preview(path: PathBuf, kind: String) -> CmdResult<Vec<DiffLine>> {
    let base = std::fs::read_to_string(envfile::env_path(&path)).unwrap_or_default();
    Ok(envfile::apply(&base, &mail_changes(&kind)).1)
}

/// Liga o projeto ao Mailpit (ajusta o .env com cópia) ou desvincula.
#[tauri::command]
pub async fn project_mail_apply(app: AppHandle, path: PathBuf, kind: String) -> CmdResult<()> {
    let guard = crate::project_env::lock(&path).await?;
    project_mail_apply_locked(app, &guard, kind).await
}

pub(crate) async fn project_mail_apply_locked(app: AppHandle, guard: &crate::project_env::ProjectEnvGuard, kind: String) -> CmdResult<()> {
    let path = guard.path().to_path_buf();
    if kind == "mailpit" {
        start_mailpit(&app).await?;
        if envfile::env_path(&path).exists() {
            envfile::write(&path, &mail_changes(&kind)).map_err(|e| e.to_string())?;
            env_changed(&app, &path);
        }
    } else if kind != "none" {
        return Err(t!("serviço de e-mail desconhecido: {kind}", kind = kind));
    }
    update_project(&app, &path, |p| p.mail = (kind == "mailpit").then_some(kind.clone()))
}

/// Confere a prévia pelo mesmo handle antes de alterar o arquivo ou iniciar o servi?o.
pub(crate) async fn project_mail_apply_if_matches(
    app: AppHandle,
    guard: &crate::project_env::ProjectEnvGuard,
    kind: &str,
    matches: impl FnOnce(&str, &str) -> bool,
) -> CmdResult<bool> {
    if kind != "mailpit" {
        return Err(t!("serviço de e-mail desconhecido: {kind}", kind = kind));
    }
    let path = guard.path();
    if !envfile::env_path(path).is_file() {
        return Err(t!("o projeto não tem arquivo .env"));
    }
    let applied = envfile::write_if_matches(path, &mail_changes(kind), matches).map_err(|e| e.to_string())?;
    if applied.is_none() {
        return Ok(false);
    }
    env_changed(&app, path);
    start_mailpit(&app).await?;
    update_project(&app, path, |p| p.mail = Some(kind.to_string()))?;
    Ok(true)
}

// ================= Logs =================

#[derive(Serialize)]
pub struct LogFile {
    name: String,
    size: u64,
    modified: u64,
}

/// Pasta de logs do projeto: `storage\logs` (Laravel) ou `logs`.
fn log_dir(project: &Path) -> PathBuf {
    let laravel = project.join("storage").join("logs");
    if laravel.is_dir() { laravel } else { project.join("logs") }
}

fn safe_log(project: &Path, name: &str) -> Result<PathBuf, String> {
    if name.is_empty() || name.contains(['/', '\\', ':']) || name.contains("..") || !name.ends_with(".log") {
        return Err(t!("arquivo de log inválido"));
    }
    Ok(log_dir(project).join(name))
}

// O caminho é conferido no handle após a abertura.
#[cfg(windows)]
fn open_log_checked_mode(project: &Path, name: &str, write: bool) -> CmdResult<std::fs::File> {
    use std::os::windows::{fs::{MetadataExt, OpenOptionsExt}, io::AsRawHandle};
    use std::os::windows::ffi::OsStringExt;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetFinalPathNameByHandleW(handle: *mut std::ffi::c_void, path: *mut u16, size: u32, flags: u32) -> u32;
    }
    const REPARSE: u32 = 0x400;
    const OPEN_REPARSE: u32 = 0x0020_0000;
    let root = project.canonicalize().map_err(|e| e.to_string())?;
    let chosen = log_dir(&root);
    let relative = chosen.strip_prefix(&root).map_err(|_| t!("pasta de logs inválida"))?;
    let mut component = root.clone();
    for part in relative.components() {
        component.push(part);
        if std::fs::symlink_metadata(&component).map_err(|e| e.to_string())?.file_attributes() & REPARSE != 0 {
        return Err(t!("pasta de logs inválida"));
        }
    }
    let path = safe_log(&root, name)?;
    let file = std::fs::OpenOptions::new().read(true).write(write).custom_flags(OPEN_REPARSE).open(path).map_err(|e| e.to_string())?;
    let metadata = file.metadata().map_err(|e| e.to_string())?;
    if !metadata.is_file() || metadata.file_attributes() & REPARSE != 0 {
        return Err(t!("arquivo de log inválido"));
    }
    let handle = file.as_raw_handle();
    // SAFETY: handle is owned by file; the second call writes within the allocated buffer.
    let length = unsafe { GetFinalPathNameByHandleW(handle, std::ptr::null_mut(), 0, 0) };
    if length == 0 { return Err(std::io::Error::last_os_error().to_string()); }
    let mut buffer = vec![0u16; length as usize + 1];
    let count = unsafe { GetFinalPathNameByHandleW(handle, buffer.as_mut_ptr(), buffer.len() as u32, 0) };
    if count == 0 || count as usize >= buffer.len() { return Err(t!("arquivo de log inválido")); }
    buffer.truncate(count as usize);
    let final_path = PathBuf::from(std::ffi::OsString::from_wide(&buffer));
    if !final_path.starts_with(&root) { return Err(t!("arquivo de log inválido")); }
    Ok(file)
}

#[cfg(not(windows))]
fn open_log_checked_mode(_: &Path, _: &str, _: bool) -> CmdResult<std::fs::File> {
    Err("Leitura segura de logs disponível apenas no Windows".into())
}

fn open_log_checked(project: &Path, name: &str) -> CmdResult<std::fs::File> {
    open_log_checked_mode(project, name, false)
}

#[tauri::command]
pub fn log_files(path: PathBuf) -> Vec<LogFile> {
    let mut list: Vec<LogFile> = std::fs::read_dir(log_dir(&path))
        .map(|r| {
            r.flatten()
                .filter(|e| e.path().extension().is_some_and(|x| x == "log"))
                .filter_map(|e| {
                    let name = e.file_name().to_string_lossy().to_string();
                    let m = open_log_checked(&path, &name).ok()?.metadata().ok()?;
                    Some(LogFile {
                        name,
                        size: m.len(),
                        modified: m.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs(),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    list.sort_by_key(|f| std::cmp::Reverse(f.modified));
    list
}

#[derive(Serialize)]
pub struct LogChunk {
    text: String,
    offset: u64,
    /// O arquivo encolheu (foi limpo ou trocado): o texto recomeça.
    reset: bool,
}

/// Lê o que entrou no log desde `offset`. Na primeira leitura (sem
/// offset) traz só o final (até 256 KB), para não pesar.
#[tauri::command]
pub fn log_read(path: PathBuf, name: String, offset: Option<u64>) -> CmdResult<LogChunk> {
    const FIRST: u64 = 256 * 1024;
    let mut f = open_log_checked(&path, &name)?;
    let size = f.metadata().map_err(|e| e.to_string())?.len();
    let (start, reset) = match offset {
        Some(o) if o <= size => (o, false),
        Some(_) => (size.saturating_sub(FIRST), true),
        None => (size.saturating_sub(FIRST), true),
    };
    let len = (size - start).min(4 * 1024 * 1024);
    f.seek(SeekFrom::Start(start)).map_err(|e| e.to_string())?;
    let mut buf = vec![0u8; len as usize];
    f.read_exact(&mut buf).map_err(|e| e.to_string())?;
    Ok(LogChunk { text: String::from_utf8_lossy(&buf).to_string(), offset: start + len, reset })
}

/// Esvazia o arquivo de log (a pessoa confirma antes).
#[tauri::command]
pub fn log_clear(path: PathBuf, name: String) -> CmdResult<()> {
    log_clear_if_matches(&path, &name, |_| Ok(()))
}

#[derive(Serialize)]
pub(crate) struct LogSnapshot {
    volume: u32,
    file_id: u64,
    pub(crate) bytes: u64,
    modified: u64,
}

#[cfg(windows)]
fn log_snapshot(file: &std::fs::File) -> CmdResult<LogSnapshot> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle};
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: o handle pertence ao arquivo aberto e o buffer tem o tipo exigido.
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
        return Err(std::io::Error::last_os_error().to_string());
    }
    if info.nNumberOfLinks != 1 {
        return Err(t!("arquivo de log inválido"));
    }
    let parts = |high, low| (u64::from(high) << 32) | u64::from(low);
    Ok(LogSnapshot {
        volume: info.dwVolumeSerialNumber,
        file_id: parts(info.nFileIndexHigh, info.nFileIndexLow),
        bytes: parts(info.nFileSizeHigh, info.nFileSizeLow),
        modified: parts(info.ftLastWriteTime.dwHighDateTime, info.ftLastWriteTime.dwLowDateTime),
    })
}

#[cfg(not(windows))]
fn log_snapshot(_: &std::fs::File) -> CmdResult<LogSnapshot> {
    Err(t!("só no Windows"))
}

pub(crate) fn log_clear_preview(path: &Path, name: &str) -> CmdResult<LogSnapshot> {
    log_snapshot(&open_log_checked(path, name)?)
}

pub(crate) fn log_clear_if_matches<E: From<String>>(
    path: &Path, name: &str, check: impl FnOnce(&LogSnapshot) -> Result<(), E>,
) -> Result<(), E> {
    let file = open_log_checked_mode(path, name, true)?;
    check(&log_snapshot(&file)?)?;
    file.set_len(0).map_err(|e| e.to_string())
        .map_err(E::from)
}

#[tauri::command]
pub fn log_open(app: AppHandle, path: PathBuf, name: String) -> CmdResult<()> {
    use tauri_plugin_opener::OpenerExt;
    let file = safe_log(&path, &name)?;
    app.opener().open_path(file.display().to_string(), None::<&str>).map_err(|e| e.to_string())
}

// ================= Após mudar o .env =================

/// `php artisan config:clear` se o projeto tiver a configuração em cache
/// (`bootstrap/cache/config.php`): com o cache, o Laravel ignora o `.env`.
#[cfg(all(test, windows))]
mod log_safety_tests {
    use super::*;
    #[test]
    fn incremental_read_and_unsafe_name() {
        let root = std::env::temp_dir().join(format!("larafim-log-test-{}", std::process::id()));
        std::fs::create_dir_all(root.join("logs")).unwrap();
        std::fs::write(root.join("logs").join("app.log"), b"abcdef").unwrap();
        let part = log_read(root.clone(), "app.log".into(), Some(3)).unwrap();
        assert_eq!(part.text, "def");
        assert_eq!(part.offset, 6);
        assert!(log_read(root.clone(), "../secret.log".into(), None).is_err());
        assert!(log_clear(root.clone(), "../secret.log".into()).is_err());
        let preview = log_clear_preview(&root, "app.log").unwrap();
        let path = root.join("logs").join("app.log");
        std::fs::write(&path, b"abcdefghi").unwrap();
        assert!(log_clear_if_matches::<String>(&root, "app.log", |current| {
            if preview.bytes == current.bytes { Ok(()) } else { Err("prévia vencida".into()) }
        }).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"abcdefghi");
        log_clear(root.clone(), "app.log".into()).unwrap();
        assert_eq!(std::fs::metadata(root.join("logs").join("app.log")).unwrap().len(), 0);
        std::fs::remove_dir_all(root).unwrap();
    }
}

fn clear_config_cache(app: &AppHandle, path: &Path) {
    if !path.join("artisan").is_file() || !path.join("bootstrap").join("cache").join("config.php").is_file() {
        return;
    }
    let Ok(view) = view_of(app, path) else { return };
    let installed = rphp::list_installed(&app.state::<AppState>().paths.php_dir());
    let Some(php) = crate::server::php_for(&view, &installed).0 else { return };
    let (exe, artisan) = (php.dir.join("php.exe").display().to_string(), path.join("artisan").display().to_string());
    let ok = crate::redis::run_hidden(&exe, &[&artisan, "config:clear"], std::time::Duration::from_secs(60)).is_some_and(|(ok, _)| ok);
    tracing::info!(path = %path.display(), ok, "config:clear depois de mudar o .env");
}

/// Laravel Go/Rust lê o `.env` só ao subir, e o PHP a cada requisição.
async fn restart_app_if_running(app: &AppHandle, path: &Path) {
    let Ok(view) = view_of(app, path) else { return };
    if view.kind.is_compiled()
        && app.state::<ServerState>().dev.is_running(&crate::server::dev_key(path))
        && let Err(e) = crate::server::restart_dev(app.clone(), path.to_path_buf()).await
    {
        tracing::warn!(project = view.name, "servidor do projeto não reiniciou: {}", e.message);
    }
}

/// Depois de mudar o `.env`: limpa o cache de configuração e reinicia os
/// workers que estão rodando (processos longos leem o `.env` só ao subir).
pub fn env_changed(app: &AppHandle, path: &Path) {
    let (app, path) = (app.clone(), path.to_path_buf());
    tauri::async_runtime::spawn(async move {
        let (a, p) = (app.clone(), path.clone());
        let _ = tauri::async_runtime::spawn_blocking(move || clear_config_cache(&a, &p)).await;
        restart_app_if_running(&app, &path).await;
        let Ok(view) = view_of(&app, &path) else { return };
        for w in ["queue", "schedule", "reverb"] {
            if app.state::<ServerState>().dev.is_running(&worker_key(&path, w))
                && let Err(e) = start_worker(&app, &view, w)
            {
                tracing::warn!(project = view.name, worker = w, "worker não reiniciou: {e}");
            }
        }
    });
}

// ================= Instalações no projeto (Composer/Artisan) =================

#[derive(Clone, Serialize)]
struct InstallProgress {
    path: PathBuf,
    line: String,
    percent: u8,
}

/// Roda um comando do Composer/Artisan no projeto e manda cada linha (com a
/// porcentagem estimada) no evento `project-install`. Devolve (ok, saída).
pub(crate) fn run_install(
    app: &AppHandle,
    path: &Path,
    exe: &Path,
    args: &[String],
    env: &[(&str, String)],
) -> (bool, String) {
    use std::io::BufRead;
    use std::process::{Command, Stdio};
    let mut cmd = Command::new(exe);
    cmd.args(args).current_dir(path).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    for (k, v) in env {
        cmd.env(k, v);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => return (false, e.to_string()),
    };
    let out = std::sync::Arc::new(Mutex::new(String::new()));
    let percent = std::sync::Arc::new(Mutex::new(5u8));
    let emit = |line: &str, p: u8| {
        let _ = app.emit("project-install", InstallProgress { path: path.to_path_buf(), line: line.to_string(), percent: p });
    };
    emit("", 5);
    let readers: Vec<Box<dyn std::io::Read + Send>> = vec![
        Box::new(child.stdout.take().expect("stdout")),
        Box::new(child.stderr.take().expect("stderr")),
    ];
    let handles: Vec<_> = readers
        .into_iter()
        .map(|r| {
            let (app, path, out, percent) = (app.clone(), path.to_path_buf(), out.clone(), percent.clone());
            std::thread::spawn(move || {
                for line in std::io::BufReader::new(r).lines().map_while(Result::ok) {
                    let line = larafim_server::devserver::strip_ansi(&line);
                    let p = {
                        let mut cur = percent.lock().unwrap();
                        if let Some(n) = larafim_core::composer::progress(&line) {
                            *cur = (*cur).max(n); // nunca volta
                        }
                        *cur
                    };
                    {
                        let mut o = out.lock().unwrap();
                        if o.len() < 64 * 1024 {
                            o.push_str(&line);
                            o.push('\n');
                        }
                    }
                    if !line.trim().is_empty() {
                        let _ = app.emit("project-install", InstallProgress { path: path.clone(), line: line.trim().to_string(), percent: p });
                    }
                }
            })
        })
        .collect();
    let ok = child.wait().map(|s| s.success()).unwrap_or(false);
    for h in handles {
        let _ = h.join();
    }
    emit("", if ok { 100 } else { *percent.lock().unwrap() });
    let text = out.lock().unwrap().clone();
    (ok, text)
}

// ================= Ações rápidas (artisan/composer) =================

#[derive(Serialize)]
pub struct RunResult {
    pub(crate) ok: bool,
    pub(crate) output: String,
    pub(crate) millis: u64,
}

/// Roda um programa sem janela, juntando stdout e stderr (até 256 KB cada) e
/// matando o processo se passar de `timeout`. Devolve (ok, saída sem ANSI).
pub(crate) fn run_captured(exe: &Path, args: &[String], cwd: &Path, env: &[(&str, String)], timeout: std::time::Duration) -> (bool, String) {
    let c = run_split(exe, args, cwd, env, timeout);
    let mut bytes = c.stdout;
    bytes.extend(c.stderr);
    let mut text: String = String::from_utf8_lossy(&bytes)
        .lines()
        .map(larafim_server::devserver::strip_ansi)
        .collect::<Vec<_>>()
        .join("\n");
    if c.timed_out {
        text.push_str(&format!("\n{}", t!("passou de {a} minutos e foi interrompido", a = timeout.as_secs() / 60)));
    }
    (c.ok, text.trim().to_string())
}

/// Saída de um programa com stdout e stderr separados (para ler JSON).
pub(crate) struct Captured {
    pub(crate) ok: bool,
    pub(crate) timed_out: bool,
    pub(crate) stdout: Vec<u8>,
    pub(crate) stderr: Vec<u8>,
}

/// Como `run_captured`, sem juntar as saídas. Falha ao abrir vira `stderr`.
pub(crate) fn run_split(exe: &Path, args: &[String], cwd: &Path, env: &[(&str, String)], timeout: std::time::Duration) -> Captured {
    run_with(exe, args, cwd, env, timeout, None)
}

/// Como `run_split`, mas o tempo limite (e o fim do Larafim) encerra também
/// os processos que o programa abriu: um compilador não pode ficar para trás.
pub(crate) fn run_tree(exe: &Path, args: &[String], cwd: &Path, env: &[(&str, String)], timeout: std::time::Duration) -> Captured {
    run_with(exe, args, cwd, env, timeout, Some(larafim_server::devserver::job::Job::new()))
}

fn run_with(
    exe: &Path, args: &[String], cwd: &Path, env: &[(&str, String)], timeout: std::time::Duration,
    job: Option<larafim_server::devserver::job::Job>,
) -> Captured {
    use std::process::{Command, Stdio};
    let mut cmd = Command::new(exe);
    cmd.args(args).current_dir(cwd).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    for (k, v) in env {
        cmd.env(k, v);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => return Captured { ok: false, timed_out: false, stdout: Vec::new(), stderr: e.to_string().into_bytes() },
    };
    #[cfg(windows)]
    if let Some(job) = &job {
        use std::os::windows::io::AsRawHandle;
        job.assign(child.as_raw_handle());
    }
    let read = |r: Option<Box<dyn Read + Send>>| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            if let Some(r) = r {
                let _ = r.take(256 * 1024).read_to_end(&mut buf);
            }
            buf
        })
    };
    let out = read(child.stdout.take().map(|s| Box::new(s) as Box<dyn Read + Send>));
    let err = read(child.stderr.take().map(|s| Box::new(s) as Box<dyn Read + Send>));
    let started = std::time::Instant::now();
    let (ok, timed_out) = loop {
        match child.try_wait() {
            Ok(Some(s)) => break (s.success(), false),
            Ok(None) if started.elapsed() > timeout => {
                if let Some(job) = &job {
                    job.terminate();
                }
                let _ = child.kill();
                let _ = child.wait();
                break (false, true);
            }
            Ok(None) => std::thread::sleep(std::time::Duration::from_millis(50)),
            Err(_) => break (false, false),
        }
    };
    Captured { ok, timed_out, stdout: out.join().unwrap_or_default(), stderr: err.join().unwrap_or_default() }
}

/// Ação rápida do painel: `php artisan …` (botão ou texto digitado) ou uma
/// ação fechada do Composer, com o PHP do projeto, sem shell e com tempo limite.
#[tauri::command]
pub async fn project_run(app: AppHandle, path: PathBuf, tool: String, command: String) -> CmdResult<RunResult> {
    let guard = crate::project_env::lock(&path).await?;
    project_run_locked(app, &guard, tool, command).await
}

pub(crate) async fn project_run_locked(app: AppHandle, guard: &crate::project_env::ProjectEnvGuard, tool: String, command: String) -> CmdResult<RunResult> {
    let path = guard.path().to_path_buf();
    let view = view_of(&app, &path)?;
    // Node: sem PHP, com o gerenciador do projeto.
    if tool == "node-install" || tool == "node-script" {
        let result = crate::node_quick::run(&app, &view, tool == "node-install", &command).await;
        tracing::info!(path = %path.display(), tool, command, ok = result.as_ref().is_ok_and(|r| r.ok), "ação rápida");
        return result;
    }
    // Laravel Go/Rust: o comando é do próprio programa, sem PHP.
    if view.kind.is_compiled() {
        if tool != "artisan" {
            return Err(t!("ferramenta desconhecida"));
        }
        let mut args = larafim_core::artisan::app_args(&command)?;
        // Cache, fila e sessão usam o banco por padrão: liga para qualquer comando.
        crate::server::start_project_db(&app, &view).await?;
        args.push("--no-interaction".into());
        let started = std::time::Instant::now();
        let (ok, output) = crate::compiled::run(&app, &path, args).await?;
        tracing::info!(path = %path.display(), tool, command, ok, "ação rápida");
        return Ok(RunResult { ok, output, millis: started.elapsed().as_millis() as u64 });
    }
    let paths = app.state::<AppState>().paths.clone();
    let installed = rphp::list_installed(&paths.php_dir());
    let php = crate::server::php_for(&view, &installed).0.ok_or_else(|| t!("nenhum PHP instalado atende a este projeto"))?;
    let flags = ["--no-interaction".to_string(), "--no-ansi".to_string()];
    let args: Vec<String> = match tool.as_str() {
        "artisan" => {
            if !view.path.join("artisan").is_file() {
                return Err(t!("o projeto não tem o arquivo artisan"));
            }
            let a = larafim_core::artisan::artisan_args(&command)?;
            // Migrações e seeds precisam do banco do projeto ligado.
            if a[0].starts_with("migrate") || a[0].starts_with("db:") {
                crate::server::start_project_db(&app, &view).await?;
            }
            std::iter::once("artisan".to_string()).chain(a).chain(flags).collect()
        }
        "composer" => {
            let composer = larafim_runtimes::extras::composer_path(&paths);
            if !composer.is_file() {
                return Err(t!("o Composer ainda não foi baixado (instale um PHP pelo Larafim)"));
            }
            if !view.path.join("composer.json").is_file() {
                return Err(t!("o projeto não tem composer.json"));
            }
            let a = larafim_core::artisan::composer_args(&command).ok_or_else(|| t!("ação do Composer desconhecida"))?;
            std::iter::once(composer.display().to_string()).chain(a).chain(flags).collect()
        }
        _ => return Err(t!("ferramenta desconhecida")),
    };
    let exe = php.dir.join("php.exe");
    // Scripts do Composer chamam `php`: o do projeto vem primeiro no PATH.
    let env = [
        ("PATH", format!("{};{}", php.dir.display(), std::env::var("PATH").unwrap_or_default())),
        ("COMPOSER_NO_INTERACTION", "1".to_string()),
    ];
    let dir = view.path.clone();
    let started = std::time::Instant::now();
    let (ok, output) = tauri::async_runtime::spawn_blocking(move || {
        let env: Vec<(&str, String)> = env.iter().map(|(k, v)| (*k, v.clone())).collect();
        run_captured(&exe, &args, &dir, &env, std::time::Duration::from_secs(600))
    })
    .await
    .map_err(|e| e.to_string())?;
    tracing::info!(path = %path.display(), tool, command, ok, "ação rápida");
    Ok(RunResult { ok, output, millis: started.elapsed().as_millis() as u64 })
}

// ================= Workers do Laravel =================

pub fn worker_key(path: &Path, worker: &str) -> String {
    format!("{}|{worker}", path.display().to_string().to_lowercase())
}

fn worker_command(worker: &str) -> Option<&'static str> {
    match worker {
        "queue" => Some("artisan queue:work --tries=3"),
        "schedule" => Some("artisan schedule:work"),
        "reverb" => Some("artisan reverb:start"),
        _ => None,
    }
}

/// O projeto aceita este worker? No Go e no Rust a fila já roda no `npm run dev`.
fn check_worker(kind: ProjectKind, worker: &str) -> Result<(), String> {
    match kind {
        ProjectKind::Laravel => Ok(()),
        _ if !kind.is_compiled() => Err(t!("workers só existem em projetos Laravel")),
        _ if worker == "queue" => Err(t!("neste projeto a fila já roda junto com o servidor (npm run dev)")),
        _ => Ok(()),
    }
}

/// Sobe um worker com o PHP do projeto (ou com o próprio programa, no Go e no Rust).
pub fn start_worker(app: &AppHandle, view: &ProjectView, worker: &str) -> Result<(), String> {
    let args = worker_command(worker).ok_or_else(|| t!("worker desconhecido"))?;
    check_worker(view.kind, worker)?;
    let key = worker_key(&view.path, worker);
    // O Reverb escuta na porta do projeto (a linha de comando vale mais que o
    // .env), para dois projetos não disputarem a 8080.
    let args = if worker == "reverb" {
        let port = view.reverb_port.ok_or_else(|| t!("ligue o Reverb pelo painel do projeto para escolher a porta"))?;
        if !app.state::<ServerState>().dev.is_running(&key)
            && let Err(owner) = larafim_server::port::check_free(port)
        {
            let who = owner.map(|o| o.name).unwrap_or_else(|| t!("outro programa"));
            return Err(t!(
                "a porta {port} (Reverb) está ocupada por {who}; desligue e ligue o Reverb para trocar de porta",
                port = port,
                who = who
            ));
        }
        format!("{args} --host={} --port={port}", reverb::HOST)
    } else if worker == "queue" {
        // Nomes já validados (só letras, números e `._:-`): seguros no cmd.exe.
        let list: Vec<&str> = view.queues.iter().map(String::as_str).filter(|q| safety::is_queue_name(q)).collect();
        let connection = if crate::redis::wanted_by(view) { " redis" } else { "" };
        let args = args.replacen("queue:work", &format!("queue:work{connection}"), 1);
        if list.is_empty() { args } else { format!("{args} --queue={}", list.join(",")) }
    } else {
        args.to_string()
    };
    if view.kind.is_compiled() {
        let dev = &app.state::<ServerState>().dev;
        // Para antes: o programa aberto não deixa apagar o arquivo antigo.
        dev.stop(&key);
        let args = args.trim_start_matches("artisan ");
        let (command, env) = crate::compiled::worker_command(app, view, worker, args)?;
        return dev
            .start(DevSpec {
                key,
                cwd: view.path.clone(),
                command,
                node_dir: app.state::<AppState>().paths.bin_dir(),
                env,
                fixed_port: None,
            })
            .map_err(|e| e.to_string());
    }
    let installed = rphp::list_installed(&app.state::<AppState>().paths.php_dir());
    let (php, _) = crate::server::php_for(view, &installed);
    let php = php.ok_or_else(|| t!("nenhum PHP instalado atende a este projeto"))?;
    let exe = php.dir.join("php.exe");
    app.state::<ServerState>()
        .dev
        .start(DevSpec {
            key,
            cwd: view.path.clone(),
            command: format!("\"{}\" {args}", exe.display()),
            node_dir: php.dir.clone(),
            env: Vec::new(),
            fixed_port: None,
        })
        .map_err(|e| e.to_string())
}

pub fn stop_workers(app: &AppHandle, path: &Path) {
    for w in ["queue", "schedule", "reverb"] {
        app.state::<ServerState>().dev.stop(&worker_key(path, w));
    }
}

/// Liga os workers marcados de um projeto (ao ficar online).
pub fn start_workers(app: &AppHandle, view: &ProjectView) {
    for w in &view.workers {
        if check_worker(view.kind, w).is_err() {
            continue;
        }
        // Fila ligada antes de existir a descoberta: descobre e liga depois.
        if w == "queue" && view.queues.is_empty() {
            let (app, view) = (app.clone(), view.clone());
            tauri::async_runtime::spawn(async move {
                let found = discover_queues(&app, &view).await;
                // O projeto pode ter sido desligado durante a descoberta.
                let started = update_project(&app, &view.path, |p| p.queues = found)
                    .and_then(|_| view_of(&app, &view.path))
                    .and_then(|v| if v.online { start_worker(&app, &v, "queue") } else { Ok(()) });
                if let Err(e) = started {
                    tracing::warn!(project = view.name, "worker de fila não iniciou: {e}");
                }
            });
            continue;
        }
        if let Err(e) = start_worker(app, view, w) {
            tracing::warn!(project = view.name, worker = w, "worker não iniciou: {e}");
        }
    }
}

// Comandos que iniciam processos precisam ser `async`: o gerenciador de
// processos usa o runtime assíncrono (num comando síncrono o app cairia).

/// Marca/desmarca um worker. Se o projeto estiver online, liga/desliga na hora.
/// O Reverb liga na hora mesmo com o projeto offline e ajusta o `.env` (a
/// interface mostra a prévia antes).
#[tauri::command]
pub async fn worker_set(app: AppHandle, path: PathBuf, worker: String, enabled: bool) -> CmdResult<()> {
    worker_command(&worker).ok_or_else(|| t!("worker desconhecido"))?;
    if worker == "reverb" && enabled {
        return reverb_enable(&app, &path).await;
    }
    if enabled {
        check_worker(view_of(&app, &path)?.kind, &worker)?;
    }
    // Primeira vez: descobre as filas do projeto antes de ligar.
    if worker == "queue" && enabled && view_of(&app, &path)?.queues.is_empty() {
        let found = discover_queues(&app, &view_of(&app, &path)?).await;
        update_project(&app, &path, |p| p.queues = found)?;
    }
    update_project(&app, &path, |p| {
        p.workers.retain(|w| w != &worker);
        if enabled {
            p.workers.push(worker.clone());
        }
    })?;
    let view = view_of(&app, &path)?;
    if enabled && view.online {
        start_worker(&app, &view, &worker)?;
    } else if !enabled {
        app.state::<ServerState>().dev.stop(&worker_key(&path, &worker));
    }
    if worker == "reverb" {
        crate::server::after_change(&app, false);
    }
    Ok(())
}

#[tauri::command]
pub async fn worker_restart(app: AppHandle, path: PathBuf, worker: String) -> CmdResult<()> {
    let view = view_of(&app, &path)?;
    check_worker(view.kind, &worker)?;
    if worker == "reverb" {
        crate::server::start_project_db(&app, &view).await?;
        start_reverb(&app, &view).await?;
        stop_reverb_if_offline(&app, &path);
        Ok(())
    } else {
        start_worker(&app, &view, &worker)
    }
}

/// Status e saída de qualquer processo gerenciado, pela chave.
#[tauri::command]
pub fn process_info(app: AppHandle, key: String) -> crate::server::DevInfo {
    crate::server::dev_info_for(&app, &key)
}

/// Projeto tem Reverb instalado?
#[tauri::command]
pub fn has_reverb(path: PathBuf) -> bool {
    match compiled_kind(&path) {
        Some(kind) => larafim_core::compiled::missing_reverb(&path, kind).is_none(),
        None => reverb::is_installed(&path),
    }
}

/// Instala o Reverb no projeto (a pessoa confirma antes): o mesmo que
/// `php artisan install:broadcasting --reverb`, sem perguntas e sem npm,
/// usando o PHP e o Composer do Larafim. Altera composer.json, rotas e .env.
#[tauri::command]
pub async fn project_install_reverb(app: AppHandle, path: PathBuf) -> CmdResult<()> {
    let guard = crate::project_env::lock(&path).await?;
    project_install_reverb_locked(app, &guard).await
}

pub(crate) async fn project_install_reverb_locked(app: AppHandle, guard: &crate::project_env::ProjectEnvGuard) -> CmdResult<()> {
    let path = guard.path().to_path_buf();
    if reverb::is_installed(&path) {
        return Ok(());
    }
    let view = view_of(&app, &path)?;
    if view.kind != ProjectKind::Laravel {
        return Err(t!("workers só existem em projetos Laravel"));
    }
    let paths = app.state::<AppState>().paths.clone();
    let composer = larafim_runtimes::extras::composer_path(&paths);
    if !composer.is_file() {
        return Err(t!("o Composer ainda não foi baixado (instale um PHP pelo Larafim)"));
    }
    let installed = rphp::list_installed(&paths.php_dir());
    let php = crate::server::php_for(&view, &installed).0.ok_or_else(|| t!("nenhum PHP instalado atende a este projeto"))?;
    // O comando roda o reverb:install, que lê o banco/cache em alguns projetos.
    crate::server::start_project_db(&app, &view).await?;
    let (app2, dir) = (app.clone(), path.clone());
    let args: Vec<String> = ["artisan", "install:broadcasting", "--reverb", "--without-node", "--no-interaction", "--no-ansi"]
        .iter()
        .map(|s| s.to_string())
        .chain([format!("--composer={}", composer.display())])
        .collect();
    let exe = php.dir.join("php.exe");
    // O Composer chamado pelo Laravel usa este PHP (o do projeto).
    let path_env = format!("{};{}", php.dir.display(), std::env::var("PATH").unwrap_or_default());
    let (ok, out) = tauri::async_runtime::spawn_blocking(move || {
        run_install(&app2, &dir, &exe, &args, &[("PATH", path_env), ("COMPOSER_NO_INTERACTION", "1".into())])
    })
    .await
    .map_err(|e| e.to_string())?;
    tracing::info!(path = %path.display(), ok, "install:broadcasting --reverb");
    // Instalação interrompida deixa o vendor sem autoload novo ("Class Pusher\Pusher
    // not found"): refaz o autoload e publica a config, se faltar.
    let (ok, out) = if !reverb::is_installed(&path) && path.join("vendor").join("laravel").join("reverb").is_dir() {
        let (app2, dir, exe) = (app.clone(), path.clone(), php.dir.join("php.exe"));
        let args = vec![composer.display().to_string(), "dump-autoload".into(), "--no-interaction".into(), "--no-ansi".into()];
        tauri::async_runtime::spawn_blocking(move || run_install(&app2, &dir, &exe, &args, &[("COMPOSER_NO_INTERACTION", "1".into())]))
            .await
            .map_err(|e| e.to_string())?
    } else {
        (ok, out)
    };
    if reverb::is_installed(&path) && !path.join("config").join("reverb.php").is_file() {
        let (app2, dir, exe) = (app.clone(), path.clone(), php.dir.join("php.exe"));
        let args: Vec<String> = ["artisan", "vendor:publish", "--tag=reverb-config", "--no-interaction", "--no-ansi"].iter().map(|s| s.to_string()).collect();
        let _ = tauri::async_runtime::spawn_blocking(move || run_install(&app2, &dir, &exe, &args, &[])).await;
    }
    if !ok || !reverb::is_installed(&path) {
        let tail: String = out.trim().chars().rev().take(500).collect::<String>().chars().rev().collect();
        return Err(t!("não foi possível instalar o Reverb: {a}", a = tail));
    }
    env_changed(&app, &path);
    Ok(())
}

// ================= Filas =================

/// Pergunta ao Laravel quais filas ele declara (conexão padrão, Horizon,
/// `queue.names`) e junta com os `onQueue('...')` do código. Se o PHP
/// falhar (banco desligado num provider, por exemplo), fica só a varredura.
async fn discover_queues(app: &AppHandle, view: &ProjectView) -> Vec<String> {
    let installed = rphp::list_installed(&app.state::<AppState>().paths.php_dir());
    let php = crate::server::php_for(view, &installed).0.map(|p| p.dir.join("php.exe"));
    let dir = view.path.clone();
    let probe = tauri::async_runtime::spawn_blocking(move || {
        let declared = php.map(|exe| run_probe(&exe, &dir)).unwrap_or_default();
        larafim_core::queues::merge(&[declared, larafim_core::queues::scan_project(&dir)])
    });
    probe.await.unwrap_or_else(|_| vec!["default".into()])
}

/// Roda `PHP_PROBE` com tempo limite (um provider travado não segura o app).
fn run_probe(php: &Path, project: &Path) -> Vec<String> {
    use std::process::{Command, Stdio};
    let mut cmd = Command::new(php);
    cmd.arg("-r").arg(larafim_core::queues::PHP_PROBE).current_dir(project).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let Ok(mut child) = cmd.spawn() else { return Vec::new() };
    let mut stdout = child.stdout.take();
    let reader = std::thread::spawn(move || {
        let mut s = String::new();
        if let Some(out) = stdout.as_mut() {
            let _ = out.take(1024 * 1024).read_to_string(&mut s);
        }
        s
    });
    let started = std::time::Instant::now();
    while child.try_wait().ok().flatten().is_none() {
        if started.elapsed() > std::time::Duration::from_secs(30) {
            let _ = child.kill();
            tracing::warn!(path = %project.display(), "descoberta de filas passou do tempo");
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    let _ = child.wait();
    larafim_core::queues::parse_probe(&reader.join().unwrap_or_default())
}

/// Se o worker de fila estiver rodando, reinicia com a lista nova.
pub(crate) fn restart_queue_if_running(app: &AppHandle, path: &Path) -> Result<(), String> {
    if app.state::<ServerState>().dev.is_running(&worker_key(path, "queue")) {
        start_worker(app, &view_of(app, path)?, "queue")?;
    }
    Ok(())
}

/// Descobre de novo as filas do projeto e grava.
#[tauri::command]
pub async fn queues_discover(app: AppHandle, path: PathBuf) -> CmdResult<Vec<String>> {
    let view = view_of(&app, &path)?;
    if view.kind != ProjectKind::Laravel {
        return Err(t!("workers só existem em projetos Laravel"));
    }
    let found = discover_queues(&app, &view).await;
    update_project(&app, &path, |p| p.queues = found.clone())?;
    restart_queue_if_running(&app, &path)?;
    Ok(found)
}

/// Grava a lista editada pela pessoa (`a, b, c`).
#[tauri::command]
pub async fn queues_set(app: AppHandle, path: PathBuf, text: String) -> CmdResult<Vec<String>> {
    let list = larafim_core::queues::parse_list(&text).map_err(|bad| t!("nome de fila inválido: {a}", a = bad.escape_debug()))?;
    let list = if list.is_empty() { vec!["default".to_string()] } else { list };
    if list.len() > larafim_core::queues::MAX_QUEUES {
        return Err(t!("nome de fila inválido"));
    }
    update_project(&app, &path, |p| p.queues = list.clone())?;
    restart_queue_if_running(&app, &path)?;
    Ok(list)
}

// ================= Reverb =================

/// Portas que o Reverb deste projeto não pode usar: as dos outros projetos
/// (mesmo offline, para cada um manter a sua) e as dos serviços do Larafim.
fn reverb_reserved(app: &AppHandle, except: &Path) -> Vec<u16> {
    let state = app.state::<AppState>();
    let c = state.config.lock().unwrap().clone();
    let mut ports = vec![
        c.http_port,
        c.https_port,
        c.db_port,
        c.pg_port,
        MAIL_UI_PORT,
        MAIL_SMTP_PORT,
        crate::s3::S3_API_PORT,
        crate::s3::S3_CONSOLE_PORT,
    ];
    ports.extend(c.redis.as_ref().map(|r| r.port));
    for p in state.projects.lock().unwrap().projects.iter().filter(|p| !same_path(&p.path, except)) {
        ports.extend(p.reverb_port);
        ports.extend(p.db_port);
    }
    ports
}

/// Porta do Reverb do projeto: mantém a atual enquanto servir; senão, a
/// primeira livre da faixa.
fn reverb_port_for(app: &AppHandle, path: &Path) -> Result<u16, String> {
    let current = app.state::<AppState>().projects.lock().unwrap().find(path).and_then(|p| p.reverb_port);
    let reserved = reverb_reserved(app, path);
    let ours = app.state::<ServerState>().dev.is_running(&worker_key(path, "reverb"));
    if let Some(p) = current
        && reverb::PORTS.contains(&p)
        && !reserved.contains(&p)
        && (ours || larafim_server::port::check_free(p).is_ok())
    {
        return Ok(p);
    }
    reverb::pick_port(&reserved, |p| larafim_server::port::check_free(p).is_ok()).ok_or_else(|| {
        t!("nenhuma porta livre entre {a} e {b} para o Reverb", a = reverb::PORTS.start(), b = reverb::PORTS.end())
    })
}

/// Endereço do Reverb para o navegador: o domínio do projeto no gateway
/// (HTTPS, se estiver ligado).
fn reverb_public(app: &AppHandle, path: &Path) -> Result<reverb::Public, String> {
    let state = app.state::<AppState>();
    let c = state.config.lock().unwrap().clone();
    let domain = state.projects.lock().unwrap().find(path).map(|p| p.domain.clone()).ok_or_else(|| t!("importe o projeto antes"))?;
    Ok(reverb::Public {
        host: format!("{domain}.{}", c.tld),
        port: if c.https { c.https_port } else { c.http_port },
        https: c.https,
    })
}

fn reverb_credentials() -> reverb::Credentials {
    const ALNUM: &[u8] = b"abcdefghijklmnopqrstuvwxyz0123456789";
    reverb::Credentials {
        app_id: crate::s3::random_token(b"123456789", 6),
        app_key: crate::s3::random_token(ALNUM, 20),
        app_secret: crate::s3::random_token(ALNUM, 20),
    }
}

#[derive(Serialize)]
pub struct ReverbPreview {
    installed: bool,
    port: u16,
    diff: Vec<DiffLine>,
    /// Não há .env: será criado a partir do .env.example.
    from_example: bool,
    /// Não há .env nem .env.example: só a porta muda.
    no_env: bool,
}

/// O que ligar o Reverb faria: porta escolhida e mudanças no `.env`.
#[tauri::command]
pub fn reverb_preview(app: AppHandle, path: PathBuf) -> CmdResult<ReverbPreview> {
    let env = envfile::env_path(&path);
    let example = path.join(".env.example");
    if !has_reverb(path.clone()) {
        return Ok(ReverbPreview { installed: false, port: 0, diff: Vec::new(), from_example: false, no_env: false });
    }
    let port = reverb_port_for(&app, &path)?;
    let base = std::fs::read_to_string(&env).or_else(|_| std::fs::read_to_string(&example)).unwrap_or_default();
    // Credenciais novas só aparecem como "gerada": o valor real é criado ao aplicar.
    let generated = t!("(gerada)");
    let fake = reverb::Credentials { app_id: generated.clone(), app_key: generated.clone(), app_secret: generated };
    let changes = reverb::env_changes(&base, port, &reverb_public(&app, &path)?, &fake);
    envfile::validate(&changes).map_err(|e| e.to_string())?;
    Ok(ReverbPreview {
        installed: true,
        port,
        diff: envfile::apply(&base, &changes).1,
        from_example: !env.exists() && example.exists(),
        no_env: !env.exists() && !example.exists(),
    })
}

/// Espera uma resposta HTTP do Reverb. A porta TCP pode abrir antes de o
/// Laravel terminar de carregar o cache e iniciar o loop de requisições.
async fn start_reverb(app: &AppHandle, view: &ProjectView) -> Result<(), String> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::time::{Duration, sleep, timeout};

    // Compila antes (no Rust leva minutos): a espera abaixo é só pelo servidor.
    let wait = if view.kind.is_compiled() {
        crate::compiled::check_build(app, view, "reverb").await?;
        60
    } else {
        12
    };
    let port = view.reverb_port.ok_or_else(|| t!("ligue o Reverb pelo painel do projeto para escolher a porta"))?;
    let key = worker_key(&view.path, "reverb");
    let dev = &app.state::<ServerState>().dev;
    start_worker(app, view, "reverb")?;
    let ready = timeout(Duration::from_secs(wait), async {
        while dev.is_running(&key) {
            let probe = timeout(Duration::from_millis(300), async {
                let mut socket = tokio::net::TcpStream::connect((reverb::HOST, port)).await?;
                socket.write_all(b"GET / HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n").await?;
                let mut prefix = [0u8; 5];
                socket.read_exact(&mut prefix).await?;
                Ok::<bool, std::io::Error>(&prefix == b"HTTP/")
            }).await;
            if matches!(probe, Ok(Ok(true))) && dev.is_running(&key) {
                return true;
            }
            sleep(Duration::from_millis(100)).await;
        }
        false
    }).await.unwrap_or(false);
    if ready {
        return Ok(());
    }
    if dev.is_running(&key) {
        dev.stop(&key);
        return Err(t!("o Reverb não respondeu na porta {port}. Confira a configuração do projeto.", port = port));
    }
    if dev.logs(&key).iter().any(|line| reverb::missing_cache_table(line)) {
        return Err(t!("o Reverb precisa da tabela de cache do Laravel. Confira as migrations e rode php artisan migrate no banco de desenvolvimento."));
    }
    Err(t!("o Reverb encerrou antes de aceitar conexões. Confira o log do processo."))
}

/// Lê a situação de agora: o projeto pode ter sido desligado enquanto o
/// Reverb compilava ou iniciava.
fn stop_reverb_if_offline(app: &AppHandle, path: &Path) {
    if !view_of(app, path).is_ok_and(|v| v.online) {
        app.state::<ServerState>().dev.stop(&worker_key(path, "reverb"));
    }
}

/// Liga o Reverb do projeto: escolhe a porta, ajusta o `.env` (com cópia),
/// marca para ligar junto com o projeto e já inicia.
async fn reverb_enable(app: &AppHandle, path: &Path) -> Result<(), String> {
    let guard = crate::project_env::lock(path).await?;
    reverb_enable_locked(app, &guard).await
}

async fn reverb_enable_locked(app: &AppHandle, guard: &crate::project_env::ProjectEnvGuard) -> Result<(), String> {
    let path = guard.path();
    let mut view = view_of(app, path)?;
    check_worker(view.kind, "reverb")?;
    if view.kind.is_compiled() && let Some(m) = larafim_core::compiled::missing_reverb(path, view.kind) {
        return Err(t!("O Reverb é uma opção deste projeto. Acrescente em {file}: {line}", file = m.file, line = m.line));
    }
    if !has_reverb(path.to_path_buf()) {
        return Err(t!("o Reverb não está instalado neste projeto (php artisan install:broadcasting)"));
    }
    let port = reverb_port_for(app, path)?;
    let public = reverb_public(app, path)?;
    // O `reverb:start` lê o cache mesmo com o projeto offline.
    crate::server::start_project_db(app, &view).await?;
    let env = envfile::env_path(path);
    let example = path.join(".env.example");
    if !env.exists() && example.exists() {
        std::fs::copy(&example, &env).map_err(|e| e.to_string())?;
    }
    if env.exists() {
        let text = std::fs::read_to_string(&env).map_err(|e| e.to_string())?;
        envfile::write(path, &reverb::env_changes(&text, port, &public, &reverb_credentials())).map_err(|e| e.to_string())?;
        clear_config_cache(app, path);
    }
    view.reverb_port = Some(port);
    start_reverb(app, &view).await?;
    if let Err(error) = update_project(app, path, |p| {
        p.reverb_port = Some(port);
        if !p.workers.iter().any(|w| w == "reverb") {
            p.workers.push("reverb".into());
        }
    }) {
        app.state::<ServerState>().dev.stop(&worker_key(path, "reverb"));
        return Err(error);
    }
    // Com o projeto offline o Reverb só sobe para validar a configuração:
    // ele roda junto com o projeto, então desliga até o projeto ficar online.
    stop_reverb_if_offline(app, path);
    tracing::info!(path = %path.display(), port, "Reverb do projeto ligado");
    // Rotas novas: o gateway passa a repassar o WebSocket para a porta.
    crate::server::after_change(app, false);
    // A fila também publica eventos: precisa ler o BROADCAST_* novo.
    restart_queue_if_running(app, path)?;
    restart_app_if_running(app, path).await;
    Ok(())
}

// ================= Xdebug =================

#[derive(Serialize)]
pub struct XdebugInfo {
    downloaded: bool,
    enabled: bool,
    launch_json: String,
}

fn installed_php(app: &AppHandle, version: &str) -> Result<rphp::InstalledPhp, String> {
    rphp::list_installed(&app.state::<AppState>().paths.php_dir())
        .into_iter()
        .find(|p| p.version == version)
        .ok_or_else(|| t!("o PHP {version} não está instalado", version = version))
}

#[tauri::command]
pub fn xdebug_info(app: AppHandle, version: String) -> CmdResult<XdebugInfo> {
    let php = installed_php(&app, &version)?;
    let s = tools::xdebug_state(&php);
    Ok(XdebugInfo { downloaded: s.downloaded, enabled: s.enabled, launch_json: tools::vscode_launch(None) })
}

/// Liga/desliga o Xdebug numa versão do PHP. Os processos do PHP dessa
/// versão são reiniciados para valer na próxima requisição.
#[tauri::command]
pub async fn xdebug_set(app: AppHandle, version: String, enabled: bool) -> CmdResult<XdebugInfo> {
    xdebug_set_if(app, version, enabled, |_| Ok(())).await
}

pub(crate) async fn xdebug_set_if(app: AppHandle, version: String, enabled: bool, check: impl FnOnce(&rphp::InstalledPhp) -> Result<(), String>) -> CmdResult<XdebugInfo> {
    let php = installed_php(&app, &version)?;
    let state = app.state::<crate::php::PhpState>();
    let _reservation = crate::php::reserve_php(&state, &php.minor)?;
    let php = installed_php(&app, &version)?;
    check(&php)?;
    if enabled && !tools::xdebug_state(&php).downloaded {
        let client = http_client().map_err(|e| e.to_string())?;
        tools::ensure_xdebug(&client, &php).await.map_err(|e| e.to_string())?;
    }
    tools::set_xdebug(&php, enabled).map_err(|e| e.to_string())?;
    app.state::<ServerState>().restart_php().await;
    tracing::info!(version, enabled, "Xdebug alterado");
    xdebug_info(app.clone(), version)
}

// ================= Projeto Laravel novo =================

/// Linguagem do projeto novo.
#[derive(Deserialize, JsonSchema, Clone, Copy, Default, Debug, PartialEq)]
#[serde(rename_all = "snake_case")]
#[schemars(crate = "larafim_mcp::schemars")]
pub enum Stack {
    #[default]
    Php,
    Go,
    Rust,
}

impl Stack {
    /// Go e Rust: o tipo que a pasta criada precisa ter.
    fn compiled(self) -> Option<ProjectKind> {
        match self {
            Stack::Php => None,
            Stack::Go => Some(ProjectKind::LaravelGo),
            Stack::Rust => Some(ProjectKind::LaravelRust),
        }
    }
}

#[derive(Deserialize)]
pub struct NewLaravel {
    pub(crate) name: String,
    pub(crate) root: PathBuf,
    #[serde(default)]
    pub(crate) stack: Stack,
    /// Só no PHP.
    #[serde(default)]
    pub(crate) php: Option<String>,
    /// Só no PHP: id de um item de `LARAVEL_KITS` ("none", "react"…).
    #[serde(default)]
    pub(crate) kit: Option<String>,
    /// Versão do starter kit com times (branch `teams`).
    #[serde(default)]
    pub(crate) teams: bool,
    /// PHP: "sqlite" ou "mariadb". Go e Rust: "postgres" ou "none".
    pub(crate) database: String,
    #[serde(flatten)]
    pub(crate) extras: Extras,
}

/// Opções extras, as mesmas do `laravel new` (e do Herd).
#[derive(Deserialize, Clone, Copy, Default, Debug)]
pub struct Extras {
    /// Repositório Git com um commit por etapa.
    #[serde(default)]
    pub(crate) git: bool,
    /// Pest no lugar do PHPUnit (testes convertidos).
    #[serde(default)]
    pub(crate) pest: bool,
    /// Laravel Boost (diretrizes e MCP para assistentes de IA).
    #[serde(default)]
    pub(crate) boost: bool,
}

/// Um starter kit do "Novo Laravel". Sempre a versão mais nova do Laravel:
/// é o que o instalador oficial (`laravel new`) e o Herd fazem.
#[derive(Serialize, Clone, Copy)]
pub struct LaravelKit {
    /// "none", "react", "vue", "svelte" ou "livewire".
    id: &'static str,
    /// Nome no seletor ("React"); vazio no "só Laravel" (a interface traduz).
    label: &'static str,
    /// Pacote do `composer create-project`.
    package: &'static str,
    /// Mesmo kit com times; `None` se o kit não tem essa variante.
    #[serde(skip)]
    teams_package: Option<&'static str>,
    /// A interface só mostra a opção "times" quando existe.
    teams: bool,
    /// Faixa de PHP aceita (minors, inclusive). Atualizar a cada versão
    /// nova do Laravel: abaixo do mínimo o Composer cairia numa versão velha.
    php_min: &'static str,
    php_max: &'static str,
}

/// Lista única (a interface lê daqui). `laravel/laravel` sem versão pega o
/// último release; os starter kits só publicam releases para o Laravel 12,
/// então vêm do branch `main` (o mesmo que `laravel new --react` usa), que
/// acompanha o Laravel atual.
pub const LARAVEL_KITS: &[LaravelKit] = &[
    LaravelKit { id: "none", label: "", package: "laravel/laravel", teams_package: None, teams: false, php_min: "8.3", php_max: "8.5" },
    LaravelKit { id: "react", label: "React", package: "laravel/react-starter-kit:dev-main", teams_package: Some("laravel/react-starter-kit:dev-teams"), teams: true, php_min: "8.3", php_max: "8.5" },
    LaravelKit { id: "vue", label: "Vue", package: "laravel/vue-starter-kit:dev-main", teams_package: Some("laravel/vue-starter-kit:dev-teams"), teams: true, php_min: "8.3", php_max: "8.5" },
    LaravelKit { id: "svelte", label: "Svelte", package: "laravel/svelte-starter-kit:dev-main", teams_package: Some("laravel/svelte-starter-kit:dev-teams"), teams: true, php_min: "8.3", php_max: "8.5" },
    LaravelKit { id: "livewire", label: "Livewire", package: "laravel/livewire-starter-kit:dev-main", teams_package: Some("laravel/livewire-starter-kit:dev-teams"), teams: true, php_min: "8.3", php_max: "8.5" },
];

/// "8.3" → (8, 3), para comparar minors.
fn minor_key(v: &str) -> Option<(u32, u32)> {
    let (a, b) = v.split_once('.')?;
    Some((a.parse().ok()?, b.parse().ok()?))
}

impl LaravelKit {
    fn accepts(&self, php: &str) -> bool {
        match (minor_key(php), minor_key(self.php_min), minor_key(self.php_max)) {
            (Some(p), Some(lo), Some(hi)) => lo <= p && p <= hi,
            _ => false,
        }
    }

    fn package_for(&self, teams: bool) -> Option<&'static str> {
        if teams { self.teams_package } else { Some(self.package) }
    }

    fn with_node(&self) -> bool {
        self.id != "none"
    }
}

#[tauri::command]
pub fn laravel_kits() -> Vec<LaravelKit> {
    LARAVEL_KITS.to_vec()
}

/// Marcadores que o comando imprime entre as etapas: a interface usa para
/// mostrar o progresso e esconde essas linhas do log.
const NPM_STEPS: &str = " && echo @@larafim:npm && npm install --no-fund --no-audit && echo @@larafim:build && npm run build";

/// Comando da criação. Os textos vêm de `LARAVEL_KITS` e de um nome já
/// validado (letras, números, - e _), então não há o que escapar.
fn create_command(package: &str, name: &str, with_node: bool) -> String {
    let mut command = format!(
        "echo @@larafim:composer && composer create-project {package} \"{name}\" --no-interaction --prefer-dist --no-progress"
    );
    if with_node {
        command.push_str(&format!(" && cd \"{name}\"{NPM_STEPS}"));
    }
    command
}

/// Go e Rust: o instalador oficial cria o `.env`, a chave, instala o front-end
/// e compila. O nome já passou por `project_name`.
fn cli_command(kind: ProjectKind, name: &str) -> String {
    let flag = if kind == ProjectKind::LaravelGo { "--go" } else { "--rust" };
    format!("laravel new \"{name}\" {flag}")
}

/// Nome da pasta, que vai para o cmd.exe. Não pode começar com `-`, que seria
/// lido como opção; o Go e o Rust exigem uma letra no começo.
fn project_name(raw: &str, stack: Stack) -> CmdResult<String> {
    let name = raw.trim().to_lowercase();
    let valid = safety::is_safe_component(&name)
        && !name.starts_with('-')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    if !valid {
        return Err(t!("use só letras, números, - e _ no nome"));
    }
    if stack != Stack::Php && !name.starts_with(|c: char| c.is_ascii_alphabetic()) {
        return Err(t!("em projetos Go e Rust, o nome precisa começar com uma letra"));
    }
    // O pacote Rust leva o nome da pasta, e o Cargo reserva estes.
    if stack == Stack::Rust && ["build", "deps", "examples", "incremental"].contains(&name.as_str()) {
        return Err(t!("o Rust não aceita um projeto chamado {name}", name = name));
    }
    Ok(name)
}

/// Opções que não existem na linguagem escolhida são recusadas, não ignoradas.
fn check_options(input: &NewLaravel) -> CmdResult<()> {
    let databases: &[&str] = if input.stack == Stack::Php { &["sqlite", "mariadb"] } else { &["postgres", "none"] };
    if !databases.contains(&input.database.as_str()) {
        return Err(t!("esse banco não está disponível para este tipo de projeto"));
    }
    let php_only = input.php.is_some() || input.kit.is_some() || input.teams || input.extras.pest || input.extras.boost;
    if input.stack != Stack::Php && php_only {
        return Err(t!("PHP, starter kit, Times, Pest e Boost só existem em projetos PHP"));
    }
    Ok(())
}

/// O que falta para criar um projeto Go ou Rust.
#[derive(Serialize)]
pub struct Requirement {
    label: &'static str,
    /// Seção das Configurações que resolve.
    section: &'static str,
    /// `false` = só avisa.
    required: bool,
}

#[tauri::command]
pub async fn laravel_missing(app: AppHandle, stack: Stack, database: String) -> CmdResult<Vec<Requirement>> {
    let paths = app.state::<AppState>().paths.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let mut missing = missing_for(&paths, stack, &database);
        // A busca pode errar numa instalação incomum: avisa, sem impedir.
        if stack == Stack::Rust && crate::toolchain::lacks_cpp_tools(&paths) {
            missing.push(Requirement { label: "C++", section: "toolchain", required: false });
        }
        missing
    })
    .await
    .map_err(|e| e.to_string())
}

fn missing_for(paths: &larafim_core::Paths, stack: Stack, database: &str) -> Vec<Requirement> {
    let Some(kind) = stack.compiled() else { return Vec::new() };
    let mut missing = Vec::new();
    if crate::toolchain::compiler(paths, kind).is_none() {
        missing.push(Requirement { label: if stack == Stack::Go { "Go" } else { "Rust" }, section: "toolchain", required: true });
    }
    // Só a do Larafim: no PATH, `laravel` pode ser o instalador antigo, em PHP.
    if Tool::LaravelCli.installed(paths).is_none() {
        missing.push(Requirement { label: "Laravel CLI", section: "toolchain", required: true });
    }
    if larafim_runtimes::node::list_installed(&paths.node_dir()).is_empty() {
        missing.push(Requirement { label: "Node.js", section: "node", required: true });
    }
    if database == "postgres" && postgres::list_installed(&postgres::postgres_dir(paths)).is_empty() {
        missing.push(Requirement { label: "PostgreSQL", section: "services", required: true });
    }
    missing
}

/// `git add` + commit, sem falhar quando não há nada para commitar.
fn commit(message: &str) -> String {
    format!("git add . && (git diff --cached --quiet || git commit -q -m \"{message}\")")
}

/// Etapas extras na ordem do `laravel new`: Git, Pest, Boost. Os comandos
/// são texto fixo; `branch` já passou por `safe_branch`.
fn setup_stages(extras: Extras, starter_kit: bool, branch: &str) -> Vec<Stage> {
    let mut stages = Vec::new();
    if extras.git {
        // A cópia do .env tem a chave do app e não está no .gitignore do Laravel:
        // fica fora do Git deste computador, sem mexer nos arquivos do projeto.
        stages.push(Stage::Run(format!(
            "echo @@larafim:git && git init -q && (echo .env.larafim.bak>>.git\\info\\exclude || ver>nul) && git add . && git commit -q -m \"Set up a fresh Laravel app\" && git branch -M {branch}"
        )));
    }
    if extras.pest {
        // Troca o PHPUnit pelo Pest e converte os testes com o drift.
        stages.push(Stage::Run(
            "echo @@larafim:pest && composer remove phpunit/phpunit --dev --no-update \
             && composer require pestphp/pest pestphp/pest-plugin-laravel --dev --no-update \
             && composer update --no-progress && php ./vendor/bin/pest --init \
             && composer require pestphp/pest-plugin-drift --dev --no-progress && php ./vendor/bin/pest --drift \
             && composer remove pestphp/pest-plugin-drift --dev --no-progress"
                .into(),
        ));
        if starter_kit {
            stages.push(Stage::PestKit);
        }
        let mut tidy = String::from("php ./vendor/bin/pint tests");
        if extras.git {
            tidy.push_str(&format!(" && {}", commit("Install Pest")));
        }
        stages.push(Stage::Run(tidy));
    }
    if extras.boost {
        // Aspas: no cmd.exe o ^ fora delas é caractere de escape.
        let mut install = String::from(
            "echo @@larafim:boost && composer require \"laravel/boost:^2.2\" --dev -W --no-progress && php artisan boost:install --no-interaction",
        );
        if extras.git {
            install.push_str(&format!(" && {}", commit("Install Laravel Boost")));
        }
        stages.push(Stage::Run(install));
        stages.push(Stage::BoostScript);
        if extras.git {
            stages.push(Stage::Run(commit("Configure Boost post-update script")));
        }
    }
    stages
}

/// Nome do branch padrão do Git do usuário, se for um nome comum; senão "main".
/// Vai para o cmd.exe, então só letras, números e `._/-`.
fn safe_branch(configured: &str) -> String {
    let b = configured.trim();
    let ok = !b.is_empty()
        && b.len() <= 64
        && !b.starts_with(['-', '.', '/'])
        && !b.contains("..")
        && b.bytes().all(|c| c.is_ascii_alphanumeric() || b"._/-".contains(&c));
    if ok { b.to_string() } else { "main".into() }
}

/// Roda `git` com argumentos (sem shell) e devolve a saída, se deu certo.
fn git_output(args: &[&str]) -> Option<String> {
    let mut cmd = std::process::Command::new("git");
    cmd.args(args).stdin(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let out = cmd.output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// Confere o Git antes de começar: sem ele (ou sem nome e e-mail) o commit
/// falharia no fim, depois de minutos de instalação.
pub(crate) fn git_branch_or_error() -> CmdResult<String> {
    if git_output(&["--version"]).is_none() {
        return Err(t!("o Git não foi encontrado: instale o Git for Windows ou desligue a opção Git"));
    }
    let name = git_output(&["config", "user.name"]).unwrap_or_default();
    let email = git_output(&["config", "user.email"]).unwrap_or_default();
    if name.is_empty() || email.is_empty() {
        return Err(t!("configure seu nome e e-mail no Git (git config --global user.name e user.email) ou desligue a opção Git"));
    }
    Ok(safe_branch(&git_output(&["config", "--global", "init.defaultBranch"]).unwrap_or_default()))
}

/// Ajustes que o `laravel new --pest` faz nos starter kits: o CI passa a
/// rodar o Pest e o RefreshDatabase fica num lugar só (tests/Pest.php).
fn pest_kit_tweaks(dir: &Path) -> std::io::Result<()> {
    let workflow = dir.join(".github").join("workflows").join("tests.yml");
    if workflow.is_file() {
        let s = std::fs::read_to_string(&workflow)?;
        std::fs::write(&workflow, s.replace("./vendor/bin/phpunit", "./vendor/bin/pest"))?;
    }
    let tests = dir.join("tests");
    let pest = tests.join("Pest.php");
    if pest.is_file() {
        let s = std::fs::read_to_string(&pest)?;
        std::fs::write(&pest, s.replace(" // ->use(RefreshDatabase::class)", "    ->use(RefreshDatabase::class)"))?;
    }
    let mut stack = vec![tests];
    while let Some(d) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&d) else { continue };
        for e in entries.flatten() {
            // Sem seguir links: só o que o create-project acabou de criar.
            let Ok(kind) = e.file_type() else { continue };
            let p = e.path();
            if kind.is_dir() {
                stack.push(p);
            } else if kind.is_file() && p.extension().is_some_and(|x| x == "php") {
                let s = std::fs::read_to_string(&p)?;
                let line = "uses(\\Illuminate\\Foundation\\Testing\\RefreshDatabase::class);";
                let t = s.replace(&format!("\n\n{line}"), "").replace(&format!("\r\n\r\n{line}"), "");
                if t != s {
                    std::fs::write(&p, t)?;
                }
            }
        }
    }
    Ok(())
}

/// Acrescenta `boost:update` ao post-update-cmd do composer.json (como o
/// `laravel new`), mexendo só nessa linha para não reformatar o arquivo.
fn add_boost_script(composer_json: &str) -> Option<String> {
    const LINE: &str = "\"@php artisan boost:update --ansi\"";
    if composer_json.contains("boost:update") {
        return None;
    }
    let key = composer_json.find("\"post-update-cmd\"")?;
    let open = key + composer_json[key..].find('[')?;
    let rest = &composer_json[open + 1..];
    let nl = rest.find('\n')?;
    // Lista vazia na mesma linha (`[]`): não mexe.
    if rest[..nl].trim().starts_with(']') {
        return None;
    }
    let next = open + 1 + nl + 1;
    let indent: String = composer_json[next..].chars().take_while(|c| *c == ' ' || *c == '\t').collect();
    let eol = if rest[..nl].ends_with('\r') { "\r\n" } else { "\n" };
    // Entra no fim da lista: depois do último item, com vírgula nele.
    let close = next + composer_json[next..].find(']')?;
    let body = composer_json[next..close].trim_end();
    let last = next + body.len();
    let mut out = String::with_capacity(composer_json.len() + 64);
    out.push_str(&composer_json[..last]);
    out.push(',');
    out.push_str(eol);
    out.push_str(&indent);
    out.push_str(LINE);
    out.push_str(&composer_json[last..]);
    Some(out)
}

fn apply_boost_script(dir: &Path) -> std::io::Result<()> {
    let file = dir.join("composer.json");
    let s = std::fs::read_to_string(&file)?;
    if let Some(changed) = add_boost_script(&s) {
        std::fs::write(&file, changed)?;
    }
    Ok(())
}

/// O que dá para refazer depois de uma falha, olhando o que ficou na pasta.
/// No Windows a falha mais comum é o antivírus segurar um zip baixado
/// ("Permission denied"): o Composer desiste no meio da instalação.
fn recovery_command(dir: &Path, with_node: bool) -> Option<String> {
    let has_vendor = dir.join("vendor").join("autoload.php").is_file();
    if dir.join("composer.json").is_file() && !has_vendor {
        // Terminar a instalação e rodar os scripts que o create-project rodaria
        // (copiar o .env, gerar a chave, criar o SQLite, migrar).
        let mut command = String::from(
            "echo @@larafim:retry && echo @@larafim:composer && composer install --no-interaction --prefer-dist --no-progress \
             && composer run-script post-root-package-install --no-interaction \
             && composer run-script post-create-project-cmd --no-interaction",
        );
        if with_node {
            command.push_str(NPM_STEPS);
        }
        return Some(command);
    }
    let built = dir.join("public").join("build").join("manifest.json").is_file();
    if with_node && has_vendor && dir.join("artisan").is_file() && !built {
        return Some(format!("echo @@larafim:retry{NPM_STEPS}"));
    }
    None
}

/// Chave da nova tentativa. Diferente da primeira: reusar a chave faria o
/// `stop()` da anterior avisar um "terminou" falso no meio da nova. As
/// etapas extras usam `{chave}#1`, `#2`… pelo mesmo motivo.
fn retry_key(key: &str) -> String {
    format!("{key}#retry")
}

/// Cria o projeto com `composer create-project` (e `npm install` + build
/// nos starter kits) ou, em Go e Rust, com a CLI do Laravel; depois, as etapas
/// extras. A saída aparece ao vivo; no fim o projeto é importado.
#[tauri::command]
pub async fn laravel_create(app: AppHandle, input: NewLaravel) -> CmdResult<String> {
    let name = project_name(&input.name, input.stack)?;
    check_options(&input)?;
    if !input.root.is_dir() {
        return Err(t!("a pasta escolhida não existe"));
    }
    let target = input.root.join(&name);
    if target.exists() {
        return Err(t!("já existe uma pasta {name} ali", name = name));
    }
    let paths = app.state::<AppState>().paths.clone();
    let (command, with_node) = match input.stack.compiled() {
        Some(kind) => {
            let missing = missing_for(&paths, input.stack, &input.database);
            if !missing.is_empty() {
                let names = missing.iter().map(|m| m.label).collect::<Vec<_>>().join(", ");
                return Err(t!("falta instalar: {names}", names = names));
            }
            (cli_command(kind, &name), false)
        }
        None => php_command(&app, &input, &name)?,
    };
    let branch = if input.extras.git { git_branch_or_error()? } else { String::new() };
    // Os atalhos (php, composer, npm) escolhem as versões; LARAFIM_PHP fixa o PHP.
    crate::terminal::ensure_shims(&app)?;
    let key = laravel_key(&target);
    let job = CreateJob {
        path: target.clone(),
        stack: input.stack,
        php: input.php.clone(),
        database: input.database.clone(),
        ui_key: key.clone(),
        with_node,
        retried: false,
        in_setup: false,
        cancelled: false,
        next: setup_stages(input.extras, with_node, &branch),
        seq: 0,
        warning: None,
    };
    {
        let state = app.state::<ToolsState>();
        let mut creating = state.creating.lock().unwrap();
        if creating.values().any(|running| running.ui_key == key) {
            return Err(t!("já existe uma pasta {name} ali", name = name));
        }
        creating.insert(key.clone(), job.clone());
    }
    let started = start_create(&app, &key, &input.root, command, &job);
    if let Err(e) = started {
        app.state::<ToolsState>().creating.lock().unwrap().remove(&key);
        return Err(e);
    }
    tracing::info!(name, stack = ?input.stack, kit = input.kit, teams = input.teams, extras = ?input.extras, "criando projeto Laravel");
    Ok(key)
}

/// Confere o que o projeto PHP precisa. Devolve o comando e se ele usa o Node.
fn php_command(app: &AppHandle, input: &NewLaravel, name: &str) -> CmdResult<(String, bool)> {
    let kit = LARAVEL_KITS.iter().find(|k| Some(k.id) == input.kit.as_deref()).ok_or_else(|| t!("starter kit desconhecido"))?;
    let package = kit.package_for(input.teams).ok_or_else(|| t!("esse starter kit não tem a opção de times"))?;
    let php = input.php.as_deref().unwrap_or_default();
    if !kit.accepts(php) {
        return Err(t!("o Laravel mais novo precisa do PHP {a} a {b}", a = kit.php_min, b = kit.php_max));
    }
    let paths = app.state::<AppState>().paths.clone();
    if !rphp::list_installed(&paths.php_dir()).iter().any(|p| p.minor == php) {
        return Err(t!("o PHP {a} não está instalado", a = php));
    }
    if !larafim_runtimes::extras::composer_path(&paths).is_file() {
        return Err(t!("o Composer ainda não foi baixado (instale um PHP pelo Larafim)"));
    }
    let with_node = kit.with_node();
    if with_node && larafim_runtimes::node::list_installed(&paths.node_dir()).is_empty() {
        return Err(t!("os starter kits precisam do Node.js: instale em Configurações › Node.js"));
    }
    Ok((create_command(package, name, with_node), with_node))
}

pub(crate) fn laravel_key(target: &Path) -> String {
    format!("create:{}", target.display().to_string().to_lowercase())
}

pub(crate) fn laravel_task_progress(app: &AppHandle, target: &str) -> Option<serde_json::Value> {
    let state = app.state::<ToolsState>();
    let creating = state.creating.lock().ok()?;
    let job = creating.values().find(|job| {
        job.ui_key == target || job.path.parent().and_then(|parent| parent.canonicalize().ok())
            .zip(job.path.file_name()).is_some_and(|(parent, name)| laravel_key(&parent.join(name)) == target)
    })?;
    Some(serde_json::json!({
        "stage": if job.in_setup { "setup" } else { "create" },
        "retried": job.retried,
        "setup_step": job.seq,
    }))
}

fn start_create(app: &AppHandle, key: &str, cwd: &Path, command: String, job: &CreateJob) -> CmdResult<()> {
    let paths = app.state::<AppState>().paths.clone();
    let mut env = vec![
        ("COMPOSER_NO_INTERACTION".into(), "1".into()),
        // O Pest pergunta se quer apoiar o projeto; aqui não há quem responda.
        ("PEST_NO_SUPPORT".into(), "true".into()),
        // O laravel/pao (Laravel 13) muda os argumentos do Pest quando acha que
        // roda dentro de um assistente de IA, e o `pest --drift` recusa os extras.
        ("PAO_DISABLE".into(), "1".into()),
    ];
    if let Some(php) = &job.php {
        env.push(("LARAFIM_PHP".into(), php.clone()));
    }
    if job.retried {
        // Menos downloads simultâneos: menos chance de o antivírus travar um zip.
        env.push(("COMPOSER_MAX_PARALLEL_HTTP".into(), "4".into()));
    }
    app.state::<ServerState>()
        .dev
        .start(DevSpec { key: key.to_string(), cwd: cwd.to_path_buf(), command, node_dir: paths.bin_dir(), env, fixed_port: None })
        .map_err(|e| e.to_string())
}

/// Interrompe a criação. A pasta incompleta fica; se o projeto já existia
/// (etapas extras), ele é cadastrado com um aviso.
#[tauri::command]
pub fn laravel_cancel(app: AppHandle, key: String) -> CmdResult<()> {
    // Só chaves de criação em andamento: não deixa a interface parar outra coisa.
    let running = {
        let state = app.state::<ToolsState>();
        let creating = state.creating.lock().unwrap();
        creating.iter().find(|(_, j)| j.ui_key == key).map(|(k, _)| k.clone())
    };
    let Some(running) = running else { return Err(t!("essa criação já terminou")) };
    app.state::<ServerState>().dev.stop(&running);
    Ok(())
}

#[derive(Serialize, Clone)]
struct Created {
    key: String,
    path: PathBuf,
    ok: bool,
    cancelled: bool,
    error: Option<String>,
    /// Criado, mas uma etapa extra (Git, Pest, Boost) falhou.
    warning: Option<String>,
    /// Se falhou: ficou uma pasta incompleta?
    folder_exists: bool,
}

/// Chamado quando um processo termina: se era uma criação, segue para a
/// próxima etapa, tenta de novo (uma vez) ou importa o projeto.
pub fn on_process_exit(app: &AppHandle, key: &str, code: Option<i32>) {
    let Some(mut job) = app.state::<ToolsState>().creating.lock().unwrap().remove(key) else { return };
    job.cancelled = code.is_none();
    if !job.in_setup {
        // code None = interrompido (Cancelar): não tenta de novo.
        if code.is_some_and(|c| c != 0)
            && !job.retried
            && let Some(command) = recovery_command(&job.path, job.with_node)
        {
            let next = retry_key(&job.ui_key);
            let retry = CreateJob { retried: true, ..job.clone() };
            app.state::<ToolsState>().creating.lock().unwrap().insert(next.clone(), retry.clone());
            match start_create(app, &next, &job.path, command, &retry) {
                Ok(()) => {
                    tracing::warn!(key, ?code, "criação falhou; tentando de novo");
                    return;
                }
                Err(e) => {
                    app.state::<ToolsState>().creating.lock().unwrap().remove(&next);
                    tracing::warn!(key, error = e, "não deu para tentar de novo");
                }
            }
        }
        let created = match job.stack.compiled() {
            Some(kind) => compiled_kind(&job.path) == Some(kind),
            None => job.path.join("artisan").is_file(),
        };
        if code != Some(0) || !created {
            let error = match code {
                Some(c) => t!("a criação falhou (código {c}). Veja a saída.", c = c),
                None => t!("a criação foi interrompida. Veja a saída."),
            };
            finish(app, job, Err(error));
            return;
        }
        job.in_setup = true;
    } else if code != Some(0) {
        // O projeto já existe e funciona: cadastra mesmo assim, com aviso.
        tracing::warn!(key, ?code, "etapa extra da criação falhou");
        job.next.clear();
        job.warning = Some(match code {
            Some(_) => t!("O projeto foi criado, mas uma etapa extra (Git, Pest ou Boost) falhou. Veja os detalhes."),
            None => t!("O projeto foi criado, mas as etapas extras foram interrompidas."),
        });
    }
    continue_setup(app, job);
}

/// Roda as etapas extras que faltam; as de arquivo na hora, os comandos
/// como processo (a próxima segue quando ele terminar).
fn continue_setup(app: &AppHandle, mut job: CreateJob) {
    while !job.next.is_empty() {
        match job.next.remove(0) {
            Stage::PestKit => {
                if let Err(e) = pest_kit_tweaks(&job.path) {
                    tracing::warn!(error = %e, "ajustes do Pest falharam");
                }
            }
            Stage::BoostScript => {
                if let Err(e) = apply_boost_script(&job.path) {
                    tracing::warn!(error = %e, "boost:update no composer.json falhou");
                }
            }
            Stage::Run(command) => {
                job.seq += 1;
                let key = format!("{}#{}", job.ui_key, job.seq);
                app.state::<ToolsState>().creating.lock().unwrap().insert(key.clone(), job.clone());
                match start_create(app, &key, &job.path, command, &job) {
                    Ok(()) => return,
                    Err(e) => {
                        app.state::<ToolsState>().creating.lock().unwrap().remove(&key);
                        tracing::warn!(error = e, "etapa extra não iniciou");
                        job.next.clear();
                        job.warning = Some(t!("O projeto foi criado, mas uma etapa extra (Git, Pest ou Boost) falhou. Veja os detalhes."));
                    }
                }
            }
        }
    }
    finish(app, job, Ok(()));
}

/// Fim: importa o projeto (se deu certo) e avisa a interface.
fn finish(app: &AppHandle, mut job: CreateJob, outcome: Result<(), String>) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let result: Result<(), String> = async {
            outcome?;
            {
                let state = app.state::<AppState>();
                let mut store = state.projects.lock().unwrap();
                if store.find(&job.path).is_none() {
                    store.import(&job.path).map_err(|e| e.to_string())?;
                }
                if let Some(p) = store.projects.iter_mut().find(|p| same_path(&p.path, &job.path)) {
                    p.php = job.php.clone();
                }
                store.save(&state.paths.projects_file()).map_err(|e| e.to_string())?;
            }
            notify_projects(&app);
            // Daqui em diante o projeto já existe: uma falha vira aviso.
            if let Err(e) = setup_database(&app, &job).await {
                tracing::warn!(error = e, "banco do projeto novo não ficou pronto");
                let text = t!("O projeto foi criado, mas o banco não ficou pronto: {e}", e = e);
                job.warning = Some(job.warning.take().map_or(text.clone(), |w| format!("{w} {text}")));
            }
            Ok(())
        }
        .await;
        let _ = app.emit(
            "laravel:created",
            Created {
                key: job.ui_key.clone(),
                path: job.path.clone(),
                ok: result.is_ok(),
                cancelled: job.cancelled,
                error: result.err(),
                warning: job.warning.clone(),
                folder_exists: job.path.exists(),
            },
        );
    });
}

/// Banco escolhido na criação, com as migrations: sessão, cache e fila usam o
/// banco por padrão. No PHP, o Composer só migrou o SQLite, não este banco.
async fn setup_database(app: &AppHandle, job: &CreateJob) -> Result<(), String> {
    if !["mariadb", "postgres"].contains(&job.database.as_str()) {
        return Ok(());
    }
    crate::services::apply_db(app, &job.path, &job.database).await?;
    let run = project_run(app.clone(), job.path.clone(), "artisan".into(), "migrate".into()).await?;
    if !run.ok {
        let last = run.output.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or_default();
        return Err(last.trim().chars().take(300).collect());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn laravel_kits_are_latest_and_consistent() {
        let mut ids = std::collections::HashSet::new();
        // Vai para o cmd.exe: só caracteres de nome de pacote e versão.
        let safe = |p: &str| p.bytes().all(|b| b.is_ascii_alphanumeric() || b"/:-".contains(&b));
        for k in LARAVEL_KITS {
            assert!(ids.insert(k.id), "id repetido: {}", k.id);
            assert!(safe(k.package) && k.package.starts_with("laravel/"), "{}", k.package);
            // Nada de versão antiga fixada: só o último release ou o branch atual.
            match k.package.split_once(':') {
                None => assert_eq!(k.id, "none"),
                Some((_, v)) => assert_eq!(v, "dev-main", "{}", k.id),
            }
            assert_eq!(k.teams, k.teams_package.is_some(), "{}", k.id);
            if let Some(p) = k.teams_package {
                assert!(safe(p) && p.ends_with(":dev-teams"), "{p}");
            }
            assert!(minor_key(k.php_min) <= minor_key(k.php_max) && minor_key(k.php_min).is_some(), "{}", k.id);
            assert_eq!(k.id == "none", k.label.is_empty(), "{}", k.id);
        }
        assert!(LARAVEL_KITS.iter().any(|k| k.id == "none"));
    }

    #[test]
    fn php_range_is_checked() {
        let none = LARAVEL_KITS.iter().find(|k| k.id == "none").unwrap();
        assert!(none.accepts("8.3") && none.accepts("8.5"));
        assert!(!none.accepts("8.2") && !none.accepts("8.6"));
        // 8.10 é maior que 8.5 (comparação numérica, não de texto).
        for bad in ["8.10", "", "8", "x.y", "8.3; calc", "../8.3"] {
            assert!(!none.accepts(bad), "{bad:?}");
        }
    }

    #[test]
    fn teams_only_where_it_exists() {
        let find = |id: &str| LARAVEL_KITS.iter().find(|k| k.id == id).unwrap();
        assert_eq!(find("none").package_for(true), None);
        assert_eq!(find("react").package_for(true), Some("laravel/react-starter-kit:dev-teams"));
        assert_eq!(find("react").package_for(false), Some("laravel/react-starter-kit:dev-main"));
    }

    #[test]
    fn create_command_has_markers_and_quotes_the_name() {
        let c = create_command("laravel/laravel", "loja", false);
        assert!(c.starts_with("echo @@larafim:composer && composer create-project laravel/laravel \"loja\""));
        assert!(!c.contains("npm"));
        let c = create_command("laravel/vue-starter-kit:dev-main", "loja", true);
        assert!(c.contains("cd \"loja\" && echo @@larafim:npm && npm install"));
        assert!(c.ends_with("echo @@larafim:build && npm run build"));
    }

    #[test]
    fn hostile_names_never_reach_the_shell() {
        for stack in [Stack::Php, Stack::Go, Stack::Rust] {
            for bad in ["", "-x", "--php", "..", "../x", "a b", "a\"b", "a&calc", "a|b", "%PATH%", "a^b", "a\r\nb", "a;b", "<script>", "con", "nul", "a.b", "ação"] {
                assert!(project_name(bad, stack).is_err(), "{stack:?} {bad:?}");
            }
            assert_eq!(project_name(" Minha-Loja_2 ", stack).unwrap(), "minha-loja_2");
        }
        assert!(project_name("1loja", Stack::Php).is_ok());
        assert!(project_name("1loja", Stack::Go).is_err() && project_name("_loja", Stack::Rust).is_err());
        assert!(project_name("deps", Stack::Rust).is_err() && project_name("deps", Stack::Go).is_ok());
        assert_eq!(cli_command(ProjectKind::LaravelGo, "loja"), "laravel new \"loja\" --go");
        assert_eq!(cli_command(ProjectKind::LaravelRust, "loja"), "laravel new \"loja\" --rust");
    }

    #[test]
    fn options_match_the_stack() {
        let input = |json: serde_json::Value| {
            let mut all = serde_json::json!({ "name": "loja", "root": "C:\\www" });
            all.as_object_mut().unwrap().extend(json.as_object().unwrap().clone());
            check_options(&serde_json::from_value(all).unwrap())
        };
        // Sem `stack` (chamadas antigas) = PHP.
        assert!(input(serde_json::json!({ "php": "8.5", "kit": "react", "teams": true, "database": "sqlite", "pest": true })).is_ok());
        assert!(input(serde_json::json!({ "stack": "go", "database": "postgres", "git": true })).is_ok());
        assert!(input(serde_json::json!({ "stack": "rust", "database": "none" })).is_ok());
        for bad in [
            serde_json::json!({ "php": "8.5", "kit": "none", "database": "postgres" }),
            serde_json::json!({ "stack": "go", "database": "sqlite" }),
            serde_json::json!({ "stack": "go", "database": "external:x" }),
            serde_json::json!({ "stack": "go", "database": "none", "php": "8.5" }),
            serde_json::json!({ "stack": "rust", "database": "none", "kit": "react" }),
            serde_json::json!({ "stack": "rust", "database": "none", "boost": true }),
        ] {
            assert!(input(bad.clone()).is_err(), "{bad}");
        }
    }

    #[test]
    fn setup_stages_follow_laravel_new() {
        let none = Extras::default();
        assert!(setup_stages(none, true, "main").is_empty());

        let all = Extras { git: true, pest: true, boost: true };
        let s = setup_stages(all, true, "main");
        let runs: Vec<&str> = s.iter().filter_map(|x| if let Stage::Run(c) = x { Some(c.as_str()) } else { None }).collect();
        assert!(runs[0].starts_with("echo @@larafim:git && git init -q") && runs[0].ends_with("git branch -M main"));
        assert!(runs[0].contains(".env.larafim.bak>>.git\\info\\exclude"));
        assert!(runs[1].starts_with("echo @@larafim:pest") && runs[1].contains("pest --drift"));
        assert!(runs[2].contains("pint tests") && runs[2].contains("Install Pest"));
        assert!(runs[3].starts_with("echo @@larafim:boost") && runs[3].contains("\"laravel/boost:^2.2\""));
        assert!(runs[4].contains("Configure Boost post-update script"));
        // Ajustes de arquivo na ordem certa: depois do drift, antes do pint.
        assert_eq!(s[2], Stage::PestKit);
        assert!(s.contains(&Stage::BoostScript));

        // Sem Git, nenhum comando de git; sem kit, sem ajustes de kit.
        let s = setup_stages(Extras { git: false, pest: true, boost: true }, false, "main");
        assert!(!s.contains(&Stage::PestKit));
        assert!(s.iter().all(|x| !matches!(x, Stage::Run(c) if c.contains("git "))));
        // ^ só entre aspas (no cmd.exe é escape).
        for x in &s {
            if let Stage::Run(c) = x {
                assert!(!c.contains(" laravel/boost:^"), "{c}");
            }
        }
    }

    #[test]
    fn branch_from_git_config_is_sanitized() {
        assert_eq!(safe_branch("main\n"), "main");
        assert_eq!(safe_branch("trunk"), "trunk");
        assert_eq!(safe_branch("release/1.x"), "release/1.x");
        for bad in ["", "-f", "a & calc", "a\"b", "x|y", "a..b", "../x", "%PATH%", "a\r\nb", "<script>", ".hidden"] {
            assert_eq!(safe_branch(bad), "main", "{bad:?}");
        }
    }

    #[test]
    fn boost_script_is_appended_without_reformatting() {
        let src = "{\n    \"scripts\": {\n        \"post-update-cmd\": [\n            \"@php artisan vendor:publish --tag=laravel-assets --ansi --force\"\n        ],\n        \"dev\": []\n    }\n}\n";
        let out = add_boost_script(src).unwrap();
        assert!(out.contains("--force\",\n            \"@php artisan boost:update --ansi\"\n        ],"), "{out}");
        assert!(serde_json::from_str::<serde_json::Value>(&out).is_ok());
        // Idempotente, CRLF e casos que não mexe.
        assert_eq!(add_boost_script(&out), None);
        let crlf = src.replace('\n', "\r\n");
        let out = add_boost_script(&crlf).unwrap();
        assert!(serde_json::from_str::<serde_json::Value>(&out).is_ok() && out.contains("--force\",\r\n"));
        assert_eq!(add_boost_script("{\"scripts\": {\"post-update-cmd\": []}}"), None);
        assert_eq!(add_boost_script("{}"), None);
    }

    #[test]
    fn pest_kit_tweaks_match_laravel_new() {
        let dir = std::env::temp_dir().join(format!("larafim-pest-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join(".github").join("workflows")).unwrap();
        std::fs::create_dir_all(dir.join("tests").join("Feature")).unwrap();
        std::fs::write(dir.join(".github/workflows/tests.yml"), "run: ./vendor/bin/phpunit\n").unwrap();
        std::fs::write(dir.join("tests/Pest.php"), "pest()->extend(TestCase::class)\n // ->use(RefreshDatabase::class)\n").unwrap();
        let test = "<?php\n\nuses(\\Illuminate\\Foundation\\Testing\\RefreshDatabase::class);\n\ntest('x', fn () => true);\n";
        std::fs::write(dir.join("tests/Feature/AuthTest.php"), test).unwrap();
        pest_kit_tweaks(&dir).unwrap();
        assert_eq!(std::fs::read_to_string(dir.join(".github/workflows/tests.yml")).unwrap(), "run: ./vendor/bin/pest\n");
        assert!(std::fs::read_to_string(dir.join("tests/Pest.php")).unwrap().contains("\n    ->use(RefreshDatabase::class)"));
        assert!(!std::fs::read_to_string(dir.join("tests/Feature/AuthTest.php")).unwrap().contains("uses("));
        // Sem os arquivos (projeto diferente): não falha.
        let empty = dir.join("vazio");
        std::fs::create_dir_all(&empty).unwrap();
        pest_kit_tweaks(&empty).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn recovery_depends_on_what_was_left() {
        let dir = std::env::temp_dir().join(format!("larafim-recover-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // Pasta vazia (falhou antes de baixar o esqueleto): nada a refazer.
        assert_eq!(recovery_command(&dir, true), None);
        // Esqueleto baixado, vendor incompleto: termina o Composer.
        std::fs::write(dir.join("composer.json"), "{}").unwrap();
        let c = recovery_command(&dir, false).unwrap();
        assert!(c.contains("composer install") && c.contains("post-create-project-cmd") && !c.contains("npm"));
        assert!(recovery_command(&dir, true).unwrap().contains("npm run build"));
        // Composer terminou, front não: só o npm.
        std::fs::create_dir_all(dir.join("vendor")).unwrap();
        std::fs::write(dir.join("vendor").join("autoload.php"), "<?php").unwrap();
        std::fs::write(dir.join("artisan"), "").unwrap();
        let c = recovery_command(&dir, true).unwrap();
        assert!(!c.contains("composer") && c.contains("npm install"));
        // Sem starter kit e com vendor: falha foi em outro lugar, não repete.
        assert_eq!(recovery_command(&dir, false), None);
        // Front já compilado: não repete.
        std::fs::create_dir_all(dir.join("public").join("build")).unwrap();
        std::fs::write(dir.join("public").join("build").join("manifest.json"), "{}").unwrap();
        assert_eq!(recovery_command(&dir, true), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Criação de verdade, com rede (minutos). Roda os mesmos comandos e ajustes do app pelo cmd.exe:
    /// `$env:LARAFIM_E2E_DIR="<pasta vazia>"; $env:LARAFIM_E2E_KIT="react"` e
    /// `cargo test -p larafim-app e2e_create -- --ignored --nocapture`. Usa o `php`/`composer` do
    /// PATH (o atalho do Larafim na frente) e grava a saída em `<pasta>\create.log`.
    #[test]
    #[ignore]
    fn e2e_create() {
        use std::os::windows::process::CommandExt;
        let root = PathBuf::from(std::env::var("LARAFIM_E2E_DIR").expect("LARAFIM_E2E_DIR"));
        let kit_id = std::env::var("LARAFIM_E2E_KIT").unwrap_or_else(|_| "none".into());
        let kit = LARAVEL_KITS.iter().find(|k| k.id == kit_id).expect("kit");
        let php = std::env::var("LARAFIM_E2E_PHP").unwrap_or_else(|_| "8.5".into());
        let log = std::fs::File::create(root.join("create.log")).unwrap();
        let run = |cwd: &Path, command: &str| {
            let status = std::process::Command::new("cmd.exe")
                .raw_arg(format!("/D /S /C \"{command}\""))
                .current_dir(cwd)
                .env("LARAFIM_PHP", &php)
                .env("COMPOSER_NO_INTERACTION", "1")
                .env("PEST_NO_SUPPORT", "true")
                .env("PAO_DISABLE", "1")
                .env("FORCE_COLOR", "0")
                .env("NO_UPDATE_NOTIFIER", "1")
                .stdin(std::process::Stdio::null())
                .stdout(log.try_clone().unwrap())
                .stderr(log.try_clone().unwrap())
                .status()
                .unwrap();
            assert!(status.success(), "falhou: {command}");
        };
        let name = "e2e-app";
        run(&root, &create_command(kit.package, name, kit.with_node()));
        let dir = root.join(name);
        assert!(dir.join("artisan").is_file());
        let branch = git_branch_or_error().unwrap();
        for stage in setup_stages(Extras { git: true, pest: true, boost: true }, kit.with_node(), &branch) {
            match stage {
                Stage::Run(c) => run(&dir, &c),
                Stage::PestKit => pest_kit_tweaks(&dir).unwrap(),
                Stage::BoostScript => apply_boost_script(&dir).unwrap(),
            }
        }
    }

    #[test]
    fn retry_key_differs() {
        assert_ne!(retry_key("create:d:\\www\\loja"), "create:d:\\www\\loja");
    }
}
