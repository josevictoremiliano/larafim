# Pacote MSIX (Microsoft Store)

A Store assina o pacote, então ele vai **sem assinatura** para o Partner Center.

## Gerar

```powershell
cd app; npx tauri build; cd ..
.\scripts\msix.ps1            # target/msix/Larafim_X.Y.Z.0_x64.msix
```

Na release (tag `vX.Y.Z`), o workflow gera o mesmo arquivo em *Actions › execução › Artifacts*
(`larafim-msix-vX.Y.Z`). Ele não vai para a página da release, porque sem assinatura não instala
fora da Store.

## Testar neste PC antes de enviar

```powershell
.\scripts\msix.ps1 -Sign
```

O script cria um certificado de teste com o mesmo `Publisher` do manifesto e assina o pacote. Depois
você confia no certificado uma vez (PowerShell como administrador) e instala, como o script
mostra no fim. O que conferir:

- `php -v` num terminal novo, com os atalhos no PATH (Configurações › Terminal);
- um projeto em `http://<projeto>.localhost`, sem nenhum pedido de administrador (UAC);
- "Iniciar com o Windows" (reinicie e veja o ícone na bandeja);
- Configurações › Sobre mostra "Atualizado pela Microsoft Store".

Para remover: `Get-AppxPackage jotav.larafim | Remove-AppxPackage`. Os dados em `%LOCALAPPDATA%\Larafim`
ficam, como no instalador NSIS.

## Como o app muda dentro do pacote

| | Instalador NSIS | MSIX |
|---|---|---|
| Domínio dos projetos | `.offline` (dá para trocar), no arquivo `hosts` com UAC | sempre `.localhost`, sem `hosts` e sem UAC |
| Iniciar com o Windows | caminho do `larafim-app.exe` | alias `larafim.exe` (caminho fixo entre versões) |
| Servidor MCP | `larafim-mcp.exe` | `larafim.exe --mcp` (um aplicativo só: a Store recusa `AppListEntry="none"`) |
| Verificar versão nova no GitHub | sim | não (a Store atualiza) |
| Idioma inicial | escolhido no instalador | idioma do Windows |

Detecção em `app/src-tauri/src/packaged.rs`. Para testar o modo `.localhost` sem instalar o pacote,
abra o app com `LARAFIM_LOCALHOST=1`.

Os dois instaladores usam a mesma pasta de dados. Quem vem do instalador normal passa para
`.localhost` ao abrir a versão da Store, e o painel do projeto oferece trocar o endereço antigo no
`.env`. Quem volta para o instalador normal continua com `.localhost` até trocar o sufixo em
*Configurações › Rede e domínios*.

## Capacidades restritas: justificativa no envio

Na submissão, a seção *Funcionalidades restritas* tem uma caixa por capacidade, com **limite de 500
caracteres**. Cole cada bloco abaixo na caixa correspondente. A explicação completa (por que, alternativas,
caminhos gravados, proteções, suporte e garantia) fica em [CAPABILITIES.md](CAPABILITIES.md), que os
textos linkam no `main`: ele precisa estar no GitHub antes do envio.

Cada caixa termina com `Support contact:`. Troque `<SEU E-MAIL>` pelo e-mail de suporte só na hora de
colar (dado pessoal não entra no repositório) e preencha o mesmo contato em *Propriedades › Informações
de contato de suporte* e o site em *Site*.

`allowElevation` foi negada (política 10.6.3), e a própria Microsoft sugeriu removê-la. Não a declare de
novo: ela é reservada a parceiros e organizações. Se mudar o comportamento do PATH ou da pasta de dados,
atualize este arquivo e o CAPABILITIES.md.

### Notas para certificação

```text
The allowElevation capability was removed from this package, as suggested in the previous review (10.6.3). The app no longer asks for administrator rights and does not write the Windows hosts file: local projects now open at http://<project>.localhost.
```

### runFullTrust

```text
Open-source dev tool (Tauri/WebView2) that installs PHP, Node.js and databases and runs them as local processes (PHP-FastCGI, MariaDB, PostgreSQL, Redis, Mailpit) plus an HTTP gateway on localhost only (127.0.0.1 and ::1). Needs a full-trust Win32 process. Details: https://github.com/josevictoremiliano/larafim/blob/main/packaging/msix/CAPABILITIES.md
```

### unvirtualizedResources

```text
Terminal runs outside the package and must find the PHP/Node Larafim installs. Writes ONLY to %LOCALAPPDATA%\Larafim and, if the user opts in: HKCU Environment Path (one entry), HKCU Run (autostart), user Root store (local HTTPS CA). No HKLM. Details: https://github.com/josevictoremiliano/larafim/blob/main/packaging/msix/CAPABILITIES.md
I confirm it is used only for this.
Support contact: <SEU E-MAIL> | Website: https://github.com/josevictoremiliano/larafim
```
