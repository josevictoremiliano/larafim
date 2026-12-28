# Novidades

As versões do Larafim e o que mudou em cada uma. O instalador de cada versão fica em
[Releases](https://github.com/josevictoremiliano/larafim/releases).

## v0.5.0

### Laravel Go e Laravel Rust

O Larafim agora trabalha com as versões do Laravel para Go e para Rust, que ainda estão em beta.

- **Projetos no domínio local**, como os outros. Enquanto o programa compila, o navegador mostra a página
  **Compilando…**, que recarrega sozinha.
- **Novo Laravel cria projetos em PHP, Go ou Rust.** Em Go e Rust, ele roda o instalador oficial, cria o
  banco no PostgreSQL, roda as migrations e põe o projeto na lista. Se faltar algo, diz o quê e abre a tela
  certa das Configurações.
- **Banco, Redis e comandos** pelo painel, com prévia e desfazer no `.env`. Fila, agendador e Reverb também.
- **Rust:** a primeira compilação leva alguns minutos, e um projeto ocupa cerca de 2 GB.

### Go e CLI do Laravel

- **Tela nova em Configurações › Go e Rust:** instala, atualiza e remove o Go e a CLI do Laravel, baixados
  das fontes oficiais e conferidos por SHA-256. Quem já tem o Go no PATH pode continuar com ele.
- **Rust:** o Larafim só confere se ele e as ferramentas C++ da Microsoft estão instalados.
- **Terminal:** com eles instalados, os atalhos ganham `go`, `gofmt` e `laravel`.

### Assistentes de IA (MCP)

- Novas funções para consultar, instalar e remover o Go e a CLI do Laravel. `laravel_create` também cria
  projetos em Go e Rust.

### Correções

- **Novo Laravel com MariaDB:** o projeto abria com erro 500, porque as tabelas não eram criadas no
  MariaDB. Agora o Larafim roda as migrations.
- **Novo Laravel com Git:** a cópia `.env.larafim.bak`, que tem a chave do app, fica fora do repositório.

## v0.4.1

### Microsoft Store

- **A versão da Store não pede mais administrador.** Nela os projetos abrem em
  `http://<projeto>.localhost`, sem mexer no arquivo `hosts`. O instalador normal continua com `.offline`.
- **Endereço antigo no `.env`:** o painel do projeto avisa e troca, com cópia do arquivo e só depois da
  sua confirmação.
- **Assistentes de IA:** na versão da Store, o servidor MCP é o próprio `larafim.exe --mcp`. A tela do
  MCP já mostra a configuração certa.

### Rede

- O servidor local também responde em IPv6 (`::1`).

## v0.4.0

### Monorepos

- **Pacotes do monorepo no painel.** Em projetos com workspaces (npm, yarn, pnpm, bun; Turborepo, Nx,
  Lerna), a seção **Pacotes** mostra cada pacote com o framework (Next.js, NestJS, Vite…) e **Usar**
  escolhe qual deles o servidor do Node sobe no domínio.

### Novo projeto Node

- **Tela nova, como a do Novo Laravel:** escolha front-end (Vite com React, Vue, Svelte ou JavaScript
  puro, Next.js, SvelteKit, Astro) ou back-end (Express, Fastify, Hono, NestJS), a linguagem, o
  gerenciador de pacotes, a pasta e o Git. Também no menu da bandeja.

### Ações rápidas do Node

- **Um botão por script do `package.json`** (`build`, `test`, `lint`…), rodado com o gerenciador e o
  Node do projeto, sem abrir terminal. Aparece também em projetos Laravel com Node.
- **Dependências:** aviso quando falta o `node_modules` ou o lockfile mudou desde a última instalação,
  com o botão de instalar.

### Docker

- **Seção Docker** para projetos com `compose.yaml` ou `docker-compose.yml`: serviços com situação,
  portas e logs, e os botões Subir, Parar e Remover contêineres (os volumes nunca são apagados).
- **Cada projeto escolhe o modo:** só pelos botões, **junto com o projeto** (banco, Redis e afins sobem
  quando o projeto fica online e param quando ele desliga) ou **tudo no Docker** (o domínio `.offline`
  vai para o contêiner web).
- **Porta ocupada** é avisada antes de subir, com o serviço e a porta.

### Assistentes de IA (MCP)

- Novas funções: pacotes do monorepo, criar projeto Node, scripts do Node e Docker (consultar, subir e
  parar).

### Correções

- `serde_json` atualizado (avisos de segurança RUSTSEC-2026-0649, 0650 e 0659).

## v0.3.0

### Assistentes de IA (MCP)

- **O Larafim conversa com assistentes de IA** (VS Code, Claude, Cursor e outros clientes MCP), só
  neste computador. O assistente consulta e controla projetos, bancos, serviços (MariaDB, PostgreSQL,
  Redis, Mailpit, S3), PHP e Node, workers, configurações e logs, e cria projetos Laravel novos.
- **Vem desligado.** Ligue em **Configurações › MCP › Permitir acesso por MCP**. Na mesma tela,
  **Adicionar ao VS Code** instala a conexão e há a configuração pronta para outros clientes, além da
  lista de funções.
- **Nada muda sem prévia.** O que altera arquivos, serviços ou o sistema mostra antes o efeito e só
  vale para aquela prévia. Certificado HTTPS e arquivo `hosts` continuam sempre com você: o assistente
  só abre a tela.
- **Rodapé da janela de Projetos** mostra se o MCP está ligado e quantas chamadas e tarefas do
  assistente estão em andamento. Um clique abre a tela do MCP.
- Com o Larafim fechado ou o MCP desligado, o assistente só vê a lista de projetos salvos.

### Correções

- Editar o `.env` (banco, Mailpit, S3, filas) ficou mais protegido contra trocas de arquivo no meio da
  gravação, e continua funcionando em projetos dentro de pastas com junção (ex.: pasta de projetos
  apontando para outro disco).

## v0.2.0

### Novo projeto Laravel

- **Sempre o Laravel mais novo.** Saem os modelos do Laravel 12: só o Laravel usa o último release e os
  starter kits vêm do branch atual (como o `laravel new` e o Herd). Entra o starter kit **Svelte** e a
  opção **Times** nos kits.
- **Tela nova:** escolha do kit em cartões e, durante a criação, porcentagem e lista de etapas no lugar
  do log rolando. O log continua em **Detalhes**.
- **Menos falhas no Windows:** se o Composer falhar no meio (ex.: *Permission denied* com o antivírus
  segurando um zip), o Larafim tenta de novo de onde parou. Se não der, explica a causa provável.
- **Pest, Laravel Boost e Git** como no `laravel new`: Pest no lugar do PHPUnit (testes convertidos),
  Boost para assistentes de IA e repositório Git com um commit por etapa. As escolhas ficam lembradas.
- Botão **Cancelar** durante a criação.

### Diagnóstico

- Nova seção **Configurações › Diagnóstico**: abre os logs do Larafim (o de hoje ou a pasta), liga o
  **modo de depuração** sem reiniciar e gera um **relatório para suporte** (versões, runtimes e as
  últimas linhas do log, sem a sua pasta nem o seu nome de usuário) para colar numa issue.
- Os logs antigos de antes do nome Larafim (`sentinel.*.log`) são apagados.

## v0.1.5

### Correções

- **Atualizar e reiniciar** não instalava nada: o app fechava a tarefa antes de abrir o instalador e
  continuava na versão antiga. Quem está na v0.1.3 ou v0.1.4 instala esta versão pelo instalador uma
  vez; daqui para frente a atualização pelo app funciona.

## v0.1.4

### Correções

- **Janela branca ao abrir pela bandeja:** com *Iniciar com o Windows* ligado, *Abrir Larafim* no painel
  da bandeja deixava a janela em branco e o app travado. Agora a janela abre normalmente.
- **Desligar todos** desliga também os bancos (MariaDB, PostgreSQL), o Redis e o PHP, deixando o
  servidor parado de fato.

### Outras mudanças

- O seletor de banco do projeto separa o que é só do projeto, o que é compartilhado entre projetos e os
  servidores existentes.

## v0.1.3

### Novidades

- **Atualização pelo próprio app:** *Atualizar e reiniciar* baixa a versão nova, confere a assinatura,
  instala sem a tela de desinstalar a versão anterior e reabre o Larafim. Quem está na v0.1.2 instala
  esta versão pelo instalador uma última vez.

### Correções

- O `php.ini` das versões de PHP instaladas é consertado ao abrir o app quando a pasta de dados mudou
  de lugar (antes as extensões deixavam de carregar).

### Outras mudanças

- Removida do README a política de assinatura de código da SignPath, que não chegou a ser usada.

## v0.1.2

### Novidades

- **Reverb por projeto:** porta própria, credenciais no `.env` (com prévia) e liga e desliga junto
  com o projeto.
- **Filas descobertas no projeto:** o Larafim encontra as filas usadas no código e sobe um worker para
  cada uma.
- **Redis gerenciado:** Redis nativo para Windows, sem WSL, baixado com versão e SHA-256 fixos.
- **Domínios extras (aliases)** por projeto.
- **Novo Laravel** cria projetos no Laravel 13 (PHP 8.3 a 8.5).
- **Pacote para a Microsoft Store (MSIX).** Instalado pela Store, o Larafim é atualizado por ela e não
  consulta o GitHub.

### Correções

- Reverb e workers de fila param quando o projeto é desligado, removido ou falha ao subir.
- Escolher "Não gerenciado" restaura os valores anteriores de `QUEUE_CONNECTION` e `REDIS_*`.
- Domínios extras recusam os nomes reservados (`db`, `mail`, `s3`).
- `php.ini` sem avisos de recursos obsoletos e com `pgsql` ligado por padrão.

## v0.1.1

Versão de manutenção do instalador.

### Correções

- O instalador agora mostra o **ícone do Larafim**, em vez do ícone genérico do NSIS.

### Outras mudanças

- Manifestos para publicar o Larafim no **winget** (`winget install larafim`), em
  [`packaging/winget`](https://github.com/josevictoremiliano/larafim/tree/main/packaging/winget).
- **Política de assinatura de código** no README, preparando a assinatura do instalador pela
  SignPath Foundation. O instalador desta versão ainda não é assinado.

## v0.1.0

O Larafim monta o ambiente de desenvolvimento local para projetos **PHP, Laravel e Node** no
Windows: cada projeto no seu endereço (`http://loja.offline`), cada um com a sua versão de PHP, tudo
ao mesmo tempo.

### Destaques

- **Várias versões de PHP ao mesmo tempo**, baixadas do site oficial com o SHA-256 conferido, com
  aviso de atualização, extensões e `php.ini` por versão, e Composer incluso.
- **Um domínio por projeto** (`.offline`), servido por um gateway próprio em Rust: estáticos direto,
  PHP por FastCGI e projetos Node por proxy com *hot reload*. HTTPS local opcional, com uma CA restrita
  ao domínio local.
- **Serviços sob demanda:** MariaDB (compartilhado ou próprio do projeto), PostgreSQL, bancos que você
  já tem (Laragon, XAMPP…), Mailpit, storage S3 (RustFS) e Adminer.
- **`.env` com segurança:** prévia do que muda, cópia automática e desfazer.
- **Terminal certo:** `php`, `composer`, `node` e `npm` usam a versão do projeto da pasta atual.
- **Ferramentas:** visualizador de logs do Laravel (níveis, filtros e stack trace com o `vendor/`
  recolhido), Xdebug com um clique, workers (fila, agendador, Reverb) e novo projeto Laravel.
- **Bandeja:** painel de atalhos no clique esquerdo; inicia com o Windows, se você quiser.
- **Português e inglês:** o idioma é escolhido no instalador e pode ser trocado depois, sem reiniciar.
- **Leve:** cerca de 10 MB de memória na bandeja.

### Segurança

Downloads só de fontes oficiais e com SHA-256; extração de zip protegida (caminhos para fora da pasta,
links simbólicos, zip bomb); validação do arquivo `hosts`, do `.env` e dos caminhos do servidor local;
CSP estrita na interface. Detalhes em [docs/seguranca.md](https://github.com/josevictoremiliano/larafim/blob/main/docs/seguranca.md).

### Requisitos e limitações

- Windows 10 ou 11 (x64). Só Windows, por enquanto.
- O instalador **ainda não tem assinatura digital**: o SmartScreen pode avisar
  (*Mais informações › Executar assim mesmo*). Confira o download antes, como explicado abaixo.
- Na primeira vez que um projeto fica online, o Windows pede administrador (UAC) para registrar os
  domínios no arquivo `hosts`.
