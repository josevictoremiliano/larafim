use std::path::PathBuf;

use larafim_mcp::schemars::JsonSchema;
use serde::Deserialize;
use serde_json::json;
use tauri::{AppHandle, Manager};

use super::{ToolError, ToolResult, Tools, output, projects::registered_path};

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "larafim_mcp::schemars")]
struct Project {
    project_id: PathBuf,
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(crate = "larafim_mcp::schemars")]
enum Worker {
    Queue,
    Schedule,
    Reverb,
}

impl Worker {
    fn name(&self) -> &'static str {
        match self {
            Self::Queue => "queue",
            Self::Schedule => "schedule",
            Self::Reverb => "reverb",
        }
    }
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "larafim_mcp::schemars")]
struct WorkerArgs {
    project_id: PathBuf,
    worker: Worker,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "larafim_mcp::schemars")]
struct WorkerChange {
    project_id: PathBuf,
    worker: Worker,
    enabled: bool,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "larafim_mcp::schemars")]
struct QueueArgs {
    project_id: PathBuf,
    queues: Vec<String>,
}

fn error(message: String) -> ToolError {
    ToolError::new("error", message)
}

async fn worker_get(app: AppHandle, args: WorkerArgs) -> ToolResult {
    let path = registered_path(&app, &args.project_id)?;
    let worker = args.worker.name();
    let enabled = app.state::<crate::AppState>().projects.lock().map_err(|e| error(e.to_string()))?
        .find(&path).is_some_and(|p| p.workers.iter().any(|item| item == worker));
    let status = crate::tools::process_info(app, crate::tools::worker_key(&path, worker));
    // A saída do processo pode conter variáveis e credenciais definidas pelo projeto.
    let status = output(status)?;
    Ok(json!({ "enabled": enabled, "status": status["status"] }))
}

async fn worker_set(app: AppHandle, args: WorkerChange) -> ToolResult {
    let path = registered_path(&app, &args.project_id)?;
    if matches!(args.worker, Worker::Reverb) && args.enabled {
        return Err(ToolError::new("needs_user", "Ative o Reverb pela prévia de .env do Larafim."));
    }
    crate::tools::worker_set(app, path, args.worker.name().into(), args.enabled).await.map_err(error)?;
    output(())
}

async fn worker_restart(app: AppHandle, args: WorkerArgs) -> ToolResult {
    let path = registered_path(&app, &args.project_id)?;
    crate::tools::worker_restart(app, path, args.worker.name().into()).await.map_err(error)?;
    output(())
}

async fn queues_get(app: AppHandle, args: Project) -> ToolResult {
    let path = registered_path(&app, &args.project_id)?;
    let state = app.state::<crate::AppState>();
    let projects = state.projects.lock().map_err(|e| error(e.to_string()))?;
    let config = projects.find(&path).ok_or_else(|| ToolError::new("not_found", "Projeto não cadastrado."))?;
    Ok(json!({ "queues": config.queues }))
}

/// Laravel Go/Rust não tem Composer, Predis nem filas geridas pelo Larafim.
fn php_only(path: &std::path::Path) -> Result<(), ToolError> {
    if larafim_core::projects::compiled_kind(path).is_some() {
        return Err(ToolError::new("not_supported", larafim_core::t!("esta operação só vale para projetos Laravel em PHP")));
    }
    Ok(())
}

async fn queues_discover(app: AppHandle, args: Project) -> ToolResult {
    let path = registered_path(&app, &args.project_id)?;
    php_only(&path)?;
    Ok(json!({ "queues": crate::tools::queues_discover(app, path).await.map_err(error)? }))
}

async fn queues_set(app: AppHandle, args: QueueArgs) -> ToolResult {
    let path = registered_path(&app, &args.project_id)?;
    php_only(&path)?;
    if args.queues.iter().any(|name| name.contains(',')) {
        return Err(ToolError::new("invalid_input", "Informe cada nome de fila em um item separado."));
    }
    Ok(json!({ "queues": crate::tools::queues_set(app, path, args.queues.join(",")).await.map_err(error)? }))
}

