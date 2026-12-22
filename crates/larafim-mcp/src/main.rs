//! `larafim-mcp`: servidor MCP do Larafim por stdio (veja `larafim_mcp::stdio`).

fn main() -> std::process::ExitCode {
    larafim_mcp::stdio::run()
}
