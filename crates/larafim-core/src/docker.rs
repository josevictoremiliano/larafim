//! Docker Compose do projeto: quais arquivos existem, quais serviços o
//! projeto costuma subir (pelos scripts do `package.json`) e a leitura da
//! saída do `docker compose config`/`ps`. Nada aqui roda o Docker.
//!
//! A saída do `config` vem com as variáveis já substituídas (segredos do
//! `.env`): daqui só saem nomes de serviço e portas publicadas.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::safety::{is_compose_file, is_compose_service};

const MAX_FILES: usize = 16;
pub const MAX_SERVICES: usize = 64;

/// Como o projeto usa o Docker.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DockerConfig {
    /// Arquivo do Compose na raiz do projeto.
    pub file: String,
    /// Serviços que o Larafim sobe. Vazio = todos.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub services: Vec<String>,
    /// `manual` (só pelos botões), `infra` (sobe junto com o projeto; o Node
    /// roda no Larafim) ou `full` (tudo no Docker; o domínio vai para
    /// `web_port`).
    pub mode: String,
    /// Porta publicada do serviço web (modo `full`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub web_port: Option<u16>,
}

impl DockerConfig {
    /// Sobe e desce junto com o projeto?
    pub fn follows_project(&self) -> bool {
        self.mode == "infra" || self.mode == "full"
    }

    /// Só o formato: se o arquivo sumir, o projeto continua editável (quem
    /// roda o Docker confere se ele existe).
    pub fn validate(&self) -> Result<(), String> {
        if !is_compose_file(&self.file) {
            return Err(crate::t!("arquivo do Compose inválido: {f}", f = self.file));
        }
        if self.services.len() > MAX_SERVICES || self.services.iter().any(|s| !is_compose_service(s)) {
            return Err(crate::t!("nome de serviço do Docker inválido"));
        }
        if !["manual", "infra", "full"].contains(&self.mode.as_str()) {
            return Err(crate::t!("modo do Docker desconhecido"));
        }
        if self.mode == "full" && self.web_port.is_none_or(|p| p == 0) {
            return Err(crate::t!("escolha o serviço web do Docker"));
        }
        Ok(())
    }
}

/// Arquivo comum, sem seguir links/junções.
fn is_real_file(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| m.is_file())
}

/// Arquivos do Compose na raiz, o padrão primeiro (`compose.yaml`,
/// `docker-compose.yml`…), depois as variantes em ordem alfabética.
pub fn compose_files(dir: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut files: Vec<String> = entries
        .flatten()
        .filter_map(|e| e.file_name().to_str().map(str::to_owned))
        .filter(|n| is_compose_file(n) && is_real_file(&dir.join(n)))
        .take(256)
        .collect();
    let rank = |n: &str| {
        let l = n.to_ascii_lowercase();
        match l.as_str() {
            "compose.yaml" => 0,
            "compose.yml" => 1,
            "docker-compose.yaml" => 2,
            "docker-compose.yml" => 3,
            _ => 4,
        }
    };
    files.sort_by_key(|n| (rank(n), n.to_ascii_lowercase()));
    files.truncate(MAX_FILES);
    files
}

/// Tem algum arquivo do Compose? (barato: usado na varredura dos projetos)
pub fn has_compose(dir: &Path) -> bool {
    ["compose.yaml", "compose.yml", "docker-compose.yaml", "docker-compose.yml"].iter().any(|f| is_real_file(&dir.join(f)))
}

/// Serviços que um script do `package.json` sobe com `docker compose up a b`
/// (o `dev:infra` do projeto). Só o primeiro script que fizer isso com o
/// arquivo padrão.
pub fn script_services(dir: &Path) -> Vec<String> {
    let Some(package) = crate::projects::read_json(&dir.join("package.json")) else { return Vec::new() };
    let Some(scripts) = package.get("scripts").and_then(|s| s.as_object()) else { return Vec::new() };
    scripts.values().filter_map(|v| v.as_str()).find_map(services_in).unwrap_or_default()
}

