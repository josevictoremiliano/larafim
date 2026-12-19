use super::{NoArgs, ToolError, ToolResult, Tools, output};
use larafim_core::DbConnection;
use std::path::PathBuf;
use tauri::{AppHandle, Manager};

#[derive(serde::Deserialize, larafim_mcp::schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "larafim_mcp::schemars")]
struct ProjectArgs {
    project_id: PathBuf,
}

#[derive(serde::Deserialize, larafim_mcp::schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "larafim_mcp::schemars")]
struct ConnectionArgs {
    id: String,
}

#[derive(serde::Deserialize, serde::Serialize, larafim_mcp::schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "larafim_mcp::schemars")]
struct ConnectionSaveArgs {
    id: Option<String>,
    name: String,
    kind: ConnectionKind,
    host: String,
    port: u16,
    user: String,
    /// Senha (só com o Acesso completo). Sem ela, a senha salva é mantida.
    #[serde(default)]
    password: Option<String>,
    /// Pasta com os programas do servidor, como mysqldump.exe (só com o Acesso completo).
    #[serde(default)]
    client_dir: Option<PathBuf>,
}

impl ConnectionSaveArgs {
    /// Senha entra em texto puro e a pasta escolhe executáveis.
    fn needs_full_access(&self) -> bool {
        self.password.is_some() || self.client_dir.is_some()
    }
}

#[derive(serde::Deserialize, serde::Serialize, larafim_mcp::schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
#[schemars(crate = "larafim_mcp::schemars")]
enum ConnectionKind {
    Mysql,
    Mariadb,
}

fn error(_: String) -> ToolError {
    ToolError::new("error", "Não foi possível concluir a operação de banco.")
}

async fn connections_list(app: AppHandle, _: NoArgs) -> ToolResult {
    output(crate::dbconn::db_connections(app))
}

async fn connections_detect(app: AppHandle, _: NoArgs) -> ToolResult {
    output(crate::dbconn::db_detect(app).await)
}

/// Com o Acesso completo a IA vê o motivo real; sem ele, só a frase genérica.
fn detail(app: &AppHandle) -> impl Fn(String) -> ToolError + use<> {
    let full = super::full_access(app);
    move |message| if full { ToolError::new("error", message) } else { error(message) }
}

async fn connection_test(app: AppHandle, args: ConnectionArgs) -> ToolResult {
    let detail = detail(&app);
    let connection = crate::dbconn::find(&app, &args.id).map_err(&detail)?;
    let client = crate::dbconn::client_for(&app, &connection).map_err(&detail)?;
    output(client.version().await.map_err(&detail)?)
}

/// Testa os dados antes de salvar, como o botão Testar do diálogo.
async fn connection_try(app: AppHandle, args: ConnectionSaveArgs) -> ToolResult {
    super::require_full_access(&app)?;
    let saved = app.state::<crate::AppState>().config.lock().unwrap().db_connections.clone();
    let connection = prepare_connection(args, &saved)?;
    let detail = detail(&app);
    let client = crate::dbconn::client_for(&app, &connection).map_err(&detail)?;
    Ok(serde_json::json!({"version": client.version().await.map_err(&detail)?}))
}

fn prepare_connection(
    args: ConnectionSaveArgs,
    connections: &[DbConnection],
) -> Result<DbConnection, ToolError> {
    let existing = args
        .id
        .as_ref()
        .map(|id| {
            connections
                .iter()
                .find(|connection| connection.id == *id)
                .ok_or_else(|| ToolError::new("not_found", "Conexão não encontrada."))
        })
        .transpose()?;
    if args.client_dir.as_ref().is_some_and(|dir| !dir.is_absolute()) {
        return Err(ToolError::new("invalid_input", "client_dir precisa ser um caminho absoluto."));
    }
    let (new_password, new_client_dir) = (args.password.is_some(), args.client_dir.is_some());
    let input =
        serde_json::from_value(serde_json::to_value(args).map_err(|_| error(String::new()))?)
            .map_err(|_| ToolError::new("invalid_input", "Conexão inválida."))?;
    let mut connection = crate::dbconn::to_connection(input, connections)
        .map_err(|_| ToolError::new("invalid_input", "Conexão inválida."))?;
    if let Some(existing) = existing {
        // A senha salva não vai para outro servidor: ele precisa de uma senha nova.
        if !new_password
            && !existing.password_protected.is_empty()
            && (existing.kind != connection.kind
                || existing.host != connection.host
                || existing.port != connection.port
                || existing.user != connection.user)
        {
            return Err(ToolError::new(
                "needs_user",
                "Altere o destino da conexão com senha pela interface do Larafim.",
            ));
        }
        if !new_client_dir {
            connection.client_dir = existing.client_dir.clone();
        }
    }
    Ok(connection)
}

async fn connection_save(app: AppHandle, args: ConnectionSaveArgs) -> ToolResult {
    if args.needs_full_access() {
        super::require_full_access(&app)?;
    }
    let state = app.state::<crate::AppState>();
    let mut cfg = state.config.lock().unwrap();
    let connection = prepare_connection(args, &cfg.db_connections)?;
    let id = crate::dbconn::save_connection(&app, &mut cfg, connection).map_err(error)?;
    output(serde_json::json!({"id": id}))
}