async fn dev_status(app: AppHandle, args: Project) -> ToolResult {
    let path = registered_path(&app, &args.project_id)?;
    let dev = output(crate::server::dev_info(app, path))?;
    Ok(json!({ "status": dev["status"] }))
}

async fn dev_restart(app: AppHandle, args: Project) -> ToolResult {
    let path = registered_path(&app, &args.project_id)?;
    crate::server::restart_dev(app, path).await.map_err(|e| ToolError::new(e.code, e.message))?;
    output(())
}

async fn reverb_status(app: AppHandle, args: Project) -> ToolResult {
    let path = registered_path(&app, &args.project_id)?;
    Ok(json!({ "installed": crate::tools::has_reverb(path) }))
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "larafim_mcp::schemars")]
struct ConfirmProject { project_id: PathBuf, confirmation_token: String }

fn composer_snapshot(path: &std::path::Path) -> Result<Vec<Option<Vec<u8>>>, ToolError> {
    ["composer.json", "composer.lock"].iter().map(|name| {
        let file = path.join(name);
        match std::fs::metadata(&file) {
            Ok(meta) if meta.len() <= 8 * 1024 * 1024 => std::fs::read(file).map(Some).map_err(|e| error(e.to_string())),
            Ok(_) => Err(ToolError::new("invalid_input", "Arquivo Composer excede o limite de 8 MB.")),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(error(e.to_string())),
        }
    }).collect()
}

async fn predis_preview(app: AppHandle, args: Project) -> ToolResult {
    let path = registered_path(&app, &args.project_id)?;
    php_only(&path)?;
    let guard = crate::project_env::lock(&path).await.map_err(error)?;
    let snapshot = composer_snapshot(guard.path())?;
    if snapshot[0].is_none() { return Err(ToolError::new("not_found", "composer.json não encontrado.")); }
    super::confirmations::preview(&app, "predis_install", &target(&path), &snapshot,
        json!({ "package": "predis/predis", "changes": ["composer.json", "composer.lock", "vendor"] }))
}

async fn predis_install(app: AppHandle, args: ConfirmProject) -> ToolResult {
    let path = registered_path(&app, &args.project_id)?;
    let guard = crate::project_env::lock(&path).await.map_err(error)?;
    let snapshot = composer_snapshot(guard.path())?;
    super::confirmations::consume(&app, &args.confirmation_token, "predis_install", &target(&path), &snapshot)?;
    crate::redis::project_install_predis_locked(app, &guard).await.map_err(|_| ToolError::new("command_failed", "A instalação falhou. Consulte o Larafim."))?;
    output(())
}

/// Itens da raiz que entram no programa de um projeto Laravel Go/Rust. As
/// dependências baixadas ficam de fora (`go.sum` e `Cargo.lock` as fixam).
fn compiled_sources(path: &std::path::Path) -> Result<Vec<String>, ToolError> {
    const SKIP: &[&str] = &["node_modules", "vendor", "target", "public", "storage", "tests", "package-lock.json"];
    let entries = std::fs::read_dir(path).map_err(|_| ToolError::new("error", "Não foi possível verificar a pasta do projeto."))?;
    let mut names: Vec<String> = entries
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| {
            let lower = n.to_lowercase();
            !SKIP.contains(&lower.as_str()) && !lower.ends_with(".exe") && !lower.ends_with(".exe~") && !lower.ends_with(".md")
                && (!lower.starts_with('.') || lower == ".env" || lower == ".cargo")
        })
        .collect();
    names.sort();
    Ok(names)
}

