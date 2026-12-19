use std::path::{Component, Path, PathBuf};
use tauri::{AppHandle, Manager};

use super::{NoArgs, ToolError, ToolResult, Tools, output};

#[derive(serde::Deserialize, larafim_mcp::schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "larafim_mcp::schemars")]
struct ProjectId {
    project_id: PathBuf,
}

#[derive(serde::Deserialize, larafim_mcp::schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "larafim_mcp::schemars")]
struct IgnoreArgs {
    project_id: PathBuf,
    ignored: bool,
}

fn error(message: String) -> ToolError {
    ToolError::new("error", message)
}

async fn projects_list(app: AppHandle, _: NoArgs) -> ToolResult {
    let mut overview = output(
        crate::projects::list_projects(app.state::<crate::AppState>())
            .await
            .map_err(error)?,
    )?;
    overview["source"] = "app".into();
    Ok(overview)
}

async fn laravel_kits(_: AppHandle, _: NoArgs) -> ToolResult {
    output(crate::tools::laravel_kits())
}

async fn project_get(app: AppHandle, args: ProjectId) -> ToolResult {
    let overview = crate::projects::list_projects(app.state::<crate::AppState>())
        .await
        .map_err(error)?;
    let project = overview
        .projects
        .into_iter()
        .find(|p| larafim_core::store::same_path(&p.path, &args.project_id))
        .ok_or_else(|| ToolError::new("not_found", "Projeto não encontrado"))?;
    output(project)
}

async fn project_packages(app: AppHandle, args: ProjectId) -> ToolResult {
    let workspace = crate::projects::project_workspace(app.state::<crate::AppState>(), args.project_id)
        .await
        .map_err(error)?;
    output(serde_json::json!({ "workspace": workspace }))
}

async fn project_import(app: AppHandle, args: ProjectId) -> ToolResult {
    let overview = crate::projects::list_projects(app.state::<crate::AppState>())
        .await
        .map_err(error)?;
    let project = overview
        .projects
        .into_iter()
        .find(|p| larafim_core::store::same_path(&p.path, &args.project_id))
        .ok_or_else(|| ToolError::new("not_found", "Projeto não encontrado"))?;
    output(
        crate::projects::import_project(app.clone(), app.state::<crate::AppState>(), project.path)
            .map_err(error)?,
    )
}

async fn projects_import_all(app: AppHandle, _: NoArgs) -> ToolResult {
    output(crate::projects::import_all(app.clone(), app.state::<crate::AppState>()).map_err(error)?)
}

async fn project_ignore(app: AppHandle, args: IgnoreArgs) -> ToolResult {
    let overview = crate::projects::list_projects(app.state::<crate::AppState>())
        .await
        .map_err(error)?;
    let path = if args.ignored {
        overview
            .projects
            .into_iter()
            .find(|p| larafim_core::store::same_path(&p.path, &args.project_id))
            .map(|p| p.path)
    } else {
        overview
            .ignored
            .into_iter()
            .find(|p| larafim_core::store::same_path(p, &args.project_id))
    }
    .ok_or_else(|| ToolError::new("not_found", "Projeto não encontrado"))?;
    let result = if args.ignored {
        crate::projects::ignore_project(app.clone(), app.state::<crate::AppState>(), path)
    } else {
        crate::projects::unignore_project(app.clone(), app.state::<crate::AppState>(), path)
    };
    output(result.map_err(error)?)
}

#[derive(serde::Deserialize, larafim_mcp::schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "larafim_mcp::schemars")]
struct SaveArgs {
    path: PathBuf,
    domain: String,
    docroot: String,
    php: Option<String>,
    node: bool,
    node_command: Option<String>,
    node_version: Option<String>,
}

async fn project_save(app: AppHandle, args: SaveArgs) -> ToolResult {
    if !args.path.is_absolute()
        || args
            .path
            .components()
            .any(|c| matches!(c, Component::ParentDir))
    {
        return Err(ToolError::new(
            "invalid_input",
            "Use um caminho absoluto sem componentes pai",
        ));
    }
    let canonical = args
        .path
        .canonicalize()
        .map_err(|_| ToolError::new("not_found", larafim_core::t!("Pasta não encontrada")))?;
    if !canonical.is_dir() {
        return Err(ToolError::new(
            "invalid_input",
            "O caminho deve ser uma pasta",
        ));
    }
    {
        let state = app.state::<crate::AppState>();
        let store = state.projects.lock().map_err(|e| error(e.to_string()))?;
        if store.projects.iter().any(|project| {
            larafim_core::store::same_path(&project.path, &args.path)
                || project
                    .path
                    .canonicalize()
                    .is_ok_and(|existing| larafim_core::store::same_path(&existing, &canonical))
        }) {
            return Err(ToolError::new(
                "already_exists",
                "Projeto já cadastrado; use project_update",
            ));
        }
    }
    let path = args.path;
    let config: larafim_core::ProjectConfig = serde_json::from_value(serde_json::json!({
        "path": path, "domain": args.domain, "docroot": args.docroot,
        "php": args.php, "node": args.node, "node_command": args.node_command,
        "node_version": args.node_version
    }))
    .map_err(|e| ToolError::new("invalid_input", e.to_string()))?;
    output(
        crate::projects::add_project(&app, &app.state::<crate::AppState>(), {
            let mut config = config;
            config.node_command = node_command(config.node_command)?;
            config
        })
            .map_err(error)?,
    )
}

