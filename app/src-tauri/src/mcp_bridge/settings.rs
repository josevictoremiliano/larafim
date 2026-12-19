use super::{NoArgs, ToolError, ToolResult};
use crate::{AppState, commands, diagnostics, https, updates};
use larafim_core::{AppConfig, t};
use larafim_mcp::schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tauri::{AppHandle, Manager};

fn err(message: String) -> ToolError {
    ToolError::new("error", message)
}

async fn config_get(app: AppHandle, _: NoArgs) -> ToolResult {
    let c = commands::get_config(app.state::<AppState>()).map_err(err)?;
    Ok(public_config(&c))
}

fn public_config(c: &AppConfig) -> Value {
    json!({
        "language": c.language, "theme": c.theme, "keep_in_tray": c.keep_in_tray,
        "start_with_windows": c.start_with_windows, "roots": c.roots, "tld": c.tld,
        "http_port": c.http_port, "debug_log": c.debug_log, "default_php": c.default_php,
        "check_updates": c.check_updates
    })
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "larafim_mcp::schemars")]
struct ConfigSet {
    patch: commands::ConfigPatch,
    confirmation_token: Option<String>,
}

fn config_change(
    patch: &commands::ConfigPatch,
    current: &AppConfig,
) -> Result<AppConfig, ToolError> {
    let next = patch
        .apply(current)
        .map_err(|message| ToolError::new("invalid_input", message))?;
    if next.roots != current.roots && next.roots.iter().any(|root| !root.is_absolute()) {
        return Err(ToolError::new(
            "invalid_input",
            t!("Use caminhos absolutos nas pastas de projetos."),
        ));
    }
    if next.default_php != current.default_php
        && next.default_php.as_ref().is_some_and(|version| {
            !version.split_once('.').is_some_and(|(major, minor)| {
                [major, minor].iter().all(|part| {
                    (1..=2).contains(&part.len()) && part.bytes().all(|b| b.is_ascii_digit())
                })
            })
        })
    {
        return Err(ToolError::new(
            "invalid_input",
            t!("Informe a série do PHP, como 8.4."),
        ));
    }
    Ok(next)
}

/// Mudanças com efeito fora das preferências pedem prévia: domínio e hosts,
/// início com o Windows, quais pastas o Larafim varre e as atualizações de
/// segurança do próprio app.
fn requires_config_confirmation(before: &AppConfig, after: &AppConfig) -> bool {
    before.tld != after.tld
        || before.start_with_windows != after.start_with_windows
        || before.roots != after.roots
        || before.check_updates != after.check_updates
}

fn config_effect(before: &AppConfig, after: &AppConfig) -> Value {
    json!({
        "before": public_config(before),
        "after": public_config(after),
        "local_domains_change": before.tld != after.tld,
        "hosts_may_require_uac": before.tld != after.tld,
        "windows_autostart_changes": before.start_with_windows != after.start_with_windows
    })
}

async fn config_preview(app: AppHandle, patch: commands::ConfigPatch) -> ToolResult {
    let current = commands::get_config(app.state::<AppState>()).map_err(err)?;
    let next = config_change(&patch, &current)?;
    let effect = config_effect(&current, &next);
    super::confirmations::preview(&app, "config_set", "config", &effect, effect.clone())
}

async fn config_set(app: AppHandle, args: ConfigSet) -> ToolResult {
    let state = app.state::<AppState>();
    let mut current = state.config.lock().map_err(|e| err(e.to_string()))?;
    let next = config_change(&args.patch, &current)?;
    if let Some(token) = args.confirmation_token {
        let effect = config_effect(&current, &next);
        super::confirmations::consume(&app, &token, "config_set", "config", &effect)?;
    } else if requires_config_confirmation(&current, &next) && !super::full_access(&app) {
        return Err(ToolError::new(
            "confirmation_required",
            t!("Gere uma prévia em config_preview e confirme a operação."),
        ));
    }
    if next == *current {
        return Ok(public_config(&current));
    }
    let (previous, config) = commands::persist_config(&state, &mut current, next).map_err(err)?;
    drop(current);
    commands::notify_config(&app, &previous, &config);
    Ok(public_config(&config))
}
async fn https_get(app: AppHandle, _: NoArgs) -> ToolResult {
    super::output(https::https_status(app))
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "larafim_mcp::schemars")]
struct HttpsConfig {
    enabled: bool,
    port: u16,
}

