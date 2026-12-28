//! Atalho de linha de comando do Larafim. O mesmo executável é copiado
//! como `php.exe`, `composer.exe`, `node.exe`, `npm.exe` e `npx.exe` para `%LOCALAPPDATA%\Larafim\bin`
//! (e `go.exe`, `gofmt.exe` e `laravel.exe`, se instalados pelo Larafim).
//! Ao rodar, olha a pasta atual, escolhe a versão do PHP certa e repassa
//! tudo (argumentos, entrada/saída, código de saída) para o PHP real.
//!
//! Variáveis úteis:
//! - `LARAFIM_PHP=8.3` força uma versão na sessão do terminal;
//! - `LARAFIM_SHIM_WHICH=1` só mostra a escolha (JSON) e sai;
//! - `LARAFIM_SHIM_DEBUG=1` mostra a escolha no stderr antes de rodar.

use larafim_core::t;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use larafim_core::Paths;
use larafim_runtimes::php::select::{Selection, select};
use larafim_runtimes::toolchain::{Tool, go_env};

/// A pasta do Larafim: se o atalho está em `<home>\bin`, é `<home>`;
/// senão, a padrão (ou `LARAFIM_HOME`).
fn larafim_paths() -> Option<Paths> {
    let exe = std::env::current_exe().ok()?;
    if let Some(bin) = exe.parent()
        && bin.file_name().is_some_and(|n| n.eq_ignore_ascii_case("bin"))
        && let Some(home) = bin.parent()
        && home.join("runtimes").is_dir()
    {
        return Some(Paths::at(home));
    }
    Paths::default_root().ok()
}

/// Como o atalho foi chamado: `php`, `composer`…
fn tool_name() -> String {
    std::env::args_os()
        .next()
        .map(PathBuf::from)
        .and_then(|p| p.file_stem().map(|s| s.to_string_lossy().to_lowercase()))
        .unwrap_or_default()
}

fn fail(message: &str) -> ExitCode {
    eprintln!("larafim: {message}");
    ExitCode::from(1)
}

fn which_json(sel: &Selection) -> String {
    serde_json::json!({
        "version": sel.php.as_ref().map(|p| p.version.clone()),
        "exe": sel.php.as_ref().map(|p| p.php_exe().display().to_string()),
        "reason": sel.reason,
        "project": sel.project,
        "request": sel.request,
    })
    .to_string()
}

/// O terminal manda Ctrl+C para todos os processos da janela: o atalho
/// ignora e deixa o PHP decidir, esperando ele terminar.
fn ignore_ctrl_c() {
    #[cfg(windows)]
    // SAFETY: registra "ignorar Ctrl+C" para este processo; sem ponteiros.
    unsafe {
        windows_sys::Win32::System::Console::SetConsoleCtrlHandler(None, 1);
    }
}

fn run(program: &Path, args: Vec<std::ffi::OsString>) -> ExitCode {
    ignore_ctrl_c();
    match Command::new(program).args(args).status() {
        Ok(status) => match status.code() {
            Some(code) => ExitCode::from((code & 0xff) as u8),
            None => ExitCode::from(1),
        },
        Err(e) => fail(&t!("não foi possível executar {a}: {e}", a = program.display(), e = e)),
    }
}

/// node / npm / npx: escolhe o Node da pasta e roda.
fn run_node(tool: &str, paths: &Paths, cwd: &Path) -> ExitCode {
    let sel = larafim_runtimes::node::select(paths, cwd);
    if std::env::var_os("LARAFIM_SHIM_WHICH").is_some() {
        println!(
            "{}",
            serde_json::json!({
                "version": sel.node.as_ref().map(|n| n.version.clone()),
                "reason": sel.reason,
                "project": sel.project,
            })
        );
        return ExitCode::SUCCESS;
    }
    let Some(node) = sel.node else {
        return fail(&t!("{reason}. Instale em Larafim › Configurações › Node.js.", reason = sel.reason));
    };
    if std::env::var_os("LARAFIM_SHIM_DEBUG").is_some() {
        eprintln!("larafim: Node {} — {}", node.version, sel.reason);
    }
    // Scripts do npm que chamam "node" acham a mesma versão primeiro.
    let path = format!("{};{}", node.dir.display(), std::env::var("PATH").unwrap_or_default());
    // SAFETY: programa de uma thread só; nada mais lê o ambiente agora.
    unsafe { std::env::set_var("PATH", path) };
    let mut args: Vec<std::ffi::OsString> = Vec::new();
    if tool != "node" {
        args.push(node.npm_cli(tool).into_os_string());
    }
    args.extend(std::env::args_os().skip(1));
    run(&node.node_exe(), args)
}

