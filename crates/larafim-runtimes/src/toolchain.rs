//! Go e CLI do Laravel. Só a versão estável mais nova de cada um: o Go compila
//! projetos antigos e, se o `go.mod` pedir uma versão maior, ele mesmo a baixa.

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use larafim_core::{Paths, t};
use serde::{Deserialize, Serialize};

use crate::archive::{Limits, extract_zip};
use crate::download::{download_verified, fetch_text};
use crate::error::{Error, Result};

const GO_CATALOG: &str = "https://go.dev/dl/?mode=json";
/// Repositório que o instalador oficial (laravel.com/install.ps1) usa.
const CLI_API: &str = "https://api.github.com/repos/laravel/cli-releases/releases/latest";
const CLI_ASSET: &str = "laravel-cli-x86_64-pc-windows-msvc.zip";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Tool {
    Go,
    LaravelCli,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Release {
    pub version: String,
    pub url: String,
    pub sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Installed {
    pub version: String,
    pub dir: PathBuf,
}

/// "1.27.5" → [1, 27, 5]. Só números: a versão vira pasta, URL e nome de arquivo.
fn numbers(version: &str) -> Option<Vec<u32>> {
    let parts: Option<Vec<u32>> = version
        .split('.')
        .map(|p| p.bytes().all(|b| b.is_ascii_digit()).then(|| p.parse().ok()).flatten())
        .collect();
    parts.filter(|p| (2..=3).contains(&p.len()))
}

pub fn is_newer(candidate: &str, current: &str) -> bool {
    numbers(candidate) > numbers(current)
}

impl Tool {
    pub const ALL: [Self; 2] = [Self::Go, Self::LaravelCli];

    pub fn id(self) -> &'static str {
        match self {
            Self::Go => "go",
            Self::LaravelCli => "laravel-cli",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Go => "Go",
            Self::LaravelCli => "Laravel CLI",
        }
    }

    /// Atalhos do terminal que só existem com a ferramenta instalada.
    pub fn shims(self) -> &'static [&'static str] {
        match self {
            Self::Go => &["go.exe", "gofmt.exe"],
            Self::LaravelCli => &["laravel.exe"],
        }
    }

    fn home(self, paths: &Paths) -> PathBuf {
        paths.runtimes_dir().join(self.id())
    }

    pub fn exe(self, dir: &Path) -> PathBuf {
        match self {
            Self::Go => dir.join("bin").join("go.exe"),
            Self::LaravelCli => dir.join("laravel.exe"),
        }
    }

    /// Todas as versões na pasta, da mais nova para a mais antiga.
    fn versions(self, paths: &Paths) -> Vec<Installed> {
        let mut list: Vec<Installed> = std::fs::read_dir(self.home(paths))
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| Installed { version: e.file_name().to_string_lossy().into_owned(), dir: e.path() })
            .filter(|i| numbers(&i.version).is_some() && self.exe(&i.dir).is_file())
            .collect();
        list.sort_by_key(|i| std::cmp::Reverse(numbers(&i.version)));
        list
    }

    pub fn installed(self, paths: &Paths) -> Option<Installed> {
        self.versions(paths).into_iter().next()
    }

    pub async fn latest(self, client: &reqwest::Client) -> Result<Release> {
        match self {
            Self::Go => parse_go(&fetch_text(client, GO_CATALOG).await?),
            Self::LaravelCli => parse_cli(&fetch_text(client, CLI_API).await?),
        }
    }

    /// Instala ao lado da versão atual, que continua no lugar até `prune`
    /// (um projeto aberto pode estar usando os arquivos dela).
    pub async fn install(
        self,
        client: &reqwest::Client,
        paths: &Paths,
        release: &Release,
        cancel: &AtomicBool,
        on_progress: &(dyn Fn(u64, Option<u64>) + Send + Sync),
    ) -> Result<Installed> {
        if numbers(&release.version).is_none() {
            return Err(Error::Invalid(t!("versão inválida: {v}", v = release.version)));
        }
        let zip = paths.downloads_dir().join(format!("{}-{}.zip", self.id(), release.version));
        download_verified(client, &release.url, &release.sha256, &zip, cancel, on_progress).await?;
        let (paths, version) = (paths.clone(), release.version.clone());
        let z = zip.clone();
        let result = tokio::task::spawn_blocking(move || self.unpack(&z, &paths, &version))
            .await
            .map_err(|e| Error::Zip(e.to_string()))?;
        let _ = std::fs::remove_file(&zip);
        let installed = result?;
        tracing::info!(tool = self.id(), version = installed.version, "ferramenta instalada");
        Ok(installed)
    }

    fn unpack(self, zip: &Path, paths: &Paths, version: &str) -> Result<Installed> {
        let home = self.home(paths);
        sweep(&home);
        let tmp = home.join(format!(".tmp-{version}"));
        extract_zip(zip, &tmp, Limits { max_entries: 40_000, max_total_bytes: 1024 * 1024 * 1024 })?;
        let done = (|| {
            // O zip do Go tem uma pasta "go" dentro; o da CLI, não.
            let root = if self == Self::Go { tmp.join("go") } else { tmp.clone() };
            if !self.exe(&root).is_file() {
                return Err(Error::Zip(t!("o pacote não contém {a}", a = self.shims()[0])));
            }
            self.verify(&root, version)?;
            let dir = home.join(version);
            if dir.exists() {
                set_aside(&dir)?;
            }
            // O antivírus pode segurar os arquivos recém-extraídos por um instante.
            retry(|| std::fs::rename(&root, &dir)).map_err(|e| Error::io(&dir, e))?;
            Ok(Installed { version: version.into(), dir })
        })();
        let _ = std::fs::remove_dir_all(&tmp);
        done
    }

    /// Roda o programa e confere a versão que ele diz ter.
    fn verify(self, root: &Path, version: &str) -> Result<()> {
        let exe = self.exe(root);
        let mut cmd = std::process::Command::new(&exe);
        // `local`: sem isso, um `go.mod` ou uma configuração do usuário trocaria a versão.
        cmd.arg(if self == Self::Go { "version" } else { "--version" })
            .env("GOROOT", root)
            .env("GOTOOLCHAIN", "local")
            .env("NO_COLOR", "1")
            .current_dir(root)
            .stdin(std::process::Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        let out = cmd.output().map_err(|e| Error::io(&exe, e))?;
        let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
        let found = text.split_whitespace().any(|w| w.trim_start_matches("go").trim_start_matches('v') == version);
        if out.status.success() && found { Ok(()) } else { Err(Error::Verify(text)) }
    }

    /// Apaga as versões antigas. Uma que ainda esteja em uso fica para a próxima vez.
    pub fn prune(self, paths: &Paths) {
        for old in self.versions(paths).into_iter().skip(1) {
            if let Err(e) = set_aside(&old.dir) {
                tracing::info!(tool = self.id(), version = old.version, "versão antiga ainda em uso: {e}");
            }
        }
        sweep(&self.home(paths));
    }

    pub fn remove(self, paths: &Paths) -> Result<()> {
        // A mais nova sai por último: se uma falhar, a que vale continua inteira.
        for v in self.versions(paths).into_iter().rev() {
            set_aside(&v.dir)?;
        }
        sweep(&self.home(paths));
        Ok(())
    }
}

