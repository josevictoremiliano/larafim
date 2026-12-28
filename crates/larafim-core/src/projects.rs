//! Descoberta de projetos: lê as subpastas das pastas raiz e identifica o
//! tipo de cada uma só olhando arquivos (barato, sem executar nada).

use std::path::{Path, PathBuf};

use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ProjectKind {
    Laravel,
    Php,
    Node,
    #[serde(rename = "laravel-go")]
    LaravelGo,
    #[serde(rename = "laravel-rust")]
    LaravelRust,
}

impl ProjectKind {
    /// O PHP do Larafim atende o domínio.
    pub fn uses_php(self) -> bool {
        matches!(self, Self::Laravel | Self::Php)
    }

    /// Laravel compilado: o próprio programa atende HTTP, e cai enquanto recompila.
    pub fn is_compiled(self) -> bool {
        matches!(self, Self::LaravelGo | Self::LaravelRust)
    }

    /// O domínio vai para um servidor de desenvolvimento, não para o PHP.
    pub fn has_app_server(self) -> bool {
        !self.uses_php()
    }

    /// Programa que precisa estar no PATH para compilar o projeto.
    pub fn toolchain(self) -> Option<&'static str> {
        match self {
            Self::LaravelGo => Some("go"),
            Self::LaravelRust => Some("cargo"),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DetectedProject {
    /// Nome da pasta.
    pub name: String,
    /// Nome usado no domínio (`loja-virtual` → `loja-virtual.offline`).
    pub domain: String,
    pub path: PathBuf,
    /// Pasta raiz onde foi encontrado.
    pub root: PathBuf,
    pub kind: ProjectKind,
    /// Pasta pública relativa ao projeto (`public` ou vazio para a raiz).
    pub docroot: String,
    /// Versão do PHP pedida: `.php-version` tem prioridade sobre `composer.json`.
    pub php: Option<String>,
    pub has_node: bool,
    /// Versão do Node pedida (`.nvmrc` ou `engines.node`).
    pub node: Option<String>,
    /// Comando de desenvolvimento sugerido (`npm run dev`, `pnpm dev`…).
    pub node_command: Option<String>,
    /// Tem `compose.yaml`/`docker-compose.yml` na raiz.
    pub has_docker: bool,
}

/// Pastas que nunca são projetos.
const SKIP: &[&str] = &["node_modules", "vendor", "$recycle.bin", "system volume information"];

/// Varre as raízes (só o primeiro nível). Pastas inacessíveis são ignoradas.
pub fn scan_roots(roots: &[PathBuf]) -> Vec<DetectedProject> {
    let mut found = Vec::new();
    for root in roots {
        let Ok(entries) = std::fs::read_dir(root) else {
            tracing::warn!(root = %root.display(), "pasta raiz inacessível");
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with('.') || SKIP.contains(&name.to_lowercase().as_str()) {
                continue;
            }
            if let Some(project) = detect(&path, root) {
                found.push(project);
            }
        }
    }
    found.sort_by_key(|p| p.name.to_lowercase());
    found
}

/// Identifica um projeto numa pasta. `None` se não parecer projeto.
pub fn detect(dir: &Path, root: &Path) -> Option<DetectedProject> {
    let has = |f: &str| dir.join(f).exists();
    let composer = read_json(&dir.join("composer.json"));
    let package = read_json(&dir.join("package.json"));

    let is_laravel = has("artisan") && composer.is_some();
    // Go e Rust antes de PHP e Node: eles também têm `package.json` (Vite).
    let compiled = if is_laravel { None } else { compiled_kind(dir) };
    let is_php =
        compiled.is_none() && (is_laravel || composer.is_some() || has("index.php") || has("public/index.php"));
    let has_node = package.is_some();

    let kind = if is_laravel {
        ProjectKind::Laravel
    } else if let Some(kind) = compiled {
        kind
    } else if is_php {
        ProjectKind::Php
    } else if has_node {
        ProjectKind::Node
    } else {
        return None;
    };

    let docroot = if is_php && has("public") { "public".into() } else { String::new() };

    let php = if is_php {
        read_trimmed(&dir.join(".php-version")).or_else(|| {
            composer
                .as_ref()
                .and_then(|c| c.pointer("/require/php"))
                .and_then(|v| v.as_str())
                .map(str::to_owned)
        })
    } else {
        None
    };

    let node = read_trimmed(&dir.join(".nvmrc")).or_else(|| {
        package
            .as_ref()
            .and_then(|p| p.pointer("/engines/node"))
            .and_then(|v| v.as_str())
            .map(str::to_owned)
    });

    // Sem script do Vite, sobe só o servidor (sem recompilar ao salvar).
    let node_command = package.as_ref().and_then(|p| node_command(dir, p)).or_else(|| match kind {
        ProjectKind::LaravelGo => Some("go run .".into()),
        ProjectKind::LaravelRust => Some("cargo run".into()),
        _ => None,
    });

    let name = dir.file_name()?.to_string_lossy().to_string();
    Some(DetectedProject {
        domain: domain_label(&name),
        name,
        path: dir.to_path_buf(),
        root: root.to_path_buf(),
        kind,
        docroot,
        php,
        has_node,
        node,
        node_command,
        has_docker: crate::docker::has_compose(dir),
    })
}

/// Laravel para Go ou Rust, pelos mesmos sinais que o instalador oficial usa.
pub fn compiled_kind(dir: &Path) -> Option<ProjectKind> {
    let read = |f: &str| std::fs::read_to_string(dir.join(f)).ok();
    if read("go.mod").is_some_and(|t| requires_laravel_go(&t)) {
        Some(ProjectKind::LaravelGo)
    } else if read("Cargo.toml").is_some_and(|t| is_laravel_rust(&t)) {
        Some(ProjectKind::LaravelRust)
    } else {
        None
    }
}

/// O `go.mod` exige o módulo `go.laravel.com` (comentário ou nome parecido não conta).
fn requires_laravel_go(go_mod: &str) -> bool {
    let mut in_require = false;
    for line in go_mod.lines() {
        let line = line.split("//").next().unwrap_or_default().replace('(', " ( ");
        let mut words = line.split_whitespace();
        let module = match words.next() {
            Some(")") => {
                in_require = false;
                continue;
            }
            Some("require") => match words.next() {
                Some("(") => {
                    in_require = true;
                    continue;
                }
                other => other,
            },
            other if in_require => other,
            _ => continue,
        };
        if module.is_some_and(|m| m.trim_matches('"') == "go.laravel.com") {
            return true;
        }
    }
    false
}

/// O `Cargo.toml` depende de `laravel-rust` e a biblioteca se chama `app`
/// (sem isso é um pacote para o Laravel, não um aplicativo).
fn is_laravel_rust(cargo: &str) -> bool {
    let Ok(cargo) = cargo.parse::<toml::Table>() else { return false };
    let lib = cargo.get("lib").and_then(|l| l.get("name")).and_then(|n| n.as_str());
    let depends = cargo.get("dependencies").and_then(|d| d.as_table()).is_some_and(|d| {
        d.iter().any(|(name, spec)| match spec.get("package").and_then(|p| p.as_str()) {
            Some(package) => package == "laravel-rust",
            None => name == "laravel-rust",
        })
    });
    lib == Some("app") && depends
}

/// Como `detect`, mas para uma pasta escolhida à mão: se não reconhecer o
/// tipo, trata como site PHP simples na raiz.
pub fn detect_any(dir: &Path) -> Option<DetectedProject> {
    let parent = dir.parent().unwrap_or(dir);
    if let Some(p) = detect(dir, parent) {
        return Some(p);
    }
    let name = dir.file_name()?.to_string_lossy().to_string();
    dir.is_dir().then(|| DetectedProject {
        domain: domain_label(&name),
        name,
        path: dir.to_path_buf(),
        root: parent.to_path_buf(),
        kind: ProjectKind::Php,
        docroot: String::new(),
        php: None,
        has_node: false,
        node: None,
        node_command: None,
        has_docker: crate::docker::has_compose(dir),
    })
}

/// Script de desenvolvimento conforme o gerenciador de pacotes do projeto.
pub(crate) fn node_command(dir: &Path, package: &serde_json::Value) -> Option<String> {
    let script = dev_script(package)?;
    let manager = package_manager(dir);
    Some(match (manager, script) {
        ("npm", "start") => "npm start".into(),
        ("npm" | "bun", s) => format!("{manager} run {s}"),
        (m, s) => format!("{m} {s}"),
    })
}

/// Primeiro script de desenvolvimento que o `package.json` tem. O NestJS não
/// tem `dev`: o `start:dev` (com watch) vem antes do `start`.
pub(crate) fn dev_script(package: &serde_json::Value) -> Option<&'static str> {
    let scripts = package.get("scripts")?;
    ["dev", "start:dev", "start", "serve"].into_iter().find(|s| scripts.get(*s).is_some())
}

/// Gerenciador de pacotes pelo lockfile da pasta (npm se não houver).
pub(crate) fn package_manager(dir: &Path) -> &'static str {
    if dir.join("pnpm-lock.yaml").exists() {
        "pnpm"
    } else if dir.join("yarn.lock").exists() {
        "yarn"
    } else if dir.join("bun.lock").exists() || dir.join("bun.lockb").exists() {
        "bun"
    } else {
        "npm"
    }
}

