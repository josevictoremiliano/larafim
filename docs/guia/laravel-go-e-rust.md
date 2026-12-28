# Laravel Go e Rust

O Larafim reconhece projetos do Laravel para Go e do Laravel para Rust e os abre no domínio local, como
os outros. As duas versões do Laravel ainda estão em beta.

## O que precisa estar instalado

O Larafim ainda não instala essas ferramentas nem cria esses projetos. Antes de ligar, tenha no PATH:

- **Laravel Go:** o Go pedido no `go.mod`;
- **Laravel Rust:** o Rust pedido no `Cargo.toml` (no Windows, com as ferramentas C++ da Microsoft).

Se faltar, o Larafim avisa ao ligar o projeto. Depois de instalar, feche o Larafim pela bandeja e abra
de novo, para ele enxergar o PATH novo. O Node vem do próprio Larafim, como nos outros projetos.

## Ligar o projeto

O interruptor **Online** roda o script `dev` do `package.json` (servidor, fila e Vite). Sem
`package.json`, roda `go run .` ou `cargo run`, que não recompilam ao salvar. O comando pode ser trocado
em *Ambiente › Comando*.

O Larafim escolhe uma porta livre e a passa em `SERVER_PORT`, com `SERVER_HOST=127.0.0.1` e `APP_URL` com
o endereço do projeto. Essas variáveis valem mais que as do `.env`, que não é alterado.

## Compilando…

Enquanto o programa não responde, o navegador mostra a página **Compilando…**, que recarrega sozinha. Ela
aparece na primeira vez, que no Rust pode levar alguns minutos, e por alguns segundos depois de salvar
uma mudança.

Se o código tiver um erro de compilação:

- no **Rust**, a página fica até o erro ser corrigido;
- no **Go**, o projeto volta a rodar a versão anterior.

Nos dois casos, o erro aparece na saída do comando, no painel do projeto.

## Banco de dados

Em **Serviços › Banco de dados** valem as mesmas opções dos projetos PHP. O Larafim cria o banco e grava
o endereço completo em `DATABASE_URL`, com prévia (a senha aparece escondida), cópia e **desfazer**. Se o
projeto estiver online, ele reinicia para usar o banco novo.

O driver do banco precisa fazer parte do projeto, e os projetos novos trazem só o do PostgreSQL. Se
faltar, a prévia avisa. O Larafim não muda o código:

- **Go:** importe `go.laravel.com/db/mysql` (serve também para MariaDB) ou `go.laravel.com/db/sqlite` em
  `bootstrap/app.go`, acrescente `mysql.Driver` ou `sqlite.Driver` em `Drivers` e rode `go mod tidy`;
- **Rust:** acrescente `database-mysql` ou `database-sqlite` às *features* do `laravel-rust` no
  `Cargo.toml`.

O arquivo do SQLite fica em `storage/app` (no Go, em `storage/app/private`), fora do Git. Se o
`DATABASE_URL` já apontar para um arquivo SQLite, ele continua valendo.

## Redis

**Redis do Larafim (filas)** grava `QUEUE_CONNECTION=redis`, `REDIS_URL` e `REDIS_DB`. Não precisa de
pacote extra. A fila desses projetos não leva o nome do projeto, então cada um ganha um banco do Redis só
dele (de 2 a 15); sem isso, um projeto pegaria os jobs do outro. O número fica reservado para o projeto
até ele sair do Larafim, o que dá para 14 projetos.

## Migrações e outros comandos

As **Ações rápidas** têm **Migrar**, **Migrar com seed**, **Limpar cache** e um campo para outros comandos
(`route:list`, `make:migration`…). O Larafim liga o banco, compila o projeto e roda o comando. No Rust, a
primeira vez pode levar alguns minutos.

## Agendador e Reverb

A fila já sobe com o `npm run dev`. Em **Workers** ficam o **agendador** e o **Reverb**, que ligam e
desligam com o projeto. O Reverb funciona como no [Laravel PHP](ferramentas.md#reverb): porta própria,
prévia do `.env` e WebSocket pelo domínio do projeto. No Rust ele é opcional: acrescente `reverb` às
*features* do `laravel-rust` no `Cargo.toml`.

Eles rodam de uma cópia do programa, para não impedir o projeto de recompilar. Por isso não acompanham as
mudanças no código: desligue e ligue o worker para usar a versão nova.

## O que ainda não é gerenciado

- **E-mail:** o Laravel Go e o Rust não enviam por SMTP, então o Mailpit não funciona com eles.
- **Storage S3:** configure as variáveis `AWS_*` à mão.
- **HTTPS:** o projeto abre em `https://`, mas gera links com `http://`, porque só confia no aviso de
  HTTPS de proxies autorizados no código dele. Para corrigir, autorize `127.0.0.1` no middleware do
  projeto: `m.TrustedProxies = []string{"127.0.0.1"}` no Go, `middleware.trust_proxies(["127.0.0.1"])` no
  Rust.

## Espaço em disco

Cada projeto Rust guarda a própria compilação na pasta `target`, que passa fácil de 1 GB. `cargo clean`
libera o espaço, e a compilação seguinte volta a ser completa.

As cópias usadas pelo agendador, pelo Reverb e pelos comandos ficam em `data\compilados`, na pasta de
dados do Larafim, e saem quando o projeto é removido dele.
