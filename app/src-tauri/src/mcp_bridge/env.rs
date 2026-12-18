use std::path::PathBuf;

use larafim_core::{envfile, t};
use larafim_mcp::schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tauri::AppHandle;

use super::{ToolError, ToolResult, Tools, confirmations, projects::registered_path};

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "larafim_mcp::schemars")]
struct PreviewArgs {
    project_id: PathBuf,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "larafim_mcp::schemars")]
struct UndoArgs {
    project_id: PathBuf,
    /// Token da prévia. Só pode faltar com o Acesso completo ligado.
    #[serde(default)]
    confirmation_token: String,
}

fn snapshot(current: &[u8], backup: &[u8]) -> Value {
    json!([
        Sha256::digest(current).to_vec(),
        Sha256::digest(backup).to_vec()
    ])
}

fn io_error(error: impl ToString) -> ToolError {
    ToolError::new("io_error", error.to_string())
}

async fn preview(app: AppHandle, args: PreviewArgs) -> ToolResult {
    let path = registered_path(&app, &args.project_id)?;
    let guard = crate::project_env::lock(&path).await.map_err(io_error)?;
    let backup = envfile::read_backup(guard.path())
        .map_err(io_error)?
        .ok_or_else(|| ToolError::new("not_found", t!("não há cópia do .env para restaurar")))?;
    let current = envfile::read_project(guard.path()).map_err(io_error)?;
    confirmations::preview(
        &app,
        "project_env_undo",
        &path.to_string_lossy(),
        &snapshot(current.as_bytes(), &backup),
        json!({ "replaces": ".env", "backup": envfile::BACKUP_NAME, "removes_backup_after_restore": true }),
    )
}

async fn undo(app: AppHandle, args: UndoArgs) -> ToolResult {
    let path = registered_path(&app, &args.project_id)?;
    let guard = crate::project_env::lock(&path).await.map_err(io_error)?;
    let mut confirmation_error = None;
    let applied = envfile::undo_if_matches(guard.path(), |current, backup| {
        confirmation_error = confirmations::consume(
            &app,
            &args.confirmation_token,
            "project_env_undo",
            &path.to_string_lossy(),
            &snapshot(current, backup),
        )
        .err();
        confirmation_error.is_none()
    })
    .map_err(io_error)?;
    if let Some(error) = confirmation_error {
        return Err(error);
    }
    if applied {
        crate::tools::env_changed(&app, guard.path());
    }
    Ok(json!({ "restored": applied }))
}

pub(super) fn register(tools: &mut Tools) {
    tools.add(
        "project_env_undo_preview",
        "Revisar restauração do .env",
        "Mostra o efeito de restaurar a cópia do .env, sem expor os valores.",
        true,
        preview,
    );
    tools.add(
        "project_env_undo",
        "Restaurar o .env original",
        "Restaura a cópia após confirmar a prévia.",
        false,
        undo,
    );
}
