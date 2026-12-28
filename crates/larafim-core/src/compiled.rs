//! Laravel Go e Laravel Rust: o que o Larafim lê do projeto e escreve no
//! `.env` dele. Diferente do Laravel PHP, o banco vem de `DATABASE_URL`, o
//! Redis de `REDIS_URL`, e cada driver precisa estar compilado no programa.
//! Aqui fica só a parte pura, testável sem o app.

use std::path::{Path, PathBuf};

use crate::ProjectKind;
use crate::envfile::{EnvChange, get};

const MASK: &str = "••••••";

/// Bancos do Redis reservados para esses projetos: a fila deles usa sempre a
/// chave `queues:{default}`, sem o nome do projeto, e no mesmo banco um
/// projeto pegaria os jobs do outro. 0 e 1 ficam para os projetos PHP.
pub const REDIS_DBS: std::ops::RangeInclusive<u16> = 2..=15;

/// Primeiro banco do Redis que nenhum outro projeto usa.
pub fn pick_redis_db(used: &[u16]) -> Option<u16> {
    REDIS_DBS.clone().find(|db| !used.contains(db))
}

/// Codifica usuário e senha para caberem numa URL (só o que é sempre seguro passa).
fn encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// `postgres://usuario:senha@host:porta/banco`. Sem senha (`None` ou vazia), só o usuário.
pub fn database_url(scheme: &str, user: &str, password: Option<&str>, host: &str, port: u16, database: &str) -> String {
    let password = password.filter(|p| !p.is_empty()).map(|p| format!(":{}", encode(p))).unwrap_or_default();
    let host = if host.contains(':') && !host.starts_with('[') { format!("[{host}]") } else { host.to_string() };
    format!("{scheme}://{}{password}@{host}:{port}/{}", encode(user), encode(database))
}

/// Arquivo do SQLite, numa pasta que o `.gitignore` do projeto já ignora.
pub fn sqlite_file(kind: ProjectKind) -> &'static str {
    if kind == ProjectKind::LaravelGo { "storage/app/private/database.sqlite" } else { "storage/app/database.sqlite" }
}

/// O `.env` já aponta para um arquivo SQLite escolhido pela pessoa?
pub fn has_sqlite_url(env: &str) -> bool {
    get(env, "DATABASE_URL").is_some_and(|u| u.starts_with("sqlite:"))
}

/// Mudanças no `.env` para as filas usarem o Redis do Larafim.
pub fn redis_changes(port: u16, db: u16) -> Vec<EnvChange> {
    vec![
        EnvChange::set("QUEUE_CONNECTION", "redis"),
        EnvChange::set("REDIS_URL", &format!("redis://127.0.0.1:{port}")),
        EnvChange::set("REDIS_DB", &db.to_string()),
    ]
}

/// Esconde a senha de uma URL do `.env` para mostrar na prévia. O que não for
/// uma URL bem formada pode ter a senha em qualquer lugar: esconde tudo.
pub fn mask_url(url: &str) -> String {
    if url.is_empty() || url.starts_with("sqlite:") {
        return url.to_string();
    }
    let Some((scheme, rest)) = url.split_once("://") else { return MASK.into() };
    if scheme.is_empty() || !scheme.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'+') {
        return MASK.into();
    }
    let hidden = format!("{scheme}://{MASK}");
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, tail) = rest.split_at(end);
    let authority = match (authority.split_once('@'), rest.matches('@').count()) {
        (None, 0) => authority.to_string(),
        (Some((user, host)), 1) => match user.split_once(':') {
            Some((user, _)) => format!("{user}:{MASK}@{host}"),
            None => format!("{user}@{host}"),
        },
        // `@`, `/` ou `?` sem codificar dentro da senha.
        _ => return hidden,
    };
    // Opções podem trazer credenciais (`?password=…`).
    let tail = match tail.find(['?', '#']) {
        Some(i) => format!("{}{MASK}", &tail[..=i]),
        None => tail.to_string(),
    };
    format!("{scheme}://{authority}{tail}")
}

