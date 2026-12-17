use crate::config::data_dir;
use argon2::Argon2;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use hmac::{Hmac, Mac};
use rusqlite::{params, Connection};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::Sha256;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};
use uuid::Uuid;

#[derive(Clone)]
pub struct WebState {
    pub db: Arc<Mutex<Connection>>,
    pub checkout_url: Option<String>,
    pub paid_code: Option<String>,
    pub stripe_secret: Option<String>,
    pub stripe_price: Option<String>,
    pub stripe_webhook_secret: Option<String>,
    pub public_url: String,
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    if s.len() % 2 != 0 {
        return None;
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok())
        .collect()
}

fn hash_password(pw: &str) -> Result<(String, String), String> {
    let salt = Uuid::new_v4().into_bytes();
    let mut out = [0u8; 32];
    Argon2::default()
        .hash_password_into(pw.as_bytes(), &salt, &mut out)
        .map_err(|e| e.to_string())?;
    Ok((hex(&salt), hex(&out)))
}

fn verify_password(pw: &str, salt_hex: &str, hash_hex: &str) -> bool {
    let (Some(salt), Some(hash)) = (unhex(salt_hex), unhex(hash_hex)) else {
        return false;
    };
    let mut out = [0u8; 32];
    if Argon2::default()
        .hash_password_into(pw.as_bytes(), &salt, &mut out)
        .is_err()
    {
        return false;
    }
    if hash.len() != out.len() {
        return false;
    }
    let mut diff = 0u8;
    for (a, b) in out.iter().zip(hash.iter()) {
        diff |= a ^ b;
    }
    diff == 0
}

pub fn init_db(path: &std::path::Path) -> Result<Connection, String> {
    let conn = Connection::open(path).map_err(|e| e.to_string())?;
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS users (
            id TEXT PRIMARY KEY,
            email TEXT UNIQUE NOT NULL,
            pass_hash TEXT NOT NULL,
            salt TEXT NOT NULL,
            plan TEXT NOT NULL DEFAULT 'free',
            created_at INTEGER NOT NULL
        );
        CREATE TABLE IF NOT EXISTS sessions (
            token TEXT PRIMARY KEY,
            user_id TEXT NOT NULL,
            expires_at INTEGER NOT NULL
        );",
    )
    .map_err(|e| e.to_string())?;
    Ok(conn)
}

fn json_resp(status: StatusCode, body: Value, cookie: Option<String>) -> Response {
    let mut resp = (status, Json(body)).into_response();
    if let Some(c) = cookie {
        if let Ok(v) = c.parse() {
            resp.headers_mut().insert(header::SET_COOKIE, v);
        }
    }
    resp
}

fn session_token(headers: &HeaderMap) -> Option<String> {
    let cookie = headers.get(header::COOKIE)?.to_str().ok()?;
    for part in cookie.split(';') {
        if let Some(v) = part.trim().strip_prefix("mbb_session=") {
            if !v.is_empty() {
                return Some(v.to_string());
            }
        }
    }
    None
}

fn create_session(st: &WebState, user_id: &str) -> String {
    let token = format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());
    let expires = now() + 30 * 24 * 3600;
    let db = st.db.lock().unwrap();
    let _ = db.execute(
        "INSERT INTO sessions(token, user_id, expires_at) VALUES (?1, ?2, ?3)",
        params![token, user_id, expires],
    );
    format!(
        "mbb_session={token}; HttpOnly; SameSite=Lax; Path=/; Max-Age={}",
        30 * 24 * 3600
    )
}

/// (id, email, plan) del usuario de la sesión, si la hay y no ha caducado.
fn user_from_headers(st: &WebState, headers: &HeaderMap) -> Option<(String, String, String)> {
    let token = session_token(headers)?;
    let db = st.db.lock().unwrap();
    db.query_row(
        "SELECT u.id, u.email, u.plan FROM sessions s JOIN users u ON u.id = s.user_id WHERE s.token = ?1 AND s.expires_at > ?2",
        params![token, now()],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )
    .ok()
}

