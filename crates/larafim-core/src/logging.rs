use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use serde::Serialize;
use tracing_appender::non_blocking::WorkerGuard;
use tracing_subscriber::{EnvFilter, Registry, fmt, layer::SubscriberExt, reload, util::SubscriberInitExt};

/// Nível normal e o do "modo de depuração" (só os crates do Larafim em
/// debug: as bibliotecas em debug encheriam o arquivo sem ajudar).
const NORMAL: &str = "info";
const DEBUG: &str = "info,larafim_app_lib=debug,larafim_core=debug,larafim_runtimes=debug,larafim_server=debug";

/// Troca o filtro com o app rodando (modo de depuração sem reiniciar).
static FILTER: OnceLock<reload::Handle<EnvFilter, Registry>> = OnceLock::new();

/// Liga os logs: arquivo diário em `logs\larafim.AAAA-MM-DD.log` (os últimos
/// 7) e, em desenvolvimento, também no console. Guarde o `WorkerGuard`
/// enquanto o app estiver vivo, senão as últimas linhas podem se perder.
///
/// Nível padrão `info`; `set_debug` liga o modo de depuração e a variável
/// `LARAFIM_LOG` (ex.: `debug`), se existir, manda em tudo.
pub fn init(logs_dir: &Path) -> WorkerGuard {
    remove_legacy(logs_dir);
    let appender = tracing_appender::rolling::Builder::new()
        .rotation(tracing_appender::rolling::Rotation::DAILY)
        .filename_prefix("larafim")
        .filename_suffix("log")
        .max_log_files(7)
        .build(logs_dir)
        .expect("não foi possível criar o arquivo de log");
    let (file_writer, guard) = tracing_appender::non_blocking(appender);

    let filter = EnvFilter::try_from_env("LARAFIM_LOG").unwrap_or_else(|_| EnvFilter::new(NORMAL));
    let (filter, handle) = reload::Layer::new(filter);
    if std::env::var_os("LARAFIM_LOG").is_none() {
        let _ = FILTER.set(handle);
    }

    let registry = tracing_subscriber::registry()
        .with(filter)
        .with(fmt::layer().with_writer(file_writer).with_ansi(false));

    if cfg!(debug_assertions) {
        let _ = registry.with(fmt::layer().with_writer(std::io::stderr)).try_init();
    } else {
        let _ = registry.try_init();
    }
    guard
}

/// Liga ou desliga o modo de depuração (nada muda se `LARAFIM_LOG` foi definida).
pub fn set_debug(on: bool) {
    if let Some(handle) = FILTER.get() {
        let _ = handle.reload(EnvFilter::new(if on { DEBUG } else { NORMAL }));
        tracing::info!(debug = on, "nível dos logs");
    }
}

/// Logs de antes do nome Larafim (`sentinel.*.log`): o limite de 7 arquivos
/// só apaga os `larafim.*`, então estes ficariam para sempre.
fn remove_legacy(logs_dir: &Path) {
    let Ok(entries) = std::fs::read_dir(logs_dir) else { return };
    for e in entries.flatten() {
        let name = e.file_name().to_string_lossy().to_lowercase();
        if name.starts_with("sentinel.") && name.ends_with(".log") && e.file_type().is_ok_and(|t| t.is_file()) {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// Um arquivo de log do Larafim, para a tela de diagnóstico.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct LogFile {
    pub name: String,
    pub size: u64,
}

/// Os logs do Larafim, do mais novo ao mais velho (o nome tem a data).
pub fn files(logs_dir: &Path) -> Vec<LogFile> {
    let Ok(entries) = std::fs::read_dir(logs_dir) else { return Vec::new() };
    let mut list: Vec<LogFile> = entries
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let ours = name.starts_with("larafim.") && name.ends_with(".log");
            ours.then(|| LogFile { size: e.metadata().map(|m| m.len()).unwrap_or(0), name })
        })
        .collect();
    list.sort_by(|a, b| b.name.cmp(&a.name));
    list
}

/// Caminho do log mais novo, se houver.
pub fn latest(logs_dir: &Path) -> Option<PathBuf> {
    files(logs_dir).first().map(|f| logs_dir.join(&f.name))
}

/// Últimas `max` linhas dos logs (juntando o de ontem se o de hoje for curto),
/// lendo no máximo 512 KB por arquivo.
pub fn tail(logs_dir: &Path, max: usize) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for f in files(logs_dir).iter().take(2) {
        let text = read_end(&logs_dir.join(&f.name), 512 * 1024);
        let mut chunk: Vec<String> = text.lines().map(str::to_string).collect();
        chunk.append(&mut lines);
        lines = chunk;
        if lines.len() >= max {
            break;
        }
    }
    let skip = lines.len().saturating_sub(max);
    lines.split_off(skip)
}