/// O que falta no projeto para usar um recurso: o texto a acrescentar e o arquivo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Missing {
    pub file: &'static str,
    pub line: String,
}

/// O driver deste banco ("postgres", "mysql" ou "sqlite") está no projeto?
/// É uma leitura simples do código: serve para avisar, nunca para impedir.
pub fn missing_driver(project: &Path, kind: ProjectKind, driver: &str) -> Option<Missing> {
    if kind == ProjectKind::LaravelGo {
        let text = read(&project.join("bootstrap").join("app.go"))?;
        let import = format!("\"go.laravel.com/db/{driver}\"");
        let found = text.lines().any(|l| l.split("//").next().unwrap_or_default().contains(&import));
        return (!found).then(|| Missing { file: "bootstrap/app.go", line: format!("{driver}.Driver") });
    }
    missing_feature(project, &format!("database-{driver}"))
}

/// O `Cargo.toml` liga esta opção do `laravel-rust`?
pub fn missing_feature(project: &Path, feature: &str) -> Option<Missing> {
    let cargo = read(&project.join("Cargo.toml"))?.parse::<toml::Table>().ok()?;
    let spec = cargo.get("dependencies")?.as_table()?.iter().find_map(|(name, spec)| {
        let package = spec.get("package").and_then(|p| p.as_str()).unwrap_or(name);
        (package == "laravel-rust").then_some(spec)
    })?;
    // Herdada do workspace: as opções estão em outro arquivo.
    if spec.get("workspace").is_some() {
        return None;
    }
    let on = spec
        .get("features")
        .and_then(|f| f.as_array())
        .is_some_and(|f| f.iter().any(|f| f.as_str() == Some(feature)));
    (!on).then(|| Missing { file: "Cargo.toml", line: format!("laravel-rust = {{ features = [\"{feature}\"] }}") })
}

/// O que impede o Reverb: no Go ele já vem; no Rust é uma opção do `Cargo.toml`.
pub fn missing_reverb(project: &Path, kind: ProjectKind) -> Option<Missing> {
    if kind == ProjectKind::LaravelRust { missing_feature(project, "reverb") } else { None }
}

/// Chaves preenchidas no `.env` que fazem o Laravel ignorar o `DATABASE_URL`
/// (ou usar outro servidor junto).
pub fn overriding_keys(env: &str, kind: ProjectKind) -> Vec<&'static str> {
    ["DB_CONNECTION", "DB_WRITE_URL", "DB_READ_HOSTS"]
        .into_iter()
        // No Rust, DB_CONNECTION é só o nome da conexão que recebe a URL.
        .filter(|k| kind == ProjectKind::LaravelGo || *k != "DB_CONNECTION")
        .filter(|k| get(env, k).is_some_and(|v| !v.trim().is_empty()))
        .collect()
}

/// Leitura com limite: são arquivos do projeto.
fn read(path: &Path) -> Option<String> {
    let meta = std::fs::metadata(path).ok()?;
    (meta.is_file() && meta.len() <= 1024 * 1024).then(|| std::fs::read_to_string(path).ok()).flatten()
}

/// O caminho pode ir entre aspas numa linha do `cmd.exe`?
pub fn is_cmd_path(path: &Path) -> bool {
    let text = path.to_string_lossy();
    path.is_absolute() && !text.chars().any(|c| c.is_control() || "\"%!".contains(c))
}

