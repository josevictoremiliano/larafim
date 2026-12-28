# Segurança

Este documento explica o que o Larafim protege, como e quais testes garantem cada proteção. Para
reportar uma falha, veja [SECURITY.md](../SECURITY.md).

## Modelo de ameaças

O Larafim roda com os privilégios do seu usuário e baixa e executa programas (PHP, Node, bancos).
Os riscos que ele trata:

| Origem | Exemplo de ataque | Onde é barrado |
|---|---|---|
| **Internet** (catálogos e downloads) | Catálogo adulterado aponta para outro servidor ou usa `../` na versão; zip com arquivos fora da pasta ou "zip bomb" | [Downloads](#downloads) |
| **Arquivos de projetos** (repositórios clonados) | Nome de pasta ou valor que injeta linhas no `hosts` ou no `.env`; nome que vira SQL | [Arquivo hosts](#arquivo-hosts), [.env](#env), [Bancos](#bancos-de-dados) |
| **Navegador** (requisições ao servidor local) | `/../`, `/.env`, `/info.php.` para ler código; HTML/JS injetado nas páginas do Larafim | [Servidor local](#servidor-local) |
| **Outros programas e sites** | Usar o servidor local ou os bancos a partir da rede | Tudo escuta só em `127.0.0.1` |
| **Interface** | Script injetado na janela do app chamando comandos do Rust | [Interface](#interface) |

### O que o Larafim não protege

- **Código dos seus projetos.** Ligar um projeto roda o PHP dele e o comando do Node que o
  `package.json` define (`npm run dev`), e workers rodam `php artisan`. Projetos Laravel Go e Rust
  também são compilados, o que executa código das dependências. Isso é o objetivo do app, então
  só ligue projetos em que você confia, como faria com `npm install` ou `php artisan serve`.
- **Outros programas do seu usuário.** Um programa malicioso rodando como você já tem os mesmos
  acessos que o Larafim.
- **Bancos locais sem senha.** MariaDB (`root`) e PostgreSQL (`postgres`) do Larafim não têm senha,
  como no Herd e no Laragon. Eles só aceitam conexões de `127.0.0.1`, mas qualquer programa do PC
  consegue acessá-los. Não guarde dados reais ou sensíveis neles.

## Proteções

### Downloads

Código: [`download.rs`](../crates/larafim-runtimes/src/download.rs),
[`archive.rs`](../crates/larafim-runtimes/src/archive.rs),
[`safety.rs`](../crates/larafim-core/src/safety.rs) e os catálogos em
[`larafim-runtimes`](../crates/larafim-runtimes/src).

- **Só fontes oficiais, só `https://`.** Todo download precisa começar num destes hosts:
  `downloads.php.net`, `windows.php.net`, `nodejs.org`, `go.dev`, `downloads.mariadb.org`, `github.com`,
  `getcomposer.org`, `curl.se`, `xdebug.org`. Um catálogo adulterado não consegue apontar para outro
  servidor (nem com truques como `github.com@evil.com`).
- **SHA-256 obrigatório.** O hash vem da fonte oficial (catálogo do PHP, `SHASUMS256.txt` do Node, API
  do Go e da MariaDB, campo `digest` do GitHub) ou fica fixo no código (Adminer e Redis nativo). O arquivo é
  gravado como `.part` e só vira "pronto" depois de conferido. O pacote MSYS2 de
  `github.com/redis-windows/redis-windows` tem versão, URL e SHA-256 fixados no código.
- **Versões viram nomes de pasta só se forem seguras.** Versões e tags lidas dos catálogos passam por
  `is_safe_component`: nada de `..`, `/`, `\`, `:`, nomes reservados do Windows ou caracteres
  estranhos. Isso importa porque reinstalar uma versão apaga a pasta antiga.
- **Go e CLI do Laravel.** A versão só passa se tiver apenas números e pontos, e a URL é montada pelo
  Larafim: do catálogo vem só o SHA-256. A CLI vem de `laravel/cli-releases`, o repositório que o
  instalador oficial usa. Se o `go.mod` pedir um Go mais novo, quem baixa é o próprio Go, com a
  verificação dele. Em **Novo Laravel**, a CLI conferida baixa o projeto inicial e as dependências por
  conta própria, como o Composer faz no PHP. Uma versão antiga sai do lugar inteira ou não sai, nunca apagada pela metade.
- **Extração segura de zip.** Mesmo com o hash certo, o zip é tratado como hostil:
  - nenhum arquivo sai da pasta de destino (`../`, caminho absoluto, letra de unidade);
  - nada de `:` (fluxos alternativos do NTFS), nomes reservados (`CON`, `NUL`…), ponto ou espaço no
    fim do nome;
  - links simbólicos são recusados;
  - limite de 100 mil arquivos e 4 GB descompactados, contados nos bytes realmente escritos (o tamanho
    declarado no zip pode mentir);
  - se algo falhar, a pasta é apagada inteira.

### Arquivo hosts

Código: [`hosts.rs`](../crates/larafim-server/src/hosts.rs).

- A versão da Microsoft Store não usa este arquivo nem pede elevação (`packaged::fixed_tld`).
- O Larafim só escreve entre `# BEGIN LARAFIM` e `# END LARAFIM`.
- Cada domínio é validado (`valid_host`): só letras minúsculas, números, `-` e `.`, sem `..`, sem hífen
  no começo dos rótulos e sem quebra de linha. Um nome de pasta como `loja\r\n0.0.0.0 banco.com` não
  vira uma linha nova.
- O ajudante que roda como administrador **valida tudo de novo** antes de gravar (não confia no
  processo que o chamou), aceita no máximo 2000 domínios e guarda um backup do `hosts`.
- O sufixo (`.offline`) também é validado ao salvar as configurações.
- Os aliases `db`, `mail`, `s3` e seus subdomínios são reservados para serviços locais.

### `.env`

Código: [`envfile.rs`](../crates/larafim-core/src/envfile.rs).

- Chaves só com letras, números e `_`.
- Valores com quebra de linha ou caracteres de controle são **recusados**: um valor como
  `loja\nAPP_DEBUG=true` criaria outra variável.
- Valores são gravados de forma **literal**: entre aspas simples, que o phpdotenv não expande. Se o
  valor tiver aspas simples, vai entre aspas duplas com `\`, `"` e `$` escapados. `${APP_KEY}` não é
  expandido e uma `\` no fim não quebra o arquivo.
- Antes da primeira mudança, o `.env` original vai para `.env.larafim.bak` (**Desfazer**).
- No Windows, o núcleo resolve o caminho real da pasta do projeto (junções e links na pasta de
  projetos são comuns e continuam funcionando), abre essa pasta e confere que o handle aponta
  para o mesmo caminho resolvido. A pasta fica aberta sem compartilhamento de exclusão durante a
  operação, então nem ela nem as pastas acima podem ser renomeadas ou trocadas no meio. O `.env` e
  a cópia são abertos relativos a esse handle: a edição recusa `.env` que seja link ou junction,
  recusa arquivos com mais de um hard link e cria a cópia somente se o nome estiver livre. A
  restauração lê e exclui a cópia pelo mesmo handle.
- O Redis guarda os valores anteriores das chaves que altera no projeto, cifrados com DPAPI. Ao
  restaurar, o Larafim valida as chaves e os valores de uma linha e mantém a sintaxe original,
  inclusive referências a outras variáveis. A senha fica mascarada na prévia.
- Reverb ([`reverb.rs`](../crates/larafim-core/src/reverb.rs)): valores já existentes no `.env` do
  projeto (a chave do app, copiada para `VITE_REVERB_APP_KEY`) passam pela mesma validação e
  escape; a porta vem só da faixa 8080–8179, nunca do arquivo.
- Chaves repetidas: todas as linhas da chave recebem o valor novo, e a leitura usa a última (a que o
  phpdotenv e o Vite usam). Antes, uma linha repetida mais abaixo continuava valendo.

### Bancos de dados

Código: [`mariadb.rs`](../crates/larafim-server/src/mariadb.rs),
[`postgres.rs`](../crates/larafim-server/src/postgres.rs),
[`dbclient.rs`](../crates/larafim-server/src/dbclient.rs).

- Nomes de banco vêm do domínio do projeto convertido para `[a-z0-9_]` (`database_name`) e são
  validados de novo (`valid_db`) antes de entrar em `CREATE DATABASE`.
- Os servidores escutam só em `127.0.0.1`.
- Senhas de bancos externos e a chave do S3 ficam cifradas com a **DPAPI** do Windows
  ([`secret.rs`](../app/src-tauri/src/secret.rs)), legíveis só pelo seu usuário neste PC.

### Servidor local

Código: [`resolve.rs`](../crates/larafim-server/src/resolve.rs),
[`pages.rs`](../crates/larafim-server/src/pages.rs),
[`gateway.rs`](../crates/larafim-server/src/gateway.rs).

- Escuta só em `127.0.0.1`. Domínios desconhecidos recebem uma página de "não encontrado", o que
  bloqueia *DNS rebinding* contra os projetos. Projetos Laravel Go e Rust recebem o `Host` do navegador,
  mas só depois dessa checagem, e escutam só em `127.0.0.1`.
- O caminho da URL é decodificado e cada pedaço é checado. São recusados:
  - `..`, `\`, `:`, byte nulo e caracteres de controle;
  - arquivos ocultos (`.env`, `.git`), exceto `.well-known`;
  - **truques do Windows**: ponto ou espaço no fim (`/info.php.` abriria `info.php` como texto e
    vazaria o código), nomes curtos 8.3 (`/ENV~1` alcançaria o `.env`), fluxos do NTFS
    (`::$DATA`), caracteres proibidos (`<>"|?*`) e nomes de dispositivo (`CON`, `NUL`).
- Sem PHP para o projeto, arquivos `.php` dão 403 e nunca são entregues como texto.
- As páginas do próprio Larafim (projeto desligado, erro do PHP…) escapam tudo que vem da requisição
  ou do PHP (`& < > " '`).

### HTTPS local

Código: [`tls.rs`](../crates/larafim-server/src/tls.rs), [`https.rs`](../app/src-tauri/src/https.rs).

- A CA tem *name constraints*: só emite certificados para o sufixo local. Mesmo com a chave vazada,
  ela não serviria para criar certificados de sites reais.
- A chave da CA fica cifrada com DPAPI. Os certificados dos domínios são gerados em memória.
- A CA só é instalada quando você clica em **Confiar…**, e só no repositório do seu usuário.

### Interface

Código: [`tauri.conf.json`](../app/src-tauri/tauri.conf.json),
[`capabilities/`](../app/src-tauri/capabilities).

- **CSP estrita:** só scripts do próprio app (`script-src 'self'`); sem `<object>`, `<iframe>`, `<base>`
  nem envio de formulários; conexões só com a ponte do Tauri.
- **Protótipos congelados** (`freezePrototype`), contra *prototype pollution*.
- A interface nunca injeta HTML cru (`{@html}`, `innerHTML`): o Svelte escapa todo texto, inclusive
  os logs dos projetos.
- **Permissões mínimas:** as janelas só podem minimizar, maximizar, fechar, esconder, arrastar e abrir
  os diálogos de arquivo. Nada de acesso direto a arquivos ou shell pelo JavaScript.
- Os comandos do Rust validam o que recebem: `open_url` só abre endereços `http(s)://*.offline` e
  `localhost` (`is_local_url`), `open_folder` só abre pastas que existem e os logs só aceitam nomes
  `*.log` dentro da pasta de logs do projeto.

### Versão nova e atualização

Código: [`app_update.rs`](../crates/larafim-runtimes/src/app_update.rs),
[`updates.rs`](../app/src-tauri/src/updates.rs).

- A verificação só **avisa**. O instalador novo só é baixado e executado quando a pessoa clica em
  *Atualizar e reiniciar*.
- A atualização usa o *updater* do Tauri. O instalador é conferido pela **assinatura** (minisign) contra
  a chave pública embutida no app (`plugins.updater.pubkey` no `tauri.conf.json`). Um instalador
  adulterado ou de outra origem é recusado, mesmo vindo de um `latest.json` alterado. A chave privada
  fica só no *secret* `TAURI_SIGNING_PRIVATE_KEY` do GitHub.
- Além da assinatura, o link do instalador precisa ser um arquivo de release **deste** repositório
  (`updates::is_release_asset`).
- O plugin só é usado pelo Rust: a interface não tem permissão para chamá-lo direto, só o comando
  `app_update_install`, sem argumentos.
- A resposta do GitHub é validada: a tag precisa ser `vX.Y.Z` estável e o link precisa ser uma página de
  release **deste** repositório. Uma resposta adulterada não leva o usuário para outro site.
- A interface nunca envia URLs para abrir: ela pede um link pelo nome (`repo`, `issues`, `update`…), e o
  endereço sai do Rust.
- A verificação pode ser desligada em *Configurações › Sobre*. A única informação enviada ao GitHub é
  o *User-Agent* com a versão do Larafim.

### Processos

- `php-cgi`, Node, workers e serviços rodam em **Job Objects**: se o Larafim fechar, o Windows encerra
  tudo, sem processos esquecidos.
- A maioria dos programas é iniciada com argumentos separados, sem passar por um shell. Passam pelo
  `cmd.exe` só os processos supervisionados: o comando do Node do projeto, os workers, o Mailpit, o
  RustFS, o `composer create-project` e os geradores do **Novo projeto Node**. Fora o comando do Node, que é do próprio projeto, todos são
  textos fixos montados pelo Larafim, com caminhos entre aspas. Nos workers de projetos Laravel Rust, o nome do
  programa vem do `cargo metadata` e só passa se for um nome de arquivo simples, sem `"`, `%` ou `!` no
  caminho. O nome do projeto no
  `create-project` só aceita letras, números, `-` e `_`, e o pacote vem de uma lista fixa no código
  (`LARAVEL_KITS`). A nova tentativa automática e as etapas extras (Git, Pest, Boost) também são texto
  fixo e rodam na pasta que o próprio Larafim acabou de criar. O único valor de fora nelas é o branch
  padrão do Git do usuário, que só passa se tiver letras, números e `._/-` (senão vira `main`). Os
  ajustes de arquivo (CI do Pest, `composer.json` do Boost) são feitos pelo Rust, sem shell e sem seguir
  links.
- As **ações rápidas do Node** ([`node_quick.rs`](../app/src-tauri/src/node_quick.rs)) rodam sem shell
  montado pelo Larafim: o npm como `node.exe npm-cli.js run <script>`, e pnpm/yarn/bun pelo executável
  do PATH, com argumentos separados. O nome do script vem do projeto: só passa se estiver no
  `package.json` lido na hora, passar por `is_script_name` (sem `-` no começo, espaço, aspas, `&`, `|`,
  `%`, `^`) e não for um script que fica rodando. O conteúdo do script é do projeto e roda como numa
  chamada manual a `npm run` (veja [o que o Larafim não protege](#o-que-o-larafim-não-protege)).
- O **Docker Compose do projeto** ([`docker.rs`](../app/src-tauri/src/docker.rs),
  [`larafim-core/src/docker.rs`](../crates/larafim-core/src/docker.rs)):
  - O arquivo só passa se for um `compose*.y(a)ml`/`docker-compose*.y(a)ml` da raiz
    (`is_compose_file`, arquivo comum, sem seguir links/junções) e os serviços, se passarem por
    `is_compose_service` (`[a-zA-Z0-9._-]`, sem `-` no começo). Consultas rodam o `docker.exe` sem
    shell; o comando acompanhado (`up`, `stop`, `down`) monta a linha só com esses valores e o caminho
    do `docker.exe` entre aspas, recusando `"` e `%` nele.
  - A saída do `docker compose config` vem com os segredos do `.env` já substituídos: só os nomes dos
    serviços e as portas publicadas saem dela. Ela não vai para log, interface nem MCP.
  - Nunca `-v` (os volumes ficam) nem `-p`. O MCP só sobe e para; remover contêineres fica no painel,
    com confirmação.
  - O Larafim não inicia o Docker Desktop nem outro serviço do sistema.
- O **Novo projeto Node** ([`node_create.rs`](../app/src-tauri/src/node_create.rs)) só monta texto fixo
  de uma lista no código (`NODE_TEMPLATES`) com o nome do projeto, que aceita só letras minúsculas,
  números, `-` e `_`; o gerenciador vem de uma lista fechada (npm, pnpm, yarn, bun). Os geradores de
  fora rodam com `npx --yes <pacote>@latest` e as opções sem perguntas de cada um, com a entrada
  fechada. Os modelos do Express/Fastify são escritos pelo Rust numa pasta que o Larafim acabou de
  criar. Um teste confere que nenhum comando do catálogo leva `|`, `%`, `^`, `<`, `>` ou aspas soltas.
- Os comandos da seção **Pacotes** (monorepo, [`workspaces.rs`](../crates/larafim-core/src/workspaces.rs))
  são montados com dados do projeto, então só entram pastas em que cada parte passa por
  `is_safe_component` (sem `..`, espaço, `&`, `%`, `~` nem nomes reservados) e, no yarn, nomes de pacote
  que passam por `is_npm_package_name` (o que o npm aceita, sem caracteres do `cmd.exe`). Padrões com
  `!`, caminho absoluto ou mais de quatro níveis são ignorados; junções e symlinks não são seguidos (um
  pacote não pode apontar para fora do projeto); há limite de padrões e de pacotes.
- As **ações rápidas** do painel ([`artisan.rs`](../crates/larafim-core/src/artisan.rs)) rodam o
  `php.exe` direto, com cada argumento separado (sem shell): `&`, `|` e `%VAR%` digitados viram texto
  de um argumento. O nome do comando do artisan não pode começar com `-`, quebras de linha e
  caracteres de controle são recusados, e o Composer só aceita uma lista fechada (`install`,
  `dump-autoload`).

### Logs e relatório de suporte

- Os logs ficam só no PC (`%LOCALAPPDATA%\Larafim\logs`, os últimos 7 dias) e nunca são enviados
  pelo Larafim. Segredos (senhas, tokens, chaves) não vão para o log.
- O **relatório para suporte** ([`logging::redact`](../crates/larafim-core/src/logging.rs)) troca a
  pasta do usuário por `%USERPROFILE%` (com `\`, `/` e `\\`, sem diferenciar maiúsculas) e o nome de
  usuário por `<usuário>` antes de ir para a área de transferência. A pessoa vê o texto antes de copiar
  e é ela quem cola onde quiser. Nomes de projetos e pastas fora do perfil continuam no texto.

### MCP local

O canal entre o `larafim-mcp.exe` e o app vem **desligado**. A pessoa liga em **Configurações ›
MCP**; só a interface muda essa opção (`mcp_set_enabled`), nenhuma ferramenta do MCP consegue.
Desligar fecha o canal e descarta as prévias pendentes. O rodapé da janela de Projetos mostra se o
canal está ligado e se há chamadas ou tarefas do assistente em andamento.

O canal é um *named pipe* com ACL só para o usuário, recusa clientes remotos, e o cliente confere
que o servidor pertence ao mesmo usuário. Qualquer processo desse usuário pode usá-lo enquanto
estiver ligado: o token de confirmação prova que houve prévia, não que a pessoa concordou. Por isso
domínio local, início com o Windows, pastas de projetos e verificação de atualizações exigem prévia
em `config_set`, e certificado e `hosts` só abrem a tela para a pessoa decidir.

O cliente de IA executa `larafim-mcp.exe` (na versão da Store, `larafim.exe --mcp`) e usa a entrada e saída do processo. O servidor disponibiliza
`projects_list` em modo de leitura e valida os argumentos antes de acessar os arquivos. A ferramenta
retorna caminhos e metadados dos projetos consultados. A seção MCP das Configurações gera o link do VS
Code com um esquema fixo e inclui apenas a configuração local do executável e `LARAFIM_HOME` quando
definida explicitamente. O VS Code apresenta a configuração para revisão.

Ao editar uma conexão de banco pelo MCP, a senha salva fica vinculada ao mesmo tipo, endereço, porta
e usuário. Use a interface para mudar esses campos em uma conexão com senha, cadastrar uma senha ou
escolher a pasta dos executáveis do cliente de banco.

## Testes

`cargo test --workspace` roda todos. Os de segurança:

| Proteção | Teste |
|---|---|
| Nomes seguros, URLs, SHA-256, `.env`, endereços locais | `larafim-core` › `safety::tests::*` |
| Injeção no `.env` | `envfile::tests::newline_in_value_cannot_create_variables`, `bad_keys_are_refused`, `values_are_literal`, `write_refuses_injection`, `reverb::tests::hostile_env_cannot_inject_lines` |
| Domínios e sufixo | `hosts::tests::host_validation`, `config::tests::rejects_bad_tld` |
| Só fontes oficiais | `download::tests::only_official_sources`, `refuses_before_connecting` |
| Zips maliciosos | `archive::tests::refuses_path_traversal`, `refuses_symlinks`, `refuses_zip_bomb`, `refuses_too_many_entries`, `refuses_garbage` |
| Nome de projeto novo no `cmd.exe`, inclusive lido como opção (`--php`) | `tools::tests::hostile_names_never_reach_the_shell` |
| Catálogos do Go e da CLI do Laravel adulterados | `toolchain::tests::tampered_go_catalog_is_refused`, `cli_url_never_comes_from_the_answer` |
| Catálogos adulterados | `mariadb::tests::tampered_catalog_is_ignored`, `php::catalog::tests::picks_nts_x64_sorted_and_rejects_unsafe_paths`, `postgres::tests::skips_without_digest`, `redis::tests::tampered_release_is_refused` |
| Ações rápidas (artisan/composer) | `artisan::tests::hostile_commands_are_refused_or_stay_literal`, `composer_is_a_closed_list` |
| Filas e WSL na linha de comando | `safety::tests::queue_names`, `wsl_distros`, `queues::tests::hostile_names_never_become_arguments`, `redis::tests::hostile_wsl_names_are_dropped`, `config::tests::redis_config_is_validated` |
| Caminhos no servidor local | `resolve::tests::protections`, `windows_name_tricks` |
| XSS nas páginas do gateway | `pages::tests::request_data_is_escaped` |
| `Host` repassado só de domínios cadastrados | `proxy::tests::compiled_app_keeps_host_and_shows_compiling_page` |
| `go.mod` e `Cargo.toml` de fora | `projects::tests::laravel_go_and_rust_reject_lookalikes` |
| `cargo metadata` na linha de comando | `compiled::tests::hostile_metadata_never_reaches_the_command_line` |
| Senha em `DATABASE_URL`/`REDIS_URL` | `compiled::tests::password_stays_inside_the_url`, `preview_never_shows_the_password` |
| CA restrita ao domínio local | `tls::tests::ca_issues_only_inside_tld` |
| Nomes de banco | `mariadb::tests::names_and_ini` |
| Release adulterada no aviso de versão | `app_update::tests::refuses_tampered_release` |
| Instalador de fora do repositório | `updates::tests::instalador_so_das_releases_do_repositorio` |

Para rodar só esses: `cargo test --workspace -- safety envfile hosts download archive tampered resolve pages tls`.

## Cadeia de fornecimento

- **Dependências travadas:** `Cargo.lock` e `package-lock.json` versionados; o CI usa `--locked` e `npm ci`.
- **Auditoria:** o CI roda `cargo audit` e `npm audit` em cada push. O Dependabot abre PRs com
  atualizações.
- **Releases verificáveis:** cada instalador sai do workflow público, com `SHA256SUMS.txt` e atestação
  de origem (`gh attestation verify`).
- **Atualizações assinadas:** o `.sig` de cada instalador é gerado no workflow com a chave privada do
  updater, guardada só em *secret* do GitHub.
- **Sem segredos no repositório:** chaves de assinatura e tokens ficam só em *secrets* do GitHub.

## Ao mexer no código

Se a mudança lê algo de fora (arquivo de projeto, resposta de catálogo, requisição HTTP, nome de
pasta), siga estas regras:

1. Valide **antes** de usar, com as funções de [`safety.rs`](../crates/larafim-core/src/safety.rs)
   (ou acrescente uma lá, com testes).
2. Nunca monte caminho, linha de arquivo, SQL ou comando com texto não validado.
3. Para extrair arquivos, use `archive::extract_zip`; para baixar, `download_verified`.
4. Acrescente um teste com a **entrada maliciosa** (`../`, quebra de linha, `"`, `;`, `<script>`…).
