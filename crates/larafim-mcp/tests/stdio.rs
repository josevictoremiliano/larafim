//! Ponta a ponta: roda o executável de verdade por stdio, com uma pasta de
//! dados temporária (`LARAFIM_HOME`), e faz o handshake, a descoberta e a
//! listagem como um cliente MCP faria.

use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

use serde_json::{Value, json};

struct Client {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
}

impl Client {
    fn start(home: &Path) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_larafim-mcp"))
            .env("LARAFIM_HOME", home)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("executável do MCP");
        let stdin = child.stdin.take().unwrap();
        let stdout = BufReader::new(child.stdout.take().unwrap());
        Self { child, stdin, stdout }
    }

    fn send(&mut self, msg: Value) {
        writeln!(self.stdin, "{msg}").unwrap();
        self.stdin.flush().unwrap();
    }

    /// Lê até a resposta do `id`. Toda linha do stdout tem de ser JSON-RPC.
    fn response(&mut self, id: u64) -> Value {
        loop {
            let mut line = String::new();
            assert!(self.stdout.read_line(&mut line).unwrap() > 0, "o servidor fechou o stdout");
            let msg: Value = serde_json::from_str(&line).unwrap_or_else(|_| panic!("stdout fora do protocolo: {line}"));
            assert_eq!(msg["jsonrpc"], "2.0", "{line}");
            if msg["id"] == json!(id) {
                return msg;
            }
        }
    }

    fn handshake(&mut self) -> Value {
        self.send(json!({
            "jsonrpc": "2.0", "id": 1, "method": "initialize",
            "params": {
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": { "name": "teste", "version": "0" }
            }
        }));
        let init = self.response(1);
        self.send(json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }));
        init
    }

    fn call(&mut self, id: u64, name: &str) -> Value {
        self.call_with(id, name, Some(json!({})))
    }

    /// `arguments: None` omite o campo, como clientes que não mandam nada.
    fn call_with(&mut self, id: u64, name: &str, arguments: Option<Value>) -> Value {
        let mut params = json!({ "name": name });
        if let Some(a) = arguments {
            params["arguments"] = a;
        }
        self.send(json!({ "jsonrpc": "2.0", "id": id, "method": "tools/call", "params": params }));
        self.response(id)
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn laravel(dir: &Path) {
    std::fs::create_dir_all(dir.join("public")).unwrap();
    std::fs::write(dir.join("artisan"), "").unwrap();
    std::fs::write(dir.join("composer.json"), r#"{"require":{"php":"^8.3"}}"#).unwrap();
}

fn toml_path(p: &Path) -> String {
    // Aspas literais do TOML: barras invertidas do Windows sem escape.
    format!("'{}'", p.display())
}

#[test]
fn handshake_discovery_and_projects_list() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("Larafim");
    let www = tmp.path().join("www");
    laravel(&www.join("loja"));
    laravel(&www.join("blog"));
    laravel(&www.join("velho"));
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(home.join("config.toml"), format!("language = \"en\"\nroots = [{}]\n", toml_path(&www))).unwrap();
    std::fs::write(
        home.join("projects.toml"),
        format!(
            "ignored = [{}]\n\n[[project]]\npath = {}\ndomain = \"loja\"\ndocroot = \"public\"\n",
            toml_path(&www.join("velho")),
            toml_path(&www.join("loja"))
        ),
    )
    .unwrap();
    let before = std::fs::read_dir(&home).unwrap().count();

    let mut client = Client::start(&home);
    let init = client.handshake();
    assert_eq!(init["result"]["serverInfo"]["name"], "larafim", "{init}");
    assert!(init["result"]["capabilities"]["tools"].is_object(), "{init}");

    client.send(json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }));
    let tools = client.response(2);
    let list = tools["result"]["tools"].as_array().unwrap();
    assert_eq!(list.len(), 1, "só leituras no primeiro recorte: {tools}");
    assert_eq!(list[0]["name"], "projects_list");
    assert_eq!(list[0]["annotations"]["title"], "List projects");
    assert_eq!(list[0]["annotations"]["readOnlyHint"], true);
    // Schema fechado: sem propriedades e sem campos extras.
    let schema = &list[0]["inputSchema"];
    assert_eq!(schema["type"], "object", "{schema}");
    assert_eq!(schema["additionalProperties"], false, "{schema}");
    assert!(schema["properties"].as_object().is_none_or(|p| p.is_empty()), "{schema}");

    let res = client.call(3, "projects_list");
    let result = &res["result"];
    assert_eq!(result["isError"], false, "{res}");
    let data = &result["structuredContent"];
    assert_eq!(data["source"], "disk");
    let projects = data["projects"].as_array().unwrap();
    let status = |name: &str| projects.iter().find(|p| p["name"] == name).map(|p| p["status"].clone());
    assert_eq!(status("loja"), Some(json!("imported")));
    assert_eq!(status("blog"), Some(json!("new")));
    assert_eq!(status("velho"), None, "ignorado não aparece");
    assert_eq!(data["ignored"].as_array().unwrap().len(), 1);

    // Sem `arguments`: mesma resposta que com `{}`.
    let bare = client.call_with(4, "projects_list", None);
    assert_eq!(bare["result"]["isError"], false, "{bare}");
    assert_eq!(bare["result"]["structuredContent"], *data);

    // Ler não grava nem cria nada na pasta de dados.
    assert_eq!(std::fs::read_dir(&home).unwrap().count(), before);
}