fn services_in(script: &str) -> Option<Vec<String>> {
    // Só o trecho até o primeiro separador do shell.
    let first = script.split(['&', '|', ';', '\n']).next()?;
    let words: Vec<&str> = first.split_whitespace().collect();
    let up = words.windows(3).position(|w| w == ["docker", "compose", "up"]).map(|i| i + 3).or_else(|| {
        words.windows(2).position(|w| w == ["docker-compose", "up"]).map(|i| i + 2)
    })?;
    // Outro arquivo (`-f x.yml`): não dá para saber se é o mesmo.
    if words[..up].iter().any(|w| *w == "-f" || w.starts_with("--file")) {
        return None;
    }
    let services: Vec<String> = words[up..]
        .iter()
        .filter(|w| !w.starts_with('-'))
        .take_while(|w| is_compose_service(w))
        .map(|w| w.to_string())
        .take(MAX_SERVICES)
        .collect();
    (!services.is_empty()).then_some(services)
}

/// Um serviço do Compose, sem nada da configuração além do necessário.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Service {
    pub name: String,
    /// Portas TCP publicadas no Windows (`3000:3000` → 3000).
    pub ports: Vec<u16>,
    /// Tem `build:` (a primeira subida compila a imagem).
    pub build: bool,
}

/// Lê `docker compose config --format json`. Nomes inválidos ficam de fora.
pub fn parse_config(json: &str) -> Option<Vec<Service>> {
    let v: serde_json::Value = serde_json::from_str(json).ok()?;
    let services = v.get("services")?.as_object()?;
    let mut out: Vec<Service> = services
        .iter()
        .filter(|(name, _)| is_compose_service(name))
        .map(|(name, s)| {
            let mut ports: Vec<u16> = s
                .get("ports")
                .and_then(|p| p.as_array())
                .into_iter()
                .flatten()
                // UDP não serve para o domínio nem para o teste de porta ocupada.
                .filter(|p| p.get("protocol").and_then(|x| x.as_str()) != Some("udp"))
                .filter_map(|p| match p.get("published") {
                    // O Compose devolve texto ("3000") ou número.
                    Some(serde_json::Value::String(t)) => t.parse().ok(),
                    Some(serde_json::Value::Number(n)) => n.as_u64().and_then(|n| u16::try_from(n).ok()),
                    _ => None,
                })
                .filter(|p| *p != 0)
                .collect();
            ports.sort_unstable();
            ports.dedup();
            Service { name: name.clone(), ports, build: s.get("build").is_some() }
        })
        .take(MAX_SERVICES)
        .collect();
    out.sort_by(|a, b| a.name.cmp(&b.name));
    Some(out)
}

/// Situação de um contêiner (`docker compose ps --all --format json`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ServiceState {
    pub service: String,
    /// `running`, `exited`, `restarting`, `paused`, `created`…
    pub state: String,
    /// `healthy`, `unhealthy`, `starting` ou vazio.
    pub health: String,
}

