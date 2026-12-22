// Sem janela de console no executável final.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() -> std::process::ExitCode {
    // Servidor MCP por stdio, sem abrir o app (versão da Microsoft Store).
    if std::env::args().nth(1).as_deref() == Some(larafim_mcp::stdio::FLAG) {
        return larafim_mcp::stdio::run();
    }
    // Execução elevada (UAC) só para gravar o arquivo hosts.
    if let Some(code) = larafim_server::hosts::run_helper_if_requested() {
        std::process::exit(code);
    }
    larafim_app_lib::run();
    std::process::ExitCode::SUCCESS
}