/// Pasta escolhida à mão → raiz do projeto. Quem escolhe a `public` de um
/// Laravel quer o projeto inteiro: senão o Larafim o veria como PHP simples
/// (sem `artisan`, sem workers) e serviria a pasta errada.
pub fn project_root(dir: &Path) -> PathBuf {
    let Some(parent) = dir.parent() else { return dir.to_path_buf() };
    if detect(dir, parent).is_some_and(|d| d.kind == ProjectKind::Laravel) {
        return dir.to_path_buf();
    }
    let grand = parent.parent().unwrap_or(parent);
    match (dir.file_name(), detect(parent, grand)) {
        (Some(name), Some(p)) if p.kind == ProjectKind::Laravel && name.eq_ignore_ascii_case(p.docroot.as_str()) => {
            parent.to_path_buf()
        }
        _ => dir.to_path_buf(),
    }
}

/// Pastas que podem servir de pasta pública. `""` é a raiz do projeto.
pub fn docroot_options(dir: &Path) -> Vec<String> {
    let mut options = vec![String::new()];
    for name in ["public", "public_html", "web", "www", "htdocs", "dist", "build"] {
        if dir.join(name).is_dir() {
            options.push(name.into());
        }
    }
    options
}

/// Transforma o nome da pasta num rótulo de domínio válido.
pub fn domain_label(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for c in name.chars() {
        let c = c.to_ascii_lowercase();
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    let out = out.trim_matches('-').to_string();
    if out.is_empty() { crate::t!("projeto") } else { out }
}

pub(crate) fn read_json(path: &Path) -> Option<serde_json::Value> {
    let text = std::fs::read_to_string(path).ok()?;
    serde_json::from_str(&text).ok()
}

fn read_trimmed(path: &Path) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    let line = text.lines().next()?.trim().trim_start_matches('v');
    (!line.is_empty()).then(|| line.to_string())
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
    fn detects_kinds_and_versions() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();

        let loja = root.join("Loja Virtual");
        write(&loja, "artisan", "");
        write(&loja, "composer.json", r#"{"require":{"php":"^8.3"}}"#);
        write(&loja, "public/index.php", "");
        write(&loja, "package.json", r#"{"scripts":{"dev":"vite"}}"#);

        let blog = root.join("blog");
        write(&blog, "index.php", "");
        write(&blog, ".php-version", "8.1\n");

        let site = root.join("site");
        write(&site, "package.json", r#"{"engines":{"node":">=20"}}"#);
        write(&site, ".nvmrc", "v22\n");

        fs::create_dir_all(root.join("fotos")).unwrap();
        fs::create_dir_all(root.join("node_modules")).unwrap();
        write(&root.join(".git"), "index.php", "");

        let found = scan_roots(&[root.to_path_buf()]);
        let names: Vec<_> = found.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["blog", "Loja Virtual", "site"]);

        let loja = &found[1];
        assert_eq!(loja.kind, ProjectKind::Laravel);
        assert_eq!(loja.domain, "loja-virtual");
        assert_eq!(loja.docroot, "public");
        assert_eq!(loja.php.as_deref(), Some("^8.3"));
        assert!(loja.has_node);

        let blog = &found[0];
        assert_eq!(blog.kind, ProjectKind::Php);
        assert_eq!(blog.php.as_deref(), Some("8.1"));
        assert_eq!(blog.docroot, "");

        let site = &found[2];
        assert_eq!(site.kind, ProjectKind::Node);
        assert_eq!(site.node.as_deref(), Some("22"));
        assert_eq!(site.php, None);
        assert_eq!(site.node_command, None, "sem scripts no package.json");
        assert_eq!(loja.node_command.as_deref(), Some("npm run dev"));
    }

    #[test]
    fn detects_laravel_go_and_rust() {
        let tmp = tempfile::tempdir().unwrap();
        let dev = r#"{"scripts":{"dev":"concurrently x"},"engines":{"node":">=22"}}"#;
        let cargo = "[package]\nname = \"x\"\n[lib]\nname = \"app\"\n[dependencies]\nlaravel-rust = { version = \"0.7\" }\n";

        let go = tmp.path().join("api-go");
        write(&go, "go.mod", "module app\r\n\r\ngo 1.27\r\n\r\nrequire go.laravel.com v0.7.0\r\n");
        write(&go, "package.json", dev);
        write(&go, "public/robots.txt", "");
        let d = detect(&go, tmp.path()).unwrap();
        assert_eq!((d.kind, d.docroot.as_str(), d.php), (ProjectKind::LaravelGo, "", None));
        assert_eq!(d.node_command.as_deref(), Some("npm run dev"));

        // Sem `package.json`, sobe direto pelo compilador.
        let rust = tmp.path().join("api-rust");
        write(&rust, "Cargo.toml", cargo);
        let d = detect(&rust, tmp.path()).unwrap();
        assert_eq!((d.kind, d.has_node, d.node_command.as_deref()), (ProjectKind::LaravelRust, false, Some("cargo run")));

        // Laravel em PHP com um go.mod ao lado continua sendo PHP.
        let php = tmp.path().join("loja");
        write(&php, "artisan", "");
        write(&php, "composer.json", "{}");
        write(&php, "go.mod", "require go.laravel.com v0.7.0");
        assert_eq!(detect(&php, tmp.path()).unwrap().kind, ProjectKind::Laravel);

        assert_eq!(serde_json::to_string(&ProjectKind::LaravelGo).unwrap(), r#""laravel-go""#);
        assert_eq!(serde_json::to_string(&ProjectKind::LaravelRust).unwrap(), r#""laravel-rust""#);
    }

    /// Arquivos vêm de repositórios clonados: nome parecido, comentário ou
    /// arquivo quebrado não viram Laravel.
    #[test]
    fn laravel_go_and_rust_reject_lookalikes() {
        assert!(requires_laravel_go("require (\n\tgithub.com/a/b v1.0.0\n\tgo.laravel.com v0.7.0 // indirect\n)"));
        assert!(requires_laravel_go("require(\n\"go.laravel.com\" v0.7.0\n)"));
        for evil in [
            "",
            "module go.laravel.com",
            "// require go.laravel.com v0.7.0",
            "require go.laravel.com.evil.dev v1.0.0",
            "require evil.dev/go.laravel.com v1.0.0",
            "require (\n\tevil.dev v1.0.0 // go.laravel.com v0.7.0\n)",
            "require (\n)\nexclude go.laravel.com v0.7.0",
            "replace go.laravel.com => ../../../Windows",
            "require",
            "\0\0<script>",
        ] {
            assert!(!requires_laravel_go(evil), "{evil:?}");
        }

        let lib = "[lib]\nname = \"app\"\n";
        assert!(is_laravel_rust(&format!("{lib}[dependencies]\nfw = {{ package = \"laravel-rust\", version = \"0.7\" }}")));
        for evil in [
            "",
            "[dependencies]\nlaravel-rust = \"0.7\"",
            "[lib]\nname = \"outro\"\n[dependencies]\nlaravel-rust = \"0.7\"",
            "[lib]\nname = \"app\"\n[dependencies]\nlaravel-rust-evil = \"1\"",
            "[lib]\nname = \"app\"\n[dependencies]\nlaravel-rust = { package = \"evil\" }",
            "[lib]\nname = \"app\"\n# laravel-rust = \"0.7\"",
            "lib = 1\ndependencies = \"laravel-rust\"",
            "[lib\nname = ",
        ] {
            assert!(!is_laravel_rust(evil), "{evil:?}");
        }
    }

    #[test]
    fn node_command_follows_lockfile() {
        let tmp = tempfile::tempdir().unwrap();
        let app = tmp.path().join("app");
        write(&app, "package.json", r#"{"scripts":{"dev":"vite"}}"#);
        write(&app, "pnpm-lock.yaml", "");
        assert_eq!(detect(&app, tmp.path()).unwrap().node_command.as_deref(), Some("pnpm dev"));

        let api = tmp.path().join("api");
        write(&api, "package.json", r#"{"scripts":{"start":"node index.js"}}"#);
        assert_eq!(detect(&api, tmp.path()).unwrap().node_command.as_deref(), Some("npm start"));

        let nest = tmp.path().join("nest");
        write(&nest, "package.json", r#"{"scripts":{"start":"nest start","start:dev":"nest start --watch"}}"#);
        assert_eq!(detect(&nest, tmp.path()).unwrap().node_command.as_deref(), Some("npm run start:dev"));
    }

    #[test]
    fn detect_any_and_docroots() {
        let tmp = tempfile::tempdir().unwrap();
        let plain = tmp.path().join("pasta-qualquer");
        fs::create_dir_all(plain.join("public")).unwrap();
        fs::create_dir_all(plain.join("web")).unwrap();
        let p = detect_any(&plain).unwrap();
        assert_eq!(p.kind, ProjectKind::Php);
        assert_eq!(docroot_options(&plain), ["", "public", "web"]);
        assert!(detect_any(&tmp.path().join("nao-existe")).is_none());
    }

    #[test]
    fn missing_root_is_ignored() {
        assert!(scan_roots(&[PathBuf::from(r"Z:\nao\existe")]).is_empty());
    }

    #[test]
    fn public_folder_points_to_laravel_root() {
        let tmp = tempfile::tempdir().unwrap();
        let app = tmp.path().join("autoai");
        write(&app, "artisan", "");
        write(&app, "composer.json", "{}");
        write(&app, "public/index.php", "");
        assert_eq!(project_root(&app.join("public")), app);
        assert_eq!(project_root(&app), app);
        // Outra subpasta, ou `public` de um PHP simples: fica como escolhida.
        fs::create_dir_all(app.join("storage")).unwrap();
        assert_eq!(project_root(&app.join("storage")), app.join("storage"));
        let site = tmp.path().join("site");
        write(&site, "public/index.php", "");
        assert_eq!(project_root(&site.join("public")), site.join("public"));
        // Nomes hostis não sobem de pasta.
        for evil in ["..", "public.", "CON", "PUBLIC~1"] {
            assert_ne!(project_root(&app.join(evil)), app, "{evil}");
        }
    }

    #[test]
    fn domain_labels() {
        assert_eq!(domain_label("Loja_Virtual 2"), "loja-virtual-2");
        assert_eq!(domain_label("--api--"), "api");
        assert_eq!(domain_label("çã"), "projeto");
    }
}
