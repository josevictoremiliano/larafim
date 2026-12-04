use std::{
    ffi::c_void,
    future::Future,
    io::{self, ErrorKind},
    os::windows::{
        ffi::OsStrExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::Path,
    ptr::null_mut,
    sync::Arc,
    time::Duration,
};

use serde::{Serialize, de::DeserializeOwned};
use serde_json::Value;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::windows::named_pipe::{ClientOptions, NamedPipeServer, ServerOptions},
    sync::Semaphore,
    time::timeout,
};
use windows_sys::Win32::{
    Foundation::{ERROR_PIPE_BUSY, HANDLE, LocalFree},
    Security::{
        Authorization::{
            ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
        },
        GetTokenInformation, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER, TokenUser,
    },
    System::{
        Pipes::GetNamedPipeServerProcessId,
        Threading::{GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION},
    },
};

use super::Request;
use crate::{ToolError, ToolResult};

const MAX_REQUEST: usize = 128 * 1024;
const MAX_RESPONSE: usize = 16 * 1024 * 1024;
const READ_TIMEOUT: Duration = Duration::from_secs(5);
const CALL_TIMEOUT: Duration = Duration::from_secs(60);

struct LocalAllocation(*mut c_void);

impl Drop for LocalAllocation {
    fn drop(&mut self) {
        unsafe { LocalFree(self.0) };
    }
}

