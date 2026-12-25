mod config;
mod printer;

use std::sync::Mutex;

use serde::Serialize;
use tauri::{AppHandle, Manager, State};

use config::Config;
use printer::Server;

pub struct AppState {
    pub config: Mutex<Config>,
    pub server: tokio::sync::Mutex<Option<Server>>,
    pub http: reqwest::Client,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Status {
    running: bool,
    address: Option<String>,
}

async fn status(state: &AppState) -> Status {
    let server = state.server.lock().await;
    Status {
        running: server.is_some(),
        address: server.as_ref().map(|s| s.addr.to_string()),
    }
}

#[tauri::command]
fn get_config(state: State<'_, AppState>) -> Config {
    state.config.lock().unwrap().clone()
}

#[tauri::command]
async fn get_status(state: State<'_, AppState>) -> Result<Status, String> {
    Ok(status(&state).await)
}

/// Starts or stops the TCP listener and remembers the choice for next launch.
#[tauri::command]
async fn set_printer_on(
    app: AppHandle,
    state: State<'_, AppState>,
    on: bool,
) -> Result<Status, String> {
    {
        let mut server = state.server.lock().await;
        if let Some(s) = server.take() {
            s.stop();
        }
        if on {
            let (host, port) = {
                let cfg = state.config.lock().unwrap();
                (cfg.host.clone(), cfg.port)
            };
            *server = Some(printer::start(app.clone(), &host, port).await?);
        }
    }
    {
        let mut cfg = state.config.lock().unwrap();
        cfg.is_on = on;
        config::save(&app, &cfg)?;
    }
    Ok(status(&state).await)
}

/// Saves settings; a running printer is restarted so network changes apply.
#[tauri::command]
async fn save_config(
    app: AppHandle,
    state: State<'_, AppState>,
    config: Config,
) -> Result<Status, String> {
    config.validate()?;
    let running = {
        let mut cfg = state.config.lock().unwrap();
        // The counter and on/off state are owned by the backend.
        let next = Config {
            counter: cfg.counter,
            is_on: cfg.is_on,
            ..config
        };
        config::save(&app, &next)?;
        *cfg = next;
        cfg.is_on
    };
    if running && state.server.lock().await.is_some() {
        set_printer_on(app, state, true).await
    } else {
        Ok(status(&state).await)
    }
}

/// Renders ZPL typed into the app, as if it had arrived over the network.
#[tauri::command]
async fn print_zpl(app: AppHandle, zpl: String) -> Result<(), String> {
    if zpl.trim().is_empty() {
        return Err("Nothing to print".into());
    }
    printer::print_label(&app, zpl.into_bytes(), None).await;
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let config = config::load(app.handle());
            let http = reqwest::Client::builder()
                .user_agent(concat!("zpl-printer/", env!("CARGO_PKG_VERSION")))
                .build()?;
            app.manage(AppState {
                config: Mutex::new(config),
                server: tokio::sync::Mutex::new(None),
                http,
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_config,
            get_status,
            set_printer_on,
            save_config,
            print_zpl
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
