//! Docker Compose do projeto: ver os serviços, subir, parar e ler os logs.
//!
//! - Nada roda em segundo plano: a situação é lida quando o painel abre.
//! - O Larafim não liga o Docker (Docker Desktop etc.): só avisa.
//! - Sem `-p`: o nome do projeto no Compose é o de sempre (pasta ou
//!   `COMPOSE_PROJECT_NAME`), então os contêineres são os mesmos de quando a
//!   pessoa roda `docker compose` à mão.
//! - Nunca `-v`: os volumes (dados dos bancos) ficam.
//! - A saída do `config` tem os segredos do `.env` já substituídos: só os
//!   nomes e as portas saem daqui, e ela não vai para log nem MCP.

use std::path::{Path, PathBuf};
use std::time::Duration;

use larafim_core::docker::{self, DockerConfig, Service};
use larafim_core::safety::{is_compose_file, is_compose_service};
use larafim_core::{ProjectView, t};
use larafim_server::{DevSpec, DevState};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

use crate::AppState;
use crate::server::ServerState;

type CmdResult<T> = Result<T, String>;

/// `up` pode compilar imagens (`build:`): vários minutos na primeira vez.
const UP_TIMEOUT: Duration = Duration::from_secs(30 * 60);

pub(crate) fn key(path: &Path) -> String {
    format!("docker:{}", path.display().to_string().replace('/', "\\").to_lowercase())
}

fn docker_exe() -> Option<PathBuf> {
    crate::node_create::which("docker")
}

#[derive(Serialize)]
pub struct ServiceView {
    name: String,
    ports: Vec<u16>,
    build: bool,
    /// `running`, `exited`… ou vazio (sem contêiner).
    state: String,
    health: String,
}

#[derive(Serialize)]
pub struct Conflict {
    service: String,
    port: u16,
}

#[derive(Serialize)]
pub struct DockerInfo {
    /// `docker.exe` no PATH.
    installed: bool,
    /// O Docker respondeu (`false` = instalado mas parado).
    running: bool,
    error: Option<String>,
    files: Vec<String>,
    file: Option<String>,
    services: Vec<ServiceView>,
    /// Serviços que os scripts do `package.json` sobem (`dev:infra`).
    suggested: Vec<String>,
    /// Portas já ocupadas por outro programa.
    conflicts: Vec<Conflict>,
    config: Option<DockerConfig>,
    /// Comando do Docker rodando agora (`up`, `stop`…) e o que ele já mostrou.
    busy: bool,
    logs: Vec<String>,
}

/// Arquivo pedido, o salvo ou o primeiro; sempre um dos da raiz.
fn pick_file(files: &[String], wanted: Option<&str>, cfg: Option<&DockerConfig>) -> CmdResult<Option<String>> {
    if let Some(w) = wanted {
        if !is_compose_file(w) || !files.iter().any(|f| f == w) {
            return Err(t!("arquivo do Compose inválido: {f}", f = w));
        }
        return Ok(Some(w.to_string()));
    }
    let saved = cfg.map(|c| c.file.clone()).filter(|f| files.contains(f));
    Ok(saved.or_else(|| files.first().cloned()))
}

fn compose_args(file: &str, rest: &[&str]) -> Vec<String> {
    let mut args = vec!["compose".to_string(), "-f".to_string(), file.to_string()];
    args.extend(rest.iter().map(|s| s.to_string()));
    args
}

const ENV: [(&str, &str); 2] = [("COMPOSE_ANSI", "never"), ("COMPOSE_PROGRESS", "plain")];

fn env() -> Vec<(&'static str, String)> {
    ENV.iter().map(|(k, v)| (*k, v.to_string())).collect()
}

/// Última linha útil do erro do Docker, curta.
fn short_error(stderr: &[u8]) -> String {
    let text = String::from_utf8_lossy(stderr);
    let line = text.lines().map(str::trim).rfind(|l| !l.is_empty()).unwrap_or_default();
    line.chars().take(300).collect()
}

