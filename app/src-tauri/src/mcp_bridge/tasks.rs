use std::{collections::BTreeMap, future::Future, sync::Mutex};

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use tauri::{AppHandle, EventId, Listener, Manager};
use tokio::sync::oneshot;

use super::{NoArgs, ToolError, ToolResult, Tools};
use larafim_mcp::schemars::JsonSchema;

const MAX_TASKS: usize = 128;

type Cancel = Box<dyn Fn() -> Result<(), ToolError> + Send>;

struct Task {
    operation: &'static str,
    target: String,
    result: Option<ToolResult>,
    cancel: Option<Cancel>,
    cancel_requested: bool,
}

#[derive(Default)]
pub(crate) struct TaskState(Mutex<BTreeMap<String, Task>>);

pub(super) fn running_ids(app: &AppHandle) -> Result<Vec<String>, ToolError> {
    let state = app.state::<TaskState>();
    let tasks = state.0.lock().map_err(|_| unavailable())?;
    Ok(tasks.iter().filter(|(_, task)| task.result.is_none()).map(|(id, _)| id.clone()).collect())
}

struct Subscription(AppHandle, EventId);

impl Drop for Subscription {
    fn drop(&mut self) {
        self.0.unlisten(self.1);
    }
}

pub(super) async fn wait_for_event<T>(
    app: &AppHandle, event: &'static str, matches: impl Fn(&T) -> bool + Send + 'static,
    start: impl Future<Output = Result<(), ToolError>>,
) -> Result<T, ToolError>
where
    T: DeserializeOwned + Send + 'static,
{
    let (send, receive) = oneshot::channel();
    let send = Mutex::new(Some(send));
    let event = app.listen(event, move |event| {
        let Ok(data) = serde_json::from_str::<T>(event.payload()) else { return };
        if matches(&data)
            && let Some(send) = send.lock().ok().and_then(|mut send| send.take())
        {
            let _ = send.send(data);
        }
    });
    let _subscription = Subscription(app.clone(), event);
    start.await?;
    receive.await.map_err(|_| unavailable())
}

fn unavailable() -> ToolError {
    ToolError::new("error", "Estado das tarefas indisponível.")
}

fn not_found() -> ToolError {
    ToolError::new("not_found", "Tarefa não encontrada. O Larafim pode ter reiniciado.")
}

impl Tools {
    pub(super) fn add_task<A, F, Fut>(
        &mut self, name: &'static str, title: &str, description: &str, target: fn(&A) -> String, run: F,
    )
    where
        A: DeserializeOwned + JsonSchema + Send + 'static,
        F: Fn(AppHandle, A) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = ToolResult> + Send + 'static,
    {
        self.add(name, title, description, false, move |app, args| {
            let target = target(&args);
            let job = run(app.clone(), args);
            async move { start(app, name, target, None, job) }
        });
    }

    pub(super) fn add_cancellable_task<A, F, Fut>(
        &mut self, name: &'static str, title: &str, description: &str, target: fn(&A) -> String,
        cancel: fn(AppHandle, &A) -> Result<(), ToolError>, run: F,
    )
    where
        A: Clone + DeserializeOwned + JsonSchema + Send + 'static,
        F: Fn(AppHandle, A) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = ToolResult> + Send + 'static,
    {
        self.add(name, title, description, false, move |app, args| {
            let target = target(&args);
            let cancel_app = app.clone();
            let cancel_args = args.clone();
            let cancel: Cancel = Box::new(move || cancel(cancel_app.clone(), &cancel_args));
            let job = run(app.clone(), args);
            async move { start(app, name, target, Some(cancel), job) }
        });
    }
}

