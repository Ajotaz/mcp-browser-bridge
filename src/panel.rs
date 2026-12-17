use crate::activity;
use crate::browser;
use crate::config::{data_dir, Config};
use crate::App;
use crate::sesiones;
use axum::extract::State;
use axum::http::{header, StatusCode};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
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
        .route(
            "/api/config",
            get(api_get_config).post(api_post_config).options(cors_preflight),
        )
        .route("/api/sesiones", get(api_sesiones))
        .route("/api/actividad", get(api_actividad))
        .route(
            "/api/sesiones/importar",
            post(api_sesiones_importar).options(cors_preflight),
        )
        .route(
            "/api/chrome-real",
            get(api_chrome_real_get).post(api_chrome_real_post).options(cors_preflight),
        )
        .with_state(app)
}

fn cors_json(status: StatusCode, body: serde_json::Value) -> Response {
    let mut r = (status, Json(body)).into_response();
    let h = r.headers_mut();
    h.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*".parse().unwrap());
    h.insert(header::ACCESS_CONTROL_ALLOW_HEADERS, "content-type".parse().unwrap());
    r
}

async fn cors_preflight() -> Response {
    let mut r = StatusCode::NO_CONTENT.into_response();
    let h = r.headers_mut();
    h.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*".parse().unwrap());
    h.insert(header::ACCESS_CONTROL_ALLOW_METHODS, "GET, POST, OPTIONS".parse().unwrap());
    h.insert(header::ACCESS_CONTROL_ALLOW_HEADERS, "content-type".parse().unwrap());
    r
}

async fn api_sesiones() -> Response {
    cors_json(StatusCode::OK, sesiones::listar())
}

async fn api_actividad() -> Response {
    cors_json(
        StatusCode::OK,
        json!({"ok": true, "actividad": activity::leer(60)}),
    )
}

async fn api_chrome_real_get(State(app): State<Arc<App>>) -> Response {
    let cfg = app.cfg();
    let real = browser::detectar_real().await;
    cors_json(
        StatusCode::OK,
        json!({
            "ok": true,
            "chrome_real": cfg.chrome_real,
            "conectado": real.is_some(),
            "navegador": real.as_ref().map(|(n, _)| n.clone()),
            "endpoint": real.as_ref().map(|(_, w)| w.clone())
        }),
    )
}

async fn api_chrome_real_post(
    State(app): State<Arc<App>>,
    Json(body): Json<serde_json::Value>,
) -> Response {
    let activar = body.get("activar").and_then(|v| v.as_bool()).unwrap_or(true);
    let navegador = body
        .get("navegador")
        .and_then(|v| v.as_str())
        .unwrap_or("chrome")
        .to_string();
    let mut cfg = app.cfg();
    cfg.chrome_real = activar;
    cfg.save();
    *app.cfg.write().unwrap() = cfg;
    if !activar {
        return cors_json(StatusCode::OK, json!({"ok": true, "chrome_real": false}));
    }
    match sesiones::activar_depuracion(&navegador).await {
        Ok(v) => cors_json(
            StatusCode::OK,
            json!({"ok": v["ok"].as_bool().unwrap_or(false), "chrome_real": true, "detalle": v}),
        ),
        Err(e) => cors_json(StatusCode::BAD_REQUEST, json!({"ok": false, "error": e})),
    }
}

async fn api_sesiones_importar(
    State(app): State<Arc<App>>,
    Json(body): Json<serde_json::Value>,
) -> Response {
    let texto = |k: &str| body.get(k).and_then(|v| v.as_str()).map(|s| s.to_string());
    let lista = |k: &str| -> Option<Vec<String>> {
        body.get(k).and_then(|v| v.as_array()).map(|arr| {
            arr.iter()
                .filter_map(|x| x.as_str().map(|s| s.to_string()))
                .collect()
        })
    };
    let navegador = texto("navegador").unwrap_or_else(|| "chrome".into());
    let Some(dir) = texto("dir") else {
        return cors_json(StatusCode::BAD_REQUEST, json!({"ok": false, "error": "falta 'dir'"}));
    };
    let destino = texto("destino").unwrap_or_else(|| "default".into());
    let modo = texto("modo").unwrap_or_else(|| "directo".into());
    let sitios = lista("sitios");
    let asignar = lista("asignar");
    match sesiones::importar(app.as_ref(), &navegador, &dir, &destino, &modo, sitios.as_deref(), asignar.as_deref()) {
        Ok(v) => cors_json(StatusCode::OK, v),
        Err(e) => cors_json(StatusCode::BAD_REQUEST, json!({"ok": false, "error": e})),
    }
}

async fn api_get_config() -> Response {
    let cfg = Config::load();
    cors_json(
        StatusCode::OK,
        json!({"ok": true, "config": cfg, "path": Config::path().display().to_string()}),
    )
}

async fn api_post_config(State(app): State<Arc<App>>, body: String) -> Response {
    match serde_json::from_str::<Config>(&body) {
        Ok(cfg) => {
            let browser = cfg.browser.to_ascii_lowercase();
            if !["auto", "chrome", "edge", "brave", "chromium"].contains(&browser.as_str()) {
                return cors_json(
                    StatusCode::BAD_REQUEST,
                    json!({"ok": false, "error": "browser debe ser auto, chrome, edge, brave o chromium"}),
                );
            }
            if cfg.default_profile.trim().is_empty() {
                return cors_json(
                    StatusCode::BAD_REQUEST,
                    json!({"ok": false, "error": "default_profile no puede estar vacío"}),
                );
            }
            let p = Config::path();
            if let Some(dir) = p.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            match serde_json::to_string_pretty(&cfg)
                .map_err(|e| e.to_string())
                .and_then(|s| std::fs::write(&p, s).map_err(|e| e.to_string()))
            {
                Ok(_) => {
                    *app.cfg.write().unwrap() = cfg.clone();
                    cors_json(
                        StatusCode::OK,
                        json!({"ok": true, "config": cfg, "path": p.display().to_string(), "restart": false}),
                    )
                }
                Err(e) => cors_json(StatusCode::INTERNAL_SERVER_ERROR, json!({"ok": false, "error": e})),
            }
        }
        Err(e) => cors_json(
            StatusCode::BAD_REQUEST,
            json!({"ok": false, "error": format!("JSON inválido: {e}")}),
        ),
    }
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
    let cfg = app.cfg();
    let exe = browser::resolve_exe(&cfg).ok();
    let body = json!({
        "ok": true,
        "version": crate::VERSION,
        "data_dir": data_dir().display().to_string(),
        "config_path": Config::path().display().to_string(),
        "browser": cfg.browser,
        "browser_exe": exe.map(|p| p.display().to_string()),
        "default_profile": cfg.default_profile,
        "profiles": cfg.known_profiles(),
        "site_profiles": cfg.site_profiles,
        "chrome_real": cfg.chrome_real
    });
    ([(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")], Json(body))
}

pub fn nuevo_app() -> App {
    App {
        cfg: std::sync::RwLock::new(Config::load()),
        launcher: Mutex::new(HashMap::new()),
        active: Mutex::new(None),
        real: Mutex::new(HashMap::new()),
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
