use super::{NoArgs, ToolError, ToolResult, Tools, output};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use tauri::{AppHandle, Manager};
use larafim_core::t;
use larafim_runtimes::{mariadb, postgres};
use serde_json::{Value, json};

#[derive(serde::Deserialize, larafim_mcp::schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "larafim_mcp::schemars")]
struct ServiceArgs {
    service: Service,
}

#[derive(serde::Deserialize, larafim_mcp::schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(crate = "larafim_mcp::schemars")]
enum Service {
    Mariadb,
    Postgres,
    Mailpit,
    S3,
    Redis,
}

fn error(message: String) -> ToolError {
    ToolError::new("error", message)
}

async fn service_get(app: AppHandle, args: ServiceArgs) -> ToolResult {
    match args.service {
        Service::Mariadb => output(
            crate::services::services_overview(app, Some(false))
                .await
                .map_err(error)?,
        ),
        Service::Postgres => output(
            crate::pg::pg_overview(app, Some(false))
                .await
                .map_err(error)?,
        ),
        Service::Mailpit => output(crate::tools::mailpit_status(app)),
        Service::S3 => {
            let mut value = serde_json::to_value(crate::s3::s3_status(app))
                .map_err(|e| error(e.to_string()))?;
            if let Some(object) = value.as_object_mut() {
                object.remove("access_key");
            }
            output(value)
        }
        Service::Redis => output(crate::redis::redis_status(app).await.map_err(error)?),
    }
}

async fn service_start(app: AppHandle, args: ServiceArgs) -> ToolResult {
    match args.service {
        Service::Mariadb => crate::services::maria_start(app).await.map_err(error)?,
        Service::Postgres => crate::pg::pg_start(app).await.map_err(error)?,
        Service::Mailpit => crate::tools::mailpit_start(app).await.map_err(error)?,
        Service::S3 => crate::s3::s3_start(app).await.map_err(error)?,
        Service::Redis => crate::redis::redis_start(app).await.map_err(error)?,
    }
    output(())
}

async fn service_stop(app: AppHandle, args: ServiceArgs) -> ToolResult {
    match args.service {
        Service::Mariadb => crate::services::maria_stop(app).await.map_err(error)?,
        Service::Postgres => crate::pg::pg_stop(app).await.map_err(error)?,
        Service::Mailpit => crate::tools::mailpit_stop(app).await,
        Service::S3 => crate::s3::s3_stop(app).await,
        Service::Redis => crate::redis::redis_stop(app).await,
    }
    output(())
}

async fn services_list(app: AppHandle, _: NoArgs) -> ToolResult {
    let maria = crate::services::services_overview(app.clone(), Some(false))
        .await
        .map_err(error)?;
    let postgres = crate::pg::pg_overview(app.clone(), Some(false))
        .await
        .map_err(error)?;
    let mailpit = crate::tools::mailpit_status(app.clone());
    let mut s3 = serde_json::to_value(crate::s3::s3_status(app.clone()))
        .map_err(|e| error(e.to_string()))?;
    if let Some(object) = s3.as_object_mut() {
        object.remove("access_key");
    }
    let redis = crate::redis::redis_status(app).await.map_err(error)?;
    output(
        serde_json::json!({"mariadb": maria, "postgres": postgres, "mailpit": mailpit, "s3": s3, "redis": redis}),
    )
}

#[derive(serde::Deserialize, larafim_mcp::schemars::JsonSchema)]
#[serde(tag = "service", rename_all = "snake_case", deny_unknown_fields)]
#[schemars(crate = "larafim_mcp::schemars")]
enum ServiceConfiguration {
    Mariadb {
        version: Option<String>,
        port: u16,
    },
    Postgres {
        version: Option<String>,
        port: u16,
    },
    Redis {
        backend: RedisBackend,
        distro: Option<String>,
        port: u16,
    },
}

#[derive(serde::Deserialize, larafim_mcp::schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "larafim_mcp::schemars")]
struct ConfigureArgs {
    configuration: ServiceConfiguration,
}

#[derive(serde::Deserialize, larafim_mcp::schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(crate = "larafim_mcp::schemars")]
enum RedisBackend {
    Native,
    Docker,
    Wsl,
}