pub(super) fn registered_path(app: &AppHandle, project_id: &Path) -> Result<PathBuf, ToolError> {
    let state = app.state::<crate::AppState>();
    let store = state.projects.lock().map_err(|e| error(e.to_string()))?;
    store
        .projects
        .iter()
        .find(|p| larafim_core::store::same_path(&p.path, project_id))
        .map(|p| p.path.clone())
        .ok_or_else(|| ToolError::new("not_found", larafim_core::t!("Projeto não cadastrado")))
}

#[derive(serde::Deserialize, larafim_mcp::schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "larafim_mcp::schemars")]
struct OnlineArgs {
    project_id: PathBuf,
    online: bool,
}

#[derive(serde::Deserialize, larafim_mcp::schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "larafim_mcp::schemars")]
struct AliasesArgs {
    project_id: PathBuf,
    aliases: Vec<String>,
}

#[derive(serde::Deserialize, larafim_mcp::schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "larafim_mcp::schemars")]
struct InspectArgs {
    path: PathBuf,
}

#[derive(serde::Deserialize, larafim_mcp::schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "larafim_mcp::schemars")]
struct UpdateArgs {
    project_id: PathBuf,
    domain: Option<String>,
    docroot: Option<String>,
    php: Option<String>,
    node: Option<bool>,
    node_command: Option<String>,
    node_version: Option<String>,
}

fn node_command(command: Option<String>) -> Result<Option<String>, ToolError> {
    let Some(command) = command else { return Ok(None) };
    let command = command.trim();
    if command.is_empty() {
        return Ok(None);
    }
    let script = command.strip_prefix("npm run ").unwrap_or("");
    if script.is_empty() || script.len() > 100 || !script.as_bytes()[0].is_ascii_alphanumeric()
        || !script.bytes().all(|b| b.is_ascii_alphanumeric() || b":_-".contains(&b))
    {
        return Err(ToolError::new("invalid_input", "Use npm run seguido apenas do nome de um script npm."));
    }
    Ok(Some(command.into()))
}

async fn project_inspect(app: AppHandle, args: InspectArgs) -> ToolResult {
    if !args.path.is_absolute()
        || args
            .path
            .components()
            .any(|c| matches!(c, Component::ParentDir))
    {
        return Err(ToolError::new(
            "invalid_input",
            "Use um caminho absoluto sem componentes pai",
        ));
    }
    output(
        crate::projects::inspect_folder(app.state::<crate::AppState>(), args.path)
            .map_err(error)?,
    )
}

async fn project_update(app: AppHandle, args: UpdateArgs) -> ToolResult {
    let path = registered_path(&app, &args.project_id)?;
    let command = args.node_command.map(|value| node_command(Some(value))).transpose()?;
    let state = app.state::<crate::AppState>();
    output(crate::projects::patch_project(&app, &state, &path, |config| {
        if let Some(v) = args.domain { config.domain = v; }
        if let Some(v) = args.docroot { config.docroot = v; }
        if let Some(v) = args.php { config.php = if v.is_empty() { None } else { Some(v) }; }
        if let Some(v) = args.node { config.node = v; }
        if let Some(v) = command { config.node_command = v; }
        if let Some(v) = args.node_version { config.node_version = if v.is_empty() { None } else { Some(v) }; }
        Ok(())
    }).map_err(error)?)
}

#[derive(serde::Deserialize, larafim_mcp::schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "larafim_mcp::schemars")]
struct RemoveArgs {
    project_id: PathBuf,
    /// Token da prévia. Só pode faltar com o Acesso completo ligado.
    #[serde(default)]
    confirmation_token: String,
}