async fn adminer_url(app: AppHandle, _: NoArgs) -> ToolResult {
    output(serde_json::json!({"url": crate::services::adminer_url(&app)}))
}

async fn backups_path(app: AppHandle, args: ProjectArgs) -> ToolResult {
    let path = super::projects::registered_path(&app, &args.project_id)?;
    let cfg = crate::services::project_config(&app, &path).map_err(error)?;
    let dir = app
        .state::<crate::AppState>()
        .paths
        .backups_dir()
        .join(cfg.domain);
    output(serde_json::json!({"path": dir}))
}

async fn project_own_db_suggest_port(app: AppHandle, args: ProjectArgs) -> ToolResult {
    let path = super::projects::registered_path(&app, &args.project_id)?;
    output(crate::services::suggest_own_port(app, path))
}

async fn project_own_db_start(app: AppHandle, args: ProjectArgs) -> ToolResult {
    let path = super::projects::registered_path(&app, &args.project_id)?;
    let detail = detail(&app);
    crate::services::own_start(app, path).await.map_err(detail)?;
    output(())
}

async fn project_own_db_stop(app: AppHandle, args: ProjectArgs) -> ToolResult {
    let path = super::projects::registered_path(&app, &args.project_id)?;
    let detail = detail(&app);
    crate::services::own_stop(app, path).await.map_err(detail)?;
    output(())
}

async fn db_backups(app: AppHandle, args: ProjectArgs) -> ToolResult {
    let path = super::projects::registered_path(&app, &args.project_id)?;
    output(crate::services::db_backups(app, path).map_err(error)?)
}

#[derive(serde::Deserialize, larafim_mcp::schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "larafim_mcp::schemars")]
struct MailPreviewArgs {
    project_id: PathBuf,
    #[serde(default)]
    kind: MailKind,
}

#[derive(serde::Deserialize, larafim_mcp::schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "larafim_mcp::schemars")]
struct MailApplyArgs {
    project_id: PathBuf,
    /// Token da prévia. Só pode faltar com o Acesso completo ligado.
    #[serde(default)]
    confirmation_token: String,
    #[serde(default)]
    kind: MailKind,
}

#[derive(Default, serde::Deserialize, larafim_mcp::schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
#[schemars(crate = "larafim_mcp::schemars")]
enum MailKind {
    #[default]
    Mailpit,
    None,
}

fn mail_snapshot(before: &str, after: &str, project: &larafim_core::ProjectConfig) -> serde_json::Value {
    use sha2::{Digest, Sha256};
    serde_json::json!({"kind": "mailpit", "before": Sha256::digest(before.as_bytes()).to_vec(),
        "after": Sha256::digest(after.as_bytes()).to_vec(), "project": project})
}

fn mail_target(path: &std::path::Path) -> String {
    format!("project:{}", path.display().to_string().replace('/', "\\").to_lowercase())
}

async fn mail_preview(app: AppHandle, args: MailPreviewArgs) -> ToolResult {
    let path = super::projects::registered_path(&app, &args.project_id)?;
    let guard = crate::project_env::lock(&path).await.map_err(error)?;
    let project = crate::services::project_config(&app, guard.path()).map_err(error)?;
    if matches!(args.kind, MailKind::None) {
        return super::confirmations::preview(
            &app, "project_mail_apply", &mail_target(&path), &unmanaged_mail_snapshot(&project),
            serde_json::json!({"service": "none", "env_keys": [], "effects": [
                larafim_core::t!("Desvincular o Mailpit do projeto"),
            ]}),
        );
    }
    if !larafim_core::envfile::env_path(guard.path()).is_file() {
        return Err(ToolError::new("not_found", larafim_core::t!("o projeto não tem arquivo .env")));
    }
    let before = larafim_core::envfile::read_project(guard.path()).map_err(|_| error(String::new()))?;
    let (after, diff) = larafim_core::envfile::apply(&before, &crate::tools::mail_changes("mailpit"));
    let keys: Vec<_> = diff.into_iter().map(|line| line.key).collect();
    super::confirmations::preview(&app, "project_mail_apply", &mail_target(&path),
        &mail_snapshot(&before, &after, &project),
        serde_json::json!({"service": "mailpit", "env_keys": keys, "effects": [
            larafim_core::t!("Atualizar o .env e preservar a cópia"),
            larafim_core::t!("Iniciar Mailpit"),
            larafim_core::t!("Vincular serviço ao projeto"),
        ]}))
}

fn unmanaged_mail_snapshot(project: &larafim_core::ProjectConfig) -> serde_json::Value {
    serde_json::json!({"kind": "none", "project": project})
}

async fn mail_apply(app: AppHandle, args: MailApplyArgs) -> ToolResult {
    let path = super::projects::registered_path(&app, &args.project_id)?;
    let guard = crate::project_env::lock(&path).await.map_err(error)?;
    let project = crate::services::project_config(&app, guard.path()).map_err(error)?;
    if matches!(args.kind, MailKind::None) {
        super::confirmations::consume(
            &app, &args.confirmation_token, "project_mail_apply", &mail_target(&path),
            &unmanaged_mail_snapshot(&project),
        )?;
        crate::tools::project_mail_apply_locked(app, &guard, "none".into()).await.map_err(error)?;
        return output(());
    }
    let mut confirmation_error = None;
    let applied = crate::tools::project_mail_apply_if_matches(app.clone(), &guard, "mailpit", |before, after| {
        match super::confirmations::consume(&app, &args.confirmation_token, "project_mail_apply", &mail_target(&path), &mail_snapshot(before, after, &project)) {
            Ok(()) => true,
            Err(err) => { confirmation_error = Some(err); false }
        }
    }).await.map_err(|_| ToolError::new("command_failed", "A aplicação falhou. Confira o estado do projeto no Larafim."))?;
    if let Some(err) = confirmation_error { return Err(err); }
    if !applied { return Err(ToolError::new("confirmation_stale", "A prévia mudou. Gere outra.")); }
    output(())
}

