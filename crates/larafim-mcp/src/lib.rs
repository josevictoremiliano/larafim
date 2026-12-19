//! Servidor MCP do Larafim (requisitos em `docs/plano/06_ESPECIFICACAO_MCP.md`).
//!
//! Processos de serviços e alterações ficam no aplicativo desktop.

pub mod pipe;
pub use rmcp::schemars;
use larafim_core::{Error, Paths};
use rmcp::handler::server::common::schema_for_input;
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, Implementation, JsonObject, ListToolsResult,
    PaginatedRequestParams, ServerCapabilities, ServerConfig, Tool, ToolAnnotations,
};
use rmcp::schemars::JsonSchema;
use rmcp::service::{RequestContext, RoleServer};
use rmcp::{ErrorData as McpError, ServerHandler};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Clone, Serialize, Deserialize)]
pub struct Feature {
    pub name: String,
    pub title: String,
    pub description: String,
    pub read_only: bool,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct ToolSpec {
    pub feature: Feature,
    input_schema: std::sync::Arc<JsonObject>,
}

impl ToolSpec {
    pub fn new<A: JsonSchema + 'static>(name: &str, title: &str, description: &str, read_only: bool) -> Self {
        Self {
            feature: Feature {
                name: name.into(),
                title: title.into(),
                description: description.into(),
                read_only,
            },
            input_schema: input_schema::<A>(),
        }
    }

    fn into_tool(self) -> Tool {
        let Feature { name, title, description, read_only } = self.feature;
        Tool::new(name, description, self.input_schema)
            .with_annotations(ToolAnnotations::with_title(title).read_only(read_only))
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ToolError {
    pub code: String,
    pub message: String,
}

impl ToolError {
    pub fn new(code: &str, message: impl Into<String>) -> Self {
        Self { code: code.into(), message: message.into() }
    }
}

pub type ToolResult = Result<Value, ToolError>;

pub fn projects_list_spec() -> ToolSpec {
    ToolSpec::new::<NoArgs>(
        "projects_list",
        &larafim_core::t!("Listar projetos"),
        &larafim_core::t!("Lista projetos importados, detectados, ausentes e caminhos ignorados. O campo online é a preferência gravada."),
        true,
    )
}

/// `projects_list` não tem argumentos. O schema é fechado
/// (`additionalProperties: false`) e o serde recusa campos extras antes de
/// a ferramenta ler qualquer coisa; sem `arguments` o rmcp entrega `{}`.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(crate = "rmcp::schemars", deny_unknown_fields)]
pub struct NoArgs {}

/// Valida os argumentos no limite do servidor. O `Parameters<T>` do rmcp
/// recusaria também, mas só com texto livre; aqui a recusa sai no contrato
/// da spec (seção 4.2): `isError` + `structuredContent.code = "invalid_input"`.
fn parse_args<T: DeserializeOwned>(args: JsonObject) -> Result<T, CallToolResult> {
    serde_json::from_value(Value::Object(args)).map_err(|e| error_result("invalid_input", e.to_string()))
}

/// Schema de entrada gerado do mesmo tipo que valida (não pode divergir).
fn input_schema<T: JsonSchema + 'static>() -> std::sync::Arc<JsonObject> {
    schema_for_input::<T>().unwrap_or_else(|e| panic!("schema de entrada inválido em {}: {e}", std::any::type_name::<T>()))
}

/// Códigos estáveis (seção 4.2 da spec). A IA decide por eles; `message`
/// pode vir traduzida.
fn error_code(e: &Error) -> &'static str {
    match e {
        Error::ConfigParse { .. } => "config_unreadable",
        Error::Io { .. } => "io_error",
        Error::NoDataDir => "no_data_dir",
        Error::Invalid(_) => "invalid_input",
        Error::ConfigSerialize(_) => "error",
    }
}

fn error_result(code: &str, message: String) -> CallToolResult {
    CallToolResult::structured_error(json!({ "code": code, "message": message }))
}

#[derive(Clone)]
pub struct LarafimMcp {
    paths: Paths,
}

impl LarafimMcp {
    pub fn new(paths: Paths) -> Self {
        Self { paths }
    }

    async fn projects_list_from_disk(&self, args: JsonObject) -> CallToolResult {
        if let Err(refused) = parse_args::<NoArgs>(args) {
            return refused;
        }
        let paths = self.paths.clone();
        // A varredura toca o disco: fora da thread do protocolo.
        match tokio::task::spawn_blocking(move || larafim_core::store::read_overview(&paths)).await {
            Ok(Ok(overview)) => match serde_json::to_value(&overview) {
                Ok(data) => CallToolResult::structured(with_source(data)),
                Err(e) => error_result("error", e.to_string()),
            },
            Ok(Err(e)) => error_result(error_code(&e), e.to_string()),
            Err(e) => error_result("error", e.to_string()),
        }
    }
}

/// Diz de onde veio o dado, para a IA não confundir com estado ao vivo.
fn with_source(mut data: Value) -> Value {
    if let Value::Object(map) = &mut data {
        map.insert("source".into(), json!("disk"));
    }
    data
}

impl ServerHandler for LarafimMcp {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("larafim", env!("CARGO_PKG_VERSION")).with_title("Larafim"))
            .with_instructions(
                "Larafim gerencia PHP, Node e bancos locais no Windows. Abra o aplicativo para \
                 disponibilizar as operações da instância local. Com o aplicativo fechado, \
                 projects_list consulta os projetos salvos. Ferramentas com confirmation_token pedem \
                 antes a prévia correspondente, a não ser que a pessoa tenha ligado o Acesso completo \
                 em Configurações › MCP. O código full_access_required indica que a função depende \
                 dessa opção; só a pessoa pode ligá-la.",
            )
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, McpError> {
        let specs = match pipe::call(self.paths.root(), &pipe::Request::List).await {
            Ok(Some(Ok(value))) => serde_json::from_value::<Vec<ToolSpec>>(value)
                .map_err(|_| McpError::internal_error("Catálogo MCP inválido.", None))?,
            Ok(None) => vec![projects_list_spec()],
            _ => return Err(McpError::internal_error("Não foi possível consultar o catálogo do Larafim.", None)),
        };
        Ok(ListToolsResult::with_all_items(specs.into_iter().map(ToolSpec::into_tool).collect()))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, McpError> {
        let name = request.name.into_owned();
        let args = request.arguments.unwrap_or_default();
        let request = pipe::Request::Call { name, args };
        match pipe::call(self.paths.root(), &request).await {
            Ok(Some(Ok(value))) => Ok(CallToolResult::structured(match value {
                Value::Object(_) => value,
                _ => json!({ "data": value }),
            }).into()),
            Ok(Some(Err(error))) if error.code == "unknown_tool" => {
                Err(McpError::invalid_params(error.message, None))
            }
            Ok(Some(Err(error))) => Ok(error_result(&error.code, error.message).into()),
            Ok(None) if let pipe::Request::Call { name, args } = request => {
                if name == "projects_list" {
                    return Ok(self.projects_list_from_disk(args).await.into());
                }
                Err(McpError::invalid_params("Ferramenta indisponível. Abra o Larafim e atualize a lista de ferramentas.", None))
            }
            _ => Ok(error_result("app_unavailable", "A comunicação com o aplicativo Larafim falhou.".into()).into()),
        }
    }
}
