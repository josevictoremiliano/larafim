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

## O que ainda não é gerenciado

- **Banco, Redis, e-mail e storage:** a seção **Serviços** não aparece. Configure `DATABASE_URL` e
  `REDIS_URL` no `.env` e deixe os serviços rodando. Sem o banco, o projeto liga, mas as páginas que usam
  sessão mostram o erro de conexão do Laravel.
- **Workers:** a fila já sobe com o script `dev`. O agendador e o Reverb, por enquanto, só pelo terminal.
- **Migrações:** rode pelo terminal (`go run . migrate` ou `cargo run -- migrate`).
- **HTTPS:** o projeto abre em `https://`, mas gera links com `http://`, porque só confia no aviso de
  HTTPS de proxies autorizados no código dele. Para corrigir, autorize `127.0.0.1` no middleware do
  projeto: `m.TrustedProxies = []string{"127.0.0.1"}` no Go, `middleware.trust_proxies(["127.0.0.1"])` no
  Rust.

## Espaço em disco

Cada projeto Rust guarda a própria compilação na pasta `target`, que passa fácil de 1 GB. `cargo clean`
libera o espaço, e a compilação seguinte volta a ser completa.
