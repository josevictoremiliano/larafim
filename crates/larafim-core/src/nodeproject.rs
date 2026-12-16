//! Ações rápidas do Node: quais scripts do `package.json` oferecer como
//! botão e se as dependências estão instaladas e em dia. Só lê arquivos.

use std::path::Path;
use std::time::SystemTime;

use serde::Serialize;

use crate::projects::read_json;
use crate::safety::is_script_name;

/// Limite de botões: um `package.json` com centenas de scripts não vira uma
/// parede de botões.
const MAX_SCRIPTS: usize = 24;

/// Os mais usados primeiro, na ordem em que costumam rodar.
const FIRST: &[&str] = &["build", "test", "lint", "typecheck", "type-check", "check", "format"];

/// npm, pnpm, yarn ou bun, pelo lockfile.
pub fn manager(dir: &Path) -> &'static str {
    crate::projects::package_manager(dir)
}

/// Scripts que não terminam sozinhos (servidor, watch): esses são do
/// servidor do Node do projeto, não de um botão que espera o fim.
pub fn is_long_running(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    matches!(n.as_str(), "dev" | "start" | "serve" | "preview" | "watch" | "storybook")
        || n.starts_with("dev:")
        || n.starts_with("start:")
        || n.ends_with(":dev")
        || n.ends_with(":serve")
        || n.contains("watch")
        // Ganchos do npm rodam sozinhos antes/depois de outros scripts.
        || ["pre", "post"].iter().any(|p| n.starts_with(p) && n.len() > p.len() && is_hook(&n[p.len()..]))
}

fn is_hook(rest: &str) -> bool {
    matches!(rest, "install" | "build" | "test" | "pack" | "publish" | "prepare" | "start" | "dev" | "version")
}

/// Scripts para botões: só nomes seguros, sem os que não terminam.
pub fn quick_scripts(dir: &Path) -> Vec<String> {
    let Some(package) = read_json(&dir.join("package.json")) else { return Vec::new() };
    let Some(scripts) = package.get("scripts").and_then(|s| s.as_object()) else { return Vec::new() };
    let mut names: Vec<String> = scripts
        .iter()
        .filter(|(_, v)| v.is_string())
        .map(|(k, _)| k.clone())
        // `install`/`prepare` são ganchos do próprio gerenciador.
        .filter(|k| is_script_name(k) && !is_long_running(k) && !matches!(k.as_str(), "prepare" | "install"))
        .collect();
    names.sort_by_key(|n| (FIRST.iter().position(|f| f == n).unwrap_or(FIRST.len()), n.to_lowercase()));
    names.truncate(MAX_SCRIPTS);
    names
}

/// Situação do `node_modules`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Deps {
    /// Sem `package.json`: nada a instalar.
    None,
    /// Sem `node_modules`.
    Missing,
    /// O `package.json` ou o lockfile mudou depois da última instalação.
    Stale,
    Ok,
}

