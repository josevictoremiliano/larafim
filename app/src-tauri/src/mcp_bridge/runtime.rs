use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use tauri::{AppHandle, Manager};
use larafim_runtimes::toolchain::{Installed, Tool};
use crate::{AppState, node, php, terminal, toolchain, tools};
use super::{NoArgs, ToolError, ToolResult};

#[derive(serde::Deserialize, larafim_mcp::schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "larafim_mcp::schemars")]
struct Version { version: String }

#[derive(serde::Deserialize, larafim_mcp::schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "larafim_mcp::schemars")]
struct ExtensionChange { version: String, name: String, enabled: bool }

#[derive(serde::Deserialize, larafim_mcp::schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "larafim_mcp::schemars")]
struct DeprecationsChange { version: String, show: bool }

fn err(message: String) -> ToolError { ToolError::new("error", message) }

async fn php_list(app: AppHandle, _: NoArgs) -> ToolResult {
    super::output(php::php_overview(app.state::<AppState>(), app.state::<php::PhpState>(), Some(false)).await.map_err(err)?)
}
async fn node_list(app: AppHandle, _: NoArgs) -> ToolResult {
    super::output(node::node_overview(app.state::<AppState>(), app.state::<node::NodeState>(), Some(false)).await.map_err(err)?)
}
async fn toolchain_list(app: AppHandle, _: NoArgs) -> ToolResult {
    super::output(toolchain::toolchain_overview(app, Some(false)).await.map_err(err)?)
}
async fn php_extensions(app: AppHandle, args: Version) -> ToolResult {
    super::output(php::php_extensions(app.state::<AppState>(), args.version).map_err(err)?)
}
async fn php_set_extension(app: AppHandle, args: ExtensionChange) -> ToolResult {
    super::output(php::php_set_extension(app.state::<AppState>(), app.state::<php::PhpState>(), args.version, args.name, args.enabled).map_err(err)?)
}
async fn php_deprecations(app: AppHandle, args: Version) -> ToolResult {
    super::output(php::php_deprecations(app.state::<AppState>(), args.version).map_err(err)?)
}
async fn php_set_deprecations(app: AppHandle, args: DeprecationsChange) -> ToolResult {
    super::output(php::php_set_deprecations(app.state::<AppState>(), app.state::<php::PhpState>(), args.version, args.show).map_err(err)?)
}
async fn xdebug_info(app: AppHandle, args: Version) -> ToolResult {
    super::output(tools::xdebug_info(app, args.version).map_err(err)?)
}
async fn php_paths(app: AppHandle, args: Version) -> ToolResult {
    let (ini, folder) = php::php_paths(&app.state::<AppState>(), &args.version).map_err(err)?;
    Ok(serde_json::json!({ "ini": ini, "folder": folder, "vc_redist_url": php::vc_redist_url() }))
}
async fn terminal_status(app: AppHandle, _: NoArgs) -> ToolResult {
    super::output(terminal::terminal_status(app.clone(), app.state::<AppState>()))
}
async fn shims_install(app: AppHandle, _: NoArgs) -> ToolResult {
    super::output(terminal::install_shims(app.clone(), app.state::<AppState>()).map_err(err)?)
}

#[derive(serde::Deserialize, larafim_mcp::schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "larafim_mcp::schemars")]
struct ConfirmVersion { version: String, confirmation_token: String }