#[derive(Deserialize)]
struct Creds {
    email: String,
    password: String,
}

#[derive(Deserialize)]
struct Code {
    code: String,
}

async fn index() -> Html<&'static str> {
    Html(include_str!("../web/index.html"))
}
async fn page_login() -> Html<&'static str> {
    Html(include_str!("../web/login.html"))
}
async fn page_register() -> Html<&'static str> {
    Html(include_str!("../web/register.html"))
}
async fn page_app() -> Html<&'static str> {
    Html(include_str!("../web/app.html"))
}

async fn api_register(State(st): State<WebState>, Json(c): Json<Creds>) -> Response {
    let email = c.email.trim().to_ascii_lowercase();
    if !email.contains('@') || email.len() < 5 {
        return json_resp(StatusCode::BAD_REQUEST, json!({"error": "email inválido"}), None);
    }
    if c.password.len() < 8 {
        return json_resp(
            StatusCode::BAD_REQUEST,
            json!({"error": "la contraseña debe tener al menos 8 caracteres"}),
            None,
        );
    }
    let Ok((salt, hash)) = hash_password(&c.password) else {
        return json_resp(StatusCode::INTERNAL_SERVER_ERROR, json!({"error": "error interno"}), None);
    };
    let id = Uuid::new_v4().to_string();
    {
        let db = st.db.lock().unwrap();
        let existe: i64 = db
            .query_row("SELECT COUNT(*) FROM users WHERE email = ?1", params![email], |r| r.get(0))
            .unwrap_or(0);
        if existe > 0 {
            return json_resp(StatusCode::CONFLICT, json!({"error": "ese email ya está registrado"}), None);
        }
        if db
            .execute(
                "INSERT INTO users(id, email, pass_hash, salt, plan, created_at) VALUES (?1, ?2, ?3, ?4, 'free', ?5)",
                params![id, email, hash, salt, now()],
            )
            .is_err()
        {
            return json_resp(StatusCode::INTERNAL_SERVER_ERROR, json!({"error": "error interno"}), None);
        }
    }
    let cookie = create_session(&st, &id);
    json_resp(StatusCode::OK, json!({"ok": true, "email": email, "plan": "free"}), Some(cookie))
}