async fn https_configure(app: AppHandle, args: HttpsConfig) -> ToolResult {
    if args.port == 0 {
        return Err(ToolError::new("invalid_input", t!("porta inválida")));
    }
    https::https_configure(app.clone(), args.enabled, args.port)
        .await
        .map_err(err)?;
    super::output(https::https_status(app))
}

#[derive(Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(crate = "larafim_mcp::schemars")]
enum CertificateAction {
    Trust,
    Untrust,
    OpenFolder,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "larafim_mcp::schemars")]
struct CertificateRequest {
    action: CertificateAction,
}

async fn https_trust_request(app: AppHandle, args: CertificateRequest) -> ToolResult {
    if super::full_access(&app) && !matches!(args.action, CertificateAction::OpenFolder) {
        // Quem decide é o aviso do Windows na tela; aqui só se faz o pedido.
        let trust = matches!(args.action, CertificateAction::Trust);
        tauri::async_runtime::spawn(async move {
            let result = if trust { https::https_trust(app).await } else { https::https_untrust(app).await };
            if let Err(e) = result {
                tracing::warn!("certificado pelo MCP: {e}");
            }
        });
        return Ok(json!({ "status": "needs_user", "action": args.action, "prompt": "windows", "check_with": "https_get" }));
    }
    crate::show_settings_window(&app, "network");
    Ok(json!({ "status": "needs_user", "action": args.action, "section": "network" }))
}

async fn hosts_status(app: AppHandle, _: NoArgs) -> ToolResult {
    super::output(crate::server::server_status(app).await)
}

async fn hosts_sync_request(app: AppHandle, _: NoArgs) -> ToolResult {
    if super::full_access(&app) {
        // O aviso de administrador aparece para a pessoa responder.
        tauri::async_runtime::spawn(async move {
            if let Err(e) = crate::server::fix_hosts(app).await {
                tracing::warn!("hosts pelo MCP: {}", e.message);
            }
        });
        return Ok(json!({ "status": "needs_user", "action": "fix_hosts", "prompt": "uac", "check_with": "hosts_status" }));
    }
    crate::show_main_window(&app);
    Ok(json!({ "status": "needs_user", "action": "fix_hosts", "section": "projects" }))
}
async fn diagnostics_get(app: AppHandle, _: NoArgs) -> ToolResult {
    super::output(diagnostics::diagnostics(app.state::<AppState>()))
}
async fn diagnostics_report(app: AppHandle, _: NoArgs) -> ToolResult {
    super::output(diagnostics::diagnostics_report(app.state::<AppState>()))
}
async fn app_update_get(app: AppHandle, _: NoArgs) -> ToolResult {
    super::output(updates::app_update_status(app))
}
async fn app_update_check(app: AppHandle, _: NoArgs) -> ToolResult {
    super::output(updates::app_update_check(app).await)
}

#[derive(Serialize)]
struct UpdatePreview {
    current: String,
    latest: String,
    running_tasks: Vec<String>,
    restarts_app: bool,
}

fn update_effect(app: &AppHandle) -> Result<UpdatePreview, ToolError> {
    let status = updates::app_update_status(app.clone());
    if status.store {
        return Err(ToolError::new(
            "needs_user",
            t!("Abra a Microsoft Store para atualizar o Larafim."),
        ));
    }
    if status.installing {
        return Err(ToolError::new(
            "busy",
            t!("Já há uma atualização em andamento."),
        ));
    }
    let latest = status.latest.filter(|_| status.available).ok_or_else(|| {
        ToolError::new(
            "not_found",
            t!("Use app_update_check para verificar se existe uma versão nova."),
        )
    })?;
    Ok(UpdatePreview {
        current: status.current,
        latest,
        running_tasks: super::tasks::running_ids(app)?,
        restarts_app: true,
    })
}

async fn app_update_install_preview(app: AppHandle, _: NoArgs) -> ToolResult {
    let effect = update_effect(&app)?;
    super::confirmations::preview(
        &app,
        "app_update_install",
        "app",
        &effect,
        super::output(&effect)?,
    )
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "larafim_mcp::schemars")]
struct InstallUpdate {
    /// Token da prévia. Só pode faltar com o Acesso completo ligado.
    #[serde(default)]
    confirmation_token: String,
}