// A prévia fica vinculada ao conte?do, sem devolver arquivos ou credenciais ao cliente.
fn operation_snapshot(app: &AppHandle, path: &std::path::Path, seed: bool) -> Result<serde_json::Value, ToolError> {
    fn collect(root: &std::path::Path, relative: &std::path::Path, files: &mut Vec<(PathBuf, Option<Vec<u8>>)>, size: &mut u64) -> Result<(), ToolError> {
        let path = root.join(relative);
        let meta = match std::fs::symlink_metadata(&path) {
            Ok(meta) => meta,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => { files.push((relative.to_path_buf(), None)); return Ok(()); }
            Err(_) => return Err(ToolError::new("error", "Não foi possível verificar os arquivos do projeto.")),
        };
        if meta.file_type().is_symlink() { return Err(ToolError::new("invalid_input", "A prévia não aceita links nos arquivos verificados.")); }
        if meta.is_dir() {
            let mut entries = std::fs::read_dir(&path).map_err(|_| ToolError::new("error", "Não foi possível verificar a pasta do projeto."))?
                .map(|entry| entry.map(|e| e.file_name())).collect::<Result<Vec<_>, _>>()
                .map_err(|_| ToolError::new("error", "Não foi possível verificar a pasta do projeto."))?;
            entries.sort();
            files.push((relative.to_path_buf(), None));
            // `bootstrap/ssr` é gerado pelo build da interface.
            entries.retain(|name| !(relative == std::path::Path::new("bootstrap") && name == "ssr"));
            for entry in entries { collect(root, &relative.join(entry), files, size)?; }
        } else if meta.is_file() {
            *size = size.saturating_add(meta.len());
            if *size > 32 * 1024 * 1024 || files.len() >= 4096 { return Err(ToolError::new("invalid_input", "Arquivos da prévia excedem o limite.")); }
            files.push((relative.to_path_buf(), Some(std::fs::read(path).map_err(|_| ToolError::new("error", "Não foi possível ler os arquivos do projeto."))?)));
        } else { return Err(ToolError::new("invalid_input", "Arquivo de projeto incompatível com a prévia.")); }
        Ok(())
    }
    let config = app.state::<crate::AppState>().projects.lock().map_err(|_| ToolError::new("error", "Configuração indisponível."))?
        .find(path).cloned().ok_or_else(|| ToolError::new("not_found", "Projeto não cadastrado."))?;
    let mut files = Vec::new();
    let mut size = 0;
    let names = match larafim_core::projects::compiled_kind(path) {
        None => [".env", ".php-version", "artisan", "composer.json", "composer.lock", "config", "routes", "database/migrations", "database/seeders"]
            .map(String::from).to_vec(),
        // O comando compila e roda o projeto: a prévia vale para todo o código dele.
        Some(_) => compiled_sources(path)?,
    };
    for name in names {
        collect(path, std::path::Path::new(&name), &mut files, &mut size)?;
    }
    Ok(json!({ "config": config, "files": files, "seed": seed }))
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "larafim_mcp::schemars")]
struct Migrate { project_id: PathBuf, seed: bool }

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "larafim_mcp::schemars")]
struct ConfirmMigrate { project_id: PathBuf, seed: bool, confirmation_token: String }

async fn reverb_preview(app: AppHandle, args: Project) -> ToolResult {
    let path = registered_path(&app, &args.project_id)?;
    php_only(&path)?;
    let guard = crate::project_env::lock(&path).await.map_err(error)?;
    let snapshot = operation_snapshot(&app, guard.path(), false)?;
    super::confirmations::preview(&app, "reverb_install", &target(&path), &snapshot,
        json!({ "changes": ["composer.json", "composer.lock", "vendor", "routes", "config", ".env"], "starts_project_database": true }))
}

async fn reverb_install(app: AppHandle, args: ConfirmProject) -> ToolResult {
    let path = registered_path(&app, &args.project_id)?;
    let guard = crate::project_env::lock(&path).await.map_err(error)?;
    let snapshot = operation_snapshot(&app, guard.path(), false)?;
    super::confirmations::consume(&app, &args.confirmation_token, "reverb_install", &target(&path), &snapshot)?;
    crate::tools::project_install_reverb_locked(app, &guard).await.map_err(|_| ToolError::new("command_failed", "A instalação falhou. Consulte o Larafim."))?;
    output(())
}

async fn migrate_preview(app: AppHandle, args: Migrate) -> ToolResult {
    let path = registered_path(&app, &args.project_id)?;
    let guard = crate::project_env::lock(&path).await.map_err(error)?;
    let snapshot = operation_snapshot(&app, guard.path(), args.seed)?;
    super::confirmations::preview(&app, "artisan_migrate", &target(&path), &snapshot,
        json!({ "command": "migrate", "seed": args.seed, "starts_project_database": true, "pending_migrations": null }))
}

