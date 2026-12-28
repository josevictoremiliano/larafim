//! Go e CLI do Laravel instalados pelo Larafim, e a situação do Rust (que só
//! é conferido: depende das ferramentas C++ da Microsoft).

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use larafim_core::{Paths, ProjectKind, t};
use larafim_runtimes::toolchain::{self, Installed, Release, Tool};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_opener::OpenerExt;

use crate::AppState;

type CmdResult<T> = Result<T, String>;
type RunningInstall = (Arc<AtomicBool>, Option<String>);

#[derive(Default)]
pub struct ToolchainState {
    catalog: Mutex<HashMap<Tool, (Instant, Release)>>,
    running: Mutex<HashMap<Tool, RunningInstall>>,
}

/// Programa que compila o projeto e o ambiente para ele.
pub struct Compiler {
    pub exe: PathBuf,
    pub env: Vec<(&'static str, String)>,
}

/// Procura no PATH sem contar a pasta de atalhos do próprio Larafim.
fn on_path(paths: &Paths, name: &str) -> Option<PathBuf> {
    let bin = paths.bin_dir();
    std::env::split_paths(&std::env::var_os("PATH")?)
        .filter(|dir| !larafim_core::store::same_path(dir, &bin))
        .map(|dir| dir.join(name))
        .find(|f| f.is_file())
}

/// Go do Larafim, se instalado; senão, o do PATH. O Rust vem sempre do PATH.
pub fn compiler(paths: &Paths, kind: ProjectKind) -> Option<Compiler> {
    if kind == ProjectKind::LaravelGo
        && let Some(go) = Tool::Go.installed(paths)
    {
        let env = toolchain::go_env(&go, &std::env::var("PATH").unwrap_or_default()).to_vec();
        return Some(Compiler { exe: Tool::Go.exe(&go.dir), env });
    }
    let exe = on_path(paths, &format!("{}.exe", kind.toolchain()?))?;
    Some(Compiler { exe, env: Vec::new() })
}

/// O que dizer quando `compiler` não acha nada.
pub fn missing(kind: ProjectKind) -> String {
    if kind == ProjectKind::LaravelGo {
        t!("O Go não está instalado. Instale-o em Configurações › Go e Rust.")
    } else {
        t!("O Rust não foi encontrado no PATH. Instale-o e abra o Larafim de novo.")
    }
}

// ---------- Situação ----------

#[derive(Serialize)]
pub struct ToolRow {
    id: Tool,
    label: &'static str,
    installed: Option<String>,
    latest: Option<String>,
    update_available: bool,
    installing: bool,
    /// Outro programa igual no PATH, fora do Larafim.
    on_path: Option<PathBuf>,
}

#[derive(Serialize)]
pub struct RustInfo {
    /// "1.99.0"; `None` = o Cargo não foi encontrado ou não respondeu.
    version: Option<String>,
    /// As ferramentas C++ foram encontradas (`None` = não precisa ou não deu para saber).
    cpp_tools: Option<bool>,
}

#[derive(Serialize)]
pub struct ToolchainOverview {
    tools: Vec<ToolRow>,
    catalog_error: Option<String>,
    rust: RustInfo,
}

async fn latest(app: &AppHandle, tool: Tool, force: bool) -> CmdResult<Release> {
    let state = app.state::<ToolchainState>();
    if !force
        && let Some((at, r)) = state.catalog.lock().unwrap().get(&tool)
        && at.elapsed() < Duration::from_secs(30 * 60)
    {
        return Ok(r.clone());
    }
    let client = larafim_runtimes::http_client().map_err(|e| e.to_string())?;
    let r = tool.latest(&client).await.map_err(|e| e.to_string())?;
    state.catalog.lock().unwrap().insert(tool, (Instant::now(), r.clone()));
    Ok(r)
}

/// A instalação do Visual Studio (ou Build Tools) tem o `link.exe` que o Rust usa?
fn has_linker(vs: &std::path::Path) -> bool {
    std::fs::read_dir(vs.join(r"VC\Tools\MSVC"))
        .into_iter()
        .flatten()
        .flatten()
        .any(|v| ["Hostx64", "Hostx86"].iter().any(|host| v.path().join("bin").join(host).join("x64").join("link.exe").is_file()))
}

fn rust_info(paths: &Paths) -> RustInfo {
    let Some(cargo) = on_path(paths, "cargo.exe") else { return RustInfo { version: None, cpp_tools: None } };
    // Pasta neutra: num projeto, um `rust-toolchain.toml` faria o rustup baixar outra versão.
    let run = |exe: &std::path::Path, args: &[&str]| {
        let args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
        let out = crate::tools::run_tree(exe, &args, &std::env::temp_dir(), &[], Duration::from_secs(20));
        out.ok.then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
    };
    let text = run(&cargo, &["-Vv"]).unwrap_or_default();
    let field = |name: &str| text.lines().find_map(|l| l.strip_prefix(name)).map(|v| v.trim().to_string());
    let msvc = field("host:").is_some_and(|h| h.ends_with("-msvc"));
    let vswhere = std::env::var_os("ProgramFiles(x86)")
        .map(|p| PathBuf::from(p).join(r"Microsoft Visual Studio\Installer\vswhere.exe"));
    let cpp_tools = match vswhere {
        Some(exe) if msvc && exe.is_file() => {
            // `-requires` não serve: há instalações completas em que o componente não aparece registrado.
            run(&exe, &["-all", "-products", "*", "-property", "installationPath"])
                .map(|s| s.lines().any(|dir| has_linker(std::path::Path::new(dir.trim()))))
        }
        Some(_) if msvc => Some(false),
        _ => None,
    };
    RustInfo { version: field("release:"), cpp_tools }
}

/// O Rust está instalado, mas sem as ferramentas C++ que ele usa para compilar?
pub fn lacks_cpp_tools(paths: &Paths) -> bool {
    rust_info(paths).cpp_tools == Some(false)
}

#[tauri::command]
pub async fn toolchain_overview(app: AppHandle, refresh: Option<bool>) -> CmdResult<ToolchainOverview> {
    let force = refresh.unwrap_or(false);
    let (go, cli) = tokio::join!(latest(&app, Tool::Go, force), latest(&app, Tool::LaravelCli, force));
    let paths = app.state::<AppState>().paths.clone();
    let p = paths.clone();
    let rust = tauri::async_runtime::spawn_blocking(move || rust_info(&p)).await.map_err(|e| e.to_string())?;
    let mut catalog_error = None;
    let tools = [(Tool::Go, go), (Tool::LaravelCli, cli)]
        .into_iter()
        .map(|(tool, latest)| {
            let latest = latest.map_err(|e| catalog_error = Some(e)).ok().map(|r| r.version);
            let installed = tool.installed(&paths).map(|i| i.version);
            ToolRow {
                id: tool,
                label: tool.label(),
                update_available: matches!((&installed, &latest), (Some(i), Some(l)) if toolchain::is_newer(l, i)),
                installing: app.state::<ToolchainState>().running.lock().unwrap().contains_key(&tool),
                on_path: on_path(&paths, tool.shims()[0]),
                installed,
                latest,
            }
        })
        .collect();
    Ok(ToolchainOverview { tools, catalog_error, rust })
}

// ---------- Instalar, atualizar e remover ----------

#[derive(Clone, Serialize)]
struct Progress {
    id: Tool,
    received: u64,
    total: Option<u64>,
}

#[derive(Clone, Serialize)]
struct Done {
    id: Tool,
    version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    operation_id: Option<String>,
    ok: bool,
    error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    code: Option<String>,
}

#[tauri::command]
pub async fn toolchain_install(app: AppHandle, id: Tool) -> CmdResult<()> {
    install_tracked(app, id, None).await
}

pub(crate) async fn install_tracked(app: AppHandle, tool: Tool, operation_id: Option<String>) -> CmdResult<()> {
    let release = latest(&app, tool, false).await?;
    let cancel = Arc::new(AtomicBool::new(false));
    {
        let state = app.state::<ToolchainState>();
        let mut running = state.running.lock().unwrap();
        if running.contains_key(&tool) {
            return Err(t!("{name}: a instalação já está em andamento", name = tool.label()));
        }
        running.insert(tool, (cancel.clone(), operation_id.clone()));
    }
    tauri::async_runtime::spawn(async move {
        let result = install(&app, tool, &release, &cancel).await;
        app.state::<ToolchainState>().running.lock().unwrap().remove(&tool);
        let done = match result {
            Ok(i) => Done { id: tool, version: Some(i.version), operation_id, ok: true, error: None, code: None },
            Err(e) => Done { id: tool, version: None, operation_id, ok: false, code: Some(e.code().into()), error: Some(e.to_string()) },
        };
        let _ = app.emit("toolchain:done", done);
    });
    Ok(())
}

async fn install(app: &AppHandle, tool: Tool, release: &Release, cancel: &AtomicBool) -> larafim_runtimes::Result<Installed> {
    let paths = app.state::<AppState>().paths.clone();
    let previous = tool.installed(&paths);
    // Já é a mais nova: não baixa de novo nem mexe numa pasta que pode estar em uso.
    if let Some(current) = previous.as_ref().filter(|p| p.version == release.version) {
        return Ok(current.clone());
    }
    let emitter = app.clone();
    let last = Mutex::new(None::<Instant>);
    let on_progress = move |received: u64, total: Option<u64>| {
        let mut l = last.lock().unwrap();
        if l.is_none_or(|at| at.elapsed() >= Duration::from_millis(100)) {
            *l = Some(Instant::now());
            let _ = emitter.emit("toolchain:progress", Progress { id: tool, received, total });
        }
    };
    let installed = tool.install(&larafim_runtimes::http_client()?, &paths, release, cancel, &on_progress).await?;
    crate::terminal::refresh_on_start(app);
    // Os projetos abertos ainda usam a versão antiga, que só sai depois que eles a soltarem.
    if tool == Tool::Go && previous.is_some_and(|p| p.version != installed.version) {
        crate::server::restart_kind(app, ProjectKind::LaravelGo).await;
    }
    let _ = tauri::async_runtime::spawn_blocking(move || tool.prune(&paths)).await;
    Ok(installed)
}

#[tauri::command]
pub fn toolchain_cancel(app: AppHandle, id: Tool) {
    if let Some((flag, _)) = app.state::<ToolchainState>().running.lock().unwrap().get(&id) {
        flag.store(true, Ordering::Relaxed);
    }
}

/// Cancela só se a instalação em andamento for a desta operação.
pub(crate) fn cancel_tracked(state: &ToolchainState, tool: Tool, operation_id: &str) -> bool {
    match state.running.lock().unwrap().get(&tool) {
        Some((flag, Some(id))) if id == operation_id => {
            flag.store(true, Ordering::Relaxed);
            true
        }
        _ => false,
    }
}

#[tauri::command]
pub async fn toolchain_remove(app: AppHandle, id: Tool) -> CmdResult<()> {
    remove_if(&app, id, |e| e, |_| Ok(())).await
}

/// `check` roda com a instalação travada (o MCP confere a confirmação ali).
pub(crate) async fn remove_if<E: Send + 'static>(
    app: &AppHandle, tool: Tool, error: fn(String) -> E, check: impl FnOnce(Option<&Installed>) -> Result<(), E> + Send + 'static,
) -> Result<(), E> {
    let handle = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let app = handle;
        // Segura a trava até o fim: nenhuma instalação começa no meio.
        let state = app.state::<ToolchainState>();
        let running = state.running.lock().unwrap();
        if running.contains_key(&tool) {
            return Err(error(t!("espere a instalação terminar")));
        }
        if tool == Tool::Go && crate::server::any_running(&app, ProjectKind::LaravelGo) {
            return Err(error(t!("Desligue os projetos Laravel Go antes de remover o Go.")));
        }
        let paths = app.state::<AppState>().paths.clone();
        check(tool.installed(&paths).as_ref())?;
        tool.remove(&paths).map_err(|e| error(t!("{name} está em uso: {e}", name = tool.label(), e = e)))?;
        crate::terminal::refresh_on_start(&app);
        tracing::info!(tool = tool.id(), "ferramenta removida");
        Ok(())
    })
    .await
    .unwrap_or_else(|e| Err(error(e.to_string())))
}