fn modified(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

/// Compara a data do `package.json`/lockfile com o arquivo que cada
/// gerenciador grava ao instalar. Sem esse arquivo, não dá para saber: `Ok`.
pub fn deps(dir: &Path) -> Deps {
    if !dir.join("package.json").is_file() {
        return Deps::None;
    }
    let modules = dir.join("node_modules");
    if !modules.is_dir() {
        return Deps::Missing;
    }
    // O pnpm guarda uma cópia do lockfile instalado: comparar o conteúdo é
    // exato (a data muda à toa num `git checkout` que não mexe em nada).
    if manager(dir) == "pnpm"
        && let Some(same) = same_text(&dir.join("pnpm-lock.yaml"), &modules.join(".pnpm").join("lock.yaml"))
    {
        return if same { Deps::Ok } else { Deps::Stale };
    }
    let (lock, marker) = match manager(dir) {
        "pnpm" => ("pnpm-lock.yaml", ".modules.yaml"),
        "yarn" => ("yarn.lock", if modules.join(".yarn-state.yml").is_file() { ".yarn-state.yml" } else { ".yarn-integrity" }),
        "bun" => (if dir.join("bun.lock").is_file() { "bun.lock" } else { "bun.lockb" }, ".bun-tag"),
        _ => ("package-lock.json", ".package-lock.json"),
    };
    let Some(installed) = modified(&modules.join(marker)) else { return Deps::Ok };
    // Folga de 2 s: o gerenciador grava o lockfile e o marcador quase juntos.
    let newer = |f: &str| modified(&dir.join(f)).is_some_and(|m| m > installed + std::time::Duration::from_secs(2));
    if newer("package.json") || newer(lock) { Deps::Stale } else { Deps::Ok }
}

/// Mesmo texto, sem contar o fim de linha (`\r\n` × `\n`). `None` se um
/// dos dois não puder ser lido ou for grande demais para comparar.
fn same_text(a: &Path, b: &Path) -> Option<bool> {
    const LIMIT: u64 = 32 * 1024 * 1024;
    let small = |p: &Path| std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.len() <= LIMIT);
    if !small(a) || !small(b) {
        return None;
    }
    let read = |p: &Path| std::fs::read(p).ok().map(|bytes| bytes.into_iter().filter(|c| *c != b'\r').collect::<Vec<u8>>());
    Some(read(a)? == read(b)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn write(dir: &Path, file: &str, content: &str) {
        let path = dir.join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }

    fn set_old(path: &Path) {
        let old = SystemTime::now() - std::time::Duration::from_secs(3600);
        fs::File::options().write(true).open(path).unwrap().set_modified(old).unwrap();
    }

    #[test]
    fn scripts_order_and_filters() {
        let tmp = tempfile::tempdir().unwrap();
        write(
            tmp.path(),
            "package.json",
            r#"{"scripts":{"zeta":"x","dev":"vite","start:dev":"nest start --watch","test:watch":"vitest","lint":"eslint .",
            "build":"vite build","preview":"vite preview","prebuild":"rimraf dist","postinstall":"x","prepare":"husky",
            "format":"prettier -w .","install":"node-gyp rebuild","precommit":"lint-staged","test":"vitest run","numero":1}}"#,
        );
        assert_eq!(quick_scripts(tmp.path()), ["build", "test", "lint", "format", "precommit", "zeta"]);
    }

    #[test]
    fn hostile_script_names() {
        let tmp = tempfile::tempdir().unwrap();
        write(
            tmp.path(),
            "package.json",
            r#"{"scripts":{"ok":"x","a&calc":"x","--help":"x","a b":"x","%PATH%":"x","a|b":"x","x\"y":"x","..\\x":"x","<script>":"x","a\r\nb":"x"}}"#,
        );
        assert_eq!(quick_scripts(tmp.path()), ["ok"]);
        write(tmp.path(), "package.json", r#"{"scripts":["build"]}"#);
        assert!(quick_scripts(tmp.path()).is_empty());
        assert!(quick_scripts(&tmp.path().join("nao-existe")).is_empty());

        let many: Vec<String> = (0..100).map(|i| format!("\"s{i}\":\"x\"")).collect();
        write(tmp.path(), "package.json", &format!(r#"{{"scripts":{{{}}}}}"#, many.join(",")));
        assert_eq!(quick_scripts(tmp.path()).len(), MAX_SCRIPTS);
    }

    #[test]
    fn long_running() {
        for yes in ["dev", "start", "start:dev", "dev:api", "serve", "watch", "build:watch", "test:watch", "preview", "web:dev", "prebuild", "postinstall"] {
            assert!(is_long_running(yes), "{yes}");
        }
        for no in ["build", "test", "lint", "typecheck", "precommit", "prettier", "deploy", "starter"] {
            assert!(!is_long_running(no), "{no}");
        }
    }

    #[test]
    fn deps_states() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        assert_eq!(deps(dir), Deps::None);
        write(dir, "package.json", "{}");
        assert_eq!(deps(dir), Deps::Missing);

        write(dir, "package-lock.json", "{}");
        write(dir, "node_modules/.package-lock.json", "{}");
        assert_eq!(deps(dir), Deps::Ok);
        set_old(&dir.join("node_modules/.package-lock.json"));
        assert_eq!(deps(dir), Deps::Stale);

        // pnpm: compara com a cópia instalada, ignorando o fim de linha.
        write(dir, "pnpm-lock.yaml", "lockfileVersion: '9.0'\r\npackages: {}\r\n");
        write(dir, "node_modules/.pnpm/lock.yaml", "lockfileVersion: '9.0'\npackages: {}\n");
        assert_eq!(manager(dir), "pnpm");
        set_old(&dir.join("node_modules/.pnpm/lock.yaml"));
        assert_eq!(deps(dir), Deps::Ok, "data velha, mesmo conteúdo");
        write(dir, "pnpm-lock.yaml", "lockfileVersion: '9.0'\npackages: {a: 1}\n");
        assert_eq!(deps(dir), Deps::Stale);

        // Sem a cópia: cai na data do .modules.yaml.
        fs::remove_file(dir.join("node_modules/.pnpm/lock.yaml")).unwrap();
        write(dir, "node_modules/.modules.yaml", "");
        assert_eq!(deps(dir), Deps::Ok);
        set_old(&dir.join("node_modules/.modules.yaml"));
        assert_eq!(deps(dir), Deps::Stale);

        // Sem marcador conhecido: não acusa.
        fs::remove_file(dir.join("node_modules/.modules.yaml")).unwrap();
        assert_eq!(deps(dir), Deps::Ok);
    }
}
