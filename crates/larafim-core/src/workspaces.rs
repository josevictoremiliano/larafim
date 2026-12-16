//! Monorepos do Node: lê os workspaces declarados (`workspaces` do
//! `package.json` no npm/yarn/bun, `pnpm-workspace.yaml` no pnpm) e descreve
//! cada pacote. Só roda quando o painel do projeto abre, nunca na varredura
//! das pastas raiz (que passa por todos os projetos).
//!
//! Nomes de pasta e de pacote vêm do projeto (dado de fora) e acabam num
//! comando do `cmd.exe`: só entram os que passam por `safety`.

use std::path::Path;

use serde::Serialize;

use crate::projects::{dev_script, package_manager, read_json};
use crate::safety::{is_npm_package_name, is_safe_component};

/// Limites para um `package.json` hostil não fazer o Larafim varrer o disco.
const MAX_PATTERNS: usize = 32;
const MAX_PACKAGES: usize = 64;
const MAX_DEPTH: usize = 4;

/// O que o pacote parece ser, pelas dependências.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum PackageRole {
    /// Interface (Vite, Next, Nuxt…).
    Frontend,
    /// API/servidor (Express, Fastify, NestJS…).
    Backend,
    /// Tem script de desenvolvimento, mas sem framework conhecido.
    App,
    /// Sem script de desenvolvimento: biblioteca/config compartilhada.
    Library,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct WorkspacePackage {
    /// Nome do `package.json` (ou a pasta, se não tiver). Só para exibir.
    pub name: String,
    /// Pasta relativa à raiz, com `/` (`apps/web`).
    pub dir: String,
    pub role: PackageRole,
    pub framework: Option<&'static str>,
    /// Scripts comuns que o pacote tem (`dev`, `build`…).
    pub scripts: Vec<&'static str>,
    /// Comando, rodado na raiz, que sobe só este pacote (`pnpm --filter ./apps/web dev`).
    pub dev_command: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Workspace {
    /// npm, pnpm, yarn ou bun.
    pub manager: &'static str,
    /// Orquestrador do monorepo, se houver (Turborepo, Nx, Lerna).
    pub tool: Option<&'static str>,
    /// Comando de desenvolvimento da raiz (costuma subir tudo junto).
    pub root_command: Option<String>,
    pub packages: Vec<WorkspacePackage>,
}

/// Frameworks reconhecidos, na ordem de prioridade: meta-frameworks primeiro
/// (um Next com `express` continua sendo front), depois servidores, depois
/// ferramentas de build genéricas.
const FRAMEWORKS: &[(&str, &str, PackageRole)] = &[
    ("next", "Next.js", PackageRole::Frontend),
    ("nuxt", "Nuxt", PackageRole::Frontend),
    ("@sveltejs/kit", "SvelteKit", PackageRole::Frontend),
    ("astro", "Astro", PackageRole::Frontend),
    ("@remix-run/react", "Remix", PackageRole::Frontend),
    ("@angular/core", "Angular", PackageRole::Frontend),
    ("@nestjs/core", "NestJS", PackageRole::Backend),
    ("@adonisjs/core", "AdonisJS", PackageRole::Backend),
    ("fastify", "Fastify", PackageRole::Backend),
    ("hono", "Hono", PackageRole::Backend),
    ("express", "Express", PackageRole::Backend),
    ("koa", "Koa", PackageRole::Backend),
    ("@hapi/hapi", "hapi", PackageRole::Backend),
    ("elysia", "Elysia", PackageRole::Backend),
    ("vite", "Vite", PackageRole::Frontend),
    ("react-scripts", "Create React App", PackageRole::Frontend),
];

const SCRIPTS: &[&str] = &["dev", "start", "build", "test", "lint"];

/// Lê o monorepo da pasta. `None` se não declarar workspaces ou nenhum
/// pacote existir.
pub fn inspect(dir: &Path) -> Option<Workspace> {
    let package = read_json(&dir.join("package.json"))?;
    let mut patterns = package_patterns(&package);
    if let Ok(text) = std::fs::read_to_string(dir.join("pnpm-workspace.yaml")) {
        patterns.extend(pnpm_patterns(&text));
    }
    patterns.truncate(MAX_PATTERNS);

    let manager = package_manager(dir);
    let mut packages: Vec<WorkspacePackage> = Vec::new();
    for pattern in patterns {
        for rel in expand(dir, &pattern) {
            if packages.len() >= MAX_PACKAGES {
                break;
            }
            if packages.iter().any(|p| p.dir.eq_ignore_ascii_case(&rel)) {
                continue;
            }
            if let Some(p) = describe(dir, &rel, manager) {
                packages.push(p);
            }
        }
    }
    if packages.is_empty() {
        return None;
    }

    let tool = [("turbo.json", "Turborepo"), ("nx.json", "Nx"), ("lerna.json", "Lerna")]
        .into_iter()
        .find(|(file, _)| dir.join(file).is_file())
        .map(|(_, name)| name);

    Some(Workspace {
        manager,
        tool,
        root_command: crate::projects::node_command(dir, &package),
        packages,
    })
}

/// `"workspaces": ["apps/*"]` ou `"workspaces": {"packages": ["apps/*"]}`.
fn package_patterns(package: &serde_json::Value) -> Vec<String> {
    let list = match package.get("workspaces") {
        Some(serde_json::Value::Array(a)) => a,
        Some(serde_json::Value::Object(o)) => match o.get("packages") {
            Some(serde_json::Value::Array(a)) => a,
            _ => return Vec::new(),
        },
        _ => return Vec::new(),
    };
    list.iter().filter_map(|v| v.as_str()).map(str::to_owned).collect()
}

/// Lê só a lista `packages:` do `pnpm-workspace.yaml`, em bloco (`- 'apps/*'`)
/// ou na mesma linha (`packages: ['apps/*']`). O formato usado na prática é
/// simples (uma lista de textos), então não vale um parser de YAML.
fn pnpm_patterns(text: &str) -> Vec<String> {
    let clean = |item: &str| item.trim().trim_matches(|c| c == '"' || c == '\'').trim().to_string();
    let mut out = Vec::new();
    let mut inside = false;
    for line in text.lines() {
        let line = line.split(" #").next().unwrap_or("");
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let top_level = !line.starts_with([' ', '\t', '-']);
        if top_level {
            let rest = trimmed.strip_prefix("packages:").map(str::trim);
            inside = rest.is_some_and(str::is_empty);
            if let Some(flow) = rest.and_then(|r| r.strip_prefix('[')).and_then(|r| r.strip_suffix(']')) {
                out.extend(flow.split(',').map(clean).filter(|i| !i.is_empty()));
            }
            continue;
        }
        if inside && let Some(item) = trimmed.strip_prefix('-') {
            let item = clean(item);
            if !item.is_empty() {
                out.push(item);
            }
        }
    }
    out
}

/// Pastas (relativas, com `/`) que casam com o padrão. Aceita só o que se vê
/// nos monorepos: pastas literais e `*`/`**` no último nível (`apps/*`).
/// Negação (`!…`), caminhos absolutos, `..` e nomes estranhos ficam de fora.
fn expand(root: &Path, pattern: &str) -> Vec<String> {
    let pattern = pattern.trim().replace('\\', "/");
    let pattern = pattern.trim_start_matches("./").trim_end_matches('/');
    if pattern.is_empty() || pattern.starts_with(['!', '/']) {
        return Vec::new();
    }
    let parts: Vec<&str> = pattern.split('/').collect();
    let (last, base) = parts.split_last().expect("split nunca é vazio");
    if parts.len() > MAX_DEPTH || !base.iter().all(|p| is_safe_component(p)) {
        return Vec::new();
    }
    // Cada nível precisa ser pasta de verdade: uma junção no meio
    // (`apps` → fora do projeto) também levaria para fora.
    let mut base_dir = root.to_path_buf();
    for part in base {
        base_dir.push(part);
        if !is_real_dir(&base_dir) {
            return Vec::new();
        }
    }
    let prefix = |name: &str| {
        let mut rel = base.join("/");
        if !rel.is_empty() {
            rel.push('/');
        }
        rel.push_str(name);
        rel
    };

    if *last == "*" || *last == "**" {
        let Ok(entries) = std::fs::read_dir(&base_dir) else { return Vec::new() };
        let mut names: Vec<String> = entries
            .flatten()
            // `file_type` não segue links: junções e symlinks (que podem levar
            // para fora do projeto) ficam de fora.
            .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| is_safe_component(n) && !n.eq_ignore_ascii_case("node_modules"))
            .filter(|n| base_dir.join(n).join("package.json").is_file())
            .collect();
        names.sort_by_key(|n| n.to_lowercase());
        names.iter().map(|n| prefix(n)).collect()
    } else if is_safe_component(last) && is_real_dir(&base_dir.join(last)) {
        vec![prefix(last)]
    } else {
        Vec::new()
    }
}

