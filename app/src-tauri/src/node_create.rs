//! "Novo projeto Node": cria um projeto front-end ou back-end com o gerador
//! oficial de cada framework (sempre a versão mais nova, sem perguntas) ou
//! com um modelo mínimo do próprio Larafim (Express, Fastify), instala as
//! dependências com o gerenciador escolhido e cadastra o projeto já com o
//! servidor do Node ligado.
//!
//! Os comandos vão para o `cmd.exe`: são texto fixo deste arquivo mais o
//! nome do projeto, que só aceita letras minúsculas, números, `-` e `_`.

use larafim_core::t;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use larafim_server::DevSpec;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};

use crate::AppState;
use crate::server::ServerState;

type CmdResult<T> = Result<T, String>;

pub const MANAGERS: &[&str] = &["npm", "pnpm", "yarn", "bun"];

/// Como o projeto é gerado.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Source {
    /// `create-vite` com o modelo (`react`, `vue`…); `-ts` quando TypeScript.
    Vite(&'static str),
    Next,
    SvelteKit,
    Astro,
    Hono,
    Nest,
    /// Modelo mínimo escrito pelo Larafim + `add` das dependências.
    Express,
    Fastify,
}

/// Um item do "Novo projeto Node".
#[derive(Serialize, Clone, Copy)]
pub struct NodeTemplate {
    id: &'static str,
    label: &'static str,
    /// "frontend" ou "backend".
    kind: &'static str,
    /// Resumo no cartão ("React · Vite").
    about: &'static str,
    /// Dá para escolher JavaScript ou TypeScript; senão o gerador decide.
    language_choice: bool,
    /// Node mínimo (major) que o framework pede.
    node_min: u32,
    #[serde(skip)]
    source: Source,
}

/// Lista única (a interface lê daqui). Os geradores rodam com `@latest`:
/// como no "Novo Laravel", o projeto nasce na versão mais nova. As opções de
/// cada um foram conferidas na documentação oficial (todas sem perguntas).
pub const NODE_TEMPLATES: &[NodeTemplate] = &[
    NodeTemplate { id: "vite-react", label: "React", kind: "frontend", about: "Vite · SPA", language_choice: true, node_min: 20, source: Source::Vite("react") },
    NodeTemplate { id: "vite-vue", label: "Vue", kind: "frontend", about: "Vite · SPA", language_choice: true, node_min: 20, source: Source::Vite("vue") },
    NodeTemplate { id: "vite-svelte", label: "Svelte", kind: "frontend", about: "Vite · SPA", language_choice: true, node_min: 20, source: Source::Vite("svelte") },
    NodeTemplate { id: "vite-vanilla", label: "Vanilla", kind: "frontend", about: "Vite", language_choice: true, node_min: 20, source: Source::Vite("vanilla") },
    NodeTemplate { id: "next", label: "Next.js", kind: "frontend", about: "React · App Router · Tailwind", language_choice: true, node_min: 20, source: Source::Next },
    NodeTemplate { id: "sveltekit", label: "SvelteKit", kind: "frontend", about: "Svelte · SSR", language_choice: true, node_min: 20, source: Source::SvelteKit },
    NodeTemplate { id: "astro", label: "Astro", kind: "frontend", about: "Sites · TypeScript", language_choice: false, node_min: 22, source: Source::Astro },
    NodeTemplate { id: "express", label: "Express", kind: "backend", about: "API · REST", language_choice: true, node_min: 20, source: Source::Express },
    NodeTemplate { id: "fastify", label: "Fastify", kind: "backend", about: "API · REST", language_choice: true, node_min: 20, source: Source::Fastify },
    NodeTemplate { id: "hono", label: "Hono", kind: "backend", about: "API · TypeScript", language_choice: false, node_min: 20, source: Source::Hono },
    NodeTemplate { id: "nestjs", label: "NestJS", kind: "backend", about: "API · Controllers", language_choice: true, node_min: 20, source: Source::Nest },
];

#[derive(Serialize)]
pub struct NodeCreateInfo {
    templates: &'static [NodeTemplate],
    /// Gerenciadores encontrados (o npm sempre, pelo Node do Larafim).
    managers: Vec<&'static str>,
    /// Major do Node mais novo instalado no Larafim.
    node_major: Option<u32>,
}

/// Onde está o programa no PATH (`pnpm.exe`, `pnpm.cmd`, `bun.exe`…).
pub(crate) fn which(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .flat_map(|dir| ["exe", "cmd"].map(|ext| dir.join(format!("{name}.{ext}"))))
        .find(|f| f.is_file())
}