/// Abre a página oficial do que o Larafim não instala.
#[tauri::command]
pub fn toolchain_help(app: AppHandle, topic: String) -> CmdResult<()> {
    let url = match topic.as_str() {
        "cpp" => "https://visualstudio.microsoft.com/visual-cpp-build-tools/",
        _ => "https://www.rust-lang.org/tools/install",
    };
    app.opener().open_url(url, None::<&str>).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn managed_go_wins_and_brings_its_goroot() {
        let tmp = std::env::temp_dir().join(format!("larafim-toolchain-{}", std::process::id()));
        let paths = Paths::at(&tmp);
        let dir = paths.runtimes_dir().join("go").join("1.27.5");
        std::fs::create_dir_all(dir.join("bin")).unwrap();
        std::fs::write(dir.join("bin").join("go.exe"), b"").unwrap();
        let c = compiler(&paths, ProjectKind::LaravelGo).unwrap();
        assert_eq!(c.exe, dir.join("bin").join("go.exe"));
        assert!(c.env.contains(&("GOROOT", dir.display().to_string())));
        assert!(c.env.iter().any(|(k, v)| *k == "PATH" && v.starts_with(&dir.join("bin").display().to_string())));
        assert!(compiler(&paths, ProjectKind::Laravel).is_none());
        std::fs::remove_dir_all(&tmp).unwrap();
    }

    #[test]
    fn linker_is_looked_for_on_disk() {
        let vs = std::env::temp_dir().join(format!("larafim-vs-{}", std::process::id()));
        let bin = vs.join(r"VC\Tools\MSVC\14.44\bin\Hostx64\x64");
        std::fs::create_dir_all(&bin).unwrap();
        assert!(!has_linker(&vs));
        std::fs::write(bin.join("link.exe"), b"").unwrap();
        assert!(has_linker(&vs));
        std::fs::remove_dir_all(&vs).unwrap();
    }

    #[test]
    fn cancels_only_matching_operation() {
        let state = ToolchainState::default();
        let flag = Arc::new(AtomicBool::new(false));
        state.running.lock().unwrap().insert(Tool::Go, (flag.clone(), Some("id".into())));
        assert!(!cancel_tracked(&state, Tool::Go, "outro") && !cancel_tracked(&state, Tool::LaravelCli, "id"));
        assert!(!flag.load(Ordering::Relaxed));
        assert!(cancel_tracked(&state, Tool::Go, "id") && flag.load(Ordering::Relaxed));
    }
}
