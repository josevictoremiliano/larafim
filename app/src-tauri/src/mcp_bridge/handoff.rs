use std::path::PathBuf;

use larafim_mcp::schemars::JsonSchema;
use serde::Deserialize;
use serde_json::json;
use tauri::AppHandle;

use super::{ToolError, ToolResult, Tools, projects::registered_path};

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(crate = "larafim_mcp::schemars")]
enum Destination {
    Projects,
    NewLaravel,
    NewNode,
    Services,
    General,
    ProjectFolders,
    Network,
    Php,
    Terminal,
    Node,
    Mcp,
    Diagnostics,
    About,
    Logs,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "larafim_mcp::schemars")]
struct Handoff {
    destination: Destination,
    project_id: Option<PathBuf>,
}

async fn show(app: AppHandle, args: Handoff) -> ToolResult {
    if args.project_id.is_some() && !matches!(args.destination, Destination::Logs) {
        return Err(ToolError::new("invalid_input", "project_id só se aplica à janela de logs."));
    }
    let settings = |section| crate::show_settings_window(&app, section);
    match args.destination {
        Destination::Projects => crate::show_main_window(&app),
        Destination::NewLaravel => crate::show_main_window_new_laravel(&app),
        Destination::NewNode => crate::show_main_window_new_node(&app),
        Destination::Services => settings("services"),
        Destination::General => settings("general"),
        Destination::ProjectFolders => settings("folders"),
        Destination::Network => settings("network"),
        Destination::Php => settings("php"),
        Destination::Terminal => settings("terminal"),
        Destination::Node => settings("node"),
        Destination::Mcp => settings("mcp"),
        Destination::Diagnostics => settings("diagnostics"),
        Destination::About => settings("about"),
        Destination::Logs => {
            let path = args.project_id.as_deref().map(|path| registered_path(&app, path)).transpose()?;
            crate::show_logs_window(&app, path.as_ref().and_then(|path| path.to_str()));
        }
    }
    Ok(json!({ "requested": true }))
}

pub(super) fn register(tools: &mut Tools) {
    tools.add("ui_handoff", "Abrir janela do Larafim", "Abre uma área do Larafim para a pessoa continuar na interface.", false, show);
}
