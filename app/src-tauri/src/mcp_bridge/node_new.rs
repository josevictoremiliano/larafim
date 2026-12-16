//! `node_create`: o mesmo "Novo projeto Node" da interface, como tarefa.

use std::{path::PathBuf, sync::Mutex};

use larafim_mcp::schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};
use tauri::{AppHandle, EventId, Listener};
use tokio::sync::oneshot;

use super::{NoArgs, ToolError, ToolResult, Tools, output};

#[derive(Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "larafim_mcp::schemars")]
struct Create {
    name: String,
    root: PathBuf,
    /// Id de `node_templates` ("vite-react", "next", "nestjs"…).
    template: String,
    /// "npm", "pnpm", "yarn" ou "bun".
    #[serde(default = "npm")]
    manager: String,
    #[serde(default = "yes")]
    typescript: bool,
    #[serde(default)]
    git: bool,
}

fn npm() -> String {
    "npm".into()
}

fn yes() -> bool {
    true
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
    crate::node_create::node_key(&root.join(args.name.trim().to_ascii_lowercase()))
}

fn cancel(app: AppHandle, args: &Create) -> Result<(), ToolError> {
    crate::node_create::node_create_cancel(app, crate::node_create::node_key(&args.path()))
        .map_err(|error| ToolError::new("not_running", error))
}

async fn templates(app: AppHandle, _: NoArgs) -> ToolResult {
    output(crate::node_create::node_create_info(app).await.map_err(|e| ToolError::new("error", e))?)
}

async fn create(app: AppHandle, args: Create) -> ToolResult {
    if !args.root.is_absolute() || !args.root.is_dir() {
        return Err(ToolError::new("invalid_input", "Informe o caminho absoluto de uma pasta existente."));
    }
    let key = crate::node_create::node_key(&args.path());
    let (send, recv) = oneshot::channel();
    let send = Mutex::new(Some(send));
    let event = app.listen("node:created", move |event| {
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
    let input = crate::node_create::NewNode {
        name: args.name, root: args.root, template: args.template, manager: args.manager,
        typescript: args.typescript, git: args.git,
    };
    crate::node_create::node_create(app.clone(), input).await
        .map_err(|error| ToolError::new("node_start_failed", error))?;
    let data = recv.await.map_err(|_| ToolError::new("error", "Resultado da criação indisponível."))?;
    if data["ok"] == true && data["cancelled"] != true {
        return Ok(data);
    }
    let registered = tauri::Manager::state::<crate::AppState>(&app).projects.lock()
        .is_ok_and(|projects| projects.find(&path).is_some());
    let cancelled = data["cancelled"] == true;
    let fallback = if cancelled { larafim_core::t!("A criação foi interrompida.") }
        else { larafim_core::t!("A criação do projeto falhou.") };
    let error = data["error"].as_str().unwrap_or(&fallback);
    Err(ToolError::new(if cancelled { "cancelled" } else { "node_create_failed" }, json!({
        "message": error, "folder_exists": path.exists(), "registered": registered,
    }).to_string()))
}

pub(super) fn register(tools: &mut Tools) {
    tools.add(
        "node_templates", "Modelos de projeto Node",
        "Lista os modelos do Novo projeto Node (front-end e back-end), os gerenciadores de pacotes encontrados e o Node mais novo instalado.",
        true, templates,
    );
    tools.add_cancellable_task(
        "node_create", "Criar projeto Node",
        "Cria um projeto Node (Vite, Next.js, SvelteKit, Astro, Express, Fastify, Hono, NestJS) com o mesmo instalador da interface e retorna uma tarefa acompanhável.",
        target, cancel, create,
    );
}