#[test]
fn unreadable_projects_file_is_a_stable_error() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("Larafim");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(home.join("projects.toml"), "[[project]]\npath = \n").unwrap();

    let mut client = Client::start(&home);
    client.handshake();
    let res = client.call(2, "projects_list");
    assert_eq!(res["result"]["isError"], true, "{res}");
    assert_eq!(res["result"]["structuredContent"]["code"], "config_unreadable");
}

#[test]
fn missing_data_dir_lists_nothing_and_creates_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("nao-existe");

    let mut client = Client::start(&home);
    client.handshake();
    let res = client.call(2, "projects_list");
    assert_eq!(res["result"]["isError"], false, "{res}");
    assert!(res["result"]["structuredContent"]["projects"].as_array().unwrap().is_empty());
    assert!(!home.exists(), "o MCP não cria a pasta de dados");
}

#[test]
fn extra_arguments_are_refused_before_reading() {
    // projects.toml ilegível: se a ferramenta chegasse a ler, a resposta seria
    // `config_unreadable`. O esperado é a recusa dos argumentos antes disso.
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("Larafim");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(home.join("projects.toml"), "[[project]]\npath = \n").unwrap();

    let mut client = Client::start(&home);
    client.handshake();
    for (id, args) in [(2, json!({ "extra": "inesperado" })), (3, json!({ "../x": null })), (4, json!({ "": 1 }))] {
        let res = client.call_with(id, "projects_list", Some(args));
        // Recusa no contrato do servidor, sem depender do texto do SDK.
        let result = &res["result"];
        assert_eq!(result["isError"], true, "{res}");
        assert_eq!(result["structuredContent"]["code"], "invalid_input", "não pode ter lido os dados: {res}");
        assert!(result["structuredContent"]["message"].is_string(), "{res}");
    }
    // O mesmo servidor continua atendendo e só então lê (e acusa o arquivo).
    let ok = client.call(5, "projects_list");
    assert_eq!(ok["result"]["structuredContent"]["code"], "config_unreadable", "{ok}");
}

#[test]
fn unknown_tool_is_refused() {
    let tmp = tempfile::tempdir().unwrap();
    let mut client = Client::start(tmp.path());
    client.handshake();
    let res = client.call(2, "project_set_online");
    // Falha de protocolo continua como erro JSON-RPC do SDK, não como resultado.
    assert!(res["result"].is_null(), "{res}");
    assert!(res["error"]["code"].is_i64(), "{res}");
}