/// Pasta de verdade (não link) dentro do projeto.
fn is_real_dir(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| m.is_dir())
}

fn describe(root: &Path, rel: &str, manager: &str) -> Option<WorkspacePackage> {
    let package = read_json(&root.join(rel).join("package.json"))?;
    let folder = rel.rsplit('/').next().unwrap_or(rel).to_string();
    let declared = package.get("name").and_then(|v| v.as_str()).filter(|n| is_npm_package_name(n));

    let has_dep = |dep: &str| {
        ["dependencies", "devDependencies"].iter().any(|k| package.get(*k).and_then(|d| d.get(dep)).is_some())
    };
    let found = FRAMEWORKS.iter().find(|(dep, _, _)| has_dep(dep));
    let script = dev_script(&package);
    let role = match (found, script) {
        (Some((_, _, role)), _) => *role,
        (None, Some(_)) => PackageRole::App,
        (None, None) => PackageRole::Library,
    };
    let scripts = package.get("scripts");
    let scripts = SCRIPTS.iter().copied().filter(|s| scripts.and_then(|x| x.get(*s)).is_some()).collect();

    Some(WorkspacePackage {
        name: declared.map(str::to_owned).unwrap_or(folder),
        dir: rel.to_string(),
        role,
        framework: found.map(|(_, name, _)| *name),
        scripts,
        dev_command: script.and_then(|s| filtered_command(manager, rel, declared, s)),
    })
}

