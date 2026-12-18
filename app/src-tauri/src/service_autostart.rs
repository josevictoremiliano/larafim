//! Serviços que ligam junto com o Larafim, mesmo sem projeto online.
//! Desligado por padrão em todos: a pessoa escolhe em Configurações › Serviços.

use std::collections::BTreeMap;
use std::sync::Mutex;

use larafim_core::config::AutostartService;
use larafim_core::t;
use larafim_runtimes::tools::mailpit_installed;
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

use crate::AppState;

/// Por que um serviço não ligou na abertura (a janela pode nem existir ainda).
#[derive(Default)]
pub struct AutostartState(Mutex<BTreeMap<String, String>>);

#[derive(Serialize)]
pub struct AutostartInfo {
    services: Vec<String>,
    /// Falhas da última abertura, por serviço.
    errors: BTreeMap<String, String>,
}

fn errors(app: &AppHandle) -> std::sync::MutexGuard<'_, BTreeMap<String, String>> {
    app.state::<AutostartState>().inner().0.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

#[tauri::command]
pub fn service_autostart(app: AppHandle) -> AutostartInfo {
    let services = app.state::<AppState>().config.lock().unwrap().autostart().iter().map(AutostartService::id).collect();
    let errors = errors(&app).clone();
    AutostartInfo { services, errors }
}

/// Liga ou desliga o "iniciar com o Larafim" de um serviço. Não mexe no
/// serviço agora: vale a partir da próxima abertura.
#[tauri::command]
pub fn service_autostart_set(app: AppHandle, service: String, enabled: bool) -> Result<AutostartInfo, String> {
    let service = AutostartService::parse(&service).ok_or_else(|| t!("serviço desconhecido"))?;
    if let AutostartService::Own(path) = &service
        && enabled
    {
        crate::services::own_of(&crate::services::project_config(&app, path)?)
            .ok_or_else(|| t!("o projeto não tem MariaDB próprio configurado"))?;
    }
    let state = app.state::<AppState>();
    {
        let mut current = state.config.lock().map_err(|e| e.to_string())?;
        let mut next = current.clone();
        next.set_autostart(&service, enabled);
        if next != *current {
            let (_, config) = crate::commands::persist_config(&state, &mut current, next)?;
            let _ = app.emit("config-changed", config);
        }
    }
    errors(&app).remove(&service.id());
    let _ = app.emit("services-changed", ());
    Ok(service_autostart(app))
}

pub async fn start_databases(app: &AppHandle) {
    start(app, |s| matches!(s, AutostartService::MariaDb | AutostartService::Postgres | AutostartService::Own(_))).await;
}

pub async fn start_others(app: &AppHandle) {
    start(app, |s| matches!(s, AutostartService::Mailpit | AutostartService::S3 | AutostartService::Redis)).await;
}

/// Um de cada vez; a falha de um não impede os outros.
async fn start(app: &AppHandle, group: impl Fn(&AutostartService) -> bool) {
    let list: Vec<_> = app.state::<AppState>().config.lock().unwrap().autostart().into_iter().filter(group).collect();
    for service in list {
        let result = match &service {
            AutostartService::MariaDb => crate::services::start_maria(app).await,
            AutostartService::Postgres => crate::pg::start_pg(app).await,
            AutostartService::Own(path) => crate::services::start_own(app, path).await,
            // `start_mailpit` baixa o programa se faltar: ao abrir, nada de download sem pedir.
            AutostartService::Mailpit if !mailpit_installed(&app.state::<AppState>().paths) => {
                Err(t!("o Mailpit não está instalado (Configurações › Serviços)"))
            }
            AutostartService::Mailpit => crate::tools::start_mailpit(app).await,
            AutostartService::S3 => crate::s3::start_s3(app).await,
            AutostartService::Redis => crate::redis::start_redis(app).await,
        };
        let id = service.id();
        match result {
            Ok(()) => {
                tracing::info!(service = id, "serviço ligado junto com o Larafim");
                errors(app).remove(&id);
            }
            Err(e) => {
                tracing::warn!(service = id, "serviço não ligou junto com o Larafim: {e}");
                errors(app).insert(id, e);
                let _ = app.emit("services-changed", ());
            }
        }
    }
}