fn on_path(name: &str) -> bool {
    which(name).is_some()
}

fn available_managers() -> Vec<&'static str> {
    MANAGERS.iter().copied().filter(|m| *m == "npm" || on_path(m)).collect()
}

fn newest_node(app: &AppHandle) -> Option<u32> {
    let paths = &app.state::<AppState>().paths;
    larafim_runtimes::node::list_installed(&paths.node_dir()).iter().filter_map(|n| n.major.parse().ok()).max()
}

#[tauri::command]
pub async fn node_create_info(app: AppHandle) -> CmdResult<NodeCreateInfo> {
    let managers = tauri::async_runtime::spawn_blocking(available_managers).await.map_err(|e| e.to_string())?;
    Ok(NodeCreateInfo { templates: NODE_TEMPLATES, managers, node_major: newest_node(&app) })
}

#[derive(Deserialize, Clone)]
pub struct NewNode {
    pub(crate) name: String,
    pub(crate) root: PathBuf,
    /// Id de um item de `NODE_TEMPLATES`.
    pub(crate) template: String,
    /// "npm", "pnpm", "yarn" ou "bun".
    pub(crate) manager: String,
    #[serde(default = "yes")]
    pub(crate) typescript: bool,
    #[serde(default)]
    pub(crate) git: bool,
}

fn yes() -> bool {
    true
}

/// Nome do projeto: vira pasta, nome do pacote npm e argumento do `cmd.exe`.
pub(crate) fn valid_name(name: &str) -> bool {
    larafim_core::safety::is_safe_component(name)
        && name.len() <= 64
        && name.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
        && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
}

/// Etapa da criação: um comando (cada um vira um processo) ou o fim.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Stage {
    /// Roda na pasta raiz (o gerador cria a pasta do projeto) ou no projeto.
    in_root: bool,
    command: String,
    /// Falhar aqui deixa o projeto inutilizável (o Git não é).
    critical: bool,
}

fn install(manager: &str) -> String {
    match manager {
        "npm" => "npm install --no-fund --no-audit".into(),
        "yarn" => "yarn install".into(),
        m => format!("{m} install"),
    }
}

fn add(manager: &str, dev: bool, packages: &str) -> String {
    match (manager, dev) {
        ("npm", false) => format!("npm install --no-fund --no-audit {packages}"),
        ("npm", true) => format!("npm install --no-fund --no-audit --save-dev {packages}"),
        ("pnpm", d) => format!("pnpm add{} {packages}", if d { " --save-dev" } else { "" }),
        (m, d) => format!("{m} add{} {packages}", if d { " --dev" } else { "" }),
    }
}

/// Comandos da criação, em ordem. `name` e `manager` já foram validados.
fn stages(template: &NodeTemplate, name: &str, manager: &str, ts: bool, git_branch: Option<&str>) -> Vec<Stage> {
    let ts = ts || !template.language_choice;
    let scaffold = |command: String| Stage { in_root: true, command: format!("echo @@larafim:scaffold && {command}"), critical: true };
    let deps = |command: String| Stage { in_root: false, command: format!("echo @@larafim:install && {command}"), critical: true };
    let mut out = match template.source {
        Source::Vite(base) => vec![
            scaffold(format!(
                "npx --yes create-vite@latest {name} --template {base}{} --no-interactive",
                if ts { "-ts" } else { "" }
            )),
            deps(install(manager)),
        ],
        Source::Next => vec![
            scaffold(format!(
                "npx --yes create-next-app@latest {name} --yes {} --eslint --tailwind --app --src-dir --import-alias @/* --use-{manager} --disable-git --skip-install",
                if ts { "--ts" } else { "--js" }
            )),
            deps(install(manager)),
        ],
        Source::SvelteKit => vec![
            scaffold(format!(
                "npx --yes sv@latest create {name} --template minimal --types {} --no-add-ons --package-manager {manager} --no-install",
                if ts { "ts" } else { "jsdoc" }
            )),
            deps(install(manager)),
        ],
        Source::Astro => vec![
            scaffold(format!(
                "npx --yes create-astro@latest {name} --template minimal --yes --no-install --no-git --skip-houston --no-ai"
            )),
            deps(install(manager)),
        ],
        // O create-hono só não pergunta se instala com `--install`: já instala aqui.
        Source::Hono => vec![scaffold(format!("npx --yes create-hono@latest {name} --template nodejs --pm {manager} --install"))],
        Source::Nest => vec![
            scaffold(format!(
                "npx --yes @nestjs/cli@latest new {name} --no-interactive --package-manager {manager} --language {} --skip-git --skip-install --no-observe --skip-skills",
                if ts { "TS" } else { "JS" }
            )),
            deps(install(manager)),
        ],
        Source::Express | Source::Fastify => {
            let (runtime, types) = if template.source == Source::Express {
                ("express", "tsx typescript @types/node @types/express")
            } else {
                ("fastify", "tsx typescript @types/node")
            };
            let mut command = add(manager, false, runtime);
            if ts {
                command.push_str(&format!(" && {}", add(manager, true, types)));
            }
            vec![deps(command)]
        }
    };
    if let Some(branch) = git_branch {
        out.push(Stage {
            in_root: false,
            command: format!(
                "echo @@larafim:git && git init -q && git add . && git commit -q -m \"Initial commit\" && git branch -M {branch}"
            ),
            critical: false,
        });
    }
    out
}