async fn api_login(State(st): State<WebState>, Json(c): Json<Creds>) -> Response {
    let email = c.email.trim().to_ascii_lowercase();
    let row: Option<(String, String, String, String)> = {
        let db = st.db.lock().unwrap();
        db.query_row(
            "SELECT id, pass_hash, salt, plan FROM users WHERE email = ?1",
            params![email],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .ok()
    };
    let Some((id, hash, salt, plan)) = row else {
        return json_resp(StatusCode::UNAUTHORIZED, json!({"error": "email o contraseña incorrectos"}), None);
    };
    if !verify_password(&c.password, &salt, &hash) {
        return json_resp(StatusCode::UNAUTHORIZED, json!({"error": "email o contraseña incorrectos"}), None);
    }
    let cookie = create_session(&st, &id);
    json_resp(StatusCode::OK, json!({"ok": true, "email": email, "plan": plan}), Some(cookie))
}

async fn api_logout(State(st): State<WebState>, headers: HeaderMap) -> Response {
    if let Some(token) = session_token(&headers) {
        let db = st.db.lock().unwrap();
        let _ = db.execute("DELETE FROM sessions WHERE token = ?1", params![token]);
    }
    json_resp(
        StatusCode::OK,
        json!({"ok": true}),
        Some("mbb_session=; HttpOnly; SameSite=Lax; Path=/; Max-Age=0".into()),
    )
}

async fn api_me(State(st): State<WebState>, headers: HeaderMap) -> Response {
    match user_from_headers(&st, &headers) {
        Some((_, email, plan)) => json_resp(
            StatusCode::OK,
            json!({
                "ok": true,
                "email": email,
                "plan": plan,
                "checkout_url": st.checkout_url,
                "stripe_enabled": st.stripe_secret.is_some() && st.stripe_price.is_some()
            }),
            None,
        ),
        None => json_resp(StatusCode::UNAUTHORIZED, json!({"ok": false, "error": "no autenticado"}), None),
    }
}

fn stripe_firma_ok(payload: &str, header: &str, secret: &str) -> bool {
    let mut ts: Option<String> = None;
    let mut firmas: Vec<String> = Vec::new();
    for parte in header.split(',') {
        if let Some((k, v)) = parte.trim().split_once('=') {
            match k {
                "t" => ts = Some(v.to_string()),
                "v1" => firmas.push(v.to_string()),
                _ => {}
            }
        }
    }
    let Some(t) = ts else {
        return false;
    };
    let firmado = format!("{t}.{payload}");
    let Ok(mut mac) = Hmac::<Sha256>::new_from_slice(secret.as_bytes()) else {
        return false;
    };
    mac.update(firmado.as_bytes());
    let esperado = hex(&mac.finalize().into_bytes());
    firmas.iter().any(|f| f == &esperado)
}

/// Crea una sesión de Stripe Checkout (suscripción) para el usuario autenticado.
async fn api_checkout(State(st): State<WebState>, headers: HeaderMap) -> Response {
    let Some((id, email, plan)) = user_from_headers(&st, &headers) else {
        return json_resp(StatusCode::UNAUTHORIZED, json!({"ok": false, "error": "no autenticado"}), None);
    };
    if plan == "paid" {
        return json_resp(StatusCode::OK, json!({"ok": true, "already": true, "url": null}), None);
    }
    let (Some(secret), Some(price)) = (st.stripe_secret.clone(), st.stripe_price.clone()) else {
        return json_resp(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"ok": false, "error": "Stripe no está configurado en este servidor"}),
            None,
        );
    };
    let success = format!("{}/app?pago=ok", st.public_url);
    let cancel = format!("{}/app", st.public_url);
    let form = vec![
        ("mode", "subscription".to_string()),
        ("line_items[0][price]", price),
        ("line_items[0][quantity]", "1".to_string()),
        ("success_url", success),
        ("cancel_url", cancel),
        ("client_reference_id", id),
        ("customer_email", email),
    ];
    let cliente = reqwest::Client::new();
    match cliente
        .post("https://api.stripe.com/v1/checkout/sessions")
        .bearer_auth(&secret)
        .form(&form)
        .send()
        .await
    {
        Ok(r) => {
            let status = r.status();
            let body: Value = r.json().await.unwrap_or(Value::Null);
            if status.is_success() {
                if let Some(url) = body.get("url").and_then(|v| v.as_str()) {
                    return json_resp(StatusCode::OK, json!({"ok": true, "url": url}), None);
                }
            }
            let err = body
                .get("error")
                .and_then(|e| e.get("message"))
                .and_then(|m| m.as_str())
                .unwrap_or("Stripe rechazó la sesión de pago");
            json_resp(StatusCode::BAD_GATEWAY, json!({"ok": false, "error": err}), None)
        }
        Err(e) => json_resp(
            StatusCode::BAD_GATEWAY,
            json!({"ok": false, "error": format!("no se pudo contactar con Stripe: {e}")}),
            None,
        ),
    }
}

