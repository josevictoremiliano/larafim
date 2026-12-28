//! Comandos, agendador e Reverb dos projetos Laravel Go/Rust. O programa é
//! compilado e roda de um `.exe` só dele, na pasta de dados do Larafim:
//! no Windows, um programa aberto de `target\debug` impediria o
//! `npm run dev` de recompilar ("Acesso negado").

use std::path::{Path, PathBuf};
use std::time::Duration;

use larafim_core::{ProjectKind, ProjectView, compiled, t};
use tauri::{AppHandle, Manager};

use crate::AppState;
use crate::tools::{Captured, run_tree, view_of};

/// A primeira compilação de um projeto Rust leva minutos.
const BUILD_TIMEOUT: Duration = Duration::from_secs(20 * 60);
const RUN_TIMEOUT: Duration = Duration::from_secs(600);

struct Build {
    tool: PathBuf,
    /// `GOROOT` e `PATH` do Go do Larafim.
    env: Vec<(&'static str, String)>,
    args: Vec<String>,
    /// No Rust: o programa que o Cargo gera, a copiar para `exe`.
    produced: Option<PathBuf>,
    exe: PathBuf,
}

fn dir_for(app: &AppHandle, project: &Path) -> PathBuf {
    use sha2::{Digest, Sha256};
    let key = project.display().to_string().replace('/', "\\").to_lowercase();
    let id: String = Sha256::digest(key.as_bytes()).iter().take(8).map(|b| format!("{b:02x}")).collect();
    app.state::<AppState>().paths.data_dir().join("compilados").join(id)
}

/// Apaga os programas antigos de um papel ("schedule", "reverb", "comando").
/// Um que ainda esteja rodando não sai, e fica para a próxima vez.
fn clean(dir: &Path, role: &str) {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        if entry.file_name().to_string_lossy().starts_with(&format!("{role}-")) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// Projeto removido do Larafim: apaga os programas guardados.
pub fn forget(app: &AppHandle, project: &Path) {
    let dir = dir_for(app, project);
    if !dir.is_dir() {
        return;
    }
    // Os workers acabaram de ser encerrados: o Windows leva um instante para soltar os arquivos.
    std::thread::spawn(move || {
        for _ in 0..10 {
            if std::fs::remove_dir_all(&dir).is_ok() {
                return;
            }
            std::thread::sleep(Duration::from_millis(500));
        }
        tracing::warn!(path = %dir.display(), "programas compilados não saíram");
    });
}

fn plan(app: &AppHandle, view: &ProjectView, role: &str) -> Result<Build, String> {
    let crate::toolchain::Compiler { exe: tool, mut env } =
        crate::toolchain::compiler(&app.state::<AppState>().paths, view.kind).ok_or_else(|| crate::toolchain::missing(view.kind))?;
    env.push(("NO_COLOR", "1".into()));
    let dir = dir_for(app, &view.path);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    clean(&dir, role);
    let stamp = std::time::UNIX_EPOCH.elapsed().map(|d| d.as_millis()).unwrap_or_default();
    let exe = dir.join(format!("{role}-{stamp}.exe"));
    let (args, produced) = if view.kind == ProjectKind::LaravelGo {
        (vec!["build".to_string(), "-o".into(), exe.display().to_string(), ".".into()], None)
    } else {
        let args = ["metadata", "--no-deps", "--format-version", "1"].map(String::from);
        let out = run_tree(&tool, &args, &view.path, &[], Duration::from_secs(60));
        let produced = compiled::cargo_exe(&String::from_utf8_lossy(&out.stdout), &view.path).ok_or_else(|| {
            t!("o Cargo não informou qual programa o projeto gera: {a}", a = tail(&text_of(&out)))
        })?;
        (vec!["build".to_string()], Some(produced))
    };
    // Os caminhos entram na linha do `cmd.exe` dos workers.
    if ![&tool, &exe].into_iter().all(|p| compiled::is_cmd_path(p)) {
        return Err(t!("caminho com caracteres não aceitos: {a}", a = exe.display()));
    }
    Ok(Build { tool, env, args, produced, exe })
}

/// Linha de comando e ambiente de um worker: compila, copia e roda. A compilação
/// faz parte do processo gerenciado, então aparece na saída dele e para junto.
pub fn worker_command(app: &AppHandle, view: &ProjectView, role: &str, args: &str) -> Result<(String, Vec<(String, String)>), String> {
    let b = plan(app, view, role)?;
    let quoted = |p: &Path| format!("\"{}\"", p.display());
    let build = if b.produced.is_some() { "build".to_string() } else { format!("build -o {} .", quoted(&b.exe)) };
    let copy = b.produced.map(|p| format!(" && copy /Y {} {} >nul", quoted(&p), quoted(&b.exe))).unwrap_or_default();
    let env = b.env.into_iter().map(|(k, v)| (k.to_string(), v)).collect();
    Ok((format!("{} {build}{copy} && {} {args}", quoted(&b.tool), quoted(&b.exe)), env))
}

fn text_of(c: &Captured) -> String {
    let bytes = [c.stdout.as_slice(), c.stderr.as_slice()].concat();
    let text = String::from_utf8_lossy(&bytes);
    text.lines().map(larafim_server::devserver::strip_ansi).collect::<Vec<_>>().join("\n").trim().to_string()
}

fn tail(text: &str) -> String {
    let skip = text.chars().count().saturating_sub(1500);
    text.chars().skip(skip).collect()
}

/// O `npm run dev` ainda está com o programa aberto: ele fecha sozinho logo
/// depois de uma mudança no código, então vale esperar.
fn is_locked(output: &str) -> bool {
    output.contains("(os error 5)") || output.contains("(os error 32)") || output.contains("LNK1104")
}

fn build(b: &Build, cwd: &Path) -> Result<(), String> {
    for attempt in 0.. {
        let out = run_tree(&b.tool, &b.args, cwd, &b.env, BUILD_TIMEOUT);
        let text = text_of(&out);
        let copied = match (&b.produced, out.ok) {
            (Some(from), true) => std::fs::copy(from, &b.exe).map(|_| ()).map_err(|e| e.to_string()),
            (None, true) => Ok(()),
            (_, false) if out.timed_out => return Err(t!("a compilação passou de {a} minutos e foi interrompida", a = BUILD_TIMEOUT.as_secs() / 60)),
            (_, false) if is_locked(&text) => Err(text),
            (_, false) => return Err(t!("o projeto não compilou: {a}", a = tail(&text))),
        };
        match copied {
            Ok(()) => return Ok(()),
            Err(e) if attempt >= 5 => return Err(t!("o projeto não compilou: {a}", a = tail(&e))),
            Err(_) => std::thread::sleep(Duration::from_secs(2)),
        }
    }
    unreachable!()
}

/// Compila antes de iniciar um worker, para mostrar o erro do compilador.
pub async fn check_build(app: &AppHandle, view: &ProjectView, role: &str) -> Result<(), String> {
    let (app, view, role) = (app.clone(), view.clone(), role.to_string());
    tauri::async_runtime::spawn_blocking(move || {
        let b = plan(&app, &view, &role)?;
        let built = build(&b, &view.path);
        let _ = std::fs::remove_file(&b.exe);
        built
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Roda um comando do projeto (`migrate`, `cache:clear`…). Devolve (ok, saída).
pub async fn run(app: &AppHandle, path: &Path, args: Vec<String>) -> Result<(bool, String), String> {
    let (app, view) = (app.clone(), view_of(app, path)?);
    tauri::async_runtime::spawn_blocking(move || {
        let b = plan(&app, &view, "comando")?;
        if let Err(e) = build(&b, &view.path) {
            return Ok((false, e));
        }
        let out = run_tree(&b.exe, &args, &view.path, &b.env, RUN_TIMEOUT);
        let _ = std::fs::remove_file(&b.exe);
        let mut text = text_of(&out);
        if out.timed_out {
            text.push_str(&format!("\n{}", t!("passou de {a} minutos e foi interrompido", a = RUN_TIMEOUT.as_secs() / 60)));
        }
        Ok((out.ok, text.trim().to_string()))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_old_files_of_the_same_role_are_removed() {
        let dir = std::env::temp_dir().join(format!("larafim-compilados-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for f in ["schedule-1.exe", "reverb-1.exe"] {
            std::fs::write(dir.join(f), b"").unwrap();
        }
        clean(&dir, "schedule");
        assert!(!dir.join("schedule-1.exe").exists());
        assert!(dir.join("reverb-1.exe").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn timeout_ends_the_whole_tree() {
        // O filho (`ping`) herda a saída: sem encerrar a árvore, a leitura esperaria por ele.
        let args = ["/c", "ping -n 30 127.0.0.1"].map(String::from);
        let started = std::time::Instant::now();
        let out = run_tree(Path::new("cmd.exe"), &args, &std::env::temp_dir(), &[], Duration::from_millis(500));
        assert!(out.timed_out && !out.ok);
        assert!(started.elapsed() < Duration::from_secs(10), "{:?}", started.elapsed());
    }
}