fn user_sid(process: HANDLE) -> io::Result<String> {
    let mut token = null_mut();
    if unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) } == 0 {
        return Err(io::Error::last_os_error());
    }
    // A partir daqui o handle aberto está sob RAII.
    let token = unsafe { OwnedHandle::from_raw_handle(token) };
    let mut size = 0;
    unsafe { GetTokenInformation(token.as_raw_handle(), TokenUser, null_mut(), 0, &mut size) };
    if size < std::mem::size_of::<TOKEN_USER>() as u32 {
        return Err(io::Error::last_os_error());
    }
    // TOKEN_USER contém ponteiros e precisa de alinhamento de palavra.
    let mut data = vec![0usize; (size as usize).div_ceil(std::mem::size_of::<usize>())];
    if unsafe { GetTokenInformation(token.as_raw_handle(), TokenUser, data.as_mut_ptr().cast(), size, &mut size) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let sid = unsafe { (*data.as_ptr().cast::<TOKEN_USER>()).User.Sid };
    let mut encoded = null_mut();
    if unsafe { ConvertSidToStringSidW(sid, &mut encoded) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let allocation = LocalAllocation(encoded.cast());
    let length = (0..).take_while(|&index| unsafe { *encoded.add(index) } != 0).count();
    let encoded = unsafe { std::slice::from_raw_parts(encoded, length) };
    let sid = String::from_utf16(encoded).map_err(io::Error::other)?;
    drop(allocation);
    Ok(sid)
}

fn pipe_name(root: &Path, sid: &str) -> io::Result<String> {
    // Separar instalações e ambientes de desenvolvimento sem publicar o caminho.
    // FNV-1a, e não o `DefaultHasher`: o app e o `larafim-mcp.exe` precisam
    // chegar ao mesmo nome, e o algoritmo do `DefaultHasher` pode mudar entre
    // versões do Rust.
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for unit in std::fs::canonicalize(root)?.as_os_str().encode_wide() {
        for byte in unit.to_le_bytes() {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    Ok(format!(r"\\.\pipe\larafim-mcp-v1-{sid}-{hash:016x}"))
}

fn listener(name: &str, sid: &str, first: bool) -> io::Result<NamedPipeServer> {
    let sddl: Vec<u16> = format!("D:P(A;;GA;;;{sid})").encode_utf16().chain([0]).collect();
    let mut descriptor = null_mut();
    if unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(sddl.as_ptr(), SDDL_REVISION_1, &mut descriptor, null_mut())
    } == 0 {
        return Err(io::Error::last_os_error());
    }
    let descriptor = LocalAllocation(descriptor);
    let mut attributes = SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor.0,
        bInheritHandle: 0,
    };
    // O Windows copia a ACL na criação. O descritor vive até a chamada retornar.
    unsafe {
        ServerOptions::new()
            .first_pipe_instance(first)
            .reject_remote_clients(true)
            .create_with_security_attributes_raw(name, (&mut attributes as *mut SECURITY_ATTRIBUTES).cast())
    }
}

fn check_server(pipe: HANDLE, sid: &str) -> io::Result<()> {
    let mut pid = 0;
    if unsafe { GetNamedPipeServerProcessId(pipe, &mut pid) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if process.is_null() {
        return Err(io::Error::last_os_error());
    }
    let process = unsafe { OwnedHandle::from_raw_handle(process) };
    if user_sid(process.as_raw_handle())? != sid {
        return Err(io::Error::new(ErrorKind::PermissionDenied, "o servidor MCP pertence a outro usuário"));
    }
    Ok(())
}

fn at(step: &'static str) -> impl FnOnce(io::Error) -> io::Error {
    move |error| io::Error::new(error.kind(), format!("{step}: {error}"))
}

async fn read_frame<T: DeserializeOwned>(reader: &mut (impl AsyncReadExt + Unpin), limit: usize) -> io::Result<T> {
    let size = reader.read_u32_le().await? as usize;
    if size == 0 || size > limit {
        return Err(io::Error::new(ErrorKind::InvalidData, "tamanho inválido de mensagem MCP"));
    }
    let mut bytes = vec![0; size];
    reader.read_exact(&mut bytes).await?;
    serde_json::from_slice(&bytes).map_err(io::Error::other)
}

async fn write_frame(
    writer: &mut (impl AsyncWriteExt + Unpin),
    value: &impl Serialize,
    limit: usize,
) -> io::Result<()> {
    let bytes = serde_json::to_vec(value).map_err(io::Error::other)?;
    if bytes.len() > limit {
        return Err(io::Error::new(ErrorKind::InvalidData, "mensagem MCP excede o limite"));
    }
    writer.write_u32_le(bytes.len() as u32).await?;
    writer.write_all(&bytes).await
}

pub async fn call(root: &Path, request: &Request) -> io::Result<Option<ToolResult>> {
    let sid = user_sid(unsafe { GetCurrentProcess() }).map_err(at("identidade do cliente"))?;
    let name = match pipe_name(root, &sid) {
        Ok(name) => name,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let mut attempts = 0;
    let mut pipe = loop {
        match ClientOptions::new().open(&name) {
            Ok(pipe) => break pipe,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
            Err(error) if error.raw_os_error() == Some(ERROR_PIPE_BUSY as i32) && attempts < 10 => {
                attempts += 1;
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            Err(error) => return Err(at("abertura do canal")(error)),
        }
    };
    check_server(pipe.as_raw_handle(), &sid).map_err(at("identidade do servidor"))?;
    timeout(READ_TIMEOUT, write_frame(&mut pipe, request, MAX_REQUEST)).await??;
    let response = timeout(CALL_TIMEOUT, read_frame(&mut pipe, MAX_RESPONSE)).await??;
    Ok(Some(response))
}

pub async fn serve<F, Fut>(root: &Path, handler: F) -> io::Result<()>
where
    F: Fn(Request) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = ToolResult> + Send + 'static,
{
    let sid = user_sid(unsafe { GetCurrentProcess() })?;
    let name = pipe_name(root, &sid)?;
    let mut next = listener(&name, &sid, true).map_err(at("criação do canal"))?;
    let slots = Arc::new(Semaphore::new(8));
    let handler = Arc::new(handler);
    loop {
        let permit = Arc::clone(&slots).acquire_owned().await.map_err(io::Error::other)?;
        // Um cliente que desiste antes do aceite (ERROR_NO_DATA) não pode
        // derrubar o canal: descarta a instância e espera o próximo.
        let accepted = next.connect().await;
        // Sem a próxima instância, a conexão aceita ficaria sem resposta e o
        // laço voltaria a "aceitar" a mesma instância: insiste até recriar.
        let fresh = loop {
            match listener(&name, &sid, false) {
                Ok(fresh) => break fresh,
                Err(error) => {
                    tracing::warn!("não foi possível recriar o canal do MCP: {error}");
                    tokio::time::sleep(Duration::from_millis(200)).await;
                }
            }
        };
        let mut pipe = std::mem::replace(&mut next, fresh);
        if let Err(error) = accepted {
            tracing::debug!("conexão MCP descartada: {error}");
            continue;
        }
        let handler = Arc::clone(&handler);
        tokio::spawn(async move {
            let _permit = permit;
            let request = match timeout(READ_TIMEOUT, read_frame(&mut pipe, MAX_REQUEST)).await {
                Ok(Ok(request)) => request,
                _ => return,
            };
            let result = handler(request).await;
            let write = timeout(READ_TIMEOUT, write_frame(&mut pipe, &result, MAX_RESPONSE)).await;
            if matches!(write, Ok(Err(ref error)) if error.kind() == ErrorKind::InvalidData) {
                let error = Err::<Value, _>(ToolError::new("response_too_large", "Resultado excede o limite do canal MCP."));
                let _ = timeout(READ_TIMEOUT, write_frame(&mut pipe, &error, MAX_RESPONSE)).await;
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[tokio::test]
    async fn connects_only_to_the_pipes_registered_for_the_selected_root() {
        let active = tempfile::tempdir().unwrap();
        let inactive = tempfile::tempdir().unwrap();
        let root = active.path().to_owned();
        let server = tokio::spawn(async move {
            serve(&root, |request| async move {
                match request {
                    Request::List => Ok(json!([{ "name": "catalogue" }])),
                    Request::Call { name, args } => Ok(json!({ "name": name, "args": args })),
                }
            }).await.unwrap();
        });
        let listed = timeout(READ_TIMEOUT, async {
            loop {
                if let Some(result) = call(active.path(), &Request::List).await.unwrap() {
                    break result.unwrap();
                }
                tokio::task::yield_now().await;
            }
        }).await.unwrap();
        assert_eq!(listed[0]["name"], "catalogue");
        assert!(call(inactive.path(), &Request::List).await.unwrap().is_none());

        // Maior que o buffer padrão do pipe para conferir o framing de ida e volta.
        let args = serde_json::Map::from_iter([("body".into(), json!("x".repeat(96 * 1024)))]);
        let request = Request::Call { name: "test".into(), args: args.clone() };
        let reply = call(active.path(), &request).await.unwrap().unwrap().unwrap();
        assert_eq!(reply, json!({ "name": "test", "args": args }));

        // Clientes que abrem e desistem na hora não podem derrubar o canal.
        let name = pipe_name(active.path(), &user_sid(unsafe { GetCurrentProcess() }).unwrap()).unwrap();
        for _ in 0..20 {
            if let Ok(pipe) = ClientOptions::new().open(&name) {
                drop(pipe);
            }
        }
        let listed = timeout(READ_TIMEOUT, async {
            loop {
                match call(active.path(), &Request::List).await {
                    Ok(Some(result)) => break result.unwrap(),
                    _ => tokio::task::yield_now().await,
                }
            }
        }).await.unwrap();
        assert_eq!(listed[0]["name"], "catalogue");
        server.abort();
    }
}
