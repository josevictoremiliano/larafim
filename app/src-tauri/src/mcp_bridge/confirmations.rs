use std::{collections::HashMap, sync::Mutex, time::{Duration, Instant}};

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::Serialize;
use serde_json::{Value, json};
use tauri::{AppHandle, Manager};

use super::{ToolError, ToolResult};

const VALID_FOR: Duration = Duration::from_secs(300);
const MAX_PREVIEWS: usize = 128;

struct Preview {
    action: String,
    target: String,
    snapshot: Vec<u8>,
    expires: Instant,
}

#[derive(Default)]
pub(crate) struct ConfirmationState(Mutex<HashMap<String, Preview>>);

pub(super) fn preview(
    app: &AppHandle, action: &str, target: &str, snapshot: &impl Serialize, effect: Value,
) -> ToolResult {
    let snapshot = serde_json::to_vec(snapshot).map_err(|error| ToolError::new("error", error.to_string()))?;
    let mut bytes = [0; 24];
    getrandom::fill(&mut bytes).map_err(|err| ToolError::new("error", err.to_string()))?;
    let token = URL_SAFE_NO_PAD.encode(bytes);
    let state = app.state::<ConfirmationState>();
    let mut previews = state.0.lock().map_err(|_| ToolError::new("error", "Prévias indisponíveis."))?;
    let now = Instant::now();
    previews.retain(|_, preview| preview.expires > now);
    if previews.len() >= MAX_PREVIEWS {
        return Err(ToolError::new("busy", "Há muitas prévias pendentes."));
    }
    previews.insert(token.clone(), Preview {
        action: action.into(), target: target.into(), snapshot, expires: now + VALID_FOR,
    });
    Ok(json!({ "confirmation_token": token, "expires_in_seconds": VALID_FOR.as_secs(), "effect": effect }))
}

/// Descarta todas as prévias pendentes (o canal foi desligado).
pub(super) fn clear(app: &AppHandle) {
    if let Ok(mut previews) = app.state::<ConfirmationState>().0.lock() {
        previews.clear();
    }
}

pub(super) fn consume(
    app: &AppHandle, token: &str, action: &str, target: &str, snapshot: &impl Serialize,
) -> Result<(), ToolError> {
    // Com o Acesso completo a prévia é opcional; um token enviado continua conferido.
    if token.is_empty() && super::full_access(app) {
        tracing::info!(action, target, "MCP aplicou sem prévia (acesso completo)");
        return Ok(());
    }
    let snapshot = serde_json::to_vec(snapshot).map_err(|error| ToolError::new("error", error.to_string()))?;
    let state = app.state::<ConfirmationState>();
    let mut previews = state.0.lock().map_err(|_| ToolError::new("error", "Prévias indisponíveis."))?;
    let expected = previews.remove(token).ok_or_else(|| ToolError::new("confirmation_required", "Gere uma nova prévia e confirme a operação."))?;
    if expected.expires <= Instant::now() || expected.action != action || expected.target != target || expected.snapshot != snapshot {
        return Err(ToolError::new("confirmation_stale", "A prévia expirou ou o alvo mudou. Gere uma nova prévia."));
    }
    Ok(())
}
