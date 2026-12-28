//! Teste de ponta a ponta com um app Laravel Go ou Rust de verdade.
//!
//! O app precisa das dependências instaladas, do banco do `.env` rodando e de
//! uma rota `/probe` que devolva o endereço absoluto da página inicial. Rode com:
//! `LARAFIM_TEST_APP=<pasta do app> cargo test -p larafim-server --test e2e_compiled -- --ignored --nocapture`

use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use larafim_server::{DevServers, DevSpec, DevState, Gateway, PoolSettings, Pools, Routes, Site};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}

async fn get(gateway: u16, path: &str) -> String {
    let mut s = tokio::net::TcpStream::connect(("127.0.0.1", gateway)).await.unwrap();
    let req = format!("GET {path} HTTP/1.1\r\nHost: demo.localhost:{gateway}\r\nConnection: close\r\n\r\n");
    s.write_all(req.as_bytes()).await.unwrap();
    let mut out = Vec::new();
    let _ = s.read_to_end(&mut out).await;
    String::from_utf8_lossy(&out).into_owned()
}

fn compiling(response: &str) -> bool {
    response.starts_with("HTTP/1.1 503") && response.contains("Compilando")
}

/// Espera o resultado e devolve quanto demorou.
async fn wait(gateway: u16, what: &str, ok: impl Fn(&str) -> bool) -> Duration {
    let begin = Instant::now();
    loop {
        let last = get(gateway, "/up").await;
        if ok(&last) {
            println!("{what}: {:.1} s", begin.elapsed().as_secs_f32());
            return begin.elapsed();
        }
        assert!(begin.elapsed() < Duration::from_secs(300), "{what}: {last}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// Devolve o arquivo ao original mesmo se o teste falhar no meio.
struct Restore(PathBuf, String);
impl Drop for Restore {
    fn drop(&mut self) {
        let _ = std::fs::write(&self.0, &self.1);
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn compiled_laravel_through_the_gateway() {
    let app = PathBuf::from(std::env::var("LARAFIM_TEST_APP").expect("defina LARAFIM_TEST_APP"));
    let project = larafim_core::projects::detect(&app, app.parent().unwrap()).expect("projeto não reconhecido");
    assert!(project.kind.is_compiled(), "{:?}", project.kind);
    let go = project.kind.toolchain() == Some("go");
    let source = app.join(if go { "main.go" } else { "src/lib.rs" });

    let (port, gw_port) = (free_port(), free_port());
    let servers = DevServers::new(|_| {});
    servers
        .start(DevSpec {
            key: "app".into(),
            cwd: app.clone(),
            command: project.node_command.clone().unwrap(),
            node_dir: Path::new(".").into(),
            env: vec![
                ("APP_URL".into(), format!("http://demo.localhost:{gw_port}")),
                ("PORT".into(), port.to_string()),
                ("SERVER_HOST".into(), "127.0.0.1".into()),
                ("SERVER_PORT".into(), port.to_string()),
            ],
            fixed_port: Some(port),
        })
        .unwrap();

    let routes = Arc::new(RwLock::new(Routes::default()));
    routes.write().unwrap().sites.insert(
        "demo.localhost".into(),
        Site {
            name: "demo".into(),
            docroot: app.clone(),
            php: None,
            php_missing: false,
            online: true,
            proxy: servers.port_cell("app"),
            compiled: true,
            ws: None,
        },
    );
    let gw = Gateway::start(gw_port, routes, Pools::new(PoolSettings::default())).await.unwrap();

    assert!(compiling(&get(gw_port, "/up").await), "a página de espera vem antes do app");
    assert_eq!(servers.status("app").unwrap().state, DevState::Starting);
    let begin = Instant::now();
    while !get(gw_port, "/up").await.starts_with("HTTP/1.1 200") {
        let s = servers.status("app").unwrap();
        assert!(s.state != DevState::Exited, "o comando saiu:\n{}", servers.logs("app").join("\n"));
        assert!(begin.elapsed() < Duration::from_secs(300), "{}", servers.logs("app").join("\n"));
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    println!("primeira subida: {:.1} s", begin.elapsed().as_secs_f32());
    tokio::time::sleep(Duration::from_secs(1)).await;
    let s = servers.status("app").unwrap();
    assert_eq!((s.state, s.port), (DevState::Running, Some(port)));

    // O domínio abre o app (não o Vite) e os links saem com domínio e porta certos.
    let probe = get(gw_port, "/probe").await;
    let url = format!("http://demo.localhost:{gw_port}");
    // Sem banco, a página de erro do Laravel também mostra o endereço: não vale.
    assert!(probe.starts_with("HTTP/1.1 2"), "{}", probe.chars().take(600).collect::<String>());
    assert!(probe.replace("\\/", "/").contains(&url), "{probe}");

    let original = std::fs::read_to_string(&source).unwrap();
    let restore = Restore(source.clone(), original.clone());
    let up = |r: &str| r.starts_with("HTTP/1.1 200");

    std::fs::write(&source, format!("{original}\n// teste do Larafim\n")).unwrap();
    wait(gw_port, "salvou: página de espera", compiling).await;
    wait(gw_port, "salvou: app de volta", up).await;

    // Erro de compilação: no Rust a página de espera fica até corrigir; no Go o
    // `air` volta a rodar a versão anterior.
    std::fs::write(&source, format!("{original}\nisto nao compila\n")).unwrap();
    tokio::time::sleep(Duration::from_secs(10)).await;
    let last = get(gw_port, "/up").await;
    assert!(if go { up(&last) } else { compiling(&last) }, "com erro: {last}");
    assert_ne!(servers.status("app").unwrap().state, DevState::Exited);
    drop(restore);
    tokio::time::sleep(Duration::from_secs(1)).await;
    wait(gw_port, "corrigiu: app de volta", up).await;

    // Parar encerra a árvore inteira: a porta fica livre.
    servers.stop("app");
    tokio::time::sleep(Duration::from_secs(1)).await;
    std::net::TcpListener::bind(("127.0.0.1", port)).expect("porta ainda ocupada");
    gw.stop();
}