/// Webhook de Stripe: verifica la firma y activa el plan al completarse el pago.
async fn api_stripe_webhook(State(st): State<WebState>, headers: HeaderMap, body: Bytes) -> Response {
    let Some(secret) = st.stripe_webhook_secret.clone() else {
        return json_resp(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"ok": false, "error": "webhook de Stripe no configurado"}),
            None,
        );
    };
    let firma = headers
        .get("stripe-signature")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let payload = String::from_utf8_lossy(&body);
    if !stripe_firma_ok(&payload, firma, &secret) {
        return json_resp(StatusCode::BAD_REQUEST, json!({"ok": false, "error": "firma de Stripe no válida"}), None);
    }
    let evento: Value = serde_json::from_str(&payload).unwrap_or(Value::Null);
    let tipo = evento.get("type").and_then(|v| v.as_str()).unwrap_or("");
    if tipo == "checkout.session.completed" {
        if let Some(uid) = evento
            .pointer("/data/object/client_reference_id")
            .and_then(|v| v.as_str())
        {
            let db = st.db.lock().unwrap();
            let _ = db.execute("UPDATE users SET plan = 'paid' WHERE id = ?1", params![uid]);
        }
        return json_resp(StatusCode::OK, json!({"ok": true}), None);
    }
    json_resp(StatusCode::OK, json!({"ok": true, "ignored": true}), None)
}

async fn api_activate(State(st): State<WebState>, headers: HeaderMap, Json(c): Json<Code>) -> Response {
    let Some((id, email, _)) = user_from_headers(&st, &headers) else {
        return json_resp(StatusCode::UNAUTHORIZED, json!({"ok": false, "error": "no autenticado"}), None);
    };
    match &st.paid_code {
        None => json_resp(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"ok": false, "error": "la activación de pago no está configurada en este servidor"}),
            None,
        ),
        Some(code) if code == &c.code => {
            let db = st.db.lock().unwrap();
            let _ = db.execute("UPDATE users SET plan = 'paid' WHERE id = ?1", params![id]);
            json_resp(StatusCode::OK, json!({"ok": true, "email": email, "plan": "paid"}), None)
        }
        Some(_) => json_resp(StatusCode::BAD_REQUEST, json!({"ok": false, "error": "código no válido"}), None),
    }
}

pub fn router(st: WebState) -> Router {
    Router::new()
        .route("/", get(index))
        .route("/login", get(page_login))
        .route("/register", get(page_register))
        .route("/app", get(page_app))
        .route("/api/register", post(api_register))
        .route("/api/login", post(api_login))
        .route("/api/logout", post(api_logout))
        .route("/api/me", get(api_me))
        .route("/api/checkout", post(api_checkout))
        .route("/api/stripe/webhook", post(api_stripe_webhook))
        .route("/api/plan/activate", post(api_activate))
        .with_state(st)
}

pub async fn run() -> Result<(), String> {
    let addr = std::env::var("MBB_WEB_ADDR").unwrap_or_else(|_| "127.0.0.1:8090".into());
    let db_path = std::env::var("MBB_WEB_DB")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|_| data_dir().join("web.sqlite"));
    if let Some(parent) = db_path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let conn = init_db(&db_path)?;
    let st = WebState {
        db: Arc::new(Mutex::new(conn)),
        checkout_url: std::env::var("MBB_CHECKOUT_URL").ok().filter(|s| !s.is_empty()),
        paid_code: std::env::var("MBB_PAID_CODE").ok().filter(|s| !s.is_empty()),
        stripe_secret: std::env::var("MBB_STRIPE_SECRET").ok().filter(|s| !s.is_empty()),
        stripe_price: std::env::var("MBB_STRIPE_PRICE").ok().filter(|s| !s.is_empty()),
        stripe_webhook_secret: std::env::var("MBB_STRIPE_WEBHOOK_SECRET").ok().filter(|s| !s.is_empty()),
        public_url: std::env::var("MBB_PUBLIC_URL").unwrap_or_else(|_| format!("http://{addr}")),
    };
    let listener = tokio::net::TcpListener::bind(&addr)
        .await
        .map_err(|e| format!("no se pudo escuchar en {addr}: {e}"))?;
    println!("MCP Browser Bridge · web en http://{addr}");
    axum::serve(listener, router(st)).await.map_err(|e| e.to_string())
}