async fn app_update_install(app: AppHandle, args: InstallUpdate) -> ToolResult {
    let effect = update_effect(&app)?;
    super::confirmations::consume(
        &app,
        &args.confirmation_token,
        "app_update_install",
        "app",
        &effect,
    )?;
    if !updates::reserve_install(&app, Some(&effect.latest)).map_err(err)? {
        return Err(ToolError::new(
            "busy",
            t!("Já há uma atualização em andamento."),
        ));
    }
    let version = effect.latest;
    let result = json!({ "status": "app_restarting", "version": version });
    tauri::async_runtime::spawn(async move {
        let _ = updates::install_reserved(&app, Some(&version)).await;
    });
    Ok(result)
}

#[derive(serde::Deserialize, larafim_mcp::schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "larafim_mcp::schemars")]
struct LogsArgs {
    project_id: std::path::PathBuf,
}
#[derive(serde::Deserialize, larafim_mcp::schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "larafim_mcp::schemars")]
struct LogArgs {
    project_id: std::path::PathBuf,
    name: String,
    offset: Option<u64>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "larafim_mcp::schemars")]
struct LogTarget {
    project_id: std::path::PathBuf,
    name: String,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "larafim_mcp::schemars")]
struct ClearLog {
    target: LogTarget,
    /// Token da prévia. Só pode faltar com o Acesso completo ligado.
    #[serde(default)]
    confirmation_token: String,
}

async fn log_clear_preview(app: AppHandle, args: LogTarget) -> ToolResult {
    let path = super::projects::registered_path(&app, &args.project_id)?;
    let log = crate::tools::log_clear_preview(&path, &args.name).map_err(err)?;
    super::confirmations::preview(&app, "log_clear", &path.to_string_lossy(),
        &(&args.name, &log), json!({"name": args.name, "bytes_to_clear": log.bytes}))
}

async fn log_clear(app: AppHandle, args: ClearLog) -> ToolResult {
    let path = super::projects::registered_path(&app, &args.target.project_id)?;
    let mut rejection = None;
    let result = crate::tools::log_clear_if_matches::<String>(&path, &args.target.name, |log| {
        super::confirmations::consume(&app, &args.confirmation_token, "log_clear", &path.to_string_lossy(),
            &(&args.target.name, log)).map_err(|error| {
                rejection = Some(error);
                String::new()
            })
    });
    if let Some(error) = rejection { return Err(error); }
    result.map_err(err)?;
    Ok(json!({"cleared": true}))
}
async fn logs_list(app: AppHandle, args: LogsArgs) -> ToolResult {
    let path = super::projects::registered_path(&app, &args.project_id)?;
    super::output(crate::tools::log_files(path))
}
async fn log_read(app: AppHandle, args: LogArgs) -> ToolResult {
    let path = super::projects::registered_path(&app, &args.project_id)?;
    let files = super::output(crate::tools::log_files(path.clone()))?;
    if !files.as_array().is_some_and(|list| {
        list.iter()
            .any(|f| f.get("name").and_then(|n| n.as_str()) == Some(args.name.as_str()))
    }) {
        return Err(ToolError::new(
            "not_found",
            larafim_core::t!("Log não encontrado."),
        ));
    }
    super::output(crate::tools::log_read(path, args.name, args.offset).map_err(err)?)
}