async fn project_remove_preview(app: AppHandle, args: ProjectId) -> ToolResult {
    let path = registered_path(&app, &args.project_id)?;
    let state = app.state::<crate::AppState>();
    let projects = state.projects.lock().map_err(|e| error(e.to_string()))?;
    let project = projects.find(&path).ok_or_else(|| ToolError::new("not_found", "Projeto não cadastrado."))?;
    super::confirmations::preview(
        &app, "project_remove", &path.to_string_lossy(), project,
        serde_json::json!({ "project_id": path, "remove_from_catalog": true, "delete_files": false }),
    )
}

async fn project_remove(app: AppHandle, args: RemoveArgs) -> ToolResult {
    let path = registered_path(&app, &args.project_id)?;
    let target = path.to_string_lossy().into_owned();
    let mut rejected = None;
    let state = app.state::<crate::AppState>();
    let result = crate::projects::remove_checked(&app, &state, path, |project| {
        let check = project.ok_or_else(|| ToolError::new("not_found", "Projeto não cadastrado."))
            .and_then(|p| super::confirmations::consume(&app, &args.confirmation_token, "project_remove", &target, p));
        check.map_err(|error| {
            let message = error.message.clone();
            rejected = Some(error);
            larafim_core::Error::Invalid(message)
        })
    });
    match rejected {
        Some(error) => Err(error),
        None => output(result.map_err(error)?),
    }
}

async fn project_set_aliases(app: AppHandle, args: AliasesArgs) -> ToolResult {
    let path = registered_path(&app, &args.project_id)?;
    output(
        crate::projects::set_project_aliases(
            app.clone(),
            app.state::<crate::AppState>(),
            path,
            args.aliases,
        )
        .map_err(error)?,
    )
}

async fn project_set_online(app: AppHandle, args: OnlineArgs) -> ToolResult {
    let path = registered_path(&app, &args.project_id)?;
    output(
        crate::server::set_project_online(app, path, args.online)
            .await
            .map_err(|e| ToolError::new(e.code, e.message))?,
    )
}

async fn stop_all(app: AppHandle, _: NoArgs) -> ToolResult {
    output(
        crate::server::stop_all_projects(app)
            .await
            .map_err(|e| ToolError::new(e.code, e.message))?,
    )
}

pub(super) fn register(tools: &mut Tools) {
    tools.add("project_remove_preview", "Prévia de remoção", "Mostra o efeito de tirar um projeto do Larafim e retorna um token.", true, project_remove_preview);
    tools.add("project_remove", "Remover projeto", "Tira o projeto do Larafim após confirmar a prévia, sem apagar arquivos.", false, project_remove);
    tools.add(
        "project_save",
        "Cadastrar projeto",
        "Cadastra uma pasta existente como projeto.",
        false,
        project_save,
    );
    tools.add(
        "project_inspect",
        "Inspecionar pasta",
        "Inspeciona uma pasta de projeto existente.",
        true,
        project_inspect,
    );
    tools.add(
        "project_update",
        "Editar projeto",
        "Atualiza os campos informados; texto vazio limpa PHP ou Node.",
        false,
        project_update,
    );
    tools.add(
        "project_set_aliases",
        "Definir aliases",
        "Define os domínios extras de projeto cadastrado.",
        false,
        project_set_aliases,
    );
    tools.add(
        "project_set_online",
        "Alterar estado do projeto",
        "Liga ou desliga projeto cadastrado; pode pedir UAC.",
        false,
        project_set_online,
    );
    tools.add(
        "stop_all",
        "Desligar todos",
        "Desliga projetos e serviços gerenciados.",
        false,
        stop_all,
    );
    tools.add(
        "projects_list",
        "Listar projetos",
        "Lista os projetos com varredura atualizada.",
        true,
        projects_list,
    );
    tools.add(
        "project_get",
        "Detalhar projeto",
        "Obtém os dados conhecidos de um projeto.",
        true,
        project_get,
    );
    tools.add(
        "project_packages",
        "Pacotes do monorepo",
        "Lista os pacotes dos workspaces de um projeto Node cadastrado (pasta, papel, framework e comando para subir só aquele pacote). `workspace` é nulo se o projeto não for um monorepo.",
        true,
        project_packages,
    );
    tools.add(
        "project_import",
        "Importar projeto",
        "Importa um projeto detectado.",
        false,
        project_import,
    );
    tools.add(
        "projects_import_all",
        "Importar projetos",
        "Importa todos os projetos detectados.",
        false,
        projects_import_all,
    );
    tools.add(
        "project_ignore",
        "Ignorar projeto",
        "Ignora ou reexibe um projeto conhecido.",
        false,
        project_ignore,
    );
    tools.add(
        "laravel_kits",
        "Listar kits Laravel",
        "Lista os kits disponíveis para novos projetos.",
        true,
        laravel_kits,
    );
}
