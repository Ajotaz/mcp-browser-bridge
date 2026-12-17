use crate::browser;
use crate::config::{data_dir, Config};
use crate::App;
use axum::extract::State;
use axum::http::header;
use axum::response::{Html, IntoResponse};
use axum::routing::get;
use axum::{Json, Router};
use serde_json::json;
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::Mutex;

pub fn router(app: Arc<App>) -> Router {
    Router::new()
        .route("/", get(panel_page))
        .route("/api/status", get(api_status))
        .route("/api/mcp-config", get(api_mcp_config))
        .with_state(app)
}

fn mcp_config_json() -> serde_json::Value {
    let exe = std::env::current_exe()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|_| "mcp-browser-bridge".into());
    json!({"mcpServers": {"browser": {"command": exe, "args": ["mcp"]}}})
}

async fn api_mcp_config() -> impl IntoResponse {
    let cfg = mcp_config_json();
    let texto = serde_json::to_string_pretty(&cfg).unwrap_or_default();
    (
        [(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")],
        Json(json!({"ok": true, "config": cfg, "text": texto})),
    )
}

async fn panel_page() -> Html<&'static str> {
    Html(include_str!("../ui/index.html"))
}

async fn api_status(State(app): State<Arc<App>>) -> impl IntoResponse {
    let exe = browser::resolve_exe(&app.cfg).ok();
    let body = json!({
        "ok": true,
        "version": crate::VERSION,
        "data_dir": data_dir().display().to_string(),
        "config_path": Config::path().display().to_string(),
        "browser": app.cfg.browser,
        "browser_exe": exe.map(|p| p.display().to_string()),
        "default_profile": app.cfg.default_profile,
        "profiles": app.cfg.known_profiles(),
        "site_profiles": app.cfg.site_profiles
    });
    ([(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")], Json(body))
}

pub fn nuevo_app() -> App {
    App {
        cfg: Config::load(),
        launcher: Mutex::new(HashMap::new()),
        active: Mutex::new(None),
    }
}

pub async fn serve() -> Result<(), String> {
    let addr = std::env::var("MBB_PANEL_ADDR").unwrap_or_else(|_| "127.0.0.1:8791".into());
    let app = Arc::new(nuevo_app());
    let listener = tokio::net::TcpListener::bind(&addr)
        .await
        .map_err(|e| format!("no se pudo escuchar en {addr}: {e}"))?;
    println!("MCP Browser Bridge · panel en http://{addr}");
    axum::serve(listener, router(app))
        .await
        .map_err(|e| e.to_string())
}