/// `.exe` que o `cargo build` gera, a partir de `cargo metadata --no-deps`.
pub fn cargo_exe(metadata: &str, project: &Path) -> Option<PathBuf> {
    let json: serde_json::Value = serde_json::from_str(metadata).ok()?;
    let packages = json.get("packages")?.as_array()?;
    let package = packages
        .iter()
        .find(|p| {
            let manifest = p.get("manifest_path").and_then(|m| m.as_str()).map(Path::new);
            manifest.and_then(Path::parent).is_some_and(|dir| crate::store::same_path(dir, project))
        })
        .or_else(|| packages.first().filter(|_| packages.len() == 1))?;
    let bins: Vec<&str> = package
        .get("targets")?
        .as_array()?
        .iter()
        .filter(|t| t.get("kind").and_then(|k| k.as_array()).is_some_and(|k| k.iter().any(|k| k == "bin")))
        .filter_map(|t| t.get("name")?.as_str())
        .collect();
    let text = |key: &str| package.get(key).and_then(|v| v.as_str());
    // A mesma escolha do `cargo run`.
    let name = text("default_run")
        .or_else(|| (bins.len() == 1).then(|| bins[0]))
        .or_else(|| text("name").filter(|n| bins.contains(n)))?;
    if !crate::safety::is_safe_component(name) {
        return None;
    }
    let exe = Path::new(json.get("target_directory")?.as_str()?).join("debug").join(format!("{name}.exe"));
    is_cmd_path(&exe).then_some(exe)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::envfile::{apply, validate};
    use ProjectKind::{LaravelGo, LaravelRust};

    #[test]
    fn builds_urls() {
        assert_eq!(database_url("postgres", "postgres", None, "127.0.0.1", 5432, "loja"), "postgres://postgres@127.0.0.1:5432/loja");
        assert_eq!(database_url("mysql", "root", None, "::1", 3306, "loja"), "mysql://root@[::1]:3306/loja");
        assert_eq!(encode("a@b:c/d%"), "a%40b%3Ac%2Fd%25");
    }

    #[test]
    fn password_stays_inside_the_url() {
        // Todos os caracteres ASCII, inclusive aspas, `$`, `#` e quebras de linha.
        let password: String = (0u8..128).map(char::from).collect();
        let url = database_url("mysql", "r@x", Some(&password), "db.local", 3306, "loja");
        assert!(!url.contains(|c: char| c.is_ascii_control() || "'\"$#{}=` ".contains(c)));
        // Os separadores são só os da própria URL.
        assert_eq!((url.matches('@').count(), url.matches('/').count(), url.matches(':').count()), (1, 3, 3));
        let changes = [EnvChange::set("DATABASE_URL", &url)];
        validate(&changes).unwrap();
        let (text, _) = apply("", &changes);
        assert_eq!(text.lines().count(), 1);
        assert_eq!(get(&text, "DATABASE_URL").as_deref(), Some(url.as_str()));
    }

    #[test]
    fn preview_never_shows_the_password() {
        assert_eq!(mask_url("postgres://u:segredo@h:5432/loja"), "postgres://u:••••••@h:5432/loja");
        assert_eq!(mask_url("postgres://postgres@127.0.0.1:5432/loja"), "postgres://postgres@127.0.0.1:5432/loja");
        assert_eq!(mask_url("redis://127.0.0.1:6379"), "redis://127.0.0.1:6379");
        assert_eq!(mask_url("sqlite:storage/app/database.sqlite"), "sqlite:storage/app/database.sqlite");
        for bad in [
            "postgres://u:segredo@x@h/loja", "postgres://u:a/segredo@h/loja", "postgres://u:a?segredo@h/loja",
            "postgres://h/loja?user=u&password=segredo", "postgres://u:x@h/loja?sslpassword=segredo", "redis://:segredo@h",
            "segredo", "u:segredo@h", "://u:segredo@h", "pg segredo://h/x", "postgres://h/loja#segredo",
        ] {
            assert!(!mask_url(bad).contains("segredo"), "{bad} → {}", mask_url(bad));
        }
    }

    #[test]
    fn each_project_gets_its_redis_db() {
        assert_eq!(pick_redis_db(&[]), Some(2));
        assert_eq!(pick_redis_db(&[2, 4]), Some(3));
        assert_eq!(pick_redis_db(&(0..=15).collect::<Vec<_>>()), None);
        validate(&redis_changes(6379, 2)).unwrap();
    }

    #[test]
    fn finds_missing_drivers() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        // Sem o arquivo não dá para saber: não avisa.
        assert_eq!(missing_driver(dir, LaravelGo, "postgres"), None);
        std::fs::create_dir_all(dir.join("bootstrap")).unwrap();
        std::fs::write(dir.join("bootstrap/app.go"), "import (\n\t\"go.laravel.com/db/postgres\"\n\t// \"go.laravel.com/db/mysql\"\n)").unwrap();
        assert_eq!(missing_driver(dir, LaravelGo, "postgres"), None);
        assert_eq!(missing_driver(dir, LaravelGo, "mysql").unwrap().file, "bootstrap/app.go");

        let cargo = |text: &str| std::fs::write(dir.join("Cargo.toml"), text).unwrap();
        cargo("[dependencies]\nlaravel-rust = { version = \"0.7\", features = [\"database-postgres\", \"redis\"] }");
        assert_eq!(missing_driver(dir, LaravelRust, "postgres"), None);
        assert!(missing_driver(dir, LaravelRust, "sqlite").is_some());
        assert!(missing_reverb(dir, LaravelRust).is_some());
        assert_eq!(missing_reverb(dir, LaravelGo), None);
        cargo("[dependencies]\nl = { package = \"laravel-rust\", features = [\"reverb\"] }");
        assert_eq!(missing_reverb(dir, LaravelRust), None);
        cargo("[dependencies]\nlaravel-rust = { workspace = true }");
        assert_eq!(missing_reverb(dir, LaravelRust), None);
        cargo("[dependencies\nlaravel-rust = \"\\u0000\"");
        assert_eq!(missing_reverb(dir, LaravelRust), None);
    }

    #[test]
    fn warns_about_keys_that_win_over_the_url() {
        let env = "DB_CONNECTION=reporting\nDB_READ_HOSTS=\nDB_WRITE_URL=postgres://x\n";
        assert_eq!(overriding_keys(env, LaravelGo), ["DB_CONNECTION", "DB_WRITE_URL"]);
        assert_eq!(overriding_keys(env, LaravelRust), ["DB_WRITE_URL"]);
    }

    fn metadata(target: &str, name: &str, bins: &[&str], default_run: Option<&str>) -> String {
        let targets: Vec<_> = bins.iter().map(|b| serde_json::json!({ "kind": ["bin"], "name": b })).collect();
        serde_json::json!({
            "packages": [{ "name": name, "manifest_path": "C:\\p\\loja\\Cargo.toml", "targets": targets, "default_run": default_run }],
            "target_directory": target,
        })
        .to_string()
    }

    #[cfg(windows)]
    #[test]
    fn picks_the_program_cargo_would_run() {
        let dir = Path::new("C:\\p\\loja");
        let exe = |m: String| cargo_exe(&m, dir);
        assert_eq!(exe(metadata("C:\\p\\loja\\target", "loja", &["loja"], None)), Some("C:\\p\\loja\\target\\debug\\loja.exe".into()));
        assert_eq!(exe(metadata("C:\\t", "loja", &["a", "b"], Some("b"))), Some("C:\\t\\debug\\b.exe".into()));
        assert_eq!(exe(metadata("C:\\t", "loja", &["a", "b"], None)), None);
    }

    #[cfg(windows)]
    #[test]
    fn hostile_metadata_never_reaches_the_command_line() {
        let dir = Path::new("C:\\p\\loja");
        for name in ["..\\..\\x", "a\" & calc & \"", "%PATH%", "a b", "CON", ""] {
            assert_eq!(cargo_exe(&metadata("C:\\t", "loja", &[name], None), dir), None, "{name:?}");
        }
        for target in ["C:\\t\" & calc", "C:\\%TEMP%", "relativo", "C:\\t\r\ncalc", "C:\\a!b!"] {
            assert_eq!(cargo_exe(&metadata(target, "loja", &["loja"], None), dir), None, "{target:?}");
        }
        assert_eq!(cargo_exe("não é json", dir), None);
    }
}
