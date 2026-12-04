//! `larafim-mcp`: servidor MCP do Larafim por stdio.
//!
//! A saída padrão é só do protocolo: logs vão para a saída de erro (nível em
//! `LARAFIM_LOG`, padrão `warn`). A pasta de dados é a do app
//! (`%LOCALAPPDATA%\Larafim` ou `LARAFIM_HOME`) e não é criada aqui.

use larafim_mcp::LarafimMcp;
use rmcp::ServiceExt;
use tracing_subscriber::EnvFilter;

#[tokio::main(flavor = "current_thread")]
async fn main() -> std::process::ExitCode {
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_ansi(false)
        .with_env_filter(EnvFilter::try_from_env("LARAFIM_LOG").unwrap_or_else(|_| EnvFilter::new("warn")))
        .init();

    let paths = match larafim_core::Paths::default_root() {
        Ok(p) => p,
        Err(e) => {
            eprintln!("larafim-mcp: {e}");
            return std::process::ExitCode::FAILURE;
        }
    };
    if let Ok(config) = larafim_core::AppConfig::load(&paths.config_file())
        && let Some(language) = config.language
    {
        larafim_core::i18n::set_language(&language);
    }
    let service = match LarafimMcp::new(paths).serve(rmcp::transport::stdio()).await {
        Ok(s) => s,
        Err(e) => {
            tracing::error!("falha ao iniciar o MCP: {e}");
            return std::process::ExitCode::FAILURE;
        }
    };
    if let Err(e) = service.waiting().await {
        tracing::error!("MCP encerrado com erro: {e}");
        return std::process::ExitCode::FAILURE;
    }
    std::process::ExitCode::SUCCESS
}
