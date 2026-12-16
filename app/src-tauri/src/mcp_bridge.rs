//! Registro explícito de operações usadas pelo MCP no processo do aplicativo.

mod confirmations;
mod database;
mod env;
mod handoff;
mod laravel;
mod node_new;
mod projects;
mod runtime;
mod services;
mod settings;
mod tasks;
mod docker;
mod workers;

pub(crate) use confirmations::ConfirmationState;
pub(crate) use tasks::TaskState;

use std::{collections::BTreeMap, future::Future, pin::Pin, sync::{Arc, Mutex}};

use larafim_mcp::{Feature, NoArgs, ToolError, ToolResult, ToolSpec, schemars::JsonSchema};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Map, Value};
use tauri::{AppHandle, Emitter, Manager};

type Call = Pin<Box<dyn Future<Output = ToolResult> + Send>>;
type Handler = Box<dyn Fn(AppHandle, Map<String, Value>) -> Call + Send + Sync>;

struct Tool {
    specification: ToolSpec,
    invoke: Handler,
}

fn localize(feature: &mut Feature) {
    feature.title = larafim_core::i18n::tr(&feature.title);
    feature.description = larafim_core::i18n::tr(&feature.description);
}

#[derive(Default)]
struct Tools(BTreeMap<&'static str, Tool>);

impl Tools {
    fn add<A, F, Fut>(&mut self, name: &'static str, title: &str, description: &str, read_only: bool, run: F)
    where
        A: DeserializeOwned + JsonSchema + Send + 'static,
        F: Fn(AppHandle, A) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = ToolResult> + Send + 'static,
    {
        let specification = ToolSpec::new::<A>(name, title, description, read_only);
        let run = Arc::new(run);
        let invoke = Box::new(move |app, args| {
            let run = Arc::clone(&run);
            Box::pin(async move {
                let args = serde_json::from_value(Value::Object(args))
                    .map_err(|error| ToolError::new("invalid_input", error.to_string()))?;
                run(app, args).await
            }) as Call
        });
        assert!(self.0.insert(name, Tool { specification, invoke }).is_none(), "ferramenta MCP duplicada: {name}");
    }

    fn specifications(&self) -> impl Iterator<Item = &ToolSpec> {
        self.0.values().map(|tool| &tool.specification)
    }
}

fn output(value: impl Serialize) -> ToolResult {
    serde_json::to_value(value).map_err(|error| ToolError::new("error", error.to_string()))
}

pub(crate) struct Bridge(Arc<Tools>);

impl Bridge {
    pub(crate) fn new() -> Self {
        let mut tools = Tools::default();
        projects::register(&mut tools);
        database::register(&mut tools);
        env::register(&mut tools);
        handoff::register(&mut tools);
        laravel::register(&mut tools);
        node_new::register(&mut tools);
        runtime::register(&mut tools);
        services::register(&mut tools);
        settings::register(&mut tools);
        tasks::register(&mut tools);
        workers::register(&mut tools);
        docker::register(&mut tools);
        Self(Arc::new(tools))
    }

    pub(crate) fn features(&self) -> Vec<Feature> {
        self.0.specifications().map(|spec| {
            let mut feature = spec.feature.clone();
            localize(&mut feature);
            feature
        }).collect()
    }
}

/// Estado do canal local, para Configurações › MCP e o rodapé da janela.
#[derive(Default)]
pub(crate) struct McpRuntime(Mutex<Runtime>);

#[derive(Default)]
struct Runtime {
    server: Option<tauri::async_runtime::JoinHandle<()>>,
    error: Option<String>,
    active_calls: usize,
    /// Segundos desde 1970 da última chamada de ferramenta.
    last_call: Option<u64>,
}

#[derive(Clone, Serialize)]
pub(crate) struct McpStatus {
    enabled: bool,
    listening: bool,
    active_calls: usize,
    running_tasks: usize,
    last_call: Option<u64>,
    error: Option<String>,
}

fn with_runtime<T>(app: &AppHandle, change: impl FnOnce(&mut Runtime) -> T) -> T {
    let state = app.state::<McpRuntime>();
    let mut runtime = state.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    change(&mut runtime)
}

fn enabled(app: &AppHandle) -> bool {
    app.state::<crate::AppState>().config.lock().is_ok_and(|config| config.mcp_enabled)
}

fn status(app: &AppHandle) -> McpStatus {
    let enabled = enabled(app);
    let running_tasks = tasks::running_ids(app).map(|ids| ids.len()).unwrap_or(0);
    with_runtime(app, |runtime| McpStatus {
        enabled,
        listening: runtime.server.is_some(),
        active_calls: runtime.active_calls,
        running_tasks,
        last_call: runtime.last_call,
        error: runtime.error.clone(),
    })
}

pub(super) fn emit_status(app: &AppHandle) {
    let _ = app.emit("mcp:status", status(app));
}

/// Conta a chamada enquanto ela roda, para o rodapé mostrar atividade.
struct CallGuard(AppHandle);

impl CallGuard {
    fn new(app: &AppHandle) -> Self {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_secs())
            .ok();
        with_runtime(app, |runtime| {
            runtime.active_calls += 1;
            runtime.last_call = now;
        });
        emit_status(app);
        Self(app.clone())
    }
}

impl Drop for CallGuard {
    fn drop(&mut self) {
        with_runtime(&self.0, |runtime| runtime.active_calls = runtime.active_calls.saturating_sub(1));
        emit_status(&self.0);
    }
}

/// Ao iniciar o app, abre o canal só se a pessoa ligou o MCP.
pub(crate) fn start(app: &AppHandle) {
    if enabled(app) {
        open_channel(app);
    }
}

fn open_channel(app: &AppHandle) {
    let root = app.state::<crate::AppState>().paths.root().to_owned();
    let tools = Arc::clone(&app.state::<Bridge>().0);
    let handler_app = app.clone();
    let task_app = app.clone();
    let server = tauri::async_runtime::spawn(async move {
        let result = larafim_mcp::pipe::serve(&root, move |request| {
            let tools = Arc::clone(&tools);
            let app = handler_app.clone();
            async move {
                match request {
                    larafim_mcp::pipe::Request::List => output(tools.specifications().map(|spec| {
                        let mut spec = spec.clone();
                        localize(&mut spec.feature);
                        spec
                    }).collect::<Vec<_>>()),
                    larafim_mcp::pipe::Request::Call { name, args } => match tools.0.get(name.as_str()) {
                        Some(tool) => {
                            let _guard = CallGuard::new(&app);
                            (tool.invoke)(app.clone(), args).await
                        }
                        None => Err(ToolError::new("unknown_tool", "Ferramenta MCP desconhecida.")),
                    },
                }
            }
        }).await;
        if let Err(error) = result {
            tracing::warn!("canal do MCP indisponível: {error}");
            with_runtime(&task_app, |runtime| {
                runtime.server = None;
                runtime.error = Some(larafim_core::t!("Não foi possível abrir o canal do MCP: {e}", e = error.to_string()));
            });
            emit_status(&task_app);
        }
    });
    with_runtime(app, |runtime| {
        if let Some(old) = runtime.server.replace(server) {
            old.abort();
        }
        runtime.error = None;
    });
}

fn close_channel(app: &AppHandle) {
    let server = with_runtime(app, |runtime| {
        runtime.error = None;
        runtime.server.take()
    });
    if let Some(server) = server {
        server.abort();
    }
    // Prévias pendentes deixam de valer: ao religar, a IA gera outras.
    confirmations::clear(app);
}

#[tauri::command]
pub(crate) fn mcp_status(app: AppHandle) -> McpStatus {
    status(&app)
}

/// Liga ou desliga o canal e grava a escolha. Só a interface chama: o MCP
/// não tem ferramenta para isso.
#[tauri::command]
pub(crate) fn mcp_set_enabled(app: AppHandle, enabled: bool) -> Result<McpStatus, String> {
    let state = app.state::<crate::AppState>();
    let mut current = state.config.lock().map_err(|e| e.to_string())?;
    if current.mcp_enabled != enabled {
        let mut next = current.clone();
        next.mcp_enabled = enabled;
        let (previous, config) = crate::commands::persist_config(&state, &mut current, next)?;
        drop(current);
        crate::commands::notify_config(&app, &previous, &config);
    } else {
        drop(current);
    }
    if enabled {
        if with_runtime(&app, |runtime| runtime.server.is_none()) {
            open_channel(&app);
        }
    } else {
        close_channel(&app);
    }
    tracing::info!(enabled, "canal do MCP alterado");
    let status = status(&app);
    let _ = app.emit("mcp:status", &status);
    Ok(status)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Monta o catálogo inteiro como o app faz ao abrir: um schema inválido
    // entra em pânico aqui, e não na mão da pessoa.
    #[test]
    fn catalogo_completo_tem_schemas_validos() {
        let bridge = Bridge::new();
        let specs: Vec<_> = bridge.0.specifications().collect();
        assert!(specs.len() > 50, "catálogo incompleto: {}", specs.len());
        for spec in specs {
            let value = serde_json::to_value(spec).unwrap();
            assert_eq!(value["input_schema"]["type"], "object", "{}", spec.feature.name);
        }
    }
}