/// Arquivos do modelo do Larafim (Express/Fastify). O servidor lê `PORT`,
/// que o Larafim define, e imprime o endereço (a porta é lida dessa linha).
fn own_files(source: Source, name: &str, ts: bool) -> Vec<(&'static str, String)> {
    let scripts = if ts {
        r#"{ "dev": "tsx watch src/index.ts", "build": "tsc", "start": "node dist/index.js" }"#
    } else {
        r#"{ "dev": "node --watch src/index.js", "start": "node src/index.js" }"#
    };
    let package = format!(
        "{{\n  \"name\": \"{name}\",\n  \"version\": \"0.1.0\",\n  \"private\": true,\n  \"type\": \"module\",\n  \"scripts\": {scripts}\n}}\n"
    );
    let index = match source {
        Source::Express => "import express from \"express\";\n\n\
            const app = express();\n\
            const port = Number(process.env.PORT) || 3000;\n\n\
            app.use(express.json());\n\n\
            app.get(\"/\", (_req, res) => {\n  res.json({ ok: true, message: \"Hello from Express\" });\n});\n\n\
            app.listen(port, () => {\n  console.log(`Server running at http://localhost:${port}`);\n});\n"
            .to_string(),
        _ => "import Fastify from \"fastify\";\n\n\
            const app = Fastify({ logger: true });\n\
            const port = Number(process.env.PORT) || 3000;\n\n\
            app.get(\"/\", async () => ({ ok: true, message: \"Hello from Fastify\" }));\n\n\
            app.listen({ port, host: \"localhost\" }).catch((error) => {\n  app.log.error(error);\n  process.exit(1);\n});\n"
            .to_string(),
    };
    let mut files = vec![
        ("package.json", package),
        (if ts { "src/index.ts" } else { "src/index.js" }, index),
        (".gitignore", "node_modules\ndist\n.env\n".to_string()),
    ];
    if ts {
        files.push((
            "tsconfig.json",
            "{\n  \"compilerOptions\": {\n    \"target\": \"ES2022\",\n    \"module\": \"NodeNext\",\n    \"moduleResolution\": \"NodeNext\",\n    \"outDir\": \"dist\",\n    \"rootDir\": \"src\",\n    \"strict\": true,\n    \"esModuleInterop\": true,\n    \"skipLibCheck\": true\n  },\n  \"include\": [\"src\"]\n}\n".to_string(),
        ));
    }
    files
}

fn write_own_files(target: &Path, files: &[(&str, String)]) -> std::io::Result<()> {
    std::fs::create_dir(target)?;
    for (rel, content) in files {
        let path = target.join(rel);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, content)?;
    }
    Ok(())
}

#[derive(Clone)]
struct Job {
    root: PathBuf,
    path: PathBuf,
    /// Chave que a interface acompanha.
    ui_key: String,
    next: Vec<Stage>,
    seq: u32,
    cancelled: bool,
    warning: Option<String>,
    /// A etapa em andamento é essencial (falhar = projeto inutilizável).
    critical: bool,
    /// Modelo usado (para os ajustes depois do gerador).
    source: Source,
}

#[derive(Default)]
pub struct NodeCreateState {
    jobs: Mutex<HashMap<String, Job>>,
}

pub(crate) fn node_key(target: &Path) -> String {
    format!("node-create:{}", target.display().to_string().to_lowercase())
}