/// O Docker não respondeu porque o serviço dele está parado?
fn daemon_down(stderr: &[u8]) -> bool {
    let text = String::from_utf8_lossy(stderr).to_lowercase();
    ["cannot connect to the docker daemon", "error during connect", "docker daemon is not running", "pipe/docker_engine", "is the docker daemon running"]
        .iter()
        .any(|m| text.contains(m))
}

/// Alguém já atende nessa porta? Conecta em vez de escutar: escutar em
/// 0.0.0.0 faria o Firewall do Windows perguntar pelo Larafim, e a conexão
/// no 127.0.0.1 enxerga quem escuta no 127.0.0.1 e no 0.0.0.0.
fn port_busy(port: u16) -> bool {
    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], port));
    std::net::TcpStream::connect_timeout(&addr, Duration::from_millis(200)).is_ok()
}

/// Serviços que o Larafim sobe: os salvos, os do `dev:infra` ou todos.
fn selection(cfg: Option<&DockerConfig>, suggested: &[String], services: &[Service]) -> Vec<String> {
    match cfg {
        Some(c) if !c.services.is_empty() => c.services.clone(),
        Some(_) => services.iter().map(|s| s.name.clone()).collect(),
        None if !suggested.is_empty() => suggested.to_vec(),
        None => services.iter().map(|s| s.name.clone()).collect(),
    }
}

fn read_info(exe: Option<PathBuf>, view: &ProjectView, wanted: Option<&str>) -> CmdResult<DockerInfo> {
    let dir = view.path.clone();
    let files = docker::compose_files(&dir);
    let cfg = view.docker.clone();
    let file = pick_file(&files, wanted, cfg.as_ref())?;
    let suggested = docker::script_services(&dir);
    let mut info = DockerInfo {
        installed: exe.is_some(),
        running: false,
        error: None,
        files,
        file: file.clone(),
        services: Vec::new(),
        suggested,
        conflicts: Vec::new(),
        config: cfg.clone(),
        busy: false,
        logs: Vec::new(),
    };
    let (Some(exe), Some(file)) = (exe, file) else { return Ok(info) };

    let config = crate::tools::run_split(&exe, &compose_args(&file, &["config", "--format", "json"]), &dir, &env(), Duration::from_secs(60));
    let services = if config.ok { docker::parse_config(&String::from_utf8_lossy(&config.stdout)) } else { None };
    let Some(services) = services else {
        info.error = Some(if config.ok { t!("não foi possível ler o arquivo do Compose") } else { short_error(&config.stderr) });
        return Ok(info);
    };

    let ps = crate::tools::run_split(&exe, &compose_args(&file, &["ps", "--all", "--format", "json"]), &dir, &env(), Duration::from_secs(30));
    info.running = ps.ok;
    if !ps.ok {
        info.error = Some(if daemon_down(&ps.stderr) { t!("O Docker não está rodando. Abra o Docker e tente de novo.") } else { short_error(&ps.stderr) });
    }
    let states = docker::parse_ps(&String::from_utf8_lossy(&ps.stdout));
    let selected = selection(cfg.as_ref(), &info.suggested, &services);
    for s in &services {
        let st = states.iter().find(|x| x.service == s.name);
        let up = st.is_some_and(|x| x.state == "running" || x.state == "restarting");
        if !up && selected.contains(&s.name) {
            info.conflicts.extend(s.ports.iter().filter(|p| port_busy(**p)).map(|p| Conflict { service: s.name.clone(), port: *p }));
        }
        info.services.push(ServiceView {
            name: s.name.clone(),
            ports: s.ports.clone(),
            build: s.build,
            state: st.map(|x| x.state.clone()).unwrap_or_default(),
            health: st.map(|x| x.health.clone()).unwrap_or_default(),
        });
    }
    Ok(info)
}

/// Situação do Docker no projeto (roda `docker compose config` e `ps`).
#[tauri::command]
pub async fn docker_info(app: AppHandle, path: PathBuf, file: Option<String>) -> CmdResult<DockerInfo> {
    let view = crate::tools::view_of(&app, &path)?;
    let k = key(&view.path);
    let mut info = tauri::async_runtime::spawn_blocking(move || read_info(docker_exe(), &view, file.as_deref()))
        .await
        .map_err(|e| e.to_string())??;
    let dev = &app.state::<ServerState>().dev;
    info.busy = dev.is_running(&k);
    info.logs = dev.logs(&k);
    Ok(info)
}

