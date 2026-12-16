//! Docker Compose do projeto pelo MCP: ver os serviços, subir e parar.
//! Sem `down` nem volumes: remover fica com a pessoa, no painel.

use std::path::PathBuf;

use larafim_mcp::schemars::JsonSchema;
use serde::Deserialize;
use serde_json::json;
use tauri::AppHandle;

use super::{ToolError, ToolResult, Tools, output, projects::registered_path};

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "larafim_mcp::schemars")]
struct Status {
    project_id: PathBuf,
    /// Arquivo do Compose (um dos listados em `files`). Sem ele, o salvo ou o padrão.
    #[serde(default)]
    file: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "larafim_mcp::schemars")]
struct Run {
    project_id: PathBuf,
    /// Serviços. Sem eles, os escolhidos no projeto (ou todos).
    #[serde(default)]
    services: Option<Vec<String>>,
    #[serde(default)]
    file: Option<String>,
}

fn error(message: String) -> ToolError {
    ToolError::new("docker_failed", message)
}

async fn docker_status(app: AppHandle, args: Status) -> ToolResult {
    let path = registered_path(&app, &args.project_id)?;
    output(crate::docker::docker_info(app, path, args.file).await.map_err(error)?)
}

async fn run(app: AppHandle, args: Run, action: &str) -> ToolResult {
    let path = registered_path(&app, &args.project_id)?;
    let view = crate::tools::view_of(&app, &path).map_err(error)?;
    let saved = view.docker.clone();
    let file = args
        .file
        .or_else(|| saved.as_ref().map(|d| d.file.clone()))
        .or_else(|| larafim_core::docker::compose_files(&path).into_iter().next())
        .ok_or_else(|| ToolError::new("not_found", "O projeto não tem arquivo do Compose."))?;
    let services = args.services.unwrap_or_else(|| saved.map(|d| d.services).unwrap_or_default());
    let started = std::time::Instant::now();
    crate::docker::run_and_wait(&app, &path, action, &file, &services).await.map_err(error)?;
    Ok(json!({ "file": file, "services": services, "millis": started.elapsed().as_millis() as u64 }))
}

async fn docker_up(app: AppHandle, args: Run) -> ToolResult {
    run(app, args, "up").await
}

async fn docker_stop(app: AppHandle, args: Run) -> ToolResult {
    run(app, args, "stop").await
}

fn target(args: &Run) -> String {
    format!("docker:{}", args.project_id.display().to_string().replace('/', "\\").to_lowercase())
}

pub(super) fn register(tools: &mut Tools) {
    tools.add(
        "docker_status",
        "Consultar Docker do projeto",
        "Lista os arquivos do Compose, os serviços com portas e situação, portas ocupadas e o modo do projeto.",
        true,
        docker_status,
    );
    tools.add_task("docker_up", "Subir serviços do Docker", "Sobe os serviços do Compose do projeto (docker compose up -d --wait) e espera ficarem prontos.", target, docker_up);
    tools.add_task("docker_stop", "Parar serviços do Docker", "Para os serviços do Compose do projeto, sem remover contêineres nem volumes.", target, docker_stop);
}