/// Cria o projeto. A saída aparece ao vivo (eventos `node:log` com a chave
/// devolvida, ou `{chave}#n` nas etapas seguintes); no fim, `node:created`.
#[tauri::command]
pub async fn node_create(app: AppHandle, input: NewNode) -> CmdResult<String> {
    let name = input.name.trim().to_lowercase();
    if !valid_name(&name) {
        return Err(t!("use só letras minúsculas, números, - e _ no nome (começando com letra ou número)"));
    }
    let template = NODE_TEMPLATES.iter().find(|tpl| tpl.id == input.template).ok_or_else(|| t!("modelo desconhecido"))?;
    let manager = MANAGERS.iter().copied().find(|m| *m == input.manager).ok_or_else(|| t!("gerenciador de pacotes desconhecido"))?;
    if !input.root.is_dir() {
        return Err(t!("a pasta escolhida não existe"));
    }
    let target = input.root.join(&name);
    if target.exists() {
        return Err(t!("já existe uma pasta {name} ali", name = name));
    }
    match newest_node(&app) {
        None => return Err(t!("instale o Node.js em Configurações › Node.js")),
        Some(major) if major < template.node_min => {
            return Err(t!("o {fw} precisa do Node {v} ou mais novo: instale em Configurações › Node.js", fw = template.label, v = template.node_min));
        }
        Some(_) => {}
    }
    let found = tauri::async_runtime::spawn_blocking(move || manager == "npm" || on_path(manager)).await.map_err(|e| e.to_string())?;
    if !found {
        return Err(t!("o {pm} não foi encontrado: instale ou escolha o npm", pm = manager));
    }
    let branch = if input.git { Some(crate::tools::git_branch_or_error()?) } else { None };
    crate::terminal::ensure_shims(&app)?;

    let ts = input.typescript || !template.language_choice;
    let key = node_key(&target);
    let job = Job {
        root: input.root.clone(),
        path: target.clone(),
        ui_key: key.clone(),
        next: stages(template, &name, manager, ts, branch.as_deref()),
        seq: 0,
        cancelled: false,
        warning: None,
        critical: true,
        source: template.source,
    };
    {
        let state = app.state::<NodeCreateState>();
        let jobs = state.jobs.lock().unwrap();
        if jobs.values().any(|j| j.ui_key == key) {
            return Err(t!("já existe uma pasta {name} ali", name = name));
        }
    }
    if matches!(template.source, Source::Express | Source::Fastify) {
        write_own_files(&target, &own_files(template.source, &name, ts)).map_err(|e| e.to_string())?;
    }
    tracing::info!(name, template = template.id, manager, ts, git = input.git, "criando projeto Node");
    run_next(&app, job).map(|()| key)
}

/// Inicia a próxima etapa (a primeira com a chave da interface, as outras
/// com `{chave}#n`) ou termina.
fn run_next(app: &AppHandle, mut job: Job) -> CmdResult<()> {
    if job.next.is_empty() {
        finish(app, job, Ok(()));
        return Ok(());
    }
    let stage = job.next.remove(0);
    let key = if job.seq == 0 { job.ui_key.clone() } else { format!("{}#{}", job.ui_key, job.seq) };
    job.seq += 1;
    job.critical = stage.critical;
    let cwd = if stage.in_root { job.root.clone() } else { job.path.clone() };
    app.state::<NodeCreateState>().jobs.lock().unwrap().insert(key.clone(), job);
    let paths = app.state::<AppState>().paths.clone();
    let env = vec![
        // Sem telemetria nem avisos dos geradores: só a saída que interessa.
        ("NEXT_TELEMETRY_DISABLED".into(), "1".into()),
        ("ASTRO_TELEMETRY_DISABLED".into(), "1".into()),
        ("npm_config_fund".into(), "false".into()),
        ("npm_config_audit".into(), "false".into()),
        ("npm_config_update_notifier".into(), "false".into()),
    ];
    let started = app
        .state::<ServerState>()
        .dev
        .start(DevSpec { key: key.clone(), cwd, command: stage.command, node_dir: paths.bin_dir(), env, fixed_port: None })
        .map_err(|e| e.to_string());
    if started.is_err() {
        app.state::<NodeCreateState>().jobs.lock().unwrap().remove(&key);
    }
    started
}