/// Linha do `cmd.exe` para o processo acompanhado. Tudo validado antes:
/// caminho do `docker.exe` entre aspas, arquivo e serviços com nomes seguros.
fn command_line(exe: &Path, file: &str, action: &str, services: &[String]) -> CmdResult<String> {
    if !is_compose_file(file) {
        return Err(t!("arquivo do Compose inválido: {f}", f = file));
    }
    if services.len() > docker::MAX_SERVICES || services.iter().any(|s| !is_compose_service(s)) {
        return Err(t!("nome de serviço do Docker inválido"));
    }
    let exe = exe.display().to_string();
    if exe.contains('"') || exe.contains('%') {
        return Err(t!("caminho do Docker inválido"));
    }
    let verb = match action {
        "up" => "up -d --wait",
        "stop" => "stop",
        // Sem -v: os volumes ficam.
        "down" => "down",
        _ => return Err(t!("ação do Docker desconhecida")),
    };
    // `down` vale para o projeto todo (não aceita serviços).
    let list = if action == "down" { String::new() } else { services.join(" ") };
    Ok(format!("\"{exe}\" compose -f {file} {verb} {list}").trim_end().to_string())
}

fn start(app: &AppHandle, dir: &Path, file: &str, action: &str, services: &[String]) -> CmdResult<()> {
    let exe = docker_exe().ok_or_else(|| t!("o Docker não foi encontrado no PATH"))?;
    let command = command_line(&exe, file, action, services)?;
    let k = key(dir);
    let dev = &app.state::<ServerState>().dev;
    if dev.is_running(&k) {
        return Err(t!("já tem um comando do Docker rodando neste projeto"));
    }
    let env = ENV.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect();
    let node_dir = app.state::<AppState>().paths.bin_dir();
    tracing::info!(path = %dir.display(), action, services = services.join(","), "docker compose");
    dev.start(DevSpec { key: k, cwd: dir.to_path_buf(), command, node_dir, env, fixed_port: None }).map_err(|e| e.to_string())
}

/// Sobe, para ou remove os contêineres. Volta na hora; a saída chega pelos
/// eventos `node:log`/`node:status` com a chave `docker:<pasta>`.
#[tauri::command]
pub async fn docker_run(app: AppHandle, path: PathBuf, action: String, file: String, services: Vec<String>) -> CmdResult<()> {
    let view = crate::tools::view_of(&app, &path)?;
    if !docker::compose_files(&view.path).contains(&file) {
        return Err(t!("arquivo do Compose inválido: {f}", f = file));
    }
    if action == "up" {
        check_ports(&view.path, &file, &services).await?;
    }
    start(&app, &view.path, &file, &action, &services)
}

/// Recusa o `up` se uma porta publicada estiver ocupada por outro programa.
async fn check_ports(dir: &Path, file: &str, services: &[String]) -> CmdResult<()> {
    let (dir, file, services) = (dir.to_path_buf(), file.to_string(), services.to_vec());
    let conflicts = tauri::async_runtime::spawn_blocking(move || -> Vec<(String, u16)> {
        let Some(exe) = docker_exe() else { return Vec::new() };
        let config = crate::tools::run_split(&exe, &compose_args(&file, &["config", "--format", "json"]), &dir, &env(), Duration::from_secs(60));
        let ps = crate::tools::run_split(&exe, &compose_args(&file, &["ps", "--format", "json"]), &dir, &env(), Duration::from_secs(30));
        let running = docker::parse_ps(&String::from_utf8_lossy(&ps.stdout));
        let all = docker::parse_config(&String::from_utf8_lossy(&config.stdout)).unwrap_or_default();
        all.iter()
            .filter(|s| services.is_empty() || services.contains(&s.name))
            .filter(|s| !running.iter().any(|r| r.service == s.name && r.state == "running"))
            .flat_map(|s| s.ports.iter().filter(|p| port_busy(**p)).map(|p| (s.name.clone(), *p)))
            .collect()
    })
    .await
    .map_err(|e| e.to_string())?;
    match conflicts.first() {
        None => Ok(()),
        Some((service, port)) => Err(t!(
            "a porta {port} do serviço {service} já está em uso por outro programa (o Redis ou um banco do Larafim, por exemplo)",
            port = port,
            service = service
        )),
    }
}

