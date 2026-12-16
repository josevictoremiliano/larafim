# Larafim — Especificação de requisitos do MCP

> Este documento registra os requisitos para que um assistente de IA possa operar o Larafim com o
> alcance da interface. O [guia de uso](../guia/mcp.md) descreve o recorte disponível e o
> [modelo de segurança](../seguranca.md#mcp-local) descreve as proteções implementadas.

## 1. Objetivo e escopo

- **Objetivo:** permitir que um assistente de IA local opere o Larafim com o mesmo alcance da interface
  (criar projetos, ligar serviços, configurar `.env`, instalar runtimes etc.), sem perder as travas que
  hoje existem só na tela.
- **Paridade significa ação equivalente, não comando equivalente.** O app registra 132 comandos Tauri
  (`app/src-tauri/src/lib.rs`), mas vários são internos (`tray_fit`), só abrem algo na tela (`open_*`) ou
  existem sem botão (`worker_restart`). Essa contagem descreve a revisão base. A matriz da seção 5
  lista as ações a cobrir.
- **Fora do escopo deste documento:** código, testes, mudanças de interface e a escolha final de
  bibliotecas MCP.

## 2. Evidência e limites desta especificação

| Item | Situação |
|---|---|
| Revisão base | `feat/larafim-mcp` em `ea8f5fedb45a7b3ab7da50f39253bbfe8a2fd4df` ("chore: v0.2.0") |
| Inventário anterior | Interface lida em `8ca038b7413e85e5d77f033815ee5f6f9c1c81db`; o delta até `ea8f5fe` foi incorporado aqui |
| Método | **Leitura estática** do código e das docs (`app/src`, `app/src-tauri/src`, `crates/`, `docs/`) |
| Interface ao vivo | **Não testada.** Nenhum fluxo foi executado no app |
| Revisão independente do backend | Ficou bloqueada antes de começar. As afirmações sobre o backend se limitam aos handlers citados na seção 10, que foram abertos e conferidos |
| Linhas citadas | Valem para `ea8f5fe`; mudam com o código |

## 3. Arquitetura proposta

1. **Transporte inicial: `stdio` local.** O cliente MCP (o assistente) inicia um executável do Larafim e
   conversa por entrada e saída padrão. Sem porta de rede aberta, sem afrouxar a CSP nem as
   *capabilities* do Tauri. HTTP local fica para uma fase posterior, se houver motivo.
2. **Núcleo Rust compartilhado com autoridade única sobre o estado.** Interface e MCP chamam as mesmas
   funções de domínio (hoje nos módulos de `app/src-tauri/src` e nos crates). Só um processo grava
   `config.toml`, `projects.toml`, `.env` e controla os processos filhos. Se o app estiver aberto, o
   executável `stdio` vira cliente dele por um canal local (ex.: *named pipe* restrito ao usuário); se não
   estiver, a decisão de iniciar o núcleo sem janela fica na seção 9.
3. **Sem executor genérico.** O MCP não expõe `project_run` com texto livre nem qualquer forma de comando
   arbitrário de shell. Cada tarefa da UI vira uma ferramenta tipada (seção 5.12).
4. **A validação mora no backend.** Tudo que chega pelo MCP é dado de fora (AGENTS.md, Segurança 1-2).
   Validações que hoje existem só no cliente (slug de domínio, aliases reservados, faixa de porta) passam
   a ser checadas no núcleo com `larafim_core::safety`, com teste de entrada maliciosa.

## 4. Contrato comum a todas as ferramentas

### 4.1 Entrada e saída
- Entrada em JSON com *schema* fechado (campos desconhecidos são recusados).
- Projetos identificados por `project_id` estável (caminho normalizado ou id persistido; decisão na seção 9),
  nunca por texto livre que vire caminho sem validação.
- Saída estruturada: `{ ok, data }` ou `{ ok: false, error: { code, message, details } }`. `message` pode
  vir traduzida; a IA decide pelo `code`.

### 4.2 Códigos de erro estáveis
Reaproveitar os de `ServerError` (`app/src-tauri/src/server.rs:76-84`): `port_busy`, `db_failed`,
`uac_denied`, `hosts_failed`, `no_php`, `no_node`, `no_command`, `error`. Acrescentar, no mínimo:

| Código | Quando |
|---|---|
| `invalid_input` | campo fora do *schema*, caminho inseguro, porta fora da faixa |
| `not_found` | projeto, versão, backup ou conexão inexistente |
| `already_exists` | pasta ou domínio já usado |
| `missing_dependency` | falta PHP, Node, Composer, Git ou serviço instalado |
| `busy` | outro pedido mutando o mesmo alvo (4.4) |
| `confirmation_required` | ação exige aprovação (4.5) |
| `confirmation_stale` | o alvo mudou depois da prévia |
| `needs_user` | só a pessoa pode concluir (UAC, confiar na CA, janela) |
| `cancelled` | tarefa cancelada |
| `app_restarting` | o núcleo vai reiniciar (atualização) |

### 4.3 Tarefas longas
- Operações demoradas (criar Laravel, instalar PHP/Node/MariaDB/PostgreSQL/Redis/S3, `composer require`,
  Reverb, backup, restauração) devolvem `task_id` na hora.
- Ferramentas comuns: `task_get(task_id)` (estado, etapa, progresso 0–100 quando houver, últimas linhas de
  saída, resultado), `task_list()` e `task_cancel(task_id)`.
- `task_cancel` só existe onde o núcleo já cancela: `php_cancel` (`php.rs:204`), `node_cancel`
  (`node.rs:150`) e `laravel_cancel` (`tools.rs:1454`). Nas outras tarefas, devolve
  `error.code = "not_supported"` até haver suporte.
- Os eventos que a interface já recebe (`php:progress`, `node:log`, `laravel:created` etc.) alimentam o
  estado da tarefa. Notificações MCP de progresso são opcionais; `task_get` é obrigatório.
- **Falha parcial:** a tarefa informa o que ficou feito (ex.: pasta criada, projeto não cadastrado).
- **Reconexão e retomada:** o estado das tarefas vive no núcleo. Se o cliente `stdio` cair, um novo cliente
  consulta o mesmo `task_id`. Se o núcleo reiniciar, tarefas em andamento terminam como `interrupted`,
  com o que já foi feito e a ação para continuar (ex.: a nova tentativa já existente no Laravel,
  `recovery_command` em `tools.rs`).

### 4.4 Concorrência
- Bloqueio por alvo (projeto, serviço, versão de runtime). Um segundo pedido de escrita no mesmo alvo
  recebe `busy`, com o `task_id` em andamento.
- Leituras não bloqueiam.
- Repetição segura: pedidos de escrita aceitam `request_id`; repetir o mesmo `request_id` devolve o mesmo
  resultado ou a mesma tarefa, sem executar duas vezes.

### 4.5 Prévia e aprovação vinculada à mudança
- Vale para: escrita de `.env`, restauração de backup, desfazer `.env`, `composer require`/instalações no
  projeto, remoções (`*_remove`, `remove_project`, `db_connection_remove`), `log_clear` e ações rápidas
  destrutivas.
- Fluxo: `*_preview` devolve o diff ou o efeito e um `confirmation_token`. O `*_apply` correspondente só
  executa com esse token.
- O token é de uso único, expira (prazo a definir) e fica ligado ao alvo e ao conteúdo da prévia (hash do
  `.env` atual e do resultado). Se o arquivo mudou, a resposta é `confirmation_stale`.
- Quem aprova é a pessoa, pelo cliente MCP. O token prova que houve prévia, não que houve consentimento;
  se o cliente não mostrar a prévia à pessoa, a política da seção 9 decide se a ação fica bloqueada.
- `.env` continua só por `envfile::write`/`preview`, com `.env.larafim.bak` e desfazer (AGENTS.md, Produto).

### 4.6 Segredos
- Senhas e chaves nunca voltam em respostas, logs ou tarefas. Respostas mostram `has_password: true`.
- Conexões externas: a senha entra só na criação ou edição, é cifrada com DPAPI (`secret.rs:12`,
  `protect`) e `password: null` mantém a atual (`dbconn.rs:152`).
- Prévias de `.env` mascaram valores de chaves sensíveis (`*_PASSWORD`, `*_SECRET`, `*_KEY`, `APP_KEY`).
- O relatório de diagnóstico sai só com a redação que já existe (`diagnostics.rs:56`).

### 4.7 Ações de abrir janela, navegador ou terminal
- O MCP devolve o equivalente: URL (projeto, Adminer, Mailpit, painel S3) ou caminho (pasta de dados,
  backups, logs, `php.ini`).
- Abrir algo na tela da pessoa vira `ui_handoff(target)`, que só abre a janela do Larafim na seção certa
  (ex.: Configurações › HTTPS). A ferramenta não age dentro da janela.

### 4.8 Windows: UAC e CA
- `hosts` continua só pelo fluxo de `hosts.rs` com o ajudante elevado. O MCP pode **pedir** a ação; o
  prompt de UAC aparece para a pessoa e a resposta da ferramenta é `needs_user` até ela aceitar ou
  `uac_denied` se recusar.
- Confiar ou deixar de confiar na CA (`https_trust`, `https_untrust`) mantém o aviso nativo do Windows.
  Pelo AGENTS.md, o agente não aceita UAC nem instala certificado pela pessoa.

## 5. Matriz por ação e fluxo

Legenda das colunas:
- **Origem na UI:** tela ou componente em `app/src`.
- **Operação existente:** comando Tauri e onde está o handler (`app/src-tauri/src`).
- **Contrato MCP:** ferramenta proposta (nomes provisórios).
- **Confirmação/limite:** P = prévia + token (4.5); T = tarefa (4.3); U = precisa da pessoa (4.8); — = nenhuma.
- **Aceite:** o que precisa ser verdade para a linha estar pronta.

### 5.1 Criação de projeto Laravel

| Ação | Origem na UI | Operação existente | Contrato MCP | Confirmação/limite | Aceite |
|---|---|---|---|---|---|
| Listar kits e faixa de PHP | `main-window/NewLaravelDialog.svelte` | `laravel_kits` (`tools.rs:1153`) | `laravel_kits()` → `[{id, php_min, php_max, teams}]` | — | Mesma lista que o diálogo mostra |
| Criar projeto | idem; bandeja `tray_action("new-laravel")` | `laravel_create` (`tools.rs:1375`), entrada `NewLaravel` (`tools.rs:1067`): `name`, `root`, `php`, `kit` (`none/react/vue/svelte/livewire`), `teams`, `database` (`sqlite/mariadb`), `git`, `pest`, `boost` | `laravel_create(...)` → `task_id` | T | Nome inválido, kit desconhecido, times sem suporte, PHP fora da faixa ou não instalado, pasta inexistente ou já existente, Composer/Node/Git ausentes viram códigos estáveis; projeto aparece na lista do app e em `projects_list` |
| Criar projeto Node | `main-window/NewNodeDialog.svelte`; bandeja `tray_action("new-node")` | `node_create_info`, `node_create`, `node_create_cancel` (`node_create.rs`), entrada `NewNode`: `name`, `root`, `template`, `manager` (`npm/pnpm/yarn/bun`), `typescript`, `git` | `node_templates`, `node_create(...)` → `task_id` | T | Nome inválido, modelo ou gerenciador desconhecido, gerenciador fora do PATH, Node ausente ou velho demais, pasta existente; falha do Git só gera aviso; projeto aparece em `projects_list` com o Node ligado |
| Acompanhar etapas | idem, `lib/laravelCreate.ts` (etapas `download, packages, configure, npm, build, git, pest, boost, register`) | eventos `node:log`, `node:status`, `laravel:created` | `task_get` com `stage` e saída | — | Etapa atual e saída batem com o diálogo; `warning` do resultado é repassado |
| Nova tentativa automática | idem | `recovery_command`, `retry_key` (`tools.rs`) | parte da mesma tarefa | — | A tarefa registra que houve nova tentativa |
| Cancelar | idem | `laravel_cancel` (`tools.rs:1454`) | `task_cancel` | — | Estado `cancelled`; resposta diz se a pasta ficou e se o projeto foi cadastrado |

Padrões da UI (Pest e Boost ligados, Git desligado) ficam no `localStorage`. No MCP, os padrões precisam ser
explícitos no *schema*.

### 5.2 Projetos

| Ação | Origem na UI | Operação existente | Contrato MCP | Confirmação/limite | Aceite |
|---|---|---|---|---|---|
| Listar e reescanear | `main-window/ProjectsWindow.svelte` | `list_projects` (`projects.rs:56`) | `projects_list(rescan?)` | — | Status `new/imported/missing`, domínio, PHP, online |
| Detalhar | `main-window/Inspector.svelte` | `server_status` (`server.rs:483`), `php_match`, `project_docroots` | `project_get(project_id)` | — | Inclui URL, PHP efetivo, serviços configurados |
| Pacotes do monorepo | `main-window/PackagesPanel.svelte` | `project_workspace` (`projects.rs`) | `project_packages(project_id)` | — | Só projetos cadastrados; `workspace` nulo se não for monorepo; comando por pacote montado só com pastas e nomes validados |
| Ações rápidas do Node | `main-window/QuickActions.svelte` | `node_quick_info` (`node_quick.rs`), `project_run` com `node-install`/`node-script` | `node_scripts(project_id)`, `node_run(project_id, script?)` → `task_id` | T | Só scripts listados em `node_scripts` (nome seguro, sem `dev`/`start`/`watch`); sem `script` instala as dependências; falha vira `command_failed` |
| Docker do projeto | `main-window/DockerPanel.svelte` | `docker_info`, `docker_run`, `docker_logs`, `docker_save` (`docker.rs`) | `docker_status(project_id, file?)`, `docker_up(project_id, services?, file?)`, `docker_stop(project_id, services?, file?)` → `task_id` | L/T | Nomes de arquivo e serviços validados; sem `down` nem volumes pelo MCP; porta ocupada vira `docker_failed`; a saída do `config` (com segredos) nunca é devolvida |
| Importar um ou todos | `ProjectsWindow.svelte` | `import_project`, `import_all` | `project_import(path \| all)` | — | Caminho validado; projeto aparece no app |
| Adicionar pasta avulsa | `AddProjectDialog.svelte` | `inspect_folder` → `save_project` (`projects.rs:104`) | `project_inspect(path)`, `project_save(...)` | — | Domínio duplicado → `already_exists` |
| Editar domínio, PHP, docroot, Node | `Inspector.svelte` | `save_project` | `project_update(project_id, patch)` | — | Só campos enviados mudam; slug validado no backend |
| Aliases | `AliasesPanel.svelte` | `set_project_aliases` | `project_set_aliases` | — | Reservados `db/mail/s3` e duplicados recusados no backend |
| Ignorar / reexibir | `ProjectsWindow.svelte`, Configurações › Pastas | `ignore_project`, `unignore_project` | `project_ignore(project_id, ignored)` | — | — |
| Remover do Larafim | `Inspector.svelte` | `remove_project` (`projects.rs:134`) | `project_remove` | P | Arquivos do projeto não são apagados; resposta diz isso |
| Ligar / desligar | `Inspector.svelte` | `set_project_online` (`server.rs:424`) | `project_set_online(project_id, online)` | U (hosts) | `port_busy` traz dono da porta e portas sugeridas; `no_php` traz `suggest`; repetir com o mesmo estado não falha |
| Desligar tudo | bandeja | `stop_all_projects` (`server.rs:489`) | `stop_all()` | — | Resposta lista o que parou: projetos **e** MariaDB, MariaDBs próprios, PostgreSQL, Redis e pools de PHP |
| Corrigir hosts | barra de status | `fix_hosts` (`server.rs:516`) | `hosts_fix()` | U | Sem UAC aceito, `needs_user`/`uac_denied` |
| Servidor Node do projeto | `DevPanel.svelte` | `dev_info`, `restart_dev` | `project_dev_status`, `project_dev_restart` | — | Estado e últimas linhas de saída |
| Abrir navegador, pasta, terminal, logs | `Inspector.svelte` | `open_url`, `open_folder`, `open_terminal`, `open_logs` | URL/caminho em `project_get`; `ui_handoff` | — | Nenhuma janela abre sem pedido explícito |

### 5.3 Serviços globais (ciclo de vida)

| Serviço | Origem na UI | Operação existente | Contrato MCP | Confirmação/limite | Aceite |
|---|---|---|---|---|---|
| Visão geral | `settings/ServicesSection.svelte` | `services_overview` (`services.rs:290`), `pg_overview`, `mailpit_status`, `s3_status`, `redis_status`, `service_info` (`service_info.rs:69`) | `services_list()`, `service_get(service)` | — | Versões, porta, ligado/desligado, pasta de dados, variáveis sem segredos |
| MariaDB | `AddServiceDialog.svelte`, `ServicesSection.svelte` | `maria_install` (`services.rs:383`), `maria_start` (446), `maria_stop` (451), `maria_configure` (460), `maria_remove` (431) | `service_install`, `service_start`, `service_stop`, `service_configure(port)`, `service_remove` | install T; remove P | Porta 1024–65535 validada no backend; `port_busy` estável; remover diz que os dados ficam |
| PostgreSQL | idem | `pg_install` (`pg.rs:232`), `pg_start` (295), `pg_stop`, `pg_configure`, `pg_remove` (280) | idem | idem | idem |
| Mailpit | idem | `mailpit_install` (`tools.rs:129`), `mailpit_start` (177), `mailpit_stop` | idem, sem `service_remove` | install T | URL da caixa de entrada devolvida; remoção é lacuna (seção 8) |
| Storage S3 (RustFS) | idem | `s3_install` (`s3.rs:110`), `s3_start` (192), `s3_stop` | idem, sem `service_remove` | install T | URL do painel devolvida; chaves não aparecem |
| Redis | idem | `redis_configure` (`redis.rs:157`, backend `native/docker/wsl`, distro, porta), `redis_install` (122), `redis_start` (291), `redis_stop`, `redis_remove` (175) | idem + `backend`, `distro` | install T; remove P | Distro WSL validada contra a lista detectada |

Todos os serviços sobem só sob demanda (princípio de leveza): o MCP não liga serviço para responder leitura.

### 5.4 Conexões externas (credenciais protegidas)

| Ação | Origem na UI | Operação existente | Contrato MCP | Confirmação/limite | Aceite |
|---|---|---|---|---|---|
| Listar e detectar | `ConnectionDialog.svelte` | `db_connections`, `db_detect` | `connections_list`, `connections_detect` | — | Só `has_password`, nunca a senha |
| Testar | idem | `db_connection_test` (`dbconn.rs:146`) | `connection_test(input)` | — | Erro não ecoa a senha |
| Criar / editar | idem | `db_connection_save` (`dbconn.rs:152`), DPAPI em `secret.rs:12` | `connection_save(input)` | — | Senha cifrada; `password: null` mantém a atual; decisão de aceitar senha pelo MCP na seção 9 |
| Remover | idem | `db_connection_remove` (`dbconn.rs:168`) | `connection_remove(id)` | P | Projetos que usam a conexão são listados na prévia |

### 5.5 Banco por projeto, backup e restauração

| Ação | Origem na UI | Operação existente | Contrato MCP | Confirmação/limite | Aceite |
|---|---|---|---|---|---|
| Escolher banco (`none/sqlite/mariadb/mariadb-own/postgres/external:<id>`) | `main-window/DbPanel.svelte` | `project_db_preview` (`services.rs:601`) → `project_db_apply` (`services.rs:627`) | `project_db_preview` → `project_db_apply(token)` | P | Diff do `.env` igual ao da tela; backup `.env.larafim.bak`; banco criado; estado confirmado em `project_get` |
| MariaDB próprio | idem | `suggest_own_port`, `own_start`, `own_stop` | `project_own_db_start/stop` | — | Porta sugerida validada |
| Backup | idem | `db_backup` (`services.rs:764`) | `db_backup(project_id)` | T | Devolve nome do arquivo e caminho |
| Listar backups | idem | `db_backups` | `db_backups(project_id)` | — | — |
| Restaurar | idem | `db_restore` (`services.rs:781`) | `db_restore_preview` → `db_restore(token)` | P + T | Prévia diz que as tabelas do arquivo serão substituídas; arquivo validado dentro da pasta de backups |
| Desfazer `.env` | idem | `project_env_has_backup`, `project_env_undo` (`services.rs:714`) | `project_env_undo_preview` → `project_env_undo(token)` | P | — |
| Adminer, pasta de backups | idem | `open_adminer`, `open_backups_folder` | URL/caminho (4.7) | — | — |

### 5.6 E-mail, S3, Redis e `.env` por projeto

| Ação | Origem na UI | Operação existente | Contrato MCP | Confirmação/limite | Aceite |
|---|---|---|---|---|---|
| E-mail → Mailpit / não gerenciado | `Inspector.svelte` | `project_mail_preview` → `project_mail_apply` (`tools.rs:218`) | `project_mail_preview` → `apply(token)` | P | Diff igual ao da tela |
| Storage → S3 local / não gerenciado | idem | `project_storage_preview` → `project_storage_apply` (`s3.rs:266`) | idem | P | Bucket criado; aviso de `league/flysystem-aws-s3-v3` ausente vira campo da resposta |
| Filas → Redis / não gerenciado | idem | `project_queue_redis_preview` → `project_queue_connection` (`redis.rs:396`) | idem | P | Snapshot restaurado ao desligar, quando existe |
| Instalar `predis/predis` | idem | `project_install_predis` (`redis.rs:305`) | `project_install_predis_preview` → `apply(token)` | P + T | Prévia diz que `composer.json`/`composer.lock` mudam |

### 5.7 Fila, agendador e Reverb

| Ação | Origem na UI | Operação existente | Contrato MCP | Confirmação/limite | Aceite |
|---|---|---|---|---|---|
| Ligar/desligar worker (`queue/schedule/reverb`) | `main-window/WorkersPanel.svelte` | `worker_set` (`tools.rs:646`) | `worker_set(project_id, worker, enabled)` | — | Estado igual ao do painel |
| Reiniciar worker | sem botão | `worker_restart` (`tools.rs:675`) | `worker_restart` | — | Decidir se entra antes de haver botão (seção 9) |
| Status e log | idem | `process_info` + `node:status/log` | `worker_get` | — | Estados: rodando, desligado, liga com o projeto, parou (código N), não instalado |
| Instalar Reverb | idem | `has_reverb`, `project_install_reverb` (`tools.rs:701`), `reverb_preview` | `reverb_install_preview` → `apply(token)` | P + T | Prévia diz que composer, rotas e `.env` mudam |
| Filas | idem | `queues_discover`, `queues_set` | `queues_get`, `queues_set` | — | Texto validado no backend |

### 5.8 PHP, Node, extensões e PATH

| Ação | Origem na UI | Operação existente | Contrato MCP | Confirmação/limite | Aceite |
|---|---|---|---|---|---|
| Versões de PHP | `settings/PhpSection.svelte` | `php_overview`, `php_install` (`php.rs:150`), `php_cancel` (204), `php_remove` (211) | `php_list`, `php_install(minor)`, `php_remove` | install T (cancelável); remove P | Remover avisa que o `php.ini` vai junto |
| Extensões, Xdebug, avisos de depreciação | idem | `php_extensions`, `php_set_extension` (`php.rs:236`), `xdebug_info`, `xdebug_set` (`tools.rs:1052`), `php_deprecations`, `php_set_deprecations` | `php_extensions`, `php_set_extension`, `php_set_xdebug`, `php_set_deprecations` | Xdebug pode baixar (T) | Nome de extensão validado; `php.ini` editado só pelo fluxo existente |
| PHP padrão do terminal | `TerminalSection.svelte`, bandeja | `save_config` (`default_php`) | `config_set({default_php})` | — | — |
| Node | `settings/NodeSection.svelte` | `node_overview`, `node_install` (`node.rs:110`), `node_cancel` (150), `node_remove` (157) | `node_list`, `node_install`, `node_remove` | install T (cancelável); remove P | — |
| Atalhos do terminal e PATH do usuário | `settings/TerminalSection.svelte` | `terminal_status`, `install_shims`, `set_shims_in_path` (`terminal.rs:215`), `php_for_folder` | `terminal_status`, `shims_install`, `shims_set_path` | P (`shims_set_path` altera `HKCU\Environment`) | Só PATH do usuário, nunca do sistema |
| Abrir `php.ini`, pasta, VC++ | `PhpSection.svelte` | `php_open_ini`, `php_open_folder`, `open_vc_redist` | caminho/URL (4.7) | — | — |

### 5.9 Configurações, HTTPS e CA

| Ação | Origem na UI | Operação existente | Contrato MCP | Confirmação/limite | Aceite |
|---|---|---|---|---|---|
| Ler e alterar configuração (`language`, `theme`, `keep_in_tray`, `start_with_windows`, `roots`, `tld`, `http_port`, `debug_log`) | `settings/SettingsWindow.svelte` | `save_config` (`commands.rs:23`) → evento `config-changed` | `config_get`, `config_set(patch)` | P para `tld` e `start_with_windows` | Mudar o TLD avisa que todos os domínios mudam e o hosts precisa de UAC; autostart grava só `HKCU\...\Run` |
| HTTPS | `settings/HttpsSettings.svelte` | `https_status`, `https_configure` (`https.rs:164`) | `https_get`, `https_configure(enabled, port)` | — | Porta validada |
| Confiar / deixar de confiar na CA | idem | `https_trust` (`https.rs:192`), `https_untrust`, `https_open_ca_folder` | `https_trust_request` | U | O aviso nativo do Windows aparece para a pessoa; o MCP não aceita por ela |

### 5.10 Logs e diagnóstico

| Ação | Origem na UI | Operação existente | Contrato MCP | Confirmação/limite | Aceite |
|---|---|---|---|---|---|
| Ler logs do projeto | `logs/LogsWindow.svelte` | `log_files`, `log_read` (`tools.rs:285`) | `logs_list`, `log_read(project_id, name, offset)` | — | Leitura incremental com `offset`; nome validado contra a lista |
| Esvaziar log | idem | `log_clear` (`tools.rs:304`) | `log_clear_preview` → `apply(token)` | P | — |
| Diagnóstico | `settings/DiagnosticsSection.svelte` | `diagnostics`, `diagnostics_report` (`diagnostics.rs:56`) | `diagnostics_get`, `diagnostics_report` | — | Relatório com a redação existente de pasta e usuário |
| Modo de depuração | idem | `save_config` (`debug_log`) | `config_set({debug_log})` | — | — |
| Abrir pasta/último log | idem | `open_logs_folder`, `open_latest_log`, `log_open` | caminho (4.7) | — | — |

### 5.11 Bandeja

| Ação | Origem na UI | Operação existente | Contrato MCP | Confirmação/limite | Aceite |
|---|---|---|---|---|---|
| Sites online, abrir Larafim/Logs/Serviços/Configurações | `tray/TrayPanel.svelte` | `tray_action` (`tray_panel.rs:181`) | `projects_list` + `ui_handoff` | — | Sem ferramenta própria: cada item da bandeja já tem equivalente nas seções acima |
| Novo projeto Laravel, Desligar todos, trocar PHP padrão | idem | `tray_action` | `laravel_create`, `stop_all`, `config_set` | conforme a ação | — |
| Sair do app | idem | `tray_action("quit")` | **não exposto** na primeira versão | — | Decisão na seção 9 |

### 5.12 Ações rápidas Artisan e Composer

O comando `project_run` (`tools.rs:498`) recebe texto livre de artisan. A validação de
`crates/larafim-core/src/artisan.rs` quebra argumentos sem shell e recusa comandos longos e caracteres
perigosos, mas aceita comandos destrutivos como `migrate:fresh` e `db:wipe`. O MCP **não** expõe esse texto
livre. Cada botão da UI (`main-window/QuickActions.svelte:15-22`) vira ferramenta tipada:

| Ação | Contrato MCP | Confirmação/limite | Aceite |
|---|---|---|---|
| `migrate` | `artisan_migrate(project_id, seed: bool)` | P (mostra migrações pendentes, se o núcleo conseguir listar) | Banco do projeto ligado antes, como hoje (`tools.rs:511-513`) |
| `cache:clear`, `optimize:clear` | `artisan_clear(project_id, which)` | — | — |
| `composer install`, `dump-autoload` | `composer_run(project_id, action)` | — | Lista fechada, igual a `composer_args` |
| Comando artisan arbitrário | **fora** da primeira versão | — | Só entra por decisão explícita do plano (seção 9), com lista permitida ou aprovação por comando |

Saída limitada (hoje 256 KB) e tempo máximo (hoje 10 min) continuam valendo.

### 5.13 Atualização e reinício do app

| Ação | Origem na UI | Operação existente | Contrato MCP | Confirmação/limite | Aceite |
|---|---|---|---|---|---|
| Ver se há versão nova | `settings/AboutSection.svelte`, barra da janela principal | `app_update_status`, `app_update_check` | `app_update_get` | — | Na versão da Microsoft Store, informa que a loja atualiza |
| Atualizar e reiniciar | idem | `app_update_install` (`updates.rs:154`) | `app_update_install` | P | Resposta `app_restarting` antes de fechar; tarefas em andamento listadas na prévia; cliente reconecta depois (4.3) |

## 6. Primeiro corte

O primeiro corte prova o contrato comum (seção 4) em poucos fluxos. Ele está pronto quando todos os
critérios abaixo passam, com teste automatizado onde houver núcleo testável e roteiro manual no app:

1. **Criar projeto Laravel observável no app e no MCP.** `laravel_create` devolve `task_id`; `task_get`
   mostra as etapas; `task_cancel` funciona; ao terminar, o projeto aparece em `projects_list` **e** na
   janela do Larafim sem reiniciar.
2. **Instalar, iniciar e verificar um serviço** (MariaDB ou PostgreSQL): `service_install` como tarefa,
   `service_start` e `service_get` mostrando ligado e a porta.
3. **Configurar o serviço num projeto com prévia:** `project_db_preview` mostra o diff do `.env`;
   `project_db_apply` com o token grava, cria o banco e faz o backup; `project_get` confirma o estado.
4. **Erros de porta e de alvo:** porta ocupada devolve `port_busy` com dono e sugestão; projeto, versão ou
   caminho inválido devolve `not_found`/`invalid_input`; caminho com `../`, `\r\n` ou nome reservado do
   Windows é recusado (teste de entrada maliciosa).
5. **Repetição segura:** repetir o mesmo `request_id` não cria tarefa nova; pedido concorrente no mesmo
   alvo devolve `busy`; token usado ou vencido devolve `confirmation_stale`.
6. **Segredos:** nenhuma resposta, log ou tarefa do corte contém senha ou chave.

Inclui também `projects_list`, `project_get`, `project_set_online` (com UAC como `needs_user`) e
`php_list`, necessários para os passos acima.

## 7. Fases até fechar a matriz

| Fase | Entrega | Seções da matriz |
|---|---|---|
| M0 | Núcleo compartilhado, canal local, transporte `stdio`, contrato comum (erros, tarefas, bloqueio, tokens) | 3, 4 |
| M1 | Primeiro corte | 5.1, 5.2 (parcial), 5.3 (um serviço), 5.5 (escolher banco) |
| M2 | Projetos completos e todos os serviços | 5.2, 5.3 |
| M3 | Banco, backup e restauração; e-mail, S3, Redis e `.env` por projeto; conexões externas | 5.4, 5.5, 5.6 |
| M4 | Workers e Reverb; ações rápidas tipadas | 5.7, 5.12 |
| M5 | PHP, Node, extensões, PATH; configurações, HTTPS/CA com `needs_user` | 5.8, 5.9 |
| M6 | Logs, diagnóstico, bandeja via equivalentes, atualização e reinício, `ui_handoff` | 5.10, 5.11, 5.13 |

Cada fase termina com `cargo clippy ... -D warnings`, `cargo test --workspace`, `npm run check`, traduções
completas e atualização de [seguranca.md](../seguranca.md) para a superfície nova.

## 8. Lacunas

**Já existiam em `8ca038b`:**
1. Confirmações e prévias existem só no frontend; o backend executa `*_apply`, `*_remove` e `db_restore`
   sem pedir nada.
2. Não há consulta de estado de tarefa; só eventos para a janela.
3. Erros chegam como texto traduzido, exceto `ServerError`.
4. `worker_restart` não tem botão; Mailpit e S3 não têm remoção; `onboarding_done` não é usado.
5. Falta do pacote flysystem para S3 só mostra o comando, não instala.
6. Os comandos dependem do processo Tauri aberto; não existe canal para outro processo.
7. Não há perfis nem permissões: quem acessa o MCP tem o poder total da UI.
8. Validações de domínio, aliases e portas estão em parte só no cliente.

**Novas em `ea8f5fe`:**
1. `project_run` aceita artisan livre, incluindo comandos que apagam o banco, sem confirmação.
2. `app_update_install` fecha e reabre o app; derruba a conexão se o núcleo estiver dentro dele.
3. `diagnostics_report` expõe o fim do log (com redação).
4. "Desligar todos" passou a parar também os serviços.
5. Cancelamento existe só para PHP, Node e criação Laravel; instalações de MariaDB, PostgreSQL, Redis e S3
   não cancelam.

## 9. Decisões em aberto

1. Identificador de projeto: caminho normalizado ou id persistido em `projects.toml`.
2. Núcleo sem janela: o executável `stdio` pode iniciar o núcleo quando o app está fechado, ou exige o
   app aberto.
3. Autenticação do canal local (ACL do *named pipe* por usuário, token por sessão).
4. Política quando o cliente MCP não garante mostrar a prévia à pessoa: bloquear P ou aceitar o token.
5. Prazo de validade do `confirmation_token`.
6. Se o MCP pode enviar senhas de conexões externas, ou se isso fica só na interface.
7. Se `worker_restart`, remoção de Mailpit/S3 e "Sair do app" entram.
8. Comando artisan arbitrário: fora, lista permitida ou aprovação por comando.
9. Notificações MCP de progresso além de `task_get`.

## 10. Referências no código (`ea8f5fe`)

Handlers abertos e conferidos para esta especificação:

- Registro dos 132 comandos: [lib.rs](../../app/src-tauri/src/lib.rs) (`generate_handler!`, a partir da linha 99)
- Criação Laravel, ações rápidas, workers, Mailpit, logs, Xdebug: [tools.rs](../../app/src-tauri/src/tools.rs)
  (`project_run` 498, `worker_set` 646, `worker_restart` 675, `project_install_reverb` 701,
  `NewLaravel` 1067, `laravel_kits` 1153, `laravel_create` 1375, `laravel_cancel` 1454,
  `mailpit_install` 129, `project_mail_apply` 218, `log_read` 285, `log_clear` 304, `xdebug_set` 1052)
- Servidor e erros: [server.rs](../../app/src-tauri/src/server.rs) (`ServerError` 76-84,
  `set_project_online` 424, `server_status` 483, `stop_all_projects` 489, `fix_hosts` 516)
- Projetos: [projects.rs](../../app/src-tauri/src/projects.rs) (`list_projects` 56, `save_project` 104,
  `remove_project` 134)
- MariaDB, banco por projeto, backup: [services.rs](../../app/src-tauri/src/services.rs)
  (`services_overview` 290, `maria_install` 383, `maria_remove` 431, `maria_start` 446, `maria_stop` 451,
  `maria_configure` 460, `project_db_preview` 601, `project_db_apply` 627, `project_env_undo` 714,
  `db_backup` 764, `db_restore` 781)
- PostgreSQL: [pg.rs](../../app/src-tauri/src/pg.rs) (`pg_install` 232, `pg_remove` 280, `pg_start` 295)
- S3: [s3.rs](../../app/src-tauri/src/s3.rs) (`s3_install` 110, `s3_start` 192, `project_storage_apply` 266)
- Redis: [redis.rs](../../app/src-tauri/src/redis.rs) (`redis_install` 122, `redis_configure` 157,
  `redis_remove` 175, `redis_start` 291, `project_install_predis` 305, `project_queue_connection` 396)
- Conexões externas: [dbconn.rs](../../app/src-tauri/src/dbconn.rs) (146, 152, 168) e
  [secret.rs](../../app/src-tauri/src/secret.rs) (`protect` 12, DPAPI)
- PHP: [php.rs](../../app/src-tauri/src/php.rs) (`php_install` 150, `php_cancel` 204, `php_remove` 211,
  `php_set_extension` 236)
- Node: [node.rs](../../app/src-tauri/src/node.rs) (`node_install` 110, `node_cancel` 150, `node_remove` 157)
- Terminal e PATH: [terminal.rs](../../app/src-tauri/src/terminal.rs) (`set_shims_in_path` 215)
- HTTPS: [https.rs](../../app/src-tauri/src/https.rs) (`https_configure` 164, `https_trust` 192)
- Configuração: [commands.rs](../../app/src-tauri/src/commands.rs) (`save_config` 23)
- Diagnóstico: [diagnostics.rs](../../app/src-tauri/src/diagnostics.rs) (`diagnostics_report` 56)
- Atualização: [updates.rs](../../app/src-tauri/src/updates.rs) (`app_update_install` 154)
- Bandeja: [tray_panel.rs](../../app/src-tauri/src/tray_panel.rs) (`tray_action` 181)
- Detalhes de serviço: [service_info.rs](../../app/src-tauri/src/service_info.rs) (`service_info` 69)
- Validações: [safety.rs](../../crates/larafim-core/src/safety.rs),
  [artisan.rs](../../crates/larafim-core/src/artisan.rs), [envfile.rs](../../crates/larafim-core/src/envfile.rs),
  [hosts.rs](../../crates/larafim-server/src/hosts.rs)
- Interface: [NewLaravelDialog.svelte](../../app/src/main-window/NewLaravelDialog.svelte),
  [QuickActions.svelte](../../app/src/main-window/QuickActions.svelte),
  [DbPanel.svelte](../../app/src/main-window/DbPanel.svelte),
  [Inspector.svelte](../../app/src/main-window/Inspector.svelte),
  [WorkersPanel.svelte](../../app/src/main-window/WorkersPanel.svelte),
  [ServicesSection.svelte](../../app/src/settings/ServicesSection.svelte),
  [DiagnosticsSection.svelte](../../app/src/settings/DiagnosticsSection.svelte),
  [TrayPanel.svelte](../../app/src/tray/TrayPanel.svelte)
- Regras do projeto: [AGENTS.md](../../AGENTS.md)