/// go / gofmt / laravel: a versão instalada pelo Larafim.
fn run_toolchain(name: &str, paths: &Paths) -> ExitCode {
    let tool = if name == "laravel" { Tool::LaravelCli } else { Tool::Go };
    let Some(found) = tool.installed(paths) else {
        return fail(&t!("{name} não está instalado. Instale em Larafim › Configurações › Go e Rust.", name = tool.label()));
    };
    if std::env::var_os("LARAFIM_SHIM_WHICH").is_some() {
        println!("{}", serde_json::json!({ "version": found.version }));
        return ExitCode::SUCCESS;
    }
    let mut path = std::env::var("PATH").unwrap_or_default();
    if tool == Tool::LaravelCli {
        // A CLI chama php, composer e npm: os do Larafim vêm primeiro.
        path = format!("{};{path}", paths.bin_dir().display());
    }
    let mut env = vec![("PATH", path.clone())];
    if let Some(go) = Tool::Go.installed(paths) {
        env = go_env(&go, &path).to_vec();
    }
    if tool == Tool::LaravelCli {
        // Quem atualiza é o Larafim: o atualizador da CLI instalaria outra cópia e mudaria o PATH.
        // Com isto ela acha que já tentou, e só avisa que há versão nova.
        env.push(("LARAVEL_CLI_UPDATE_ATTEMPTED", "1".into()));
    }
    for (key, value) in env {
        // SAFETY: programa de uma thread só; nada mais lê o ambiente agora.
        unsafe { std::env::set_var(key, value) };
    }
    let exe = if name == "gofmt" { found.dir.join("bin").join("gofmt.exe") } else { tool.exe(&found.dir) };
    run(&exe, std::env::args_os().skip(1).collect())
}

fn main() -> ExitCode {
    let tool = tool_name();
    let Some(paths) = larafim_paths() else {
        return fail(&t!("pasta de dados do Larafim não encontrada"));
    };
    // Mensagens no idioma escolhido no Larafim.
    if let Ok(cfg) = larafim_core::AppConfig::load(&paths.config_file())
        && let Some(lang) = cfg.language
    {
        larafim_core::i18n::set_language(&lang);
    }
    let cwd = std::env::current_dir().unwrap_or_default();
    if matches!(tool.as_str(), "node" | "npm" | "npx") {
        return run_node(&tool, &paths, &cwd);
    }
    if matches!(tool.as_str(), "go" | "gofmt" | "laravel") {
        return run_toolchain(&tool, &paths);
    }
    let sel = select(&paths, &cwd);

    if std::env::var_os("LARAFIM_SHIM_WHICH").is_some() {
        println!("{}", which_json(&sel));
        return ExitCode::SUCCESS;
    }

    let Some(php) = sel.php.clone() else {
        return fail(&t!("{reason}. Instale em Larafim › Configurações › PHP.", reason = sel.reason));
    };
    if std::env::var_os("LARAFIM_SHIM_DEBUG").is_some() {
        eprintln!("larafim: PHP {} — {}", php.version, sel.reason);
    }

    let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    match tool.as_str() {
        "composer" => {
            let phar = paths.runtimes_dir().join("composer").join("composer.phar");
            if !phar.is_file() {
                return fail(&t!("Composer não instalado. Instale um PHP pelo Larafim que ele vem junto."));
            }
            let mut full = vec![phar.into_os_string()];
            full.extend(args);
            run(&php.php_exe(), full)
        }
        // "php", "larafim-shim" (chamado direto) e qualquer outro nome = PHP.
        _ => run(&php.php_exe(), args),
    }
}
