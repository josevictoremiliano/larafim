//! Configurações › Diagnóstico: onde ficam os logs do Larafim, modo de
//! depuração e um relatório para colar ao reportar um problema.

use larafim_core::logging::{self, LogFile};
use larafim_core::t;
use larafim_runtimes::{mariadb, node, php as rphp, postgres};
use serde::Serialize;
use tauri::{AppHandle, Manager, State};
use tauri_plugin_opener::OpenerExt;

use crate::AppState;

type CmdResult<T> = Result<T, String>;

/// Linhas do log que entram no relatório.
const REPORT_LINES: usize = 200;

#[derive(Serialize)]
pub struct Diagnostics {
    logs_dir: String,
    files: Vec<LogFile>,
    debug_log: bool,
    /// `LARAFIM_LOG` definida: ela manda no nível, o interruptor não muda nada.
    env_override: bool,
}

#[tauri::command]
pub fn diagnostics(state: State<'_, AppState>) -> Diagnostics {
    let dir = state.paths.logs_dir();
    Diagnostics {
        logs_dir: dir.display().to_string(),
        files: logging::files(&dir),
        debug_log: state.config.lock().map(|c| c.debug_log).unwrap_or(false),
        env_override: std::env::var_os("LARAFIM_LOG").is_some(),
    }
}

/// Abre a pasta dos logs no Explorador.
#[tauri::command]
pub fn open_logs_folder(app: AppHandle) -> CmdResult<()> {
    let dir = app.state::<AppState>().paths.logs_dir();
    app.opener().open_path(dir.display().to_string(), None::<&str>).map_err(|e| e.to_string())
}

/// Abre o log de hoje no programa padrão de `.log` (Bloco de Notas…).
#[tauri::command]
pub fn open_latest_log(app: AppHandle) -> CmdResult<()> {
    let dir = app.state::<AppState>().paths.logs_dir();
    let file = logging::latest(&dir).ok_or_else(|| t!("ainda não há logs"))?;
    app.opener().open_path(file.display().to_string(), None::<&str>).map_err(|e| e.to_string())
}

/// Texto para colar num relatório de problema: versões, ambiente e as
/// últimas linhas do log, sem a pasta nem o nome do usuário.
#[tauri::command]
pub fn diagnostics_report(state: State<'_, AppState>) -> String {
    let paths = &state.paths;
    let config = state.config.lock().map(|c| c.clone()).unwrap_or_default();
    let projects = state.projects.lock().map(|p| p.projects.len()).unwrap_or(0);
    let list = |v: Vec<String>| if v.is_empty() { "-".to_string() } else { v.join(", ") };

    let mut r = String::new();
    let mut line = |k: &str, v: String| r.push_str(&format!("{k}: {v}\n"));
    line("Larafim", format!("{} ({})", env!("CARGO_PKG_VERSION"), if cfg!(debug_assertions) { "dev" } else { "release" }));
    line("Windows", windows_version());
    line("Idioma", config.language.clone().unwrap_or_default());
    line(
        "Rede",
        format!(
            ".{} · HTTP {} · HTTPS {}",
            config.tld,
            config.http_port,
            if config.https { config.https_port.to_string() } else { "off".into() }
        ),
    );
    line("PHP", list(rphp::list_installed(&paths.php_dir()).into_iter().map(|p| p.version).collect()));
    line("Node.js", list(node::list_installed(&paths.node_dir()).into_iter().map(|n| n.version).collect()));
    line("MariaDB", list(mariadb::list_installed(&paths.mariadb_dir()).into_iter().map(|m| m.version).collect()));
    line("PostgreSQL", list(postgres::list_installed(&postgres::postgres_dir(paths)).into_iter().map(|m| m.version).collect()));
    line("Projetos", projects.to_string());
    line("Depuração", if config.debug_log { "on".into() } else { "off".into() });
    r.push_str(&format!("\n--- últimas {REPORT_LINES} linhas do log ---\n"));
    for l in logging::tail(&paths.logs_dir(), REPORT_LINES) {
        r.push_str(&l);
        r.push('\n');
    }
    let profile = std::env::var("USERPROFILE").ok();
    let user = std::env::var("USERNAME").ok();
    logging::redact(&r, profile.as_deref(), user.as_deref())
}

/// "Windows 11 24H2 (build 26100)", lido do registro.
fn windows_version() -> String {
    use winreg::RegKey;
    use winreg::enums::HKEY_LOCAL_MACHINE;
    let Ok(key) = RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey("SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion") else {
        return "?".into();
    };
    let build: String = key.get_value("CurrentBuild").unwrap_or_default();
    let display: String = key.get_value("DisplayVersion").unwrap_or_default();
    // O ProductName ainda diz "Windows 10" no 11: o build decide (22000+ = 11).
    let major = if build.parse::<u32>().is_ok_and(|b| b >= 22000) { "11" } else { "10" };
    format!("Windows {major} {display} (build {build})").replace("  ", " ")
}
