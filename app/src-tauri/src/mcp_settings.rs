//! Conexão do cliente de IA com o servidor MCP local.

use larafim_core::t;
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use serde::Serialize;
use serde_json::json;
use std::path::PathBuf;
use tauri::{AppHandle, Manager};
use tauri_plugin_opener::OpenerExt;

const MCP_EXE: &str = "larafim-mcp.exe";

#[derive(Serialize)]
pub struct McpInfo {
    command: Option<String>,
    data_home: Option<String>,
    features: Vec<larafim_mcp::Feature>,
}

fn mcp_executable(app: &AppHandle) -> Option<PathBuf> {
    if crate::packaged::is_packaged() {
        // O caminho dentro de WindowsApps muda a cada versão do MSIX.
        let alias = PathBuf::from(std::env::var_os("LOCALAPPDATA")?)
            .join(r"Microsoft\WindowsApps")
            .join(MCP_EXE);
        return alias.is_file().then_some(alias);
    }

    let sibling = std::env::current_exe().ok().map(|p| p.with_file_name(MCP_EXE));
    let resource = app.path().resource_dir().ok().map(|p| p.join(MCP_EXE));
    sibling.into_iter().chain(resource).find(|p| p.is_file())
}

#[tauri::command]
pub fn mcp_info(app: AppHandle) -> McpInfo {
    let override_data_home = std::env::var_os("LARAFIM_HOME").is_some();
    let data_home = override_data_home.then(|| {
        std::path::absolute(app.state::<crate::AppState>().paths.root())
            .ok()
            .and_then(|p| p.into_os_string().into_string().ok())
    }).flatten();

    // Só ofereça a conexão se o cliente puder ler a mesma raiz que o app.
    let command = if override_data_home && data_home.is_none() {
        None
    } else {
        mcp_executable(&app).and_then(|p| p.into_os_string().into_string().ok())
    };
    let features = app.state::<crate::mcp_bridge::Bridge>().features();
    McpInfo { command, data_home, features }
}

fn vscode_install_link(command: &str, data_home: Option<&str>) -> String {
    let mut configuration = json!({ "name": "larafim", "type": "stdio", "command": command });
    if let Some(data_home) = data_home {
        configuration["env"] = json!({ "LARAFIM_HOME": data_home });
    }
    format!("vscode:mcp/install?{}", utf8_percent_encode(&configuration.to_string(), NON_ALPHANUMERIC))
}

#[tauri::command]
pub fn mcp_open_vscode(app: AppHandle) -> Result<(), String> {
    let McpInfo { command, data_home, .. } = mcp_info(app.clone());
    let command = command.ok_or_else(|| t!("O executável do MCP não foi encontrado."))?;
    app.opener()
        .open_url(vscode_install_link(&command, data_home.as_deref()), None::<&str>)
        .map_err(|e| {
            tracing::warn!("não foi possível abrir o link do VS Code: {e}");
            t!("Não foi possível abrir o link do VS Code.")
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn link_do_vscode_codifica_caminhos_como_dados() {
        let command = r"C:\Dev & projetos\100%\larafim-mcp.exe";
        let data_home = r"D:\pasta de teste\#restrita";
        let uri = vscode_install_link(command, Some(data_home));
        let encoded = uri.strip_prefix("vscode:mcp/install?").unwrap();
        assert!(!encoded.contains(['#', '&', ' ']));
        let decoded = percent_encoding::percent_decode_str(encoded).decode_utf8().unwrap();
        let actual: serde_json::Value = serde_json::from_str(&decoded).unwrap();
        assert_eq!(actual, json!({
            "name": "larafim", "type": "stdio", "command": command,
            "env": { "LARAFIM_HOME": data_home },
        }));
    }

    #[test]
    fn link_do_vscode_omite_raiz_padrao() {
        let uri = vscode_install_link(r"C:\Larafim\larafim-mcp.exe", None);
        let encoded = uri.strip_prefix("vscode:mcp/install?").unwrap();
        let decoded = percent_encoding::percent_decode_str(encoded).decode_utf8().unwrap();
        let actual: serde_json::Value = serde_json::from_str(&decoded).unwrap();
        assert!(actual.get("env").is_none());
    }
}
