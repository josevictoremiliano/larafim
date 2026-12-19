//! O que só existia na interface: detalhes e início automático dos serviços,
//! qual PHP atende um projeto e abrir coisas no Windows para a pessoa ver.

use std::path::PathBuf;

use larafim_mcp::schemars::JsonSchema;
use serde::Deserialize;
use serde_json::json;
use tauri::{AppHandle, Manager};

use super::{ToolError, ToolResult, Tools, output, projects::registered_path};

fn error(message: String) -> ToolError {
    ToolError::new("error", message)
}

#[derive(Clone, Copy, PartialEq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(crate = "larafim_mcp::schemars")]
enum Service {
    Mariadb,
    Postgres,
    Mailpit,
    S3,
    Redis,
    /// MariaDB próprio de um projeto (informe `project_id`).
    ProjectMariadb,
}

impl Service {
    fn name(self) -> &'static str {
        match self {
            Self::Mariadb => "mariadb",
            Self::Postgres => "postgres",
            Self::Mailpit => "mailpit",
            Self::S3 => "s3",
            Self::Redis => "redis",
            Self::ProjectMariadb => "own",
        }
    }
}

/// `project_id` só faz sentido com o banco próprio, e nele é obrigatório.
fn project_of(app: &AppHandle, service: Service, project: Option<PathBuf>) -> Result<Option<PathBuf>, ToolError> {
    match (service == Service::ProjectMariadb, project) {
        (true, Some(path)) => registered_path(app, &path).map(Some),
        (false, None) => Ok(None),
        _ => Err(ToolError::new("invalid_input", "Informe project_id só com project_mariadb.")),
    }
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "larafim_mcp::schemars")]
struct InfoArgs {
    service: Service,
    #[serde(default)]
    project_id: Option<PathBuf>,
}

async fn service_info(app: AppHandle, args: InfoArgs) -> ToolResult {
    let project = project_of(&app, args.service, args.project_id)?;
    let full = super::full_access(&app);
    // Consultar o S3 sem credencial criaria uma: só depois de iniciar o serviço.
    if args.service == Service::S3 && app.state::<crate::AppState>().config.lock().is_ok_and(|c| c.s3_secret.is_none()) {
        return Err(ToolError::new("not_found", "O storage S3 ainda não tem credencial. Inicie o serviço primeiro."));
    }
    let info = crate::service_info::service_info(app, args.service.name().into(), project).map_err(error)?;
    Ok(hide_secrets(output(info)?, full))
}

/// Sem o Acesso completo, o valor das chaves secretas e o log não saem.
fn hide_secrets(mut info: serde_json::Value, full: bool) -> serde_json::Value {
    if full {
        return info;
    }
    for pair in info["env"].as_array_mut().into_iter().flatten() {
        let secret = pair[0].as_str().is_some_and(|key| key.contains("SECRET") || key.contains("PASSWORD"));
        if secret && pair[1].as_str().is_some_and(|value| !value.is_empty() && value != "null") {
            pair[1] = "••••••".into();
        }
    }
    if let Some(object) = info.as_object_mut() {
        object.remove("log");
        object.insert("log_needs_full_access".into(), true.into());
    }
    info
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "larafim_mcp::schemars")]
struct AutostartArgs {
    service: Service,
    enabled: bool,
    #[serde(default)]
    project_id: Option<PathBuf>,
}

async fn autostart_get(app: AppHandle, _: super::NoArgs) -> ToolResult {
    output(crate::service_autostart::service_autostart(app))
}

async fn autostart_set(app: AppHandle, args: AutostartArgs) -> ToolResult {
    let id = match project_of(&app, args.service, args.project_id)? {
        Some(path) => format!("own:{}", path.display()),
        None => args.service.name().into(),
    };
    output(crate::service_autostart::service_autostart_set(app, id, args.enabled).map_err(error)?)
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "larafim_mcp::schemars")]
struct Project {
    project_id: PathBuf,
}