/// Interrompe a criação. A pasta incompleta fica.
#[tauri::command]
pub fn node_create_cancel(app: AppHandle, key: String) -> CmdResult<()> {
    // Só chaves de criação em andamento: não deixa a interface parar outra coisa.
    let running = {
        let state = app.state::<NodeCreateState>();
        let jobs = state.jobs.lock().unwrap();
        jobs.iter().find(|(_, j)| j.ui_key == key).map(|(k, _)| k.clone())
    };
    let Some(running) = running else { return Err(t!("essa criação já terminou")) };
    app.state::<ServerState>().dev.stop(&running);
    Ok(())
}

/// Chamado quando um processo termina: se era uma etapa da criação, segue
/// para a próxima ou termina.
pub fn on_process_exit(app: &AppHandle, key: &str, code: Option<i32>) {
    let Some(mut job) = app.state::<NodeCreateState>().jobs.lock().unwrap().remove(key) else { return };
    if code != Some(0) {
        job.cancelled = code.is_none();
        if job.critical {
            let error = match code {
                Some(c) => t!("a criação falhou (código {c}). Veja a saída.", c = c),
                None => t!("a criação foi interrompida. Veja a saída."),
            };
            finish(app, job, Err(error));
            return;
        }
        // Só o Git falhou: o projeto funciona, então cadastra com aviso.
        tracing::warn!(key, ?code, "etapa extra da criação do Node falhou");
        job.next.retain(|s| s.critical);
        job.warning = Some(t!("O projeto foi criado, mas o repositório Git não. Veja os detalhes."));
    }
    if job.source == Source::Hono
        && let Err(e) = hono_reads_port(&job.path)
    {
        tracing::warn!(error = %e, "ajuste da porta do Hono falhou");
    }
    if !job.path.join("package.json").is_file() {
        finish(app, job, Err(t!("o gerador terminou sem criar o package.json. Veja a saída.")));
        return;
    }
    if let Err(e) = run_next(app, job.clone()) {
        tracing::warn!(error = e, "etapa da criação do Node não iniciou");
        finish(app, job, Err(e));
    }
}

/// O modelo `nodejs` do create-hono fixa `port: 3000`: dois projetos Hono
/// brigariam pela porta. Passa a ler `PORT`, que o Larafim define. Só mexe
/// nessa linha, num arquivo que o gerador acabou de criar (sem seguir links).
fn hono_reads_port(dir: &Path) -> std::io::Result<()> {
    let file = dir.join("src").join("index.ts");
    if !std::fs::symlink_metadata(&file).is_ok_and(|m| m.is_file()) {
        return Ok(());
    }
    let text = std::fs::read_to_string(&file)?;
    if let Some(changed) = hono_port_fix(&text) {
        std::fs::write(&file, changed)?;
    }
    Ok(())
}

fn hono_port_fix(text: &str) -> Option<String> {
    const FIXED: &str = "port: 3000";
    (text.matches(FIXED).count() == 1 && !text.contains("process.env.PORT"))
        .then(|| text.replace(FIXED, "port: Number(process.env.PORT) || 3000"))
}

#[derive(Serialize, Clone)]
struct Created {
    key: String,
    path: PathBuf,
    ok: bool,
    cancelled: bool,
    error: Option<String>,
    warning: Option<String>,
}

