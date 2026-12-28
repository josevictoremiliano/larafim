//! Ações rápidas do Node: rodar um script do `package.json` (`build`,
//! `test`, `lint`…) ou instalar as dependências, com o gerenciador e o Node
//! do projeto, sem abrir terminal.
//!
//! Sem `cmd.exe` montado pelo Larafim: o npm roda como `node.exe npm-cli.js
//! run <script>`; pnpm/yarn/bun pelo executável do PATH, com argumentos
//! separados. O nome do script vem do projeto, então só passa se estiver no
//! `package.json`, for um nome seguro e não for um script que nunca termina.

use larafim_core::nodeproject::{self, Deps};
use larafim_core::{ProjectView, t};
use serde::Serialize;
use std::path::PathBuf;
use tauri::{AppHandle, Manager};

use crate::AppState;
use crate::tools::RunResult;

type CmdResult<T> = Result<T, String>;

/// Instalações grandes (monorepo, primeira vez) passam de alguns minutos.
const TIMEOUT: std::time::Duration = std::time::Duration::from_secs(15 * 60);

#[derive(Serialize)]
pub struct NodeQuickInfo {
    manager: &'static str,
    scripts: Vec<String>,
    deps: Deps,
    /// O gerenciador do projeto foi encontrado (o npm vem com o Node).
    manager_found: bool,
}

/// O que o painel mostra: scripts e situação do `node_modules`. Só para
/// projetos cadastrados.
#[tauri::command]
pub async fn node_quick_info(app: AppHandle, path: PathBuf) -> CmdResult<NodeQuickInfo> {
    let view = crate::tools::view_of(&app, &path)?;
    tauri::async_runtime::spawn_blocking(move || {
        let manager = nodeproject::manager(&view.path);
        NodeQuickInfo {
            manager,
            scripts: nodeproject::quick_scripts(&view.path),
            deps: nodeproject::deps(&view.path),
            manager_found: manager == "npm" || crate::node_create::which(manager).is_some(),
        }
    })
    .await
    .map_err(|e| e.to_string())
}

/// Programa e argumentos (sem shell). `script = None` instala as dependências.
fn command_for(manager: &str, node: &larafim_runtimes::node::InstalledNode, script: Option<&str>) -> CmdResult<(PathBuf, Vec<String>)> {
    let mut args: Vec<String> = Vec::new();
    let exe = if manager == "npm" {
        args.push(node.npm_cli("npm").display().to_string());
        node.node_exe()
    } else {
        crate::node_create::which(manager).ok_or_else(|| t!("o {pm} não foi encontrado: instale ou escolha o npm", pm = manager))?
    };
    match script {
        Some(s) => args.extend(["run".to_string(), s.to_string()]),
        None => {
            args.push("install".into());
            if manager == "npm" {
                args.extend(["--no-fund".to_string(), "--no-audit".to_string()]);
            }
        }
    }
    Ok((exe, args))
}

pub(crate) async fn run(app: &AppHandle, view: &ProjectView, install: bool, script: &str) -> CmdResult<RunResult> {
    let dir = view.path.clone();
    if !dir.join("package.json").is_file() {
        return Err(t!("o projeto não tem package.json"));
    }
    let script = if install {
        None
    } else {
        // Revalida com o package.json de agora: a interface pode estar velha.
        let allowed = {
            let dir = dir.clone();
            tauri::async_runtime::spawn_blocking(move || nodeproject::quick_scripts(&dir)).await.map_err(|e| e.to_string())?
        };
        if !allowed.iter().any(|s| s == script) {
            return Err(t!("script desconhecido ou que não termina sozinho: {s}", s = script));
        }
        Some(script.to_string())
    };
    let paths = app.state::<AppState>().paths.clone();
    let sel = larafim_runtimes::node::select(&paths, &dir);
    let node = sel.node.ok_or_else(|| format!("Node.js: {}.", sel.reason))?;
    let manager = nodeproject::manager(&dir);
    let (exe, args) = command_for(manager, &node, script.as_deref())?;
    // Scripts chamam `node`/`npx`: o Node do projeto e os atalhos vêm primeiro.
    let mut path = format!("{};{}", paths.bin_dir().display(), std::env::var("PATH").unwrap_or_default());
    let mut env = Vec::new();
    // Scripts de um projeto Laravel Go podem chamar o `go`: vale o do Larafim.
    if view.kind.is_compiled() {
        for (key, value) in crate::toolchain::compiler(&paths, view.kind).map(|c| c.env).unwrap_or_default() {
            if key == "PATH" { path = value } else { env.push((key, value)) }
        }
    }
    env.extend([
        ("PATH", format!("{};{path}", node.dir.display())),
        ("FORCE_COLOR", "0".to_string()),
        ("NO_UPDATE_NOTIFIER", "1".to_string()),
        ("npm_config_update_notifier", "false".to_string()),
    ]);
    let started = std::time::Instant::now();
    let (ok, output) = tauri::async_runtime::spawn_blocking(move || {
        let env: Vec<(&str, String)> = env.iter().map(|(k, v)| (*k, v.clone())).collect();
        crate::tools::run_captured(&exe, &args, &dir, &env, TIMEOUT)
    })
    .await
    .map_err(|e| e.to_string())?;
    Ok(RunResult { ok, output, millis: started.elapsed().as_millis() as u64 })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node() -> larafim_runtimes::node::InstalledNode {
        larafim_runtimes::node::InstalledNode { version: "22.1.0".into(), major: "22".into(), dir: PathBuf::from(r"C:\n\22") }
    }

    #[test]
    fn npm_runs_through_node_without_shell() {
        let (exe, args) = command_for("npm", &node(), Some("build")).unwrap();
        assert_eq!(exe, PathBuf::from(r"C:\n\22\node.exe"));
        assert!(args[0].ends_with("npm-cli.js"));
        assert_eq!(&args[1..], ["run", "build"]);
        let (_, args) = command_for("npm", &node(), None).unwrap();
        assert_eq!(&args[1..], ["install", "--no-fund", "--no-audit"]);
    }
}