/// Tira a pasta do lugar de uma vez só: com algum arquivo em uso o Windows
/// recusa e ela fica inteira, em vez de apagada pela metade.
fn set_aside(dir: &Path) -> Result<()> {
    let stamp = std::time::UNIX_EPOCH.elapsed().map(|d| d.as_nanos()).unwrap_or_default();
    let old = dir.with_file_name(format!(".old-{stamp}"));
    retry(|| std::fs::rename(dir, &old)).map_err(|e| Error::io(dir, e))
}

fn retry(mut action: impl FnMut() -> std::io::Result<()>) -> std::io::Result<()> {
    for _ in 0..8 {
        if action().is_ok() {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    action()
}

/// Restos de instalações e versões tiradas do lugar.
fn sweep(home: &Path) {
    for e in std::fs::read_dir(home).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if name.starts_with(".tmp-") || name.starts_with(".old-") {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
}

/// Versão estável mais nova do Go com zip para Windows x64. A URL é montada
/// aqui, com a versão já validada; do catálogo vem só o SHA-256.
pub fn parse_go(json: &str) -> Result<Release> {
    let list: Vec<serde_json::Value> = serde_json::from_str(json).map_err(|e| Error::Catalog(e.to_string()))?;
    list.iter()
        .filter(|r| r["stable"] == true)
        .filter_map(|r| {
            let version = r["version"].as_str()?.strip_prefix("go").filter(|v| numbers(v).is_some())?;
            let file = format!("go{version}.windows-amd64.zip");
            let sha = r["files"].as_array()?.iter().find(|f| f["filename"] == file)?["sha256"].as_str()?;
            larafim_core::safety::is_sha256(sha).then(|| Release {
                version: version.into(),
                url: format!("https://go.dev/dl/{file}"),
                sha256: sha.to_lowercase(),
            })
        })
        .max_by_key(|r| numbers(&r.version))
        .ok_or_else(|| Error::Catalog(t!("nenhuma versão do {name} encontrada", name = "Go")))
}

pub fn parse_cli(json: &str) -> Result<Release> {
    let v: serde_json::Value = serde_json::from_str(json).map_err(|e| Error::Catalog(e.to_string()))?;
    let release = || {
        let version = v["tag_name"].as_str()?.strip_prefix('v').filter(|v| numbers(v).is_some())?;
        let asset = v["assets"].as_array()?.iter().find(|a| a["name"] == CLI_ASSET)?;
        let sha = asset["digest"].as_str()?.strip_prefix("sha256:")?;
        larafim_core::safety::is_sha256(sha).then(|| Release {
            version: version.into(),
            url: format!("https://github.com/laravel/cli-releases/releases/download/v{version}/{CLI_ASSET}"),
            sha256: sha.to_lowercase(),
        })
    };
    release().ok_or_else(|| Error::Catalog(t!("nenhuma versão do {name} encontrada", name = "Laravel CLI")))
}

/// Ambiente para usar o Go do Larafim: `GOROOT` vai junto porque um valor
/// antigo no Windows do usuário apontaria para outra instalação.
pub fn go_env(go: &Installed, path: &str) -> [(&'static str, String); 2] {
    [("GOROOT", go.dir.display().to_string()), ("PATH", format!("{};{path}", go.dir.join("bin").display()))]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn go(version: &str, stable: bool, sha: &str) -> String {
        format!(r#"{{"version":"go{version}","stable":{stable},"files":[{{"filename":"go{version}.windows-amd64.zip","sha256":"{sha}"}}]}}"#)
    }

    #[test]
    fn picks_the_newest_stable_go() {
        let s = "a".repeat(64);
        let json = format!("[{},{},{},{}]", go("1.9.7", true, &s), go("1.28rc1", false, &s), go("1.27.5", true, &s), go("1.26.12", true, &s));
        let r = parse_go(&json).unwrap();
        assert_eq!((r.version.as_str(), r.url.as_str()), ("1.27.5", "https://go.dev/dl/go1.27.5.windows-amd64.zip"));
        assert!(is_newer("1.27.10", "1.27.9") && !is_newer("1.27.5", "1.27.5"));
    }

    #[test]
    fn tampered_go_catalog_is_refused() {
        let s = "a".repeat(64);
        for bad in ["1.27.5/../../x", "..", "1.27.5\\\\x", "1.27.5 ", "", "1..5", "+1.2", "1.27.5.windows"] {
            assert!(parse_go(&format!("[{}]", go(bad, true, &s))).is_err(), "{bad:?}");
        }
        assert!(parse_go(&format!("[{}]", go("1.27.5", true, "naoehash"))).is_err());
        assert!(parse_go(&format!("[{}]", go("1.27.5", false, &s))).is_err());
        assert!(parse_go("{}").is_err() && parse_go("<html>").is_err() && parse_go("[]").is_err());
    }

    #[test]
    fn cli_url_never_comes_from_the_answer() {
        let json = |tag: &str, digest: &str| {
            format!(r#"{{"tag_name":"{tag}","assets":[{{"name":"{CLI_ASSET}","digest":"{digest}","browser_download_url":"https://evil.example/x.zip"}}]}}"#)
        };
        let sha = format!("sha256:{}", "b".repeat(64));
        let r = parse_cli(&json("v0.5.5", &sha)).unwrap();
        assert_eq!(r.url, format!("https://github.com/laravel/cli-releases/releases/download/v0.5.5/{CLI_ASSET}"));
        for tag in ["v0.5.5/../../evil", "0.5.5", "v", "v../x", "v0.5.5-beta"] {
            assert!(parse_cli(&json(tag, &sha)).is_err(), "{tag}");
        }
        assert!(parse_cli(&json("v0.5.5", "")).is_err());
        assert!(parse_cli(&json("v0.5.5", "md5:abc")).is_err());
    }

    fn fake(paths: &Paths, version: &str) -> PathBuf {
        let exe = Tool::Go.exe(&paths.runtimes_dir().join("go").join(version));
        std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
        std::fs::write(&exe, "x").unwrap();
        exe
    }

    #[test]
    fn newest_wins_and_old_versions_go_away() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = Paths::at(tmp.path());
        for v in ["1.27.9", "1.27.10", ".tmp-1.27.11", "outra"] {
            fake(&paths, v);
        }
        assert_eq!(Tool::Go.installed(&paths).unwrap().version, "1.27.10");
        Tool::Go.prune(&paths);
        let left: Vec<_> = std::fs::read_dir(paths.runtimes_dir().join("go")).unwrap().flatten().map(|e| e.file_name()).collect();
        assert_eq!(left.len(), 2, "{left:?}"); // 1.27.10 e "outra", que não é nossa
        Tool::Go.remove(&paths).unwrap();
        assert!(Tool::Go.installed(&paths).is_none());
    }

    #[cfg(windows)]
    #[test]
    fn version_in_use_stays_whole() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = Paths::at(tmp.path());
        let exe = fake(&paths, "1.27.5");
        let open = std::fs::File::open(&exe).unwrap();
        assert!(Tool::Go.remove(&paths).is_err());
        assert!(exe.is_file());
        drop(open);
        Tool::Go.remove(&paths).unwrap();
        assert!(!exe.exists());
    }

    /// Instalação real (~80 MB). `cargo test -p larafim-runtimes -- --ignored real_toolchain`
    #[tokio::test(flavor = "multi_thread")]
    #[ignore]
    async fn real_toolchain_install() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = Paths::at(tmp.path());
        paths.ensure().unwrap();
        let client = crate::http_client().unwrap();
        for tool in Tool::ALL {
            let r = tool.latest(&client).await.unwrap();
            let i = tool.install(&client, &paths, &r, &AtomicBool::new(false), &|_, _| {}).await.unwrap();
            assert_eq!(tool.installed(&paths), Some(i));
        }
    }
}