#[derive(serde::Deserialize, larafim_mcp::schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "larafim_mcp::schemars")]
struct StoragePreviewArgs { project_id: PathBuf, kind: StorageKind }

#[derive(serde::Deserialize, larafim_mcp::schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "larafim_mcp::schemars")]
struct StorageApplyArgs { project_id: PathBuf, kind: StorageKind, #[serde(default)] confirmation_token: String }

#[derive(serde::Deserialize, larafim_mcp::schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
#[schemars(crate = "larafim_mcp::schemars")]
enum StorageKind { S3, None }

fn configured_s3_secret(app: &AppHandle) -> Result<Option<String>, ToolError> {
    let encrypted = app.state::<crate::AppState>().config.lock().unwrap().s3_secret.clone();
    // Sem credencial ainda: com o Acesso completo ela é gerada, como na interface.
    if encrypted.is_none() && super::full_access(app) {
        return crate::s3::secret(app).map(Some).map_err(|message| ToolError::new("error", message));
    }
    encrypted.map(|value| crate::secret::unprotect(&value)
        .map_err(|_| ToolError::new("needs_user", "A credencial S3 existente não pode ser lida. Confira a configuração no Larafim."))).transpose()
}

fn storage_snapshot(project: &larafim_core::ProjectConfig, kind: &str, before: &str, after: &str, secret: Option<&str>) -> serde_json::Value {
    use sha2::{Digest, Sha256};
    serde_json::json!({"kind": kind, "project": project,
        "before": Sha256::digest(before.as_bytes()).to_vec(),
        "after": Sha256::digest(after.as_bytes()).to_vec(),
        "credential": secret.map(|s| Sha256::digest(s.as_bytes()).to_vec())})
}

async fn storage_preview(app: AppHandle, args: StoragePreviewArgs) -> ToolResult {
    let path = super::projects::registered_path(&app, &args.project_id)?;
    let guard = crate::project_env::lock(&path).await.map_err(error)?;
    let project = crate::services::project_config(&app, guard.path()).map_err(error)?;
    if matches!(args.kind, StorageKind::None) {
        return super::confirmations::preview(&app, "project_storage_apply", &mail_target(&path),
            &storage_snapshot(&project, "none", "", "", None),
            serde_json::json!({"service": "none", "effects": ["Desvincular o storage do projeto"]}));
    }
    let bucket = larafim_runtimes::s3::bucket_name(&project.domain);
    let secret = configured_s3_secret(&app)?;
    if secret.is_none() {
        return Ok(serde_json::json!({"service":"s3", "bucket":bucket, "needs_user":true,
            "effects":["Gerar e salvar credencial S3 na interface", "Iniciar S3", "Criar ou confirmar bucket", "Atualizar .env e preservar cópia", "Vincular storage ao projeto"]}));
    }
    if !larafim_core::envfile::env_path(guard.path()).is_file() {
        return Err(ToolError::new("not_found", "O projeto não possui .env."));
    }
    let before = larafim_core::envfile::read_project(guard.path()).map_err(|_| error(String::new()))?;
    let (after, diff) = larafim_core::envfile::apply(&before, &crate::s3::changes(&bucket, secret.as_deref().unwrap()));
    let keys: Vec<_> = diff.into_iter().map(|line| line.key).collect();
    super::confirmations::preview(&app, "project_storage_apply", &mail_target(&path),
        &storage_snapshot(&project, "s3", &before, &after, secret.as_deref()),
        serde_json::json!({"service":"s3", "bucket":bucket, "env_keys":keys,
            "effects":["Iniciar S3", "Criar ou confirmar bucket", "Atualizar .env e preservar cópia", "Vincular storage ao projeto"]}))
}

async fn storage_apply(app: AppHandle, args: StorageApplyArgs) -> ToolResult {
    let path = super::projects::registered_path(&app, &args.project_id)?;
    let guard = crate::project_env::lock(&path).await.map_err(error)?;
    let project = crate::services::project_config(&app, guard.path()).map_err(error)?;
    if matches!(args.kind, StorageKind::None) {
        super::confirmations::consume(&app, &args.confirmation_token, "project_storage_apply", &mail_target(&path),
            &storage_snapshot(&project, "none", "", "", None))?;
        crate::s3::project_storage_apply_locked(app, &guard, "none".into()).await
            .map_err(|_| ToolError::new("command_failed", "Não foi possível desvincular o storage."))?;
        return output(());
    }
    let secret = configured_s3_secret(&app)?.ok_or_else(|| ToolError::new("needs_user", "Configure a credencial S3 pela interface e gere outra prévia."))?;
    if !larafim_core::envfile::env_path(guard.path()).is_file() {
        return Err(ToolError::new("not_found", "O projeto não possui .env."));
    }
    let bucket = larafim_runtimes::s3::bucket_name(&project.domain);
    let changes = crate::s3::changes(&bucket, &secret);
    let before = larafim_core::envfile::read_project(guard.path()).map_err(|_| error(String::new()))?;
    let (after, _) = larafim_core::envfile::apply(&before, &changes);
    let expected = storage_snapshot(&project, "s3", &before, &after, Some(&secret));
    super::confirmations::consume(&app, &args.confirmation_token, "project_storage_apply", &mail_target(&path), &expected)?;
    crate::s3::start_s3_with_secret(&app, &secret).await.map_err(|_| ToolError::new("command_failed", "Não foi possível iniciar o S3; o arquivo .env não foi alterado."))?;
    if configured_s3_secret(&app)?.as_deref() != Some(secret.as_str()) {
        return Err(ToolError::new("confirmation_stale", "A credencial S3 mudou; o serviço pode ter sido iniciado. Gere outra prévia."));
    }
    let client = larafim_runtimes::http_client().map_err(|_| ToolError::new("command_failed", "O S3 foi iniciado, mas não foi possível preparar o cliente."))?;
    larafim_runtimes::s3::create_bucket(&client, crate::s3::S3_API_PORT, crate::s3::S3_ACCESS, &secret, &bucket).await
        .map_err(|_| ToolError::new("command_failed", "A criação do bucket falhou ou não pode ser confirmada; o .env não foi alterado."))?;
    let current_project = crate::services::project_config(&app, guard.path()).map_err(|_| ToolError::new("partial_failure", "O bucket pode ter sido criado; não foi possível verificar o projeto. O .env não foi alterado."))?;
    let current_secret = configured_s3_secret(&app).map_err(|_| ToolError::new("partial_failure", "O bucket pode ter sido criado; não foi possível verificar a credencial. O .env não foi alterado."))?;
    let applied = larafim_core::envfile::write_if_matches(guard.path(), &changes, |current, proposed| {
        storage_snapshot(&current_project, "s3", current, proposed, current_secret.as_deref()) == expected
    }).map_err(|_| ToolError::new("partial_failure", "O bucket pode ter sido criado, mas a gravação do .env falhou. Confira o projeto."))?;
    if applied.is_none() {
        return Err(ToolError::new("partial_failure", "O bucket pode ter sido criado, mas a prévia mudou. O .env não foi alterado; gere outra prévia."));
    }
    crate::tools::env_changed(&app, guard.path());
    crate::tools::update_project(&app, guard.path(), |p| p.storage = Some("s3".into()))
        .map_err(|_| ToolError::new("partial_failure", "O bucket e o .env foram preparados, mas o vínculo ao projeto falhou."))?;
    output(())
}

#[derive(serde::Deserialize, larafim_mcp::schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "larafim_mcp::schemars")]
struct RemoveConnectionArgs { id: String, #[serde(default)] confirmation_token: String }

fn connection_removal_snapshot(connection: &DbConnection, projects: &[larafim_core::ProjectConfig]) -> serde_json::Value {
    use sha2::{Digest, Sha256};
    let connection_hash = Sha256::digest(serde_json::to_vec(connection).expect("DbConnection serializavel"));
    let users: Vec<_> = projects.iter().filter(|p| p.database.as_deref() == Some(&format!("external:{}", connection.id)))
        .map(|p| (&p.path, &p.domain)).collect();
    serde_json::json!({"connection": connection_hash.to_vec(), "users": users})
}

async fn connection_remove_preview(app: AppHandle, args: ConnectionArgs) -> ToolResult {
    let state = app.state::<crate::AppState>();
    let projects = state.projects.lock().unwrap();
    let config = state.config.lock().unwrap();
    let connection = config.db_connections.iter().find(|c| c.id == args.id)
        .ok_or_else(|| ToolError::new("not_found", larafim_core::t!("conexão não encontrada")))?;
    let users: Vec<_> = projects.projects.iter().filter(|p| p.database.as_deref() == Some(&format!("external:{}", connection.id)))
        .map(|p| p.domain.clone()).collect();
    super::confirmations::preview(&app, "connection_remove", &format!("connection:{}", args.id),
        &connection_removal_snapshot(connection, &projects.projects),
        serde_json::json!({"name":connection.name, "used_by":users,
            "effect":larafim_core::t!("Remover a conexão salva; bancos e dados permanecem") }))
}

async fn connection_remove(app: AppHandle, args: RemoveConnectionArgs) -> ToolResult {
    let mut confirmation_error = None;
    let removed = crate::dbconn::remove_if_matches(&app, &args.id, |connection, projects| {
        match super::confirmations::consume(&app, &args.confirmation_token, "connection_remove", &format!("connection:{}", args.id), &connection_removal_snapshot(connection, projects)) {
            Ok(()) => true,
            Err(err) => { confirmation_error = Some(err); false }
        }
    }).map_err(|_| ToolError::new("command_failed", larafim_core::t!("Não foi possível remover a conexão; verifique se algum projeto a utiliza.")))?;
    if let Some(err) = confirmation_error { return Err(err); }
    if !removed { return Err(ToolError::new("confirmation_stale", larafim_core::t!("A prévia mudou. Gere outra."))); }
    output(())
}

// `flatten` não combina com `deny_unknown_fields`: os campos vão repetidos.
#[derive(serde::Deserialize, larafim_mcp::schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "larafim_mcp::schemars")]
struct DbChoice {
    project_id: PathBuf,
    kind: DbKind,
    /// Conexão salva (id de connections_list). Só com `external`.
    #[serde(default)]
    connection_id: Option<String>,
    /// Versão (ex.: 11.8) e porta do MariaDB próprio. Só com `mariadb-own`.
    #[serde(default)]
    own: Option<OwnChoice>,
}

#[derive(serde::Deserialize, larafim_mcp::schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "larafim_mcp::schemars")]
struct ConfirmDbChoice {
    project_id: PathBuf,
    kind: DbKind,
    #[serde(default)]
    connection_id: Option<String>,
    #[serde(default)]
    own: Option<OwnChoice>,
    /// Token da prévia. Só pode faltar com o Acesso completo ligado.
    #[serde(default)]
    confirmation_token: String,
}

#[derive(Clone, serde::Deserialize, larafim_mcp::schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "larafim_mcp::schemars")]
struct OwnChoice {
    version: String,
    port: u16,
}

#[derive(Clone, Copy, PartialEq, serde::Deserialize, larafim_mcp::schemars::JsonSchema)]
#[serde(rename_all = "kebab-case")]
#[schemars(crate = "larafim_mcp::schemars")]
enum DbKind { None, Sqlite, Mariadb, MariadbOwn, Postgres, External }

/// Escolha conferida: o texto que o núcleo entende ("external:<id>") e o banco próprio.
fn db_selection(kind: DbKind, connection_id: Option<&str>, own: Option<&OwnChoice>) -> Result<(String, Option<crate::services::OwnDb>), ToolError> {
    let invalid = |message: &str| Err(ToolError::new("invalid_input", message));
    if connection_id.is_some() != (kind == DbKind::External) {
        return invalid("Informe connection_id só com kind external.");
    }
    if own.is_some() != (kind == DbKind::MariadbOwn) {
        return invalid("Informe own (versão e porta) só com kind mariadb-own.");
    }
    // A versão vira nome de pasta.
    if let Some(own) = own
        && (own.port < 1024 || !own.version.split_once('.').is_some_and(|(a, b)| [a, b].iter().all(|p| (1..=3).contains(&p.len()) && p.bytes().all(|c| c.is_ascii_digit()))))
    {
        return invalid("Versão ou porta inválida (ex.: 11.8 e uma porta de 1024 a 65535).");
    }
    let name = match kind {
        DbKind::None => "none".into(),
        DbKind::Sqlite => "sqlite".into(),
        DbKind::Mariadb => "mariadb".into(),
        DbKind::MariadbOwn => "mariadb-own".into(),
        DbKind::Postgres => "postgres".into(),
        DbKind::External => format!("external:{}", connection_id.unwrap_or_default()),
    };
    Ok((name, own.map(|o| crate::services::OwnDb { version: o.version.clone(), port: o.port })))
}

/// O que a prévia amarra: projeto, escolha e o `.env` de antes e de depois.
fn db_snapshot(app: &AppHandle, path: &std::path::Path, kind: &str, own: Option<&crate::services::OwnDb>) -> ToolResult {
    use sha2::{Digest, Sha256};
    let cfg = crate::services::project_config(app, path).map_err(error)?;
    let before = larafim_core::envfile::read_project(path).unwrap_or_default();
    let changes = crate::services::changes_for(app, path, &cfg.domain, kind, own).map_err(|m| ToolError::new("invalid_input", m))?;
    let (after, _) = larafim_core::envfile::apply(&before, &changes);
    Ok(serde_json::json!({"kind": kind, "own": own, "project": cfg,
        "before": Sha256::digest(before.as_bytes()).to_vec(), "after": Sha256::digest(after.as_bytes()).to_vec()}))
}

async fn project_db_preview(app: AppHandle, args: DbChoice) -> ToolResult {
    let path = super::projects::registered_path(&app, &args.project_id)?;
    let (kind, own) = db_selection(args.kind, args.connection_id.as_deref(), args.own.as_ref())?;
    let guard = crate::project_env::lock(&path).await.map_err(error)?;
    let snapshot = db_snapshot(&app, guard.path(), &kind, own.as_ref())?;
    // Mesma prévia da interface: a senha já vem mascarada.
    let effect = output(crate::services::project_db_preview(app.clone(), guard.path().to_path_buf(), kind.clone(), own)
        .map_err(|m| ToolError::new("invalid_input", m))?)?;
    let mut effects = vec![if kind == "none" { larafim_core::t!("Desvincular o banco do projeto") } else { larafim_core::t!("Vincular serviço ao projeto") }];
    if kind != "none" {
        effects.push(larafim_core::t!("Atualizar o .env e preservar a cópia"));
    }
    super::confirmations::preview(&app, "project_db_apply", &mail_target(&path), &snapshot,
        serde_json::json!({"kind": kind, "effects": effects, "env": effect}))
}

async fn project_db_apply(app: AppHandle, args: ConfirmDbChoice) -> ToolResult {
    let path = super::projects::registered_path(&app, &args.project_id)?;
    let (kind, own) = db_selection(args.kind, args.connection_id.as_deref(), args.own.as_ref())?;
    let guard = crate::project_env::lock(&path).await.map_err(error)?;
    let snapshot = db_snapshot(&app, guard.path(), &kind, own.as_ref())?;
    super::confirmations::consume(&app, &args.confirmation_token, "project_db_apply", &mail_target(&path), &snapshot)?;
    let full = super::full_access(&app);
    crate::services::project_db_apply_locked(app, &guard, kind.clone(), own).await
        .map_err(|e| super::command_failed(full, &e, &larafim_core::t!("Não foi possível trocar o banco. Confira o estado do projeto.")))?;
    Ok(serde_json::json!({"kind": kind}))
}

async fn db_backup(app: AppHandle, args: ProjectArgs) -> ToolResult {
    let path = super::projects::registered_path(&app, &args.project_id)?;
    let detail = detail(&app);
    let file = crate::services::db_backup(app, path).await.map_err(detail)?;
    Ok(serde_json::json!({"name": file.file_name().map(|n| n.to_string_lossy()), "file": file}))
}

#[derive(serde::Deserialize, larafim_mcp::schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "larafim_mcp::schemars")]
struct RestoreArgs {
    project_id: PathBuf,
    /// Nome do arquivo, como em db_backups.
    name: String,
}

#[derive(serde::Deserialize, larafim_mcp::schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "larafim_mcp::schemars")]
struct ConfirmRestore {
    project_id: PathBuf,
    name: String,
    /// Token da prévia. Só pode faltar com o Acesso completo ligado.
    #[serde(default)]
    confirmation_token: String,
}

/// O nome só escolhe um item da lista: nunca vira caminho.
fn pick_backup(list: &serde_json::Value, name: &str) -> Result<serde_json::Value, ToolError> {
    list.as_array().into_iter().flatten().find(|item| item["name"] == name).cloned()
        .ok_or_else(|| ToolError::new("not_found", "Backup não encontrado. Confira db_backups."))
}

fn backup_item(app: &AppHandle, path: &std::path::Path, name: &str) -> Result<(serde_json::Value, serde_json::Value), ToolError> {
    let project = crate::services::project_config(app, path).map_err(error)?;
    let list = output(crate::services::db_backups(app.clone(), path.to_path_buf()).map_err(error)?)?;
    let item = pick_backup(&list, name)?;
    let snapshot = serde_json::json!({"backup": item, "database": project.database, "domain": project.domain});
    Ok((item, snapshot))
}

async fn db_restore_preview(app: AppHandle, args: RestoreArgs) -> ToolResult {
    let path = super::projects::registered_path(&app, &args.project_id)?;
    let (item, snapshot) = backup_item(&app, &path, &args.name)?;
    super::confirmations::preview(&app, "db_restore", &mail_target(&path), &snapshot,
        serde_json::json!({"backup": item, "replaces_tables_in_backup": true}))
}

async fn db_restore(app: AppHandle, args: ConfirmRestore) -> ToolResult {
    let path = super::projects::registered_path(&app, &args.project_id)?;
    let (item, snapshot) = backup_item(&app, &path, &args.name)?;
    super::confirmations::consume(&app, &args.confirmation_token, "db_restore", &mail_target(&path), &snapshot)?;
    let file = item["file"].as_str().map(PathBuf::from).ok_or_else(|| error(String::new()))?;
    let detail = detail(&app);
    crate::services::db_restore(app, path, file).await.map_err(detail)?;
    Ok(serde_json::json!({"restored": args.name}))
}

pub(super) fn register(tools: &mut Tools) {
    tools.add("connection_remove_preview", "Prévia da remoção da conexão", "Mostra os projetos que usam a conexão.", true, connection_remove_preview);
    tools.add("connection_remove", "Remover conexão", "Remove conexão sem projetos vinculados após confirmação.", false, connection_remove);
    tools.add("project_db_preview", "Prévia da troca de banco", "Mostra o que muda no .env ao vincular o projeto a um banco ou desvincular.", true, project_db_preview);
    tools.add("project_db_apply", "Trocar banco do projeto", "Vincula o projeto a SQLite, MariaDB, PostgreSQL, MariaDB próprio ou conexão salva, ou desvincula, após confirmar a prévia.", false, project_db_apply);
    tools.add("project_storage_preview", "Prévia do storage", "Mostra os efeitos da configuração S3 sem revelar a credencial.", true, storage_preview);
    tools.add("project_storage_apply", "Configurar storage", "Aplica a prévia confirmada do storage.", false, storage_apply);
    tools.add("project_mail_preview", "Prévia do Mailpit", "Mostra os efeitos de vincular ou desvincular o Mailpit.", true, mail_preview);
    tools.add("project_mail_apply", "Configurar Mailpit no projeto", "Vincula ou desvincula o Mailpit após confirmar a prévia.", false, mail_apply);
    tools.add_task("db_backup", "Fazer backup do banco", "Liga o banco do projeto se precisar e grava um arquivo .sql na pasta de backups.", |args: &ProjectArgs| mail_target(&args.project_id), db_backup);
    tools.add("db_restore_preview", "Prévia da restauração", "Mostra qual backup será restaurado no banco do projeto.", true, db_restore_preview);
    tools.add_task("db_restore", "Restaurar backup", "Restaura um backup do projeto após confirmar a prévia. Substitui as tabelas que estão no arquivo.", |args: &ConfirmRestore| mail_target(&args.project_id), db_restore);
    tools.add("connection_try", "Testar dados de conexão", "Testa servidor, usuário e senha antes de salvar. Precisa do Acesso completo.", true, connection_try);
    tools.add(
        "connection_test",
        "Testar conexão salva",
        "Testa conexão salva usando sua credencial protegida.",
        true,
        connection_test,
    );
    tools.add(
        "connection_save",
        "Salvar conexão",
        "Cria ou edita conexões. Senha e pasta de executáveis só com o Acesso completo; sem ele, ficam na interface.",
        false,
        connection_save,
    );
    tools.add(
        "adminer_url",
        "Consultar URL do Adminer",
        "Retorna a URL configurada sem iniciar serviços.",
        true,
        adminer_url,
    );
    tools.add(
        "backups_path",
        "Consultar pasta de backups",
        "Retorna o caminho de backups do projeto cadastrado.",
        true,
        backups_path,
    );
    tools.add(
        "connections_list",
        "Listar conexões",
        "Lista conexões sem revelar senhas.",
        true,
        connections_list,
    );
    tools.add(
        "connections_detect",
        "Detectar bancos",
        "Detecta servidores locais conhecidos.",
        true,
        connections_detect,
    );
    tools.add(
        "project_own_db_suggest_port",
        "Sugerir porta",
        "Sugere porta para MariaDB do projeto.",
        true,
        project_own_db_suggest_port,
    );
    tools.add(
        "project_own_db_start",
        "Iniciar banco do projeto",
        "Inicia MariaDB próprio configurado.",
        false,
        project_own_db_start,
    );
    tools.add(
        "project_own_db_stop",
        "Parar banco do projeto",
        "Para MariaDB próprio configurado.",
        false,
        project_own_db_stop,
    );
    tools.add(
        "db_backups",
        "Listar backups",
        "Lista backups do projeto cadastrado.",
        true,
        db_backups,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn removal_snapshot_binds_connection_and_project_usage() {
        let connection = DbConnection { id:"fixture".into(), name:"Fixture".into(), kind:"mysql".into(), host:"localhost".into(), port:3306, user:"root".into(), password_protected:"protected-fixture".into(), client_dir:None };
        let mut project: larafim_core::ProjectConfig = serde_json::from_value(serde_json::json!({"path":"fixture", "domain":"fixture", "docroot":"", "node":false, "online":false})).unwrap();
        let original = connection_removal_snapshot(&connection, std::slice::from_ref(&project));
        assert!(!original.to_string().contains("protected-fixture"));
        project.database = Some("external:fixture".into());
        assert_ne!(original, connection_removal_snapshot(&connection, &[project]));
        let mut changed = connection.clone(); changed.host = "different".into();
        assert_ne!(original, connection_removal_snapshot(&changed, &[]));
        assert!(serde_json::from_value::<DbChoice>(serde_json::json!({"project_id":"fixture", "kind":"../bad"})).is_err());
    }

    #[test]
    fn storage_rejects_external_env_change_before_write() {
        let dir = std::env::temp_dir().join(format!("larafim-s3-test-{}-{}", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        std::fs::create_dir(&dir).unwrap();
        let env = dir.join(".env");
        std::fs::write(&env, "AWS_BUCKET=old\n").unwrap();
        let project: larafim_core::ProjectConfig = serde_json::from_value(serde_json::json!({"path":"fixture", "domain":"fixture", "docroot":"", "node":false, "online":false})).unwrap();
        let changes = crate::s3::changes("fixture", "secret-fixture");
        let before = larafim_core::envfile::read_project(&dir).unwrap();
        let (after, _) = larafim_core::envfile::apply(&before, &changes);
        let expected = storage_snapshot(&project, "s3", &before, &after, Some("secret-fixture"));
        std::fs::write(&env, "AWS_BUCKET=changed\n").unwrap();
        let result = larafim_core::envfile::write_if_matches(&dir, &changes, |old, new| storage_snapshot(&project, "s3", old, new, Some("secret-fixture")) == expected).unwrap();
        assert!(result.is_none());
        assert_eq!(std::fs::read_to_string(&env).unwrap(), "AWS_BUCKET=changed\n");
        assert!(!dir.join(larafim_core::envfile::BACKUP_NAME).exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn storage_snapshot_binds_project_texts_and_credential() {
        let project: larafim_core::ProjectConfig = serde_json::from_value(serde_json::json!({"path":"fixture", "domain":"fixture", "docroot":"", "node":false, "online":false})).unwrap();
        let snapshot = storage_snapshot(&project, "s3", "OLD=1", "NEW=1", Some("secret-fixture"));
        assert!(!snapshot.to_string().contains("secret-fixture"));
        assert_ne!(snapshot, storage_snapshot(&project, "s3", "OLD=2", "NEW=1", Some("secret-fixture")));
        assert_ne!(snapshot, storage_snapshot(&project, "s3", "OLD=1", "NEW=2", Some("secret-fixture")));
        assert_ne!(snapshot, storage_snapshot(&project, "s3", "OLD=1", "NEW=1", Some("other")));
        assert_ne!(snapshot, storage_snapshot(&project, "none", "", "", None));
        assert!(serde_json::from_value::<StoragePreviewArgs>(serde_json::json!({"project_id":"fixture", "kind":"../../bad"})).is_err());
    }

    #[test]
    fn mail_snapshot_binds_both_texts_without_exposing_secrets() {
        let project: larafim_core::ProjectConfig = serde_json::from_value(serde_json::json!({"path": "fixture", "domain": "fixture", "docroot": "", "node": false, "online": false})).unwrap();
        let snapshot = mail_snapshot("MAIL_PASSWORD=secret-fixture", "MAIL_PASSWORD=null", &project);
        assert!(!snapshot.to_string().contains("secret-fixture"));
        assert_ne!(snapshot, mail_snapshot("MAIL_PASSWORD=changed", "MAIL_PASSWORD=null", &project));
        assert_ne!(snapshot, mail_snapshot("MAIL_PASSWORD=secret-fixture", "MAIL_PASSWORD=changed", &project));
        assert_ne!(snapshot, unmanaged_mail_snapshot(&project));
        assert!(serde_json::from_value::<MailPreviewArgs>(serde_json::json!({"project_id":"fixture", "kind":"../../bad"})).is_err());
    }

    #[test]
    fn connection_save_gates_password_and_client_directory() {
        let input = serde_json::json!({
            "id": null, "name": "local", "kind": "mysql", "host": "localhost",
            "port": 3306, "user": "root"
        });
        assert!(serde_json::from_value::<ConnectionSaveArgs>(input.clone()).is_ok());
        assert!(!serde_json::from_value::<ConnectionSaveArgs>(input.clone()).unwrap().needs_full_access());
        for (key, value) in [("password", "example"), ("client_dir", "../bin")] {
            let mut gated = input.clone();
            gated[key] = serde_json::json!(value);
            assert!(serde_json::from_value::<ConnectionSaveArgs>(gated).unwrap().needs_full_access());
        }
        let mut relative = input.clone();
        relative["client_dir"] = serde_json::json!("../bin");
        assert_eq!(prepare_connection(serde_json::from_value(relative).unwrap(), &[]).unwrap_err().code, "invalid_input");
        let mut kind = input.clone();
        kind["kind"] = serde_json::json!("mysql;unexpected");
        assert!(serde_json::from_value::<ConnectionSaveArgs>(kind).is_err());
    }

    #[test]
    fn db_choice_refuses_hostile_version_port_and_mixed_fields() {
        let own = |version: &str, port| OwnChoice { version: version.into(), port };
        assert_eq!(db_selection(DbKind::MariadbOwn, None, Some(&own("11.8", 3310))).unwrap().0, "mariadb-own");
        assert_eq!(db_selection(DbKind::External, Some("loja"), None).unwrap().0, "external:loja");
        for evil in ["", "../11", "11.8/..", "11.8;", "CON", "11", "11.8\r\n"] {
            assert!(db_selection(DbKind::MariadbOwn, None, Some(&own(evil, 3310))).is_err(), "{evil:?}");
        }
        assert!(db_selection(DbKind::MariadbOwn, None, Some(&own("11.8", 80))).is_err());
        assert!(db_selection(DbKind::MariadbOwn, None, None).is_err());
        assert!(db_selection(DbKind::Sqlite, Some("loja"), None).is_err());
        assert!(db_selection(DbKind::External, None, None).is_err());
    }

    #[test]
    fn backup_name_only_selects_from_the_list() {
        let list = serde_json::json!([{"name": "loja-1.sql", "file": r"C:\b\loja-1.sql"}]);
        assert_eq!(pick_backup(&list, "loja-1.sql").unwrap()["file"], r"C:\b\loja-1.sql");
        for evil in ["", "../loja-1.sql", r"C:\b\loja-1.sql", "LOJA-1.sql.", "loja-1.sql:x"] {
            assert!(pick_backup(&list, evil).is_err(), "{evil:?}");
        }
    }

    #[test]
    fn saved_password_stays_bound_to_the_original_endpoint() {
        use serde_json::json;

        let existing = DbConnection {
            id: "local".into(),
            name: "Local".into(),
            kind: "mysql".into(),
            host: "localhost".into(),
            port: 3306,
            user: "dbuser".into(),
            password_protected: "example-placeholder".into(),
            client_dir: Some("fixture-bin".into()),
        };
        let edit = json!({"id":"local", "name":"Novo nome", "kind":"mysql", "host":"localhost", "port":3306, "user":"dbuser"});
        let connections = std::slice::from_ref(&existing);
        let updated =
            prepare_connection(serde_json::from_value(edit.clone()).unwrap(), connections).unwrap();
        assert_eq!(updated.name, "Novo nome");
        assert_eq!(updated.client_dir, existing.client_dir);
        assert_eq!(updated.password_protected, existing.password_protected);
        for (key, value) in [
            ("host", json!("example.invalid")),
            ("port", json!(3307)),
            ("user", json!("another")),
            ("kind", json!("mariadb")),
        ] {
            let mut redirected = edit.clone();
            redirected[key] = value;
            let error =
                prepare_connection(serde_json::from_value(redirected).unwrap(), connections)
                    .unwrap_err();
            assert_eq!(error.code, "needs_user");
        }
    }
}