async fn project_docroots(app: AppHandle, args: Project) -> ToolResult {
    let path = registered_path(&app, &args.project_id)?;
    Ok(json!({ "docroots": crate::projects::project_docroots(path) }))
}

async fn project_php(app: AppHandle, args: Project) -> ToolResult {
    let path = registered_path(&app, &args.project_id)?;
    output(crate::terminal::php_for_folder(app.state::<crate::AppState>(), path))
}

#[derive(Clone, Copy, PartialEq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(crate = "larafim_mcp::schemars")]
enum Opens {
    ProjectFolder,
    ProjectTerminal,
    BackupsFolder,
    Adminer,
    Mailpit,
    S3Console,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "larafim_mcp::schemars")]
struct OpenArgs {
    target: Opens,
    /// Obrigatório para pasta, terminal e backups. No Adminer, abre o MariaDB próprio do projeto.
    #[serde(default)]
    project_id: Option<PathBuf>,
}

async fn open_in_windows(app: AppHandle, args: OpenArgs) -> ToolResult {
    let path = args.project_id.map(|path| registered_path(&app, &path)).transpose()?;
    let needed = || path.clone().ok_or_else(|| ToolError::new("invalid_input", "Informe project_id."));
    match args.target {
        Opens::ProjectFolder => crate::commands::open_folder(app, needed()?),
        Opens::ProjectTerminal => {
            let path = needed()?;
            crate::terminal::open_terminal(app.clone(), app.state::<crate::AppState>(), path)
        }
        Opens::BackupsFolder => crate::services::open_backups_folder(app, needed()?),
        Opens::Adminer => crate::services::open_adminer(app, None, None, path).await,
        Opens::Mailpit => crate::tools::open_mailpit(app).await,
        Opens::S3Console => crate::s3::open_s3(app).await,
    }
    .map_err(error)?;
    Ok(json!({ "opened": true }))
}

pub(super) fn register(tools: &mut Tools) {
    tools.add("service_info", "Detalhes do serviço", "Mostra a pasta de dados e as variáveis prontas para o .env. O log e os segredos só com o Acesso completo.", true, service_info);
    tools.add("service_autostart_get", "Consultar início automático", "Lista os serviços que ligam junto com o Larafim e os que falharam na última abertura.", true, autostart_get);
    tools.add("service_autostart_set", "Alterar início automático", "Define se um serviço liga junto com o Larafim. Vale a partir da próxima abertura.", false, autostart_set);
    tools.add("project_docroots", "Pastas públicas do projeto", "Lista as pastas que podem ser a raiz pública do site.", true, project_docroots);
    tools.add("project_php", "PHP usado no projeto", "Mostra qual versão do PHP atende o projeto no terminal e por quê.", true, project_php);
    tools.add("open_in_windows", "Abrir no Windows", "Abre para a pessoa a pasta ou o terminal do projeto, os backups, o Adminer, o Mailpit ou o console do S3.", false, open_in_windows);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn segredos_e_log_ficam_de_fora_sem_acesso_completo() {
        let info = json!({ "env": [["AWS_SECRET_ACCESS_KEY", "segredo"], ["DB_PASSWORD", ""], ["AWS_BUCKET", "loja"]], "log": ["senha=segredo"] });
        let hidden = hide_secrets(info.clone(), false);
        assert!(!hidden.to_string().contains("segredo"));
        assert_eq!(hidden["env"][2][1], "loja");
        assert_eq!(hide_secrets(info.clone(), true), info);
    }

    #[test]
    fn argumentos_hostis_sao_recusados() {
        for args in [
            json!({ "service": "mysql & calc", "enabled": true }),
            json!({ "service": "own:C:/x", "enabled": true }),
            json!({ "service": "redis", "enabled": true, "path": "../x" }),
        ] {
            assert!(serde_json::from_value::<AutostartArgs>(args).is_err());
        }
        assert!(serde_json::from_value::<OpenArgs>(json!({ "target": "C:/Windows/System32/calc.exe" })).is_err());
    }
}
