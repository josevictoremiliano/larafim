//! Canal local entre o servidor stdio e o processo que mantém o estado.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

#[derive(Serialize, Deserialize)]
#[serde(tag = "operation", rename_all = "snake_case", deny_unknown_fields)]
pub enum Request {
    List,
    Call { name: String, args: Map<String, Value> },
}

#[cfg(windows)]
mod windows;

#[cfg(windows)]
pub use windows::{call, serve};

#[cfg(not(windows))]
pub async fn call(_root: &std::path::Path, _request: &Request) -> std::io::Result<Option<crate::ToolResult>> {
    Ok(None)
}
