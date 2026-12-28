# Ferramentas

## Visualizador de logs

Abre pelo botão de logs no painel do projeto ou pela bandeja (*Visualizador de logs*). Mostra os
arquivos `.log` de `storage\logs` (Laravel) ou `logs` do projeto, ao vivo.

- O `laravel.log` é separado em **entradas**, com nível (Error, Warning, Info, Debug), hora e
  mensagem. A mais nova fica no topo.
- **Filtros** por nível com contagem, **busca** no texto e **Agrupar** mensagens iguais (×N).
- Na entrada selecionada aparecem a exceção, o arquivo e a linha (relativos ao projeto), o
  **stack trace** com os trechos de `vendor/` recolhidos e o contexto em JSON.
- **Copiar** a entrada original ou **Markdown** pronto para uma issue.
- Setas ↑/↓ navegam pelas entradas; **Ao vivo** pausa e continua.

Logs de outros formatos aparecem uma linha por entrada.

## Xdebug

Em *Configurações › PHP*, por versão: **ligar Xdebug** baixa a DLL certa de
[xdebug.org](https://xdebug.org/download) (versão do PHP, NTS, x64, conferida pelo SHA-256 da página)
e ajusta o `php.ini` no modo `debug` com `start_with_request=trigger`. O Xdebug só entra em ação
quando o navegador ou a IDE pedem, para não deixar tudo lento. O Larafim mostra o `launch.json`
pronto para o VS Code.

## Workers do Laravel

No painel de projetos Laravel: **fila** (`queue:work`), **agendador** (`schedule:work`) e **Reverb**
(`reverb:start`). Rodam como processos gerenciados, com log ao vivo, reinício e
volta automática quando o Larafim abre. Projetos [Laravel Go e Rust](laravel-go-e-rust.md#agendador-e-reverb)
têm só o agendador e o Reverb: a fila já roda com o servidor.

### Reverb

Ligar o **Reverb** configura tudo de uma vez:

1. escolhe uma porta só do projeto, a partir da 8080 (8080–8179), pulando as dos outros projetos
   (mesmo desligados), as dos serviços do Larafim e as que outro programa estiver usando;
2. mostra o que vai mudar no `.env` e pede confirmação (cópia em `.env.larafim.bak`, como nos
   bancos);
3. grava `BROADCAST_CONNECTION=reverb` e as credenciais que faltarem (`REVERB_APP_ID`, `_KEY`,
   `_SECRET`; as que já existem ficam). O Laravel publica direto no Reverb
   (`REVERB_HOST=127.0.0.1`, `REVERB_PORT=<porta>`, `REVERB_SCHEME=http`). O navegador conecta pelo
   domínio do projeto (`VITE_REVERB_HOST=<projeto>.<domínio>`, porta e esquema do servidor local,
   `https`/443 se o HTTPS estiver ligado) e o Larafim repassa o WebSocket de `/app/...` para o Reverb.
   Assim funciona também em páginas `https://`, onde o navegador bloquearia `ws://127.0.0.1`.
   Chaves repetidas no `.env` são todas atualizadas (vale a última, como no Laravel e no Vite);
4. liga o banco do projeto, se preciso (o `reverb:start` lê o cache), e inicia na hora
   (`reverb:start --host=127.0.0.1 --port=<porta>`). O Larafim aguarda o servidor responder antes de
   marcar o Reverb como ligado. Com o projeto offline, o teste é feito e o Reverb é desligado em
   seguida: ele roda junto com o projeto e para quando o projeto é desligado ou removido.

Se o cache do Laravel usa o banco, o Reverb precisa da tabela de cache para iniciar. Confira as
migrations pendentes com `php artisan migrate:status` e aplique as necessárias no banco de
desenvolvimento. Se a página falhar ao carregar a sessão após uma atualização do PHP, selecione no
painel do projeto uma versão de PHP compatível com o Laravel instalado. A seleção vale também para o Reverb.
   Depois, liga e desliga junto com o projeto.

A porta fica guardada no projeto. Se outro programa ocupar a porta, desligue e ligue o Reverb: o
Larafim escolhe outra e atualiza o `.env`. Faça o mesmo se trocar o domínio ou ligar/desligar o
HTTPS. Se o servidor do Vite estiver rodando, ele recarrega
sozinho com o `.env` novo.

Se o projeto ainda não tem o Reverb, a linha mostra **não instalado**. Ao ligar, o Larafim pergunta se
deve instalar e, se você confirmar, roda `php artisan install:broadcasting --reverb --without-node`
com o PHP e o Composer dele (altera `composer.json`, `composer.lock`, rotas e `.env`). Depois segue
para a escolha da porta. Nada é instalado sem a sua confirmação.

### Filas

O Laravel não tem uma lista de filas: o nome é só um texto em `onQueue('...')`. Ao ligar a **Fila**
pela primeira vez, o Larafim junta a fila padrão da conexão, as filas dos supervisores do Horizon
(`config/horizon.php`), os valores de `config('queue.names')` e os `onQueue('nome')` escritos no código
em `app/`. O worker roda `queue:work --queue=<lista>`, em ordem de prioridade.

No ícone de engrenagem da linha **Fila** dá para editar a lista ou **Detectar de novo**. Filas cujo
nome é montado em tempo de execução precisam ser acrescentadas à mão.

O Horizon não roda no Windows (precisa das extensões `pcntl` e `posix`). Com a fila no Redis do
Larafim, o worker usa `queue:work redis --queue=<lista>`, que processa as mesmas filas.

## Novo projeto Laravel

**Novo Laravel** (na janela principal ou na bandeja) cria um projeto em **PHP**, **Go** ou **Rust**. O
que muda em Go e Rust está em [Laravel Go e Rust](laravel-go-e-rust.md#criar-um-projeto); o resto desta
seção vale para o PHP.

O projeto é criado com `composer create-project`, **sempre com a versão mais nova do Laravel**: nome,
starter kit, pasta, versão do PHP, banco e, nos kits, a opção **Times**. No fim, o projeto já entra na
lista com o `.env` configurado. Com o MariaDB, o Larafim também cria o banco e roda as migrations. Se isso
falhar, o projeto continua criado, com um aviso.

| Starter kit | Pacote | Front |
|---|---|---|
| **Só o Laravel** | `laravel/laravel` (último release) | Blade e Tailwind |
| **React**, **Vue**, **Svelte** | `laravel/<kit>-starter-kit`, branch `main` (com Times: branch `teams`) | Inertia e TypeScript |
| **Livewire** | `laravel/livewire-starter-kit`, branch `main` (com Times: branch `teams`) | Livewire e Flux |

Os starter kits vêm do branch `main`, que acompanha o Laravel atual: é o mesmo que o instalador
oficial (`laravel new --react`) usa. Os releases publicados dos kits (`v1.0.x`) ainda são do Laravel 12,
por isso não são usados. O Laravel mais novo precisa do PHP 8.3 a 8.5; o PHP mais novo instalado vem
selecionado. Os kits também rodam `npm install` e `npm run build` (precisam do Node.js do Larafim).

O nome e o starter kit ficam sempre à vista; pasta, PHP, banco e as opções abaixo ficam em
**Opções**, com um resumo do que está escolhido ao lado ("PHP 8.5 · SQLite · Pest · Boost").

Opções extras, as mesmas do instalador oficial (`laravel new`) e na mesma ordem, depois da criação:

| Opção | Padrão | O que faz |
|---|---|---|
| **Testes: Pest** | ligado | Troca o PHPUnit pelo Pest e converte os testes (`pest --drift`); nos kits, o CI (`tests.yml`) passa a rodar o Pest. Com **PHPUnit**, fica como o Laravel vem. |
| **Laravel Boost** | ligado | `composer require laravel/boost` e `boost:install`: diretrizes e servidor MCP para assistentes de IA. Acrescenta `boost:update` ao `post-update-cmd`. |
| **Repositório Git** | desligado | `git init` e um commit para cada etapa (no branch padrão do seu Git, ou `main`). Precisa do Git instalado e de nome e e-mail configurados (`git config --global user.name` / `user.email`); o Larafim confere antes de começar. A cópia `.env.larafim.bak` fica fora do Git, em `.git\info\exclude`. |

O Larafim lembra essas escolhas (e o starter kit) para a próxima vez. Se uma etapa extra falhar, o
projeto continua criado e cadastrado, com um aviso e o log aberto em **Detalhes**.

Durante a criação, a janela mostra a etapa atual, a porcentagem e a lista de etapas (baixar o Laravel,
pacotes do PHP, configurar, pacotes do front-end, compilar, Git, Pest, Boost, adicionar ao Larafim). A saída completa
fica em **Detalhes**, que abre sozinho se algo der errado. **Cancelar** interrompe a criação.

Se a instalação falhar no meio (o caso mais comum no Windows é o antivírus segurar um arquivo baixado:
*Permission denied*), o Larafim tenta de novo **uma vez**, de onde parou, com menos downloads ao mesmo
tempo. Se falhar de novo, ele mostra uma dica: pastas dentro de *Documentos* costumam ser protegidas
pelo *Acesso controlado a pastas* do Windows; prefira uma pasta fora dela. A pasta incompleta fica no
disco: apague-a antes de tentar de novo.

O nome só aceita letras, números, `-` e `_`, e não começa com `-`.

## Novo projeto Node

**Novo Node** (na janela principal ou na bandeja) cria um projeto Node com o **gerador oficial de cada
framework, sempre na versão mais nova** (`@latest`), instala as dependências e cadastra o projeto com o
**servidor do Node já ligado** (o script `dev` do projeto).

Primeiro escolha o tipo, **Front-end** ou **Back-end**, e depois o framework:

| Tipo | Framework | Como é criado |
|---|---|---|
| Front-end | **React**, **Vue**, **Svelte**, **Vanilla** | `create-vite` (modelo `react`, `vue`…; `-ts` com TypeScript) |
| Front-end | **Next.js** | `create-next-app` (App Router, Tailwind, ESLint, pasta `src`) |
| Front-end | **SvelteKit** | `sv create` (modelo `minimal`, sem add-ons) |
| Front-end | **Astro** | `create-astro` (modelo `minimal`; sempre TypeScript; Node 22 ou mais novo) |
| Back-end | **Express**, **Fastify** | modelo mínimo do próprio Larafim (`src/index`, lê a porta de `PORT`) + `add` do pacote; com TypeScript, `tsx` e `typescript` |
| Back-end | **Hono** | `create-hono` (modelo `nodejs`, sempre TypeScript); o Larafim troca a porta fixa `3000` por `PORT`, para dois projetos não brigarem pela porta |
| Back-end | **NestJS** | `nest new` (sem Git nem perguntas); o servidor roda o `start:dev`, com watch |

Em **Opções**: **Linguagem** (TypeScript ou JavaScript, quando o framework deixa escolher),
**Gerenciador de pacotes** (npm, pelo Node do Larafim, ou pnpm, yarn e bun, se estiverem no PATH),
**Pasta** e **Repositório Git** (`git init` e um commit inicial; mesmas exigências do Novo Laravel). O
Larafim lembra essas escolhas.

Todos os geradores rodam sem perguntas (`npx --yes` e as opções não interativas de cada um). A janela
mostra as etapas (gerar, instalar as dependências, Git, adicionar ao Larafim), e a saída completa fica
em **Detalhes**. Se o Git falhar, o projeto continua criado e cadastrado, com um aviso. Se o gerador
ou a instalação falharem, a pasta incompleta fica no disco: apague-a antes de tentar de novo.

O nome aceita letras minúsculas, números, `-` e `_`, começando com letra ou número (vira o nome do
pacote npm).

## Painel da bandeja

O **clique esquerdo** no ícone do Larafim, perto do relógio, abre um painel com:

- **Abrir Larafim**, **Novo projeto Laravel** e **Novo projeto Node**;
- **E-mail** (Mailpit), **Visualizador de logs** e **Serviços**;
- os **projetos online** (clique abre no navegador) e **Desligar todos**;
- o **PHP do terminal**: a versão usada fora dos projetos (automática ou uma fixa);
- **Configurações** e **Sair**.

O painel some ao clicar fora ou com Esc. O **clique direito** abre o menu clássico, com as mesmas
ações principais.

## Iniciar com o Windows

*Configurações › Geral*: com essa opção, o Larafim abre direto na bandeja ao entrar no Windows. Ele
usa a entrada do usuário em `HKCU\...\Run`, sem administrador.
