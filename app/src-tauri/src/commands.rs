//! Comandos chamados pela interface (`invoke`). Erros voltam como texto
//! legível para mostrar na tela.

use larafim_core::t;
use std::path::PathBuf;

use larafim_core::AppConfig;
use larafim_mcp::schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, State};
use tauri_plugin_opener::OpenerExt;

use crate::AppState;

type CmdResult<T> = Result<T, String>;

#[tauri::command]
pub fn get_config(state: State<'_, AppState>) -> CmdResult<AppConfig> {
    state.config.lock().map(|c| c.clone()).map_err(|e| e.to_string())
}

/// Grava a configuração e avisa todas as janelas (tema, domínio etc.).
#[tauri::command]
pub fn save_config(app: AppHandle, state: State<'_, AppState>, mut config: AppConfig) -> CmdResult<AppConfig> {
    let mut current = state.config.lock().map_err(|e| e.to_string())?;
    // O canal do MCP só muda por `mcp_set_enabled`, que liga e desliga o canal junto.
    config.mcp_enabled = current.mcp_enabled;
    let (previous, config) = persist_config(&state, &mut current, config)?;
    drop(current);
    notify_config(&app, &previous, &config);
    Ok(config)
}

#[derive(Clone, Copy, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
#[schemars(crate = "larafim_mcp::schemars")]
enum Theme {
    System,
    Light,
    Dark,
}

#[derive(Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "larafim_mcp::schemars")]
pub(crate) struct ConfigPatch {
    language: Option<String>,
    theme: Option<Theme>,
    keep_in_tray: Option<bool>,
    start_with_windows: Option<bool>,
    roots: Option<Vec<PathBuf>>,
    tld: Option<String>,
    http_port: Option<u16>,
    debug_log: Option<bool>,
    check_updates: Option<bool>,
    #[serde(default, deserialize_with = "nullable", skip_serializing_if = "Option::is_none")]
    default_php: Option<Option<String>>,
}

fn nullable<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Option<String>>, D::Error> {
    Option::<String>::deserialize(d).map(Some)
}

impl ConfigPatch {
    pub(crate) fn apply(&self, current: &AppConfig) -> CmdResult<AppConfig> {
        let mut next = current.clone();
        if let Some(language) = &self.language { next.language = Some(language.clone()); }
        if let Some(theme) = self.theme {
            next.theme = match theme {
                Theme::System => larafim_core::Theme::System,
                Theme::Light => larafim_core::Theme::Light,
                Theme::Dark => larafim_core::Theme::Dark,
            };
        }
        if let Some(v) = self.keep_in_tray { next.keep_in_tray = v; }
        if let Some(v) = self.start_with_windows { next.start_with_windows = v; }
        if let Some(v) = &self.roots { next.roots = v.clone(); }
        if let Some(v) = &self.tld { next.tld = v.clone(); }
        if let Some(v) = self.http_port { next.http_port = v; }
        if let Some(v) = self.debug_log { next.debug_log = v; }
        if let Some(v) = self.check_updates { next.check_updates = v; }
        if let Some(v) = &self.default_php { next.default_php = v.clone(); }
        normalize_config(&mut next)?;
        Ok(next)
    }
}

#[tauri::command]
pub(crate) fn patch_config(app: AppHandle, state: State<'_, AppState>, patch: ConfigPatch) -> CmdResult<AppConfig> {
    let mut current = state.config.lock().map_err(|e| e.to_string())?;
    let next = patch.apply(&current)?;
    let (previous, config) = persist_config(&state, &mut current, next)?;
    drop(current);
    notify_config(&app, &previous, &config);
    Ok(config)
}

fn normalize_config(config: &mut AppConfig) -> CmdResult<()> {
    config.tld = config.tld.trim().trim_start_matches('.').to_lowercase();
    if let Some(tld) = crate::packaged::fixed_tld()
        && config.tld != tld
    {
        return Err(t!("na versão da Microsoft Store os domínios são sempre .{tld}", tld = tld));
    }
    config.roots.dedup();
    if let Some(lang) = config.language.as_deref()
        && !larafim_core::i18n::is_supported(lang)
    {
        return Err(larafim_core::t!("idioma não suportado: {lang}", lang = lang));
    }
    if config.https && config.http_port == config.https_port {
        return Err(t!("a porta {port} já é a do HTTPS", port = config.http_port));
    }
    config.validate().map_err(|e| e.to_string())
}

pub(crate) fn persist_config(state: &AppState, current: &mut AppConfig, mut config: AppConfig) -> CmdResult<(AppConfig, AppConfig)> {
    normalize_config(&mut config)?;
    let autostart_changed = current.start_with_windows != config.start_with_windows;
    if autostart_changed {
        crate::autostart::set(config.start_with_windows)?;
    }
    if let Err(error) = config.save(&state.paths.config_file()) {
        if autostart_changed && let Err(error) = crate::autostart::set(current.start_with_windows) {
            tracing::warn!("não foi possível restaurar o início automático: {error}");
        }
        return Err(error.to_string());
    }
    let previous = std::mem::replace(current, config.clone());
    Ok((previous, config))
}

pub(crate) fn notify_config(app: &AppHandle, previous: &AppConfig, config: &AppConfig) {
    if previous.debug_log != config.debug_log {
        larafim_core::logging::set_debug(config.debug_log);
    }
    // Domínio ou porta mudaram: rotas, gateway e hosts acompanham.
    if previous.tld != config.tld || previous.http_port != config.http_port || previous.roots != config.roots {
        crate::server::after_change(app, previous.tld != config.tld);
    }
    if previous.language != config.language {
        crate::language_changed(app, config.language.as_deref().unwrap_or(larafim_core::i18n::SOURCE));
    }
    tracing::info!("configuração salva");
    let _ = app.emit("config-changed", config);
}

#[derive(Serialize)]
pub struct AppInfo {
    version: &'static str,
    data_dir: String,
    logs_dir: String,
    /// Sufixo dos domínios fixo (versão da Store): não dá para trocar nem usa o `hosts`.
    fixed_tld: Option<&'static str>,
}

#[tauri::command]
pub fn app_info(state: State<'_, AppState>) -> AppInfo {
    AppInfo {
        version: env!("CARGO_PKG_VERSION"),
        data_dir: state.paths.root().display().to_string(),
        logs_dir: state.paths.logs_dir().display().to_string(),
        fixed_tld: crate::packaged::fixed_tld(),
    }
}

#[tauri::command]
pub fn open_data_dir(app: AppHandle, state: State<'_, AppState>) -> CmdResult<()> {
    app.opener()
        .open_path(state.paths.root().display().to_string(), None::<&str>)
        .map_err(|e| e.to_string())
}

/// Abre uma pasta no Explorador. Só aceita pastas que existem (nunca arquivos,
/// para não executar nada).
#[tauri::command]
pub fn open_folder(app: AppHandle, path: PathBuf) -> CmdResult<()> {
    if !path.is_dir() {
        return Err(t!("a pasta {a} não existe", a = path.display()));
    }
    app.opener()
        .open_path(path.display().to_string(), None::<&str>)
        .map_err(|e| e.to_string())
}

/// Precisa ser `async`: no Windows, criar janela num comando síncrono trava o
/// WebView (a janela fica em branco).
#[tauri::command]
pub async fn open_logs(app: AppHandle, project: Option<String>) {
    crate::show_logs_window(&app, project.as_deref());
}

/// Abre as Configurações numa seção (também `async`).
#[tauri::command]
pub async fn open_settings(app: AppHandle, section: Option<String>) {
    crate::show_settings_window(&app, section.as_deref().unwrap_or("general"));
}