/// Fim: cadastra o projeto (o servidor do Node já vem ligado, com o script
/// `dev` detectado) e avisa a interface.
fn finish(app: &AppHandle, job: Job, outcome: Result<(), String>) {
    let result = outcome.and_then(|()| {
        let state = app.state::<AppState>();
        let mut store = state.projects.lock().unwrap();
        if store.find(&job.path).is_none() {
            store.import(&job.path).map_err(|e| e.to_string())?;
        }
        store.save(&state.paths.projects_file()).map_err(|e| e.to_string())
    });
    if result.is_ok() {
        crate::tools::notify_projects(app);
    }
    let _ = app.emit(
        "node:created",
        Created {
            key: job.ui_key.clone(),
            path: job.path.clone(),
            ok: result.is_ok(),
            cancelled: job.cancelled,
            error: result.err(),
            warning: job.warning.clone(),
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_is_consistent() {
        let mut ids = std::collections::HashSet::new();
        for tpl in NODE_TEMPLATES {
            assert!(ids.insert(tpl.id), "id repetido: {}", tpl.id);
            assert!(matches!(tpl.kind, "frontend" | "backend"), "{}", tpl.id);
            assert!(tpl.node_min >= 18, "{}", tpl.id);
        }
        assert!(NODE_TEMPLATES.iter().any(|t| t.kind == "frontend") && NODE_TEMPLATES.iter().any(|t| t.kind == "backend"));
    }

    /// Tudo que vai para o `cmd.exe` é texto fixo + o nome validado: nada de
    /// `&` solto, `|`, `%`, `^`, `<`, `>` ou aspas fora do commit do Git.
    #[test]
    fn commands_are_fixed_text() {
        let bad = ['|', '%', '^', '<', '>', '\r', '\n', '`', '$'];
        for tpl in NODE_TEMPLATES {
            for manager in MANAGERS {
                for ts in [true, false] {
                    for stage in stages(tpl, "meu-app_2", manager, ts, Some("main")) {
                        let c = &stage.command;
                        assert!(!c.contains(bad), "{}: {c}", tpl.id);
                        assert!(c.starts_with("echo @@larafim:"), "{c}");
                        assert!(!c.replace("\"Initial commit\"", "").contains('"'), "{c}");
                        // Os geradores de fora sempre com --yes do npx e @latest.
                        if c.contains("npx") {
                            assert!(c.contains("npx --yes ") && c.contains("@latest"), "{c}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn stages_per_template() {
        let find = |id: &str| NODE_TEMPLATES.iter().find(|t| t.id == id).unwrap();
        let s = stages(find("vite-react"), "app", "pnpm", true, None);
        assert_eq!(s.len(), 2);
        assert!(s[0].in_root && s[0].command.contains("--template react-ts --no-interactive"));
        assert_eq!(s[1].command, "echo @@larafim:install && pnpm install");
        assert!(!s[1].in_root);

        let s = stages(find("vite-vue"), "app", "npm", false, None);
        assert!(s[0].command.contains("--template vue --no-interactive"));

        let s = stages(find("next"), "app", "yarn", false, None);
        assert!(s[0].command.contains("--js") && s[0].command.contains("--use-yarn") && s[0].command.contains("--skip-install"));

        // Hono instala no próprio gerador; Astro é sempre TypeScript.
        assert_eq!(stages(find("hono"), "app", "bun", false, None).len(), 1);
        assert!(stages(find("nestjs"), "app", "npm", false, None)[0].command.contains("--language JS"));

        let s = stages(find("express"), "api", "npm", true, Some("main"));
        assert_eq!(s.len(), 2);
        assert!(s[0].command.contains("npm install --no-fund --no-audit express && npm install --no-fund --no-audit --save-dev tsx"));
        assert!(!s[1].critical && s[1].command.contains("git branch -M main"));
        assert!(stages(find("fastify"), "api", "yarn", false, None)[0].command.ends_with("yarn add fastify"));
    }

    #[test]
    fn own_templates_read_port() {
        for source in [Source::Express, Source::Fastify] {
            for ts in [true, false] {
                let files = own_files(source, "minha-api", ts);
                let package: serde_json::Value = serde_json::from_str(&files[0].1).unwrap();
                assert_eq!(package["name"], "minha-api");
                assert!(package["scripts"]["dev"].is_string());
                assert!(files[1].1.contains("process.env.PORT"));
                assert_eq!(files.iter().any(|(f, _)| *f == "tsconfig.json"), ts);
            }
        }
    }

    #[test]
    fn hono_port() {
        let generated = "serve({\n  fetch: app.fetch,\n  port: 3000\n}, (info) => {})\n";
        assert_eq!(
            hono_port_fix(generated).as_deref(),
            Some("serve({\n  fetch: app.fetch,\n  port: Number(process.env.PORT) || 3000\n}, (info) => {})\n")
        );
        // Já ajustado, ou formato inesperado: não mexe.
        assert_eq!(hono_port_fix(&hono_port_fix(generated).unwrap()), None);
        assert_eq!(hono_port_fix("port: 3000; port: 3000"), None);
        assert_eq!(hono_port_fix("port: 8080"), None);
    }

    #[test]
    fn hostile_names() {
        for ok in ["app", "minha-api", "site_2", "2024-loja"] {
            assert!(valid_name(ok), "{ok}");
        }
        for bad in [
            "", "-app", "_app", ".app", "app.", "App", "a b", "a&calc", "a|b", "a\"b", "%PATH%", "a^b", "../x", "x\\y",
            "CON", "nul", "ARQUIV~1", "x.php.", "<script>", "a\r\nb", &"a".repeat(65),
        ] {
            assert!(!valid_name(bad), "{bad:?}");
        }
    }
}
