use std::{path::PathBuf, sync::Mutex};

use larafim_mcp::schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};
use tauri::{AppHandle, EventId, Listener};
use tokio::sync::oneshot;

use super::{ToolError, ToolResult, Tools};

#[derive(Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "larafim_mcp::schemars")]
struct Create {
    name: String,
    root: PathBuf,
    /// Linguagem do projeto. Sem ela, PHP.
    #[serde(default)]
    stack: crate::tools::Stack,
    /// Versão do PHP; obrigatória e só aceita em projetos PHP.
    php: Option<String>,
    /// Starter kit de `laravel_kits`; obrigatório e só aceito em projetos PHP.
    kit: Option<String>,
    /// PHP: `sqlite` ou `mariadb`. Go e Rust: `postgres` (cria o banco e roda as migrations) ou `none`.
    database: Database,
    #[serde(default)]
    teams: bool,
    #[serde(default)]
    git: bool,
    #[serde(default)]
    pest: bool,
    #[serde(default)]
    boost: bool,
}

#[derive(Clone, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(crate = "larafim_mcp::schemars")]
enum Database {
    Sqlite,
    Mariadb,
    Postgres,
    None,
}

impl Create {
    fn path(&self) -> PathBuf {
        self.root.join(self.name.trim().to_ascii_lowercase())
    }
}

struct Subscription(AppHandle, EventId);

impl Drop for Subscription {
    fn drop(&mut self) {
        self.0.unlisten(self.1);
    }
}

fn target(args: &Create) -> String {
    let root = args.root.canonicalize().unwrap_or_else(|_| args.root.clone());
    crate::tools::laravel_key(&root.join(args.name.trim().to_ascii_lowercase()))
}

fn cancel(app: AppHandle, args: &Create) -> Result<(), ToolError> {
    crate::tools::laravel_cancel(app, crate::tools::laravel_key(&args.path()))
        .map_err(|error| ToolError::new("not_running", error))
}

async fn create(app: AppHandle, args: Create) -> ToolResult {
    if !args.root.is_absolute() || !args.root.is_dir() {
        return Err(ToolError::new("invalid_input", "Informe o caminho absoluto de uma pasta existente."));
    }
    let key = crate::tools::laravel_key(&args.path());
    let (send, recv) = oneshot::channel();
    let send = Mutex::new(Some(send));
    let event = app.listen("laravel:created", move |event| {
        let Ok(mut data) = serde_json::from_str::<Value>(event.payload()) else { return };
        if data["key"] != key {
            return;
        }
        let Some(send) = send.lock().ok().and_then(|mut send| send.take()) else { return };
        if let Some(object) = data.as_object_mut() {
            object.remove("key");
        }
        let _ = send.send(data);
    });
    let _subscription = Subscription(app.clone(), event);
    let path = args.path();
    let input = crate::tools::NewLaravel {
        name: args.name, root: args.root, stack: args.stack, php: args.php, kit: args.kit, teams: args.teams,
        database: match args.database { Database::Sqlite => "sqlite", Database::Mariadb => "mariadb", Database::Postgres => "postgres", Database::None => "none" }.into(),
        extras: crate::tools::Extras { git: args.git, pest: args.pest, boost: args.boost },
    };
    crate::tools::laravel_create(app.clone(), input).await
        .map_err(|error| ToolError::new("laravel_start_failed", error))?;
    let data = recv.await.map_err(|_| ToolError::new("error", "Resultado da criação indisponível."))?;
    if data["ok"] == true && data["cancelled"] != true {
        return Ok(data);
    }
    let registered = tauri::Manager::state::<crate::AppState>(&app).projects.lock()
        .is_ok_and(|projects| projects.find(&path).is_some());
    let cancelled = data["cancelled"] == true;
    let fallback = if cancelled { larafim_core::t!("As etapas restantes da criação foram interrompidas.") }
        else { larafim_core::t!("A criação do projeto falhou.") };
    let error = data["error"].as_str().unwrap_or(&fallback);
    Err(ToolError::new(if cancelled { "cancelled" } else { "laravel_create_failed" }, json!({
        "message": error, "folder_exists": path.exists(), "registered": registered,
    }).to_string()))
}

pub(super) fn register(tools: &mut Tools) {
    tools.add_cancellable_task(
        "laravel_create", "Criar projeto Laravel",
        "Cria um projeto Laravel em PHP, Go ou Rust com o mesmo instalador da interface e retorna uma tarefa acompanhável.",
        target, cancel, create,
    );
}