/// Interrompe o comando do Docker em andamento.
#[tauri::command]
pub fn docker_cancel(app: AppHandle, path: PathBuf) {
    app.state::<ServerState>().dev.stop(&key(&path));
}

/// Últimas linhas do log de um serviço.
#[tauri::command]
pub async fn docker_logs(app: AppHandle, path: PathBuf, file: String, service: String) -> CmdResult<crate::tools::RunResult> {
    let view = crate::tools::view_of(&app, &path)?;
    if !docker::compose_files(&view.path).contains(&file) || !is_compose_service(&service) {
        return Err(t!("nome de serviço do Docker inválido"));
    }
    let exe = docker_exe().ok_or_else(|| t!("o Docker não foi encontrado no PATH"))?;
    let started = std::time::Instant::now();
    let (ok, output) = tauri::async_runtime::spawn_blocking(move || {
        let args = compose_args(&file, &["logs", "--no-color", "--tail", "200", &service]);
        crate::tools::run_captured(&exe, &args, &view.path, &env(), Duration::from_secs(30))
    })
    .await
    .map_err(|e| e.to_string())?;
    Ok(crate::tools::RunResult { ok, output, millis: started.elapsed().as_millis() as u64 })
}

/// Guarda como o projeto usa o Docker (`None` apaga).
#[tauri::command]
pub async fn docker_save(app: AppHandle, path: PathBuf, config: Option<DockerConfig>) -> CmdResult<()> {
    let state = app.state::<AppState>();
    {
        let mut store = state.projects.lock().map_err(|e| e.to_string())?;
        let mut cfg = store.find(&path).cloned().ok_or_else(|| t!("projeto não encontrado"))?;
        cfg.docker = config;
        store.upsert(cfg).map_err(|e| e.to_string())?;
        store.save(&state.paths.projects_file()).map_err(|e| e.to_string())?;
    }
    // Modo `full` muda para onde o domínio aponta.
    let _ = crate::server::refresh(&app).await;
    crate::tools::notify_projects(&app);
    Ok(())
}

/// Ao ligar o projeto: sobe os serviços e espera o `--wait` terminar, para o
/// servidor do Node não começar antes do banco/Redis.
pub(crate) async fn up_for_project(app: &AppHandle, view: &ProjectView) -> Result<(), String> {
    let Some(cfg) = view.docker.as_ref().filter(|c| c.follows_project()) else { return Ok(()) };
    run_and_wait(app, &view.path, "up", &cfg.file, &cfg.services).await
}

/// Roda um comando do Docker e espera o fim (MCP e ligar o projeto).
pub(crate) async fn run_and_wait(app: &AppHandle, dir: &Path, action: &str, file: &str, services: &[String]) -> Result<(), String> {
    if !docker::compose_files(dir).iter().any(|f| f == file) {
        return Err(t!("arquivo do Compose inválido: {f}", f = file));
    }
    if action == "up" {
        check_ports(dir, file, services).await?;
    }
    start(app, dir, file, action, services)?;
    let k = key(dir);
    let dev = app.state::<ServerState>().dev.clone();
    let started = std::time::Instant::now();
    loop {
        tokio::time::sleep(Duration::from_millis(400)).await;
        match dev.status(&k) {
            Some(s) if s.state == DevState::Exited => {
                if s.exit_code == Some(0) {
                    return Ok(());
                }
                let tail: Vec<String> = dev.logs(&k).into_iter().rev().take(4).collect::<Vec<_>>().into_iter().rev().collect();
                return Err(t!("o comando do Docker falhou: {e}", e = tail.join(" · ")));
            }
            None => return Err(t!("o comando do Docker foi interrompido")),
            _ if started.elapsed() > UP_TIMEOUT => {
                dev.stop(&k);
                return Err(t!("o Docker passou de 30 minutos e foi interrompido"));
            }
            _ => {}
        }
    }
}