async fn service_configure(app: AppHandle, args: ConfigureArgs) -> ToolResult {
    match args.configuration {
        ServiceConfiguration::Mariadb { version, port } => {
            if port < 1024 {
                return Err(ToolError::new(
                    "invalid_input",
                    "Porta deve ser de 1024 a 65535",
                ));
            }
            crate::services::maria_configure(app, version, port)
                .await
                .map_err(error)?;
        }
        ServiceConfiguration::Postgres { version, port } => {
            if port < 1024 {
                return Err(ToolError::new(
                    "invalid_input",
                    "Porta deve ser de 1024 a 65535",
                ));
            }
            crate::pg::pg_configure(app, version, port)
                .await
                .map_err(error)?;
        }
        ServiceConfiguration::Redis {
            backend,
            distro,
            port,
        } => {
            if port < 1024 {
                return Err(ToolError::new(
                    "invalid_input",
                    "Porta deve ser de 1024 a 65535",
                ));
            }
            let backend = match backend {
                RedisBackend::Native => "native",
                RedisBackend::Docker => "docker",
                RedisBackend::Wsl => {
                    let status = serde_json::to_value(
                        crate::redis::redis_status(app.clone())
                            .await
                            .map_err(error)?,
                    )
                    .map_err(|e| error(e.to_string()))?;
                    let valid = distro.as_ref().is_some_and(|name| {
                        status["distros"].as_array().is_some_and(|items| {
                            items
                                .iter()
                                .any(|item| item.as_str() == Some(name.as_str()))
                        })
                    });
                    if !valid {
                        return Err(ToolError::new(
                            "invalid_input",
                            "Distribuição WSL não detectada",
                        ));
                    }
                    "wsl"
                }
            };
            if backend != "wsl" && distro.is_some() {
                return Err(ToolError::new(
                    "invalid_input",
                    "Distribuição só é aceita com WSL",
                ));
            }
            crate::redis::redis_configure(app, backend.to_string(), distro, port)
                .await
                .map_err(error)?;
        }
    }
    output(())
}

#[derive(serde::Deserialize, larafim_mcp::schemars::JsonSchema)]
#[serde(tag = "service", rename_all = "snake_case", deny_unknown_fields)]
#[schemars(crate = "larafim_mcp::schemars")]
enum InstallService {
    Mariadb { version: String },
    Postgres { version: String },
    Mailpit,
    S3,
    Redis,
}

#[derive(serde::Deserialize, larafim_mcp::schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "larafim_mcp::schemars")]
struct InstallArgs {
    selection: InstallService,
}

#[derive(serde::Deserialize)]
struct InstallDone {
    major: String,
    operation_id: Option<String>,
    ok: bool,
    error: Option<String>,
}

fn matches_install(done: &InstallDone, expected: &str) -> bool {
    done.operation_id.as_deref() == Some(expected)
}

fn install_target(args: &InstallArgs) -> String {
    format!(
        "service:{}",
        match args.selection {
            InstallService::Mariadb { .. } => "mariadb",
            InstallService::Postgres { .. } => "postgres",
            InstallService::Mailpit => "mailpit",
            InstallService::S3 => "s3",
            InstallService::Redis => "redis",
        }
    )
}

async fn install_database(app: AppHandle, version: String, mariadb: bool) -> ToolResult {
    if version.is_empty()
        || !version
            .chars()
            .all(|c| c.is_ascii_digit() || (mariadb && c == '.'))
    {
        return Err(ToolError::new("invalid_input", "Versão inválida"));
    }
    let mut bytes = [0u8; 24];
    getrandom::fill(&mut bytes)
        .map_err(|_| ToolError::new("error", "Identificador indisponível"))?;
    let id = URL_SAFE_NO_PAD.encode(bytes);
    let expected = id.clone();
    let start_app = app.clone();
    let event = if mariadb { "maria:done" } else { "pg:done" };
    let done: InstallDone = super::tasks::wait_for_event(
        &app,
        event,
        move |done: &InstallDone| matches_install(done, &expected),
        async move {
            if mariadb {
                crate::services::maria_install_tracked(start_app, version, Some(id))
                    .await
                    .map_err(error)
            } else {
                crate::pg::pg_install_tracked(start_app, version, Some(id))
                    .await
                    .map_err(error)
            }
        },
    )
    .await?;
    if !done.ok {
        return Err(ToolError::new(
            "error",
            done.error.unwrap_or_else(|| "Falha na instalação".into()),
        ));
    }
    output(serde_json::json!({"version": done.major}))
}

async fn service_install(app: AppHandle, args: InstallArgs) -> ToolResult {
    match args.selection {
        InstallService::Mariadb { version } => return install_database(app, version, true).await,
        InstallService::Postgres { version } => return install_database(app, version, false).await,
        InstallService::Mailpit => crate::tools::mailpit_install(app).await.map_err(error)?,
        InstallService::S3 => crate::s3::s3_install(app).await.map_err(error)?,
        InstallService::Redis => crate::redis::redis_install(app).await.map_err(error)?,
    }
    output(())
}

#[derive(serde::Deserialize, larafim_mcp::schemars::JsonSchema)]
#[serde(tag = "service", rename_all = "snake_case", deny_unknown_fields)]
#[schemars(crate = "larafim_mcp::schemars")]
enum RemoveService {
    Mariadb { version: String },
    Postgres { version: String },
    Redis,
}

impl RemoveService {
    fn target(&self) -> String {
        match self {
            Self::Mariadb { version } => format!("mariadb:{version}"),
            Self::Postgres { version } => format!("postgres:{version}"),
            Self::Redis => "redis".into(),
        }
    }
}

#[derive(serde::Deserialize, larafim_mcp::schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "larafim_mcp::schemars")]
struct RemoveServiceArgs {
    selection: RemoveService,
    /// Token da prévia. Só pode faltar com o Acesso completo ligado.
    #[serde(default)]
    confirmation_token: String,
}