/// O `ps` devolve um array (versões antigas) ou um objeto por linha.
pub fn parse_ps(text: &str) -> Vec<ServiceState> {
    let items: Vec<serde_json::Value> = match serde_json::from_str::<serde_json::Value>(text.trim()) {
        Ok(serde_json::Value::Array(a)) => a,
        Ok(o @ serde_json::Value::Object(_)) => vec![o],
        _ => text.lines().filter_map(|l| serde_json::from_str(l.trim()).ok()).collect(),
    };
    let word = |v: &serde_json::Value, k: &str| -> String {
        v.get(k)
            .and_then(|x| x.as_str())
            .map(|s| s.to_ascii_lowercase())
            .filter(|s| s.len() <= 16 && s.bytes().all(|b| b.is_ascii_lowercase()))
            .unwrap_or_default()
    };
    items
        .iter()
        .filter_map(|i| {
            let service = i.get("Service")?.as_str()?;
            is_compose_service(service).then(|| ServiceState { service: service.to_string(), state: word(i, "State"), health: word(i, "Health") })
        })
        .take(MAX_SERVICES * 4)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn files_in_order() {
        let tmp = tempfile::tempdir().unwrap();
        for f in ["docker-compose.yml", "docker-compose.sandbox.yml", "compose.yaml", "docker-compose.bench.yml", "x.yml", "docker-compose.json"] {
            fs::write(tmp.path().join(f), "services: {}").unwrap();
        }
        fs::create_dir(tmp.path().join("compose.yml")).unwrap();
        assert_eq!(compose_files(tmp.path()), ["compose.yaml", "docker-compose.yml", "docker-compose.bench.yml", "docker-compose.sandbox.yml"]);
        assert!(has_compose(tmp.path()));
        assert!(compose_files(&tmp.path().join("nada")).is_empty());
    }

    #[test]
    fn services_from_scripts() {
        assert_eq!(services_in("docker compose up redis livekit").unwrap(), ["redis", "livekit"]);
        assert_eq!(services_in("docker compose up -d --wait db && npm run dev").unwrap(), ["db"]);
        assert_eq!(services_in("docker-compose up mysql").unwrap(), ["mysql"]);
        assert!(services_in("docker compose up").is_none());
        assert!(services_in("docker compose -f outro.yml up db").is_none());
        assert!(services_in("docker compose down").is_none());
        // Hostis: param no primeiro nome que não é serviço.
        assert_eq!(services_in("docker compose up db \"x&calc\" web").unwrap(), ["db"]);
        assert_eq!(services_in("docker compose up db&calc").unwrap(), ["db"]);
        assert!(services_in("docker compose up %COMSPEC% db").is_none());

        let tmp = tempfile::tempdir().unwrap();
        fs::write(tmp.path().join("package.json"), r#"{"scripts":{"dev":"next dev","dev:infra":"docker compose up redis livekit"}}"#).unwrap();
        assert_eq!(script_services(tmp.path()), ["redis", "livekit"]);
    }

    #[test]
    fn config_keeps_only_names_and_ports() {
        let json = r#"{"name":"app","services":{
            "api":{"build":{"context":"."},"environment":{"ACCESS_TOKEN_SECRET":"segredo"},"ports":[{"mode":"ingress","target":3333,"published":"3333","protocol":"tcp"}]},
            "livekit":{"image":"livekit","ports":[{"target":7880,"published":"7880"},{"target":7882,"published":"7882","protocol":"udp"},{"target":7880,"published":"7880"}]},
            "redis":{"image":"redis","ports":[{"target":6379,"published":6379}]},
            "worker":{"image":"x"},
            "a&calc":{"image":"x"},
            "--privileged":{"image":"x"},
            "ruim":{"ports":[{"published":"70000"},{"published":"x"},{"published":"0"}]}}}"#;
        let s = parse_config(json).unwrap();
        let names: Vec<&str> = s.iter().map(|x| x.name.as_str()).collect();
        assert_eq!(names, ["api", "livekit", "redis", "ruim", "worker"]);
        assert_eq!(s[0].ports, [3333]);
        assert!(s[0].build);
        assert_eq!(s[1].ports, [7880]);
        assert_eq!(s[2].ports, [6379]);
        assert!(s[3].ports.is_empty());
        assert!(!format!("{s:?}").contains("segredo"));
        assert!(parse_config("não é json").is_none());
        assert!(parse_config(r#"{"services":[]}"#).is_none());
    }

    #[test]
    fn ps_both_formats() {
        let lines = "{\"Service\":\"redis\",\"State\":\"running\",\"Health\":\"healthy\"}\n{\"Service\":\"api\",\"State\":\"exited\",\"Health\":\"\"}\n";
        let a = parse_ps(lines);
        assert_eq!(a.len(), 2);
        assert_eq!(a[0], ServiceState { service: "redis".into(), state: "running".into(), health: "healthy".into() });
        let b = parse_ps(r#"[{"Service":"web","State":"Running"},{"Service":"a&b","State":"running"},{"Service":"x","State":"<script>"}]"#);
        assert_eq!(b.len(), 2);
        assert_eq!(b[0].state, "running");
        assert_eq!(b[1].state, "");
        assert!(parse_ps("").is_empty());
        assert!(parse_ps("error during connect").is_empty());
    }

    #[test]
    fn config_validation() {
        let ok = DockerConfig { file: "docker-compose.yml".into(), services: vec!["redis".into()], mode: "infra".into(), web_port: None };
        assert!(ok.validate().is_ok());
        for bad in [
            DockerConfig { file: "..\\docker-compose.yml".into(), ..ok.clone() },
            DockerConfig { file: "compose.yaml & calc".into(), ..ok.clone() },
            DockerConfig { services: vec!["a&calc".into()], ..ok.clone() },
            DockerConfig { services: vec!["-d".into()], ..ok.clone() },
            DockerConfig { mode: "root".into(), ..ok.clone() },
            DockerConfig { mode: "full".into(), ..ok.clone() },
        ] {
            assert!(bad.validate().is_err(), "{bad:?}");
        }
        assert!(DockerConfig { mode: "full".into(), web_port: Some(3000), ..ok }.validate().is_ok());
    }
}
