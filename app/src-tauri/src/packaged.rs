//! Larafim instalado pela Microsoft Store (pacote MSIX).
//!
//! No pacote, o executável fica numa pasta com a versão no nome
//! (`C:\Program Files\WindowsApps\jotav.larafim_0.1.2.0_...`), que muda a cada
//! atualização. Para iniciar com o Windows, usamos o alias `larafim.exe`
//! declarado no manifesto, que fica sempre no mesmo lugar. Atualizações vêm da Store, não do GitHub.

use std::path::PathBuf;
use std::sync::OnceLock;

/// Nome do alias em `packaging/msix/AppxManifest.xml` (AppExecutionAlias).
const ALIAS: &str = "larafim.exe";

/// Sufixo fixo dos domínios na versão da Store.
const STORE_TLD: &str = "localhost";

/// Sufixo obrigatório dos domínios, se houver.
///
/// A Store não aprova a capacidade `allowElevation`, então o pacote não pode
/// gravar o arquivo `hosts`. Lá os projetos ficam em `<projeto>.localhost`,
/// que os navegadores e o curl resolvem sozinhos para este PC.
/// `LARAFIM_LOCALHOST=1` liga o mesmo modo fora do pacote, para testar.
pub fn fixed_tld() -> Option<&'static str> {
    static FIXED: OnceLock<bool> = OnceLock::new();
    let fixed = *FIXED.get_or_init(|| is_packaged() || std::env::var_os("LARAFIM_LOCALHOST").is_some_and(|v| v == "1"));
    fixed.then_some(STORE_TLD)
}

/// O app está rodando como pacote MSIX.
pub fn is_packaged() -> bool {
    static PACKAGED: OnceLock<bool> = OnceLock::new();
    *PACKAGED.get_or_init(detect)
}

#[cfg(windows)]
fn detect() -> bool {
    use windows_sys::Win32::Storage::Packaging::Appx::GetCurrentPackageFullName;
    const APPMODEL_ERROR_NO_PACKAGE: u32 = 15700;
    let mut len = 0u32;
    // SAFETY: com tamanho 0 e buffer nulo a função só informa o tamanho
    // necessário (ou que não há pacote); nada é escrito no buffer.
    let r = unsafe { GetCurrentPackageFullName(&mut len, std::ptr::null_mut()) };
    r != APPMODEL_ERROR_NO_PACKAGE
}

#[cfg(not(windows))]
fn detect() -> bool {
    false
}

/// Caminho fixo do alias, se ele existir (a pessoa pode desligá-lo no Windows).
pub fn alias() -> Option<PathBuf> {
    let alias = PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join(r"Microsoft\WindowsApps").join(ALIAS);
    // Confere o link em si, sem abrir o destino.
    alias.symlink_metadata().is_ok().then_some(alias)
}

/// Executável para abrir o Larafim de fora (registro Run, UAC): o alias no
/// pacote MSIX; senão o próprio executável.
pub fn launch_exe() -> std::io::Result<PathBuf> {
    if is_packaged() {
        if let Some(alias) = alias() {
            return Ok(alias);
        }
        tracing::warn!("alias {ALIAS} não encontrado; usando o executável do pacote");
    }
    std::env::current_exe()
}