fn read_end(path: &Path, limit: u64) -> String {
    use std::io::{Read, Seek, SeekFrom};
    let Ok(mut file) = std::fs::File::open(path) else { return String::new() };
    let len = file.metadata().map(|m| m.len()).unwrap_or(0);
    let start = len.saturating_sub(limit);
    if file.seek(SeekFrom::Start(start)).is_err() {
        return String::new();
    }
    let mut buf = Vec::new();
    let _ = file.take(limit).read_to_end(&mut buf);
    let text = String::from_utf8_lossy(&buf).into_owned();
    // Começou no meio de uma linha: descarta o pedaço.
    if start > 0 { text.split_once('\n').map(|(_, r)| r.to_string()).unwrap_or_default() } else { text }
}

/// Tira o que identifica a pessoa antes de o relatório sair do PC: a pasta
/// do usuário vira `%USERPROFILE%` e o nome de usuário vira `<usuário>`.
pub fn redact(text: &str, profile: Option<&str>, user: Option<&str>) -> String {
    let mut out = text.to_string();
    if let Some(p) = profile.map(|p| p.trim_end_matches(['\\', '/'])).filter(|p| p.len() > 3) {
        out = replace_ci(&out, p, "%USERPROFILE%");
        // Também com barras normais e duplicadas (JSON, logs do Rust com escape).
        out = replace_ci(&out, &p.replace('\\', "/"), "%USERPROFILE%");
        out = replace_ci(&out, &p.replace('\\', "\\\\"), "%USERPROFILE%");
    }
    // Nomes muito curtos apareceriam dentro de outras palavras.
    if let Some(u) = user.filter(|u| u.chars().count() >= 3) {
        out = replace_ci(&out, u, "<usuário>");
    }
    out
}

/// Troca sem diferenciar maiúsculas (caminhos do Windows vêm de todo jeito).
fn replace_ci(text: &str, from: &str, to: &str) -> String {
    if from.is_empty() {
        return text.to_string();
    }
    let lower = text.to_lowercase();
    let needle = from.to_lowercase();
    // Só ASCII muda de tamanho de forma previsível; com acentos, troca exata.
    if lower.len() != text.len() || needle.len() != from.len() {
        return text.replace(from, to);
    }
    let mut out = String::with_capacity(text.len());
    let mut last = 0;
    for (i, _) in lower.match_indices(&needle) {
        out.push_str(&text[last..i]);
        out.push_str(to);
        last = i + from.len();
    }
    out.push_str(&text[last..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("larafim-logs-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn lists_only_our_logs_newest_first_and_drops_legacy() {
        let dir = temp("list");
        for n in ["larafim.2026-11-27.log", "larafim.2026-11-28.log", "sentinel.2026-11-21.log", "outro.txt", "larafim.2026-11-26.log.bak"] {
            std::fs::write(dir.join(n), "x").unwrap();
        }
        std::fs::create_dir_all(dir.join("larafim.pasta.log")).unwrap();
        let names: Vec<String> = files(&dir).into_iter().map(|f| f.name).collect();
        assert_eq!(names, ["larafim.2026-11-28.log", "larafim.2026-11-27.log"]);
        remove_legacy(&dir);
        assert!(!dir.join("sentinel.2026-11-21.log").exists());
        assert!(dir.join("outro.txt").exists() && dir.join("larafim.2026-11-28.log").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn tail_joins_yesterday_when_today_is_short() {
        let dir = temp("tail");
        std::fs::write(dir.join("larafim.2026-11-27.log"), "a\nb\nc\n").unwrap();
        std::fs::write(dir.join("larafim.2026-11-28.log"), "d\ne\n").unwrap();
        assert_eq!(tail(&dir, 3), ["c", "d", "e"]);
        assert_eq!(tail(&dir, 2), ["d", "e"]);
        assert_eq!(tail(&dir, 10), ["a", "b", "c", "d", "e"]);
        assert!(tail(&dir.join("nada"), 5).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn redact_removes_profile_and_user_name() {
        let profile = Some("C:\\Users\\Maria");
        let text = "root=c:\\users\\maria\\AppData\\Local\\Larafim key=\"create:c:\\\\users\\\\maria\\\\x\" url=C:/Users/Maria/a por Maria";
        let out = redact(text, profile, Some("Maria"));
        assert!(!out.to_lowercase().contains("maria"), "{out}");
        assert!(out.contains("root=%USERPROFILE%\\AppData") && out.contains("<usuário>"));
        // Sem perfil/usuário, ou nome curto demais: não mexe.
        assert_eq!(redact("abc", None, None), "abc");
        assert_eq!(redact("Joaquim jo", None, Some("jo")), "Joaquim jo");
        // Acentos não quebram a troca (e maiúsculas não importam).
        assert_eq!(redact("José e josé", None, Some("José")), "<usuário> e <usuário>");
        // Letras que mudam de tamanho ao minusculizar: cai na troca exata, sem pânico.
        assert_eq!(redact("İstanbul İlker", None, Some("İlker")), "İstanbul <usuário>");
    }
}