/// Comando que roda o script de um só pacote, a partir da raiz. `rel` já
/// passou por `is_safe_component` em cada parte; o yarn precisa do nome do
/// pacote, que passou por `is_npm_package_name`.
fn filtered_command(manager: &str, rel: &str, name: Option<&str>, script: &str) -> Option<String> {
    Some(match manager {
        "pnpm" => format!("pnpm --filter ./{rel} {script}"),
        "yarn" => format!("yarn workspace {} {script}", name?),
        "bun" => format!("bun run --filter ./{rel} {script}"),
        _ => format!("npm run {script} -w {rel}"),
    })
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

    #[test]
    fn npm_workspaces_with_roles() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        write(root, "package.json", r#"{"workspaces":["apps/*","packages/*"],"scripts":{"dev":"turbo dev"}}"#);
        write(root, "turbo.json", "{}");
        write(root, "apps/web/package.json", r#"{"name":"@acme/web","scripts":{"dev":"next dev","build":"next build"},"dependencies":{"next":"15","express":"4"}}"#);
        write(root, "apps/api/package.json", r#"{"name":"api","scripts":{"start":"node ."},"dependencies":{"fastify":"5"}}"#);
        write(root, "packages/ui/package.json", r#"{"name":"@acme/ui","devDependencies":{"vite":"6"}}"#);
        write(root, "packages/config/package.json", r#"{"name":"@acme/config"}"#);
        write(root, "packages/worker/package.json", r#"{"scripts":{"dev":"tsx watch ."}}"#);
        fs::create_dir_all(root.join("packages/sem-package")).unwrap();

        let w = inspect(root).unwrap();
        assert_eq!(w.manager, "npm");
        assert_eq!(w.tool, Some("Turborepo"));
        assert_eq!(w.root_command.as_deref(), Some("npm run dev"));
        let dirs: Vec<_> = w.packages.iter().map(|p| p.dir.as_str()).collect();
        assert_eq!(dirs, ["apps/api", "apps/web", "packages/config", "packages/ui", "packages/worker"]);

        let web = &w.packages[1];
        assert_eq!((web.name.as_str(), web.role, web.framework), ("@acme/web", PackageRole::Frontend, Some("Next.js")));
        assert_eq!(web.scripts, ["dev", "build"]);
        assert_eq!(web.dev_command.as_deref(), Some("npm run dev -w apps/web"));

        let api = &w.packages[0];
        assert_eq!((api.role, api.framework), (PackageRole::Backend, Some("Fastify")));
        assert_eq!(api.dev_command.as_deref(), Some("npm run start -w apps/api"));

        // Vite sem script de dev continua "front", mas sem comando.
        assert_eq!((w.packages[3].role, w.packages[3].dev_command.as_deref()), (PackageRole::Frontend, None));
        assert_eq!(w.packages[2].role, PackageRole::Library);
        let worker = &w.packages[4];
        assert_eq!((worker.name.as_str(), worker.role), ("worker", PackageRole::App));
    }

    #[test]
    fn pnpm_yaml_and_commands_per_manager() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        write(root, "package.json", r#"{"name":"mono"}"#);
        write(root, "pnpm-lock.yaml", "");
        write(
            root,
            "pnpm-workspace.yaml",
            "# comentário\npackages:\n  - 'apps/*'\n  - \"libs/core\"  # núcleo\n  - '!apps/ignorada'\ncatalog:\n  - 'outros/*'\n",
        );
        write(root, "apps/web/package.json", r#"{"name":"web","scripts":{"dev":"vite"}}"#);
        write(root, "libs/core/package.json", r#"{"name":"core"}"#);
        write(root, "outros/x/package.json", r#"{"name":"x"}"#);

        let w = inspect(root).unwrap();
        assert_eq!(w.manager, "pnpm");
        assert_eq!(w.root_command, None);
        let dirs: Vec<_> = w.packages.iter().map(|p| p.dir.as_str()).collect();
        assert_eq!(dirs, ["apps/web", "libs/core"]);
        assert_eq!(w.packages[0].dev_command.as_deref(), Some("pnpm --filter ./apps/web dev"));

        assert_eq!(filtered_command("yarn", "apps/web", Some("@a/web"), "dev").as_deref(), Some("yarn workspace @a/web dev"));
        assert_eq!(filtered_command("yarn", "apps/web", None, "dev"), None);
        assert_eq!(filtered_command("bun", "apps/web", None, "dev").as_deref(), Some("bun run --filter ./apps/web dev"));
    }

    #[test]
    fn workspaces_object_form() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        write(root, "package.json", r#"{"workspaces":{"packages":["./site/"]}}"#);
        write(root, "yarn.lock", "");
        write(root, "site/package.json", r#"{"name":"site","scripts":{"dev":"astro dev"},"dependencies":{"astro":"5"}}"#);
        let w = inspect(root).unwrap();
        assert_eq!(w.packages[0].dir, "site");
        assert_eq!(w.packages[0].framework, Some("Astro"));
        assert_eq!(w.packages[0].dev_command.as_deref(), Some("yarn workspace site dev"));
    }

    #[test]
    fn not_a_monorepo() {
        let tmp = tempfile::tempdir().unwrap();
        write(tmp.path(), "package.json", r#"{"scripts":{"dev":"vite"}}"#);
        assert_eq!(inspect(tmp.path()), None);
        write(tmp.path(), "package.json", r#"{"workspaces":["nada/*"]}"#);
        assert_eq!(inspect(tmp.path()), None);
        assert_eq!(inspect(&tmp.path().join("nao-existe")), None);
    }

    #[test]
    fn hostile_patterns_and_names() {
        let tmp = tempfile::tempdir().unwrap();
        let outer = tmp.path();
        write(outer, "segredo/package.json", r#"{"name":"segredo","scripts":{"dev":"x"}}"#);
        let root = outer.join("proj");
        write(
            &root,
            "package.json",
            r#"{"workspaces":["../segredo","x.php.","..\\segredo","../*","/etc/*","C:/Windows/*","CON","apps/*","a/b/c/d/e/*","app&calc","%TEMP%"]}"#,
        );
        write(&root, "apps/ok/package.json", r#"{"name":"ok&calc","scripts":{"dev":"vite"}}"#);
        write(&root, "apps/x y/package.json", r#"{"name":"xy","scripts":{"dev":"vite"}}"#);
        write(&root, "apps/a&b/package.json", r#"{"name":"ab","scripts":{"dev":"vite"}}"#);
        write(&root, "apps/ARQUIV~1/package.json", r#"{"name":"tilde"}"#);
        write(&root, "apps/.oculta/package.json", r#"{"name":"oculta"}"#);
        write(&root, "apps/node_modules/package.json", r#"{"name":"nm"}"#);

        let w = inspect(&root).unwrap();
        let dirs: Vec<_> = w.packages.iter().map(|p| p.dir.as_str()).collect();
        assert_eq!(dirs, ["apps/ok"]);
        // Nome inválido: mostra a pasta e não entra em comando nenhum.
        assert_eq!(w.packages[0].name, "ok");
        assert_eq!(w.packages[0].dev_command.as_deref(), Some("npm run dev -w apps/ok"));
        assert_eq!(filtered_command("yarn", "apps/ok", None, "dev"), None);
    }

    #[test]
    fn caps_hostile_sizes() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let many: Vec<String> = (0..200).map(|i| format!("\"p{i}\"")).collect();
        write(root, "package.json", &format!(r#"{{"workspaces":[{}]}}"#, many.join(",")));
        for i in 0..200 {
            write(root, &format!("p{i}/package.json"), "{}");
        }
        assert_eq!(inspect(root).unwrap().packages.len(), MAX_PATTERNS);
        assert!(pnpm_patterns("packages:\r\n  - 'a/*'\r\n").contains(&"a/*".to_string()));
        assert_eq!(pnpm_patterns("packages: ['apps/*', \"libs/ui\"] # flow\nonlyBuilt: [x]\n"), ["apps/*", "libs/ui"]);
    }

    #[cfg(windows)]
    #[test]
    fn junctions_are_not_followed() {
        let tmp = tempfile::tempdir().unwrap();
        let outer = tmp.path();
        write(outer, "fora/package.json", r#"{"name":"fora"}"#);
        write(outer, "fora/sub/x/package.json", r#"{"name":"fundo"}"#);
        let root = outer.join("proj");
        write(&root, "package.json", r#"{"workspaces":["apps/*","link","meio/sub/*","meio/sub/x"]}"#);
        write(&root, "apps/web/package.json", r#"{"name":"web"}"#);
        for link in [root.join("apps").join("fora"), root.join("link"), root.join("meio")] {
            let ok = std::process::Command::new("cmd")
                .args(["/C", "mklink", "/J"])
                .arg(&link)
                .arg(outer.join("fora"))
                .output()
                .is_ok_and(|o| o.status.success());
            assert!(ok, "mklink /J falhou");
        }
        let dirs: Vec<_> = inspect(&root).unwrap().packages.into_iter().map(|p| p.dir).collect();
        assert_eq!(dirs, ["apps/web"]);
    }
}