async fn migrate(app: AppHandle, args: ConfirmMigrate) -> ToolResult {
    let path = registered_path(&app, &args.project_id)?;
    let guard = crate::project_env::lock(&path).await.map_err(error)?;
    let snapshot = operation_snapshot(&app, guard.path(), args.seed)?;
    super::confirmations::consume(&app, &args.confirmation_token, "artisan_migrate", &target(&path), &snapshot)?;
    let command = if args.seed { "migrate --seed" } else { "migrate" };
    let result = crate::tools::project_run_locked(app, &guard, "artisan".into(), command.into()).await
        .map_err(|_| ToolError::new("command_failed", "A migração falhou. Consulte o Larafim."))?;
    if !result.ok { return Err(ToolError::new("command_failed", "A migração falhou. Consulte o Larafim.")); }
    Ok(json!({ "millis": result.millis }))
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(crate = "larafim_mcp::schemars")]
enum Cache {
    Cache,
    Optimize,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "larafim_mcp::schemars")]
struct ClearArgs {
    project_id: PathBuf,
    which: Cache,
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(crate = "larafim_mcp::schemars")]
enum Composer {
    Install,
    DumpAutoload,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "larafim_mcp::schemars")]
struct ComposerArgs {
    project_id: PathBuf,
    action: Composer,
}

async fn quick_action(app: AppHandle, project_id: &std::path::Path, tool: &str, command: &str) -> ToolResult {
    let path = registered_path(&app, project_id)?;
    let result = crate::tools::project_run(app, path, tool.into(), command.into()).await.map_err(error)?;
    if !result.ok {
        return Err(ToolError::new("command_failed", "A ação falhou. Consulte os detalhes no Larafim."));
    }
    Ok(json!({ "millis": result.millis }))
}

async fn artisan_clear(app: AppHandle, args: ClearArgs) -> ToolResult {
    if matches!(args.which, Cache::Optimize) {
        php_only(&registered_path(&app, &args.project_id)?)?;
    }
    let command = match args.which { Cache::Cache => "cache:clear", Cache::Optimize => "optimize:clear" };
    quick_action(app, &args.project_id, "artisan", command).await
}

async fn composer_run(app: AppHandle, args: ComposerArgs) -> ToolResult {
    let command = match args.action { Composer::Install => "install", Composer::DumpAutoload => "dump-autoload" };
    quick_action(app, &args.project_id, "composer", command).await
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "larafim_mcp::schemars")]
struct NodeRunArgs {
    project_id: PathBuf,
    /// Script do package.json (um dos listados por `node_scripts`). Sem ele,
    /// instala as dependências.
    #[serde(default)]
    script: Option<String>,
}

async fn node_scripts(app: AppHandle, args: Project) -> ToolResult {
    let path = registered_path(&app, &args.project_id)?;
    output(crate::node_quick::node_quick_info(app, path).await.map_err(error)?)
}

async fn node_run(app: AppHandle, args: NodeRunArgs) -> ToolResult {
    match &args.script {
        Some(script) => quick_action(app, &args.project_id, "node-script", script).await,
        None => quick_action(app, &args.project_id, "node-install", "install").await,
    }
}

fn target(path: &std::path::Path) -> String {
    format!("project:{}", path.display().to_string().replace('/', "\\").to_lowercase())
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
#[schemars(crate = "larafim_mcp::schemars")]
enum QueueConnection {
    Redis,
    None,
}

impl QueueConnection {
    fn name(&self) -> &'static str {
        match self { Self::Redis => "redis", Self::None => "none" }
    }
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "larafim_mcp::schemars")]
struct QueueTarget {
    project_id: PathBuf,
    connection: QueueConnection,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "larafim_mcp::schemars")]
struct ApplyQueue {
    target: QueueTarget,
    confirmation_token: String,
}

async fn queue_connection_preview(app: AppHandle, args: QueueTarget) -> ToolResult {
    let path = registered_path(&app, &args.project_id)?;
    let guard = crate::project_env::lock(&path).await.map_err(|message| ToolError::new("error", message))?;
    let connection = args.connection.name();
    let effect = crate::redis::queue_effect(&app, guard.path(), connection)
        .map_err(|message| ToolError::new("invalid_input", message))?;
    super::confirmations::preview(&app, "project_queue_connection", &target(&path), &effect,
        json!({"connection": connection, "env_keys": effect.env_keys, "needs_predis": effect.needs_predis}))
}