fn php_snapshot(app: &AppHandle, minor: &str) -> Vec<larafim_runtimes::php::InstalledPhp> {
    larafim_runtimes::php::list_installed(&app.state::<AppState>().paths.php_dir()).into_iter().filter(|p| p.minor == minor).collect()
}
fn node_snapshot(app: &AppHandle, major: &str) -> Vec<larafim_runtimes::node::InstalledNode> {
    larafim_runtimes::node::list_installed(&app.state::<AppState>().paths.node_dir()).into_iter().filter(|p| p.major == major).collect()
}
fn target_identity(path: &std::path::Path) -> Result<serde_json::Value, ToolError> {
    let meta = std::fs::symlink_metadata(path).map_err(|e| err(e.to_string()))?;
    if meta.file_type().is_symlink() { return Err(ToolError::new("invalid_input", larafim_core::t!("caminho inválido"))); }
    let timestamp = |v: std::io::Result<std::time::SystemTime>| v.ok().and_then(|v| v.duration_since(std::time::UNIX_EPOCH).ok()).map(|v| v.as_nanos());
    Ok(serde_json::json!({ "length": meta.len(), "created": timestamp(meta.created()), "modified": timestamp(meta.modified()) }))
}
fn php_removal_snapshot(versions: &[larafim_runtimes::php::InstalledPhp]) -> Result<serde_json::Value, ToolError> {
    let values = versions.iter().map(|v| Ok(serde_json::json!({ "version": v, "directory": target_identity(&v.dir)?, "executable": target_identity(&v.php_exe())? }))).collect::<Result<Vec<_>, ToolError>>()?;
    Ok(serde_json::json!(values))
}
fn node_removal_snapshot(versions: &[larafim_runtimes::node::InstalledNode]) -> Result<serde_json::Value, ToolError> {
    let values = versions.iter().map(|v| Ok(serde_json::json!({ "version": v, "directory": target_identity(&v.dir)?, "executable": target_identity(&v.node_exe())? }))).collect::<Result<Vec<_>, ToolError>>()?;
    Ok(serde_json::json!(values))
}
async fn php_remove_preview(app: AppHandle, args: Version) -> ToolResult {
    let snapshot = php_snapshot(&app, &args.version);
    if snapshot.is_empty() { return Err(ToolError::new("not_found", larafim_core::t!("nenhuma versão instalada"))); }
    super::confirmations::preview(&app, "php_remove", &args.version, &php_removal_snapshot(&snapshot)?, serde_json::json!({ "versions": snapshot, "removes_files": true }))
}
async fn node_remove_preview(app: AppHandle, args: Version) -> ToolResult {
    let snapshot = node_snapshot(&app, &args.version);
    if snapshot.is_empty() { return Err(ToolError::new("not_found", larafim_core::t!("nenhuma versão instalada"))); }
    super::confirmations::preview(&app, "node_remove", &args.version, &node_removal_snapshot(&snapshot)?, serde_json::json!({ "versions": snapshot, "removes_files": true }))
}
/// O enum da instalação não descreve o próprio esquema: este é o da ferramenta MCP.
#[derive(Clone, Copy, serde::Deserialize, larafim_mcp::schemars::JsonSchema)]
#[serde(rename_all = "kebab-case")]
#[schemars(crate = "larafim_mcp::schemars")]
enum ToolId { Go, LaravelCli }
impl From<ToolId> for Tool {
    fn from(id: ToolId) -> Self { match id { ToolId::Go => Self::Go, ToolId::LaravelCli => Self::LaravelCli } }
}
#[derive(serde::Deserialize, larafim_mcp::schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "larafim_mcp::schemars")]
struct ToolTarget { tool: ToolId }
#[derive(serde::Deserialize, larafim_mcp::schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "larafim_mcp::schemars")]
struct ConfirmTool { tool: ToolId, confirmation_token: String }
#[derive(Clone, serde::Deserialize, larafim_mcp::schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "larafim_mcp::schemars")]
struct ToolInstall { tool: ToolId, #[serde(skip, default = "operation_id")] operation_id: Option<String> }
#[derive(serde::Deserialize)]
struct ToolDone { operation_id: Option<String>, ok: bool, version: Option<String>, error: Option<String>, code: Option<String> }

fn tool_snapshot(tool: Tool, installed: Option<&Installed>) -> Result<serde_json::Value, ToolError> {
    let i = installed.ok_or_else(|| ToolError::new("not_found", larafim_core::t!("nenhuma versão instalada")))?;
    Ok(serde_json::json!({ "version": i, "directory": target_identity(&i.dir)?, "executable": target_identity(&tool.exe(&i.dir))? }))
}
async fn toolchain_remove_preview(app: AppHandle, args: ToolTarget) -> ToolResult {
    let tool = Tool::from(args.tool);
    let installed = tool.installed(&app.state::<AppState>().paths);
    let snapshot = tool_snapshot(tool, installed.as_ref())?;
    super::confirmations::preview(&app, "toolchain_remove", tool.id(), &snapshot, serde_json::json!({ "version": installed, "removes_files": true }))
}
async fn toolchain_remove(app: AppHandle, args: ConfirmTool) -> ToolResult {
    let (tool, handle) = (Tool::from(args.tool), app.clone());
    toolchain::remove_if(&app, tool, err, move |installed| {
        let snapshot = tool_snapshot(tool, installed)?;
        super::confirmations::consume(&handle, &args.confirmation_token, "toolchain_remove", tool.id(), &snapshot)
    }).await?;
    super::output(())
}
fn tool_target(a: &ToolInstall) -> String { format!("toolchain:{}", Tool::from(a.tool).id()) }
fn tool_cancel(app: AppHandle, a: &ToolInstall) -> Result<(), ToolError> {
    if a.operation_id.as_deref().is_some_and(|id| toolchain::cancel_tracked(&app.state::<toolchain::ToolchainState>(), a.tool.into(), id)) { Ok(()) }
    else { Err(ToolError::new("not_running", "Instalação ainda não iniciada ou já concluída.")) }
}
async fn toolchain_install(app: AppHandle, a: ToolInstall) -> ToolResult {
    let id = a.operation_id.clone().ok_or_else(|| ToolError::new("error", "Identificador indisponível."))?;
    let match_id = id.clone();
    let done: ToolDone = super::tasks::wait_for_event(&app, "toolchain:done", move |d: &ToolDone| d.operation_id.as_deref() == Some(&match_id),
        async { toolchain::install_tracked(app.clone(), a.tool.into(), Some(id)).await.map_err(err) }).await?;
    if done.ok { super::output(serde_json::json!({"version": done.version})) }
    else { Err(ToolError::new(if done.code.as_deref() == Some("cancelled") { "cancelled" } else { "error" }, done.error.unwrap_or_else(|| "A instalação falhou.".into()))) }
}
async fn php_remove(app: AppHandle, args: ConfirmVersion) -> ToolResult {
    let mut confirmation_error = None;
    let result: Result<(), String> = php::php_remove_if(&app.state::<AppState>(), &app.state::<php::PhpState>(), &args.version, |snapshot| {
        let snapshot = match php_removal_snapshot(snapshot) { Ok(v) => v, Err(e) => { confirmation_error = Some(e); return Err(String::new()); } };
        match super::confirmations::consume(&app, &args.confirmation_token, "php_remove", &args.version, &snapshot) {
            Ok(()) => Ok(()), Err(e) => { confirmation_error = Some(e); Err(String::new()) }
        }
    });
    if let Some(e) = confirmation_error { return Err(e); }
    result.map_err(err)?;
    php::emit_updates(&app).await;
    crate::server::after_change(&app, false);
    super::output(())
}
async fn node_remove(app: AppHandle, args: ConfirmVersion) -> ToolResult {
    let mut confirmation_error = None;
    let result: Result<(), String> = node::node_remove_if(&app.state::<AppState>(), &app.state::<node::NodeState>(), &args.version, |snapshot| {
        let snapshot = match node_removal_snapshot(snapshot) { Ok(v) => v, Err(e) => { confirmation_error = Some(e); return Err(String::new()); } };
        match super::confirmations::consume(&app, &args.confirmation_token, "node_remove", &args.version, &snapshot) {
            Ok(()) => Ok(()), Err(e) => { confirmation_error = Some(e); Err(String::new()) }
        }
    });
    if let Some(e) = confirmation_error { return Err(e); }
    result.map_err(err)?;
    super::output(())
}

#[derive(serde::Deserialize, larafim_mcp::schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "larafim_mcp::schemars")]
struct PathChange { enabled: bool }
#[derive(serde::Deserialize, larafim_mcp::schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "larafim_mcp::schemars")]
struct ConfirmPath { enabled: bool, confirmation_token: String }
async fn shims_path_preview(app: AppHandle, args: PathChange) -> ToolResult {
    let snapshot = (terminal::user_path_snapshot(&app.state::<AppState>()), args.enabled);
    super::confirmations::preview(&app, "shims_set_path", "user_path", &snapshot,
        serde_json::json!({ "enabled": args.enabled, "scope": "user", "installs_shims": args.enabled }))
}
async fn shims_set_path(app: AppHandle, args: ConfirmPath) -> ToolResult {
    let mut confirmation_error = None;
    let result: Result<_, String> = terminal::set_shims_in_path_if(app.clone(), &app.state::<AppState>(), args.enabled, |bin, current| {
        let snapshot = ((bin.to_path_buf(), current.to_owned()), args.enabled);
        match super::confirmations::consume(&app, &args.confirmation_token, "shims_set_path", "user_path", &snapshot) {
            Ok(()) => Ok(()), Err(e) => { confirmation_error = Some(e); Err(String::new()) }
        }
    });
    if let Some(e) = confirmation_error { return Err(e); }
    super::output(result.map_err(err)?)
}

#[derive(serde::Deserialize, larafim_mcp::schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "larafim_mcp::schemars")]
struct XdebugChange { version: String, enabled: bool }
#[derive(serde::Deserialize, larafim_mcp::schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "larafim_mcp::schemars")]
struct ConfirmXdebug { version: String, enabled: bool, confirmation_token: String }
fn xdebug_snapshot(php: &larafim_runtimes::php::InstalledPhp, enabled: bool) -> Result<serde_json::Value, ToolError> {
    let ini = php.ini();
    let bytes = match std::fs::metadata(&ini) {
        Ok(m) if m.len() <= 8 * 1024 * 1024 => Some(std::fs::read(ini).map_err(|e| err(e.to_string()))?),
        Ok(_) => return Err(ToolError::new("invalid_input", larafim_core::t!("arquivo muito grande"))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(err(e.to_string())),
    };
    Ok(serde_json::json!({ "php": php, "ini": bytes, "state": larafim_runtimes::tools::xdebug_state(php), "enabled": enabled }))
}
async fn xdebug_preview(app: AppHandle, args: XdebugChange) -> ToolResult {
    let php = larafim_runtimes::php::list_installed(&app.state::<AppState>().paths.php_dir()).into_iter().find(|p| p.version == args.version)
        .ok_or_else(|| ToolError::new("not_found", larafim_core::t!("nenhuma versão instalada")))?;
    let state = larafim_runtimes::tools::xdebug_state(&php);
    let snapshot = xdebug_snapshot(&php, args.enabled)?;
    super::confirmations::preview(&app, "php_set_xdebug", &args.version, &snapshot,
        serde_json::json!({ "version": args.version, "enabled": args.enabled, "download": args.enabled && !state.downloaded, "restarts_php": true }))
}
async fn xdebug_apply(app: AppHandle, args: ConfirmXdebug) -> ToolResult {
    let mut confirmation_error = None;
    let result = tools::xdebug_set_if(app.clone(), args.version.clone(), args.enabled, |php| {
        let snapshot = match xdebug_snapshot(php, args.enabled) {
            Ok(v) => v, Err(e) => { confirmation_error = Some(e); return Err(String::new()); }
        };
        match super::confirmations::consume(&app, &args.confirmation_token, "php_set_xdebug", &args.version, &snapshot) {
            Ok(()) => Ok(()), Err(e) => { confirmation_error = Some(e); Err(String::new()) }
        }
    }).await;
    if let Some(e) = confirmation_error { return Err(e); }
    super::output(result.map_err(err)?)
}

pub(super) fn register(tools: &mut super::Tools) {
    tools.add("php_remove_preview", "Prévia da remoção do PHP", "Mostra as versões que serão removidas.", true, php_remove_preview);
    tools.add("php_remove", "Remover PHP", "Remove as versões após confirmação.", false, php_remove);
    tools.add("node_remove_preview", "Prévia da remoção do Node", "Mostra as versões que serão removidas.", true, node_remove_preview);
    tools.add("node_remove", "Remover Node", "Remove as versões após confirmação.", false, node_remove);
    tools.add_cancellable_task("php_install", "Instalar PHP", "Instala uma versão do PHP.", php_target, php_cancel, php_install);
    tools.add_cancellable_task("node_install", "Instalar Node", "Instala uma versão do Node.", node_target, node_cancel, node_install);
    tools.add("toolchain_list", "Consultar Go, CLI do Laravel e Rust", "Lista o Go e a CLI do Laravel do Larafim e a situação do Rust e das ferramentas C++.", true, toolchain_list);
    tools.add_cancellable_task("toolchain_install", "Instalar Go ou CLI do Laravel", "Instala ou atualiza o Go ou a CLI do Laravel. Projetos Laravel Go abertos reiniciam quando o Go muda de versão.", tool_target, tool_cancel, toolchain_install);
    tools.add("toolchain_remove_preview", "Prévia da remoção do Go ou da CLI", "Mostra o que será removido.", true, toolchain_remove_preview);
    tools.add("toolchain_remove", "Remover Go ou CLI do Laravel", "Remove a ferramenta após confirmação.", false, toolchain_remove);
    tools.add("php_list", "Listar PHP", "Lista versões de PHP e seu estado.", true, php_list);
    tools.add("node_list", "Listar Node", "Lista versões de Node e seu estado.", true, node_list);
    tools.add("php_extensions", "Listar extensões PHP", "Consulta extensões de uma versão instalada.", true, php_extensions);
    tools.add("php_set_extension", "Alterar extensão PHP", "Ativa ou desativa uma extensão instalada.", false, php_set_extension);
    tools.add("php_deprecations", "Consultar avisos PHP", "Consulta avisos de obsolescência.", true, php_deprecations);
    tools.add("php_set_deprecations", "Alterar avisos PHP", "Altera avisos de obsolescência.", false, php_set_deprecations);
    tools.add("php_set_xdebug_preview", "Prévia do Xdebug", "Mostra os efeitos da alteração do Xdebug.", true, xdebug_preview);
    tools.add_task("php_set_xdebug", "Alterar Xdebug", "Altera o Xdebug após confirmação.", |args: &ConfirmXdebug| format!("php:{}", args.version), xdebug_apply);
    tools.add("xdebug_info", "Consultar Xdebug", "Consulta o estado do Xdebug.", true, xdebug_info);
    tools.add("php_paths", "Consultar caminhos do PHP", "Retorna os caminhos do php.ini e da pasta da versão instalada, e a URL oficial do VC++.", true, php_paths);
    tools.add("shims_install", "Instalar atalhos", "Instala os atalhos do terminal do Larafim.", false, shims_install);
    tools.add("shims_set_path_preview", "Prévia do PATH", "Mostra a alteração no PATH do usuário.", true, shims_path_preview);
    tools.add("shims_set_path", "Alterar PATH", "Atualiza o PATH do usuário após confirmação.", false, shims_set_path);
    tools.add("terminal_status", "Consultar terminal", "Consulta atalhos e PATH do usuário.", true, terminal_status);
}

#[derive(Clone, serde::Deserialize, larafim_mcp::schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "larafim_mcp::schemars")]
struct PhpInstall { minor: String, #[serde(skip, default = "operation_id")] operation_id: Option<String> }
#[derive(Clone, serde::Deserialize, larafim_mcp::schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "larafim_mcp::schemars")]
struct NodeInstall { major: String, #[serde(skip, default = "operation_id")] operation_id: Option<String> }
#[derive(serde::Deserialize)]
struct PhpDone { operation_id: Option<String>, ok: bool, version: Option<String>, error: Option<String>, code: Option<String> }
#[derive(serde::Deserialize)]
struct NodeDone { operation_id: Option<String>, major: String, ok: bool, error: Option<String>, code: Option<String> }
fn operation_id() -> Option<String> {
    let mut bytes = [0; 24];
    getrandom::fill(&mut bytes).ok()?;
    Some(URL_SAFE_NO_PAD.encode(bytes))
}
fn php_target(a: &PhpInstall) -> String { format!("php:{}", a.minor) }
fn node_target(a: &NodeInstall) -> String { format!("node:{}", a.major) }
fn php_cancel(app: AppHandle, a: &PhpInstall) -> Result<(), ToolError> {
    if a.operation_id.as_deref().is_some_and(|id| php::php_cancel_tracked(&app.state::<php::PhpState>(), &a.minor, id)) { Ok(()) }
    else { Err(ToolError::new("not_running", "Instalação ainda não iniciada ou já concluída.")) }
}
fn node_cancel(app: AppHandle, a: &NodeInstall) -> Result<(), ToolError> {
    if a.operation_id.as_deref().is_some_and(|id| node::node_cancel_tracked(&app.state::<node::NodeState>(), &a.major, id)) { Ok(()) }
    else { Err(ToolError::new("not_running", "Instalação ainda não iniciada ou já concluída.")) }
}
async fn php_install(app: AppHandle, a: PhpInstall) -> ToolResult {
    let id = a.operation_id.clone().ok_or_else(|| ToolError::new("error", "Identificador indisponível."))?;
    let match_id = id.clone();
    let done: PhpDone = super::tasks::wait_for_event(&app, "php:done", move |d: &PhpDone| d.operation_id.as_deref() == Some(&match_id),
        async { php::php_install_tracked(app.clone(), app.state::<php::PhpState>(), a.minor, Some(id)).await.map_err(err) }).await?;
    if done.ok { super::output(serde_json::json!({"version": done.version})) }
    else { Err(ToolError::new(if done.code.as_deref() == Some("cancelled") { "cancelled" } else { "error" }, done.error.unwrap_or_else(|| "Instalação do PHP falhou.".into()))) }
}
async fn node_install(app: AppHandle, a: NodeInstall) -> ToolResult {
    let id = a.operation_id.clone().ok_or_else(|| ToolError::new("error", "Identificador indisponível."))?;
    let match_id = id.clone();
    let done: NodeDone = super::tasks::wait_for_event(&app, "node:done", move |d: &NodeDone| d.operation_id.as_deref() == Some(&match_id),
        async { node::node_install_tracked(app.clone(), app.state::<node::NodeState>(), a.major, Some(id)).await.map_err(err) }).await?;
    if done.ok { super::output(serde_json::json!({"major": done.major})) }
    else { Err(ToolError::new(if done.code.as_deref() == Some("cancelled") { "cancelled" } else { "error" }, done.error.unwrap_or_else(|| "Instalação do Node falhou.".into()))) }
}


#[cfg(test)]
mod install_tests {
    use super::*;
    #[test]
    fn internal_id_is_generated_and_cannot_be_supplied() {
        let a: PhpInstall = serde_json::from_str(r#"{"minor":"8.4"}"#).unwrap();
        assert!(a.operation_id.is_some());
        assert_eq!(a.operation_id, a.clone().operation_id);
        assert!(serde_json::from_str::<PhpInstall>(r#"{"minor":"8.4","operation_id":"external"}"#).is_err());
        assert!(serde_json::from_str::<ToolInstall>(r#"{"tool":"laravel-cli"}"#).unwrap().operation_id.is_some());
        assert!(serde_json::from_str::<ToolInstall>(r#"{"tool":"go","operation_id":"external"}"#).is_err());
        assert!(serde_json::from_str::<ToolInstall>(r#"{"tool":"../go"}"#).is_err());
        assert!(serde_json::from_str::<NodeInstall>(r#"{"major":"22","operation_id":"external"}"#).is_err());
    }
}
