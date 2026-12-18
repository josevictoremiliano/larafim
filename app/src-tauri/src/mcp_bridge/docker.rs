//! Docker Compose do projeto pelo MCP: ver os serviços, subir e parar.
//! `down`, logs e a configuração só com o Acesso completo; volumes, nunca.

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

async fn docker_down(app: AppHandle, args: Run) -> ToolResult {
    super::require_full_access(&app)?;
    run(app, args, "down").await
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "larafim_mcp::schemars")]
struct Logs {
    project_id: PathBuf,
    service: String,
    /// Arquivo do Compose. Sem ele, o salvo ou o padrão.
    #[serde(default)]
    file: Option<String>,
}

async fn docker_logs(app: AppHandle, args: Logs) -> ToolResult {
    super::require_full_access(&app)?;
    let path = registered_path(&app, &args.project_id)?;
    let file = compose_file(&app, &path, args.file)?;
    let result = crate::docker::docker_logs(app, path, file, args.service).await.map_err(error)?;
    if !result.ok {
        return Err(error(super::tail(&result.output).into()));
    }
    Ok(json!({ "output": super::tail(&result.output) }))
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "larafim_mcp::schemars")]
struct Project {
    project_id: PathBuf,
}

async fn docker_cancel(app: AppHandle, args: Project) -> ToolResult {
    let path = registered_path(&app, &args.project_id)?;
    crate::docker::docker_cancel(app, path);
    output(())
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
#[schemars(crate = "larafim_mcp::schemars")]
enum Mode {
    /// Só pelos botões.
    Manual,
    /// Os serviços sobem junto com o projeto; o Node roda no Larafim.
    Infra,
    /// Tudo no Docker: o domínio aponta para `web_port`.
    Full,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "larafim_mcp::schemars")]
struct Configure {
    project_id: PathBuf,
    mode: Mode,
    #[serde(default)]
    file: Option<String>,
    /// Serviços que sobem. Sem eles, todos.
    #[serde(default)]
    services: Vec<String>,
    /// Porta publicada do serviço web (modo `full`).
    #[serde(default)]
    web_port: Option<u16>,
}

async fn docker_configure(app: AppHandle, args: Configure) -> ToolResult {
    super::require_full_access(&app)?;
    let path = registered_path(&app, &args.project_id)?;
    let config = larafim_core::docker::DockerConfig {
        file: compose_file(&app, &path, args.file)?,
        services: args.services,
        mode: match args.mode { Mode::Manual => "manual", Mode::Infra => "infra", Mode::Full => "full" }.into(),
        web_port: args.web_port,
    };
    config.validate().map_err(|e| ToolError::new("invalid_input", e))?;
    crate::docker::docker_save(app, path, Some(config.clone())).await.map_err(error)?;
    output(config)
}

/// Arquivo pedido, o salvo no projeto ou o padrão; sempre um dos que existem na raiz.
fn compose_file(app: &AppHandle, path: &std::path::Path, asked: Option<String>) -> Result<String, ToolError> {
    let files = larafim_core::docker::compose_files(path);
    let saved = crate::tools::view_of(app, path).map_err(error)?.docker.map(|d| d.file);
    let file = asked.or(saved).or_else(|| files.first().cloned())
        .ok_or_else(|| ToolError::new("not_found", "O projeto não tem arquivo do Compose."))?;
    if !files.contains(&file) {
        return Err(ToolError::new("invalid_input", "Arquivo do Compose não encontrado no projeto."));
    }
    Ok(file)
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
    tools.add_task("docker_down", "Remover contêineres do Docker", "Para e remove os contêineres do Compose do projeto (docker compose down). Os volumes ficam. Precisa do Acesso completo.", target, docker_down);
    tools.add("docker_cancel", "Interromper comando do Docker", "Interrompe o comando do Docker em andamento no projeto.", false, docker_cancel);
    tools.add("docker_logs", "Ler log do Docker", "Lê as últimas linhas do log de um serviço do Compose. Precisa do Acesso completo.", true, docker_logs);
    tools.add("docker_configure", "Configurar Docker do projeto", "Define arquivo, serviços e modo do Docker do projeto. Precisa do Acesso completo.", false, docker_configure);
}