/// Ao desligar o projeto: para os serviços (sem remover nada).
pub(crate) fn stop_for_project(app: &AppHandle, view: &ProjectView) {
    let Some(cfg) = view.docker.as_ref().filter(|c| c.follows_project()) else { return };
    // Um `up` em andamento é interrompido antes.
    app.state::<ServerState>().dev.stop(&key(&view.path));
    if let Err(e) = start(app, &view.path, &cfg.file, "stop", &cfg.services) {
        tracing::warn!(path = %view.path.display(), "docker compose stop: {e}");
    }
}

/// "Desligar todos": para direto (o gerenciador de processos já foi parado).
pub(crate) async fn stop_all(views: Vec<ProjectView>) {
    let Some(exe) = docker_exe() else { return };
    let _ = tauri::async_runtime::spawn_blocking(move || {
        for v in views {
            let Some(cfg) = v.docker.as_ref().filter(|c| c.follows_project()) else { continue };
            let mut args = compose_args(&cfg.file, &["stop"]);
            args.extend(cfg.services.iter().filter(|s| is_compose_service(s)).cloned());
            let (ok, _) = crate::tools::run_captured(&exe, &args, &v.path, &env(), Duration::from_secs(120));
            tracing::info!(path = %v.path.display(), ok, "docker compose stop");
        }
    })
    .await;
}

/// Fim de um comando do Docker: a interface relê a situação.
pub(crate) fn on_process_exit(app: &AppHandle, key: &str, code: Option<i32>) {
    if key.starts_with("docker:") {
        tracing::info!(key, ?code, "docker compose terminou");
        let _ = app.emit("docker:changed", key);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_line_is_validated() {
        let exe = PathBuf::from(r"C:\Program Files\Docker\docker.exe");
        let svcs = vec!["redis".to_string(), "livekit".to_string()];
        assert_eq!(
            command_line(&exe, "docker-compose.yml", "up", &svcs).unwrap(),
            r#""C:\Program Files\Docker\docker.exe" compose -f docker-compose.yml up -d --wait redis livekit"#
        );
        assert_eq!(command_line(&exe, "compose.yaml", "stop", &[]).unwrap(), r#""C:\Program Files\Docker\docker.exe" compose -f compose.yaml stop"#);
        assert!(command_line(&exe, "compose.yaml", "down", &svcs).unwrap().ends_with(" down"));
        for bad in ["a&calc", "-v", "--volumes", "x\"y", "%PATH%", "a b", "a\r\nb"] {
            assert!(command_line(&exe, "compose.yaml", "up", &[bad.to_string()]).is_err(), "{bad:?}");
        }
        for bad in ["..\\compose.yaml", "compose.yaml & calc", "x.yml", "compose.yaml\""] {
            assert!(command_line(&exe, bad, "up", &[]).is_err(), "{bad:?}");
        }
        assert!(command_line(&exe, "compose.yaml", "rm", &[]).is_err());
        assert!(command_line(&exe, "compose.yaml", "down -v", &[]).is_err());
        assert!(command_line(Path::new(r#"C:\x"&calc\docker.exe"#), "compose.yaml", "up", &[]).is_err());
    }

    #[test]
    fn daemon_messages() {
        assert!(daemon_down(b"error during connect: Get \"http://%2F%2F.%2Fpipe%2FdockerDesktopLinuxEngine/v1.47/containers/json\""));
        assert!(daemon_down(b"Cannot connect to the Docker daemon at unix:///var/run/docker.sock. Is the docker daemon running?"));
        assert!(!daemon_down(b"service \"x\" has neither an image nor a build context"));
        assert_eq!(short_error(b"\n  linha 1\nerro final  \n\n"), "erro final");
    }
}