pub(super) fn register(tools: &mut super::Tools) {
    tools.add("log_clear_preview", "Revisar limpeza do log", "Mostra qual log será esvaziado e o tamanho atual.", true, log_clear_preview);
    tools.add("log_clear", "Esvaziar log", "Esvazia o log após confirmar a prévia.", false, log_clear);
    tools.add(
        "logs_list",
        "Listar logs",
        "Lista logs de projeto cadastrado.",
        true,
        logs_list,
    );
    tools.add(
        "log_read",
        "Ler log",
        "Lê log incrementalmente.",
        true,
        log_read,
    );
    tools.add(
        "config_get",
        "Consultar configurações",
        "Consulta preferências sem expor credenciais.",
        true,
        config_get,
    );
    tools.add(
        "config_preview",
        "Revisar mudanças nas configurações",
        "Mostra o efeito das preferências, incluindo mudanças de domínio e inicialização.",
        true,
        config_preview,
    );
    tools.add(
        "config_set",
        "Alterar configurações",
        "Atualiza as preferências informadas. Domínio, inicialização, pastas de projetos e verificação de atualizações exigem confirmação.",
        false,
        config_set,
    );
    tools.add(
        "https_get",
        "Consultar HTTPS",
        "Consulta HTTPS e confiança da autoridade certificadora.",
        true,
        https_get,
    );
    tools.add(
        "https_configure",
        "Configurar HTTPS",
        "Liga ou desliga HTTPS local e configura a porta.",
        false,
        https_configure,
    );
    tools.add(
        "https_trust_request",
        "Pedir mudança no certificado HTTPS",
        "Abre Rede para a pessoa instalar, remover ou acessar o certificado. Com o Acesso completo, mostra direto o aviso do Windows para a pessoa responder.",
        false,
        https_trust_request,
    );
    tools.add(
        "hosts_status",
        "Consultar estado do arquivo hosts",
        "Consulta o estado do gateway e se o arquivo hosts precisa de correção.",
        true,
        hosts_status,
    );
    tools.add(
        "hosts_fix",
        "Pedir correção do arquivo hosts",
        "Abre Projetos para a pessoa aprovar a correção do arquivo hosts. Com o Acesso completo, mostra direto o aviso de administrador para a pessoa responder.",
        false,
        hosts_sync_request,
    );
    tools.add(
        "diagnostics_get",
        "Consultar diagnóstico",
        "Consulta arquivos de log e depuração.",
        true,
        diagnostics_get,
    );
    tools.add(
        "diagnostics_report",
        "Relatório de diagnóstico",
        "Gera relatório com a redação existente.",
        true,
        diagnostics_report,
    );
    tools.add(
        "app_update_get",
        "Consultar atualização",
        "Consulta o estado atual de atualização.",
        true,
        app_update_get,
    );
    tools.add(
        "app_update_check",
        "Verificar atualização",
        "Busca atualização disponível.",
        false,
        app_update_check,
    );
    tools.add(
        "app_update_install_preview",
        "Revisar atualização do Larafim",
        "Mostra a versão que será instalada e as tarefas em andamento antes de reiniciar.",
        true,
        app_update_install_preview,
    );
    tools.add(
        "app_update_install",
        "Atualizar e reiniciar o Larafim",
        "Baixa a atualização assinada confirmada e reinicia o aplicativo.",
        false,
        app_update_install,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_patch_refuses_credentials_and_unsafe_values() {
        for patch in [
            json!({ "s3_secret": "fixture" }),
            json!({ "roots": ["../projects"] }),
            json!({ "default_php": "../php" }),
            json!({ "tld": "offline\nlocalhost" }),
            json!({ "language": "missing" }),
            json!({ "http_port": 0 }),
        ] {
            let result = serde_json::from_value(patch)
                .ok()
                .map(|patch| config_change(&patch, &AppConfig::default()));
            assert!(!result.is_some_and(|result| result.is_ok()));
        }
    }

    #[test]
    fn config_patch_preserves_other_fields_and_marks_sensitive_changes() {
        let current = AppConfig {
            default_php: Some("8.4".into()),
            s3_secret: Some("fixture".into()),
            ..AppConfig::default()
        };
        let patch =
            serde_json::from_value(json!({ "default_php": null, "theme": "dark" })).unwrap();
        let next = config_change(&patch, &current).unwrap();
        assert_eq!(next.default_php, None);
        assert_eq!(next.theme, larafim_core::Theme::Dark);
        assert_eq!(next.s3_secret, current.s3_secret);
        assert!(!requires_config_confirmation(&current, &next));
        let sensitive = serde_json::from_value(
            json!({ "tld": " .teste ", "start_with_windows": !current.start_with_windows }),
        )
        .unwrap();
        let next = config_change(&sensitive, &current).unwrap();
        assert_eq!(next.tld, "teste");
        assert!(requires_config_confirmation(&current, &next));
        assert!(!public_config(&next).to_string().contains("fixture"));
    }

    // A IA não desliga as atualizações nem troca as pastas varridas sem prévia,
    // e o canal do MCP nem aparece no patch.
    #[test]
    fn updates_and_roots_need_confirmation_and_mcp_is_not_patchable() {
        let current = AppConfig::default();
        for patch in [
            json!({ "check_updates": !current.check_updates }),
            json!({ "roots": [r"C:\"] }),
        ] {
            let patch = serde_json::from_value(patch).unwrap();
            let next = config_change(&patch, &current).unwrap();
            assert!(requires_config_confirmation(&current, &next));
        }
        assert!(serde_json::from_value::<commands::ConfigPatch>(json!({ "mcp_enabled": false })).is_err());
    }
}