fn start(
    app: AppHandle, operation: &'static str, target: String, cancel: Option<Cancel>,
    job: impl Future<Output = ToolResult> + Send + 'static,
) -> ToolResult {
    let state = app.state::<TaskState>();
    let mut tasks = state.0.lock().map_err(|_| unavailable())?;
    if let Some((id, _)) = tasks.iter().find(|(_, task)| task.target == target && task.result.is_none()) {
        return Err(ToolError::new("busy", format!("O alvo já tem uma tarefa em andamento: {id}.")));
    }
    if tasks.len() >= MAX_TASKS {
        let Some(done) = tasks.iter().find(|(_, task)| task.result.is_some()).map(|(id, _)| id.clone()) else {
            return Err(ToolError::new("busy", "O limite de tarefas em andamento foi alcançado."));
        };
        tasks.remove(&done);
    }
    let mut id = [0; 18];
    getrandom::fill(&mut id).map_err(|_| unavailable())?;
    let id = URL_SAFE_NO_PAD.encode(id);
    tasks.insert(id.clone(), Task { operation, target, result: None, cancel, cancel_requested: false });
    drop(tasks);

    let task_id = id.clone();
    let job = tauri::async_runtime::spawn(job);
    super::emit_status(&app);
    tauri::async_runtime::spawn(async move {
        let result = job.await.unwrap_or_else(|_| Err(unavailable()));
        let state = app.state::<TaskState>();
        if let Ok(mut tasks) = state.0.lock()
            && let Some(task) = tasks.get_mut(&task_id)
        {
            task.cancel = None;
            task.result = Some(result);
        }
        super::emit_status(&app);
    });
    Ok(json!({ "task_id": id, "status": "running" }))
}

#[derive(serde::Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "larafim_mcp::schemars")]
struct TaskId {
    task_id: String,
}

fn record(id: &str, task: &Task) -> Value {
    let mut record = json!({
        "task_id": id, "operation": task.operation, "cancel_supported": task.cancel.is_some(),
    });
    match &task.result {
        None => record["status"] = if task.cancel_requested { "cancelling" } else { "running" }.into(),
        Some(Ok(result)) => {
            record["status"] = "succeeded".into();
            record["result"] = result.clone();
        }
        Some(Err(error)) => {
            record["status"] = if error.code == "cancelled" { "cancelled" } else { "failed" }.into();
            record["error"] = json!(error);
        }
    }
    record
}

async fn task_get(app: AppHandle, args: TaskId) -> ToolResult {
    let state = app.state::<TaskState>();
    let tasks = state.0.lock().map_err(|_| unavailable())?;
    let task = tasks.get(&args.task_id).ok_or_else(not_found)?;
    let mut result = record(&args.task_id, task);
    let target = (task.result.is_none() && task.operation == "laravel_create").then(|| task.target.clone());
    drop(tasks);
    if let Some(target) = target && let Some(progress) = crate::tools::laravel_task_progress(&app, &target) {
        result["progress"] = progress;
    }
    Ok(result)
}

async fn task_list(app: AppHandle, _: NoArgs) -> ToolResult {
    let state = app.state::<TaskState>();
    let tasks = state.0.lock().map_err(|_| unavailable())?;
    Ok(json!({ "tasks": tasks.iter().map(|(id, task)| record(id, task)).collect::<Vec<_>>() }))
}

async fn task_cancel(app: AppHandle, args: TaskId) -> ToolResult {
    let state = app.state::<TaskState>();
    let mut tasks = state.0.lock().map_err(|_| unavailable())?;
    let task = tasks.get_mut(&args.task_id).ok_or_else(not_found)?;
    if task.result.is_none() && !task.cancel_requested {
        let cancel = task.cancel.as_ref().ok_or_else(|| ToolError::new("not_supported", "Esta tarefa não oferece cancelamento."))?;
        cancel()?;
        task.cancel_requested = true;
    }
    Ok(record(&args.task_id, task))
}

pub(super) fn register(tools: &mut Tools) {
    tools.add("task_get", "Consultar tarefa", "Consulta o estado e o resultado de uma tarefa do MCP.", true, task_get);
    tools.add("task_list", "Listar tarefas", "Lista as tarefas conhecidas desta sessão do Larafim.", true, task_list);
    tools.add("task_cancel", "Cancelar tarefa", "Pede o cancelamento de uma tarefa que oferece essa opção.", false, task_cancel);
}