fn versions_snapshot<'a>(versions: impl Iterator<Item = (&'a String, &'a std::path::PathBuf)>) -> Value {
    let mut versions: Vec<_> = versions.collect();
    versions.sort_unstable();
    json!(versions)
}

fn version_component(text: &str) -> bool {
    (1..=3).contains(&text.len()) && text.bytes().all(|byte| byte.is_ascii_digit())
}

fn service_removal(app: &AppHandle, selection: &RemoveService) -> ToolResult {
    let state = app.state::<crate::AppState>();
    let installed = match selection {
        RemoveService::Mariadb { version }
            if version.split_once('.').is_some_and(|(major, minor)| version_component(major) && version_component(minor)) => {
            let versions = mariadb::list_installed(&state.paths.mariadb_dir());
            versions_snapshot(versions.iter().filter(|release| release.major == *version)
                .map(|release| (&release.version, &release.dir)))
        }
        RemoveService::Postgres { version } if version_component(version) => {
            let versions = postgres::list_installed(&postgres::postgres_dir(&state.paths));
            versions_snapshot(versions.iter().filter(|release| release.major == *version)
                .map(|release| (&release.version, &release.dir)))
        }
        RemoveService::Redis => json!(crate::redis::redis_config(app)),
        _ => return Err(ToolError::new("invalid_input", t!("Versão inválida."))),
    };
    if installed.is_null() || installed.as_array().is_some_and(Vec::is_empty) {
        return Err(ToolError::new("not_found", t!("Serviço ou versão não encontrado.")));
    }
    Ok(installed)
}

// O MCP exige schema de entrada com raiz `object`; um enum com tag na raiz
// vira `oneOf` sem `type`, então a seleção vai embrulhada (como no `apply`).
#[derive(serde::Deserialize, larafim_mcp::schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "larafim_mcp::schemars")]
struct RemoveServicePreviewArgs {
    selection: RemoveService,
}

async fn service_remove_preview(app: AppHandle, args: RemoveServicePreviewArgs) -> ToolResult {
    let selection = args.selection;
    let snapshot = service_removal(&app, &selection)?;
    let target = selection.target();
    super::confirmations::preview(&app, "service_remove", &target, &snapshot,
        json!({"service": target, "installed": snapshot, "preserves_data": true}))
}

async fn service_remove(app: AppHandle, args: RemoveServiceArgs) -> ToolResult {
    let snapshot = service_removal(&app, &args.selection)?;
    super::confirmations::consume(&app, &args.confirmation_token, "service_remove", &args.selection.target(), &snapshot)?;
    let compare = |actual| {
        if actual == snapshot { Ok(()) } else { Err(t!("A instalação mudou. Gere uma nova prévia.")) }
    };
    match args.selection {
        RemoveService::Mariadb { version } => crate::services::maria_remove_checked(app, version, |installed| {
            compare(versions_snapshot(installed.iter().map(|release| (&release.version, &release.dir))))
        }).await.map_err(error)?,
        RemoveService::Postgres { version } => crate::pg::pg_remove_checked(app, version, |installed| {
            compare(versions_snapshot(installed.iter().map(|release| (&release.version, &release.dir))))
        }).await.map_err(error)?,
        RemoveService::Redis => crate::redis::redis_remove_checked(app, |config| compare(json!(config))).await.map_err(error)?,
    }
    Ok(json!({"removed": true, "preserves_data": true}))
}

pub(super) fn register(tools: &mut Tools) {
    tools.add("service_remove_preview", "Revisar remoção de serviço", "Mostra o serviço ou a versão que será removida e preserva os dados.", true, service_remove_preview);
    tools.add("service_remove", "Remover serviço", "Remove MariaDB, PostgreSQL ou a configuração do Redis após confirmar a prévia.", false, service_remove);
    tools.add_task(
        "service_install",
        "Instalar serviço",
        "Instala o serviço selecionado como tarefa.",
        install_target,
        service_install,
    );
    tools.add(
        "service_configure",
        "Configurar serviço",
        "Configura versão e porta ou backend Redis.",
        false,
        service_configure,
    );
    tools.add(
        "services_list",
        "Listar serviços",
        "Consulta o estado dos serviços globais.",
        true,
        services_list,
    );
    tools.add(
        "service_get",
        "Detalhar serviço",
        "Consulta o estado de um serviço global.",
        true,
        service_get,
    );
    tools.add(
        "service_start",
        "Iniciar serviço",
        "Inicia um serviço global instalado.",
        false,
        service_start,
    );
    tools.add(
        "service_stop",
        "Parar serviço",
        "Para um serviço global.",
        false,
        service_stop,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn removal_versions_are_numeric_components() {
        assert!(version_component("18"));
        for value in ["", "../16", "16.", "CON", "16;"] {
            assert!(!version_component(value));
        }
    }
    #[test]
    fn install_event_requires_matching_internal_operation() {
        let event = |id: Option<&str>| InstallDone {
            major: "10.11".into(),
            operation_id: id.map(str::to_string),
            ok: true,
            error: None,
        };
        assert!(!matches_install(&event(None), "current"));
        assert!(!matches_install(&event(Some("previous")), "current"));
        assert!(matches_install(&event(Some("current")), "current"));
    }
}