async fn queue_connection_apply(app: AppHandle, args: ApplyQueue) -> ToolResult {
    let path = registered_path(&app, &args.target.project_id)?;
    let guard = crate::project_env::lock(&path).await.map_err(|message| ToolError::new("error", message))?;
    let connection = args.target.connection.name();
    let effect = crate::redis::queue_effect(&app, guard.path(), connection)
        .map_err(|message| ToolError::new("invalid_input", message))?;
    super::confirmations::consume(&app, &args.confirmation_token, "project_queue_connection", &target(&path), &effect)?;
    crate::redis::project_queue_connection_confirmed(app, &guard, connection, &effect).await
        .map_err(|message| ToolError::new("command_failed", message))?;
    Ok(json!({"connection": connection}))
}

pub(super) fn register(tools: &mut Tools) {
    tools.add("project_queue_redis_preview", "Revisar Redis nas filas", "Mostra as chaves que mudam ao configurar ou desvincular Redis.", true, queue_connection_preview);
    tools.add("project_queue_connection", "Configurar conexão das filas", "Aplica a conexão de filas após confirmar a prévia.", false, queue_connection_apply);
    tools.add("worker_get", "Consultar worker", "Consulta o estado de um worker Laravel.", true, worker_get);
    tools.add("worker_set", "Alterar worker", "Liga ou desliga fila e agendador, ou desliga o Reverb.", false, worker_set);
    tools.add("worker_restart", "Reiniciar worker", "Reinicia um worker existente.", false, worker_restart);
    tools.add("queues_get", "Consultar filas", "Lista as filas configuradas do projeto.", true, queues_get);
    tools.add("queues_discover", "Detectar filas", "Detecta e grava as filas usadas pelo projeto.", false, queues_discover);
    tools.add("queues_set", "Definir filas", "Atualiza a lista de filas usadas pelo worker.", false, queues_set);
    tools.add("project_dev_status", "Consultar servidor Node", "Consulta o estado do servidor Node do projeto.", true, dev_status);
    tools.add("project_dev_restart", "Reiniciar servidor Node", "Reinicia o servidor Node do projeto.", false, dev_restart);
    tools.add("predis_install_preview", "Prévia da instalação do Predis", "Mostra os arquivos afetados pela instalação do Predis.", true, predis_preview);
    tools.add_task("predis_install", "Instalar Predis", "Instala o Predis após prévia confirmada.", |args: &ConfirmProject| target(&args.project_id), predis_install);
    tools.add("reverb_install_preview", "Prévia da instalação do Reverb", "Mostra os efeitos da instalação do Reverb.", true, reverb_preview);
    tools.add_task("reverb_install", "Instalar Reverb", "Instala o Reverb após prévia confirmada.", |args: &ConfirmProject| target(&args.project_id), reverb_install);
    tools.add("artisan_migrate_preview", "Prévia da migração", "Mostra os efeitos da migração e do seed opcional.", true, migrate_preview);
    tools.add_task("artisan_migrate", "Migrar banco", "Executa a migração após prévia confirmada.", |args: &ConfirmMigrate| target(&args.project_id), migrate);
    tools.add("reverb_status", "Consultar Reverb", "Indica se o Reverb está instalado no projeto.", true, reverb_status);
    tools.add_task("artisan_clear", "Limpar cache Laravel", "Executa cache:clear ou optimize:clear.", |args: &ClearArgs| target(&args.project_id), artisan_clear);
    tools.add_task("composer_run", "Executar ação do Composer", "Executa install ou dump-autoload.", |args: &ComposerArgs| target(&args.project_id), composer_run);
    tools.add("node_scripts", "Scripts do Node", "Lista os scripts do package.json que podem rodar como ação rápida, o gerenciador de pacotes e se as dependências estão instaladas.", true, node_scripts);
    tools.add_task("node_run", "Executar script do Node", "Roda um script do package.json (build, test, lint…) ou, sem script, instala as dependências, com o gerenciador e o Node do projeto.", |args: &NodeRunArgs| target(&args.project_id), node_run);
}
