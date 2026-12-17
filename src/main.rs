mod ai;
mod browser;
mod cloud;
mod config;
mod mcp;
mod panel;
mod sesiones;
mod sites;
mod web;

use std::collections::HashMap;
use tokio::sync::Mutex;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

pub struct App {
    pub cfg: std::sync::RwLock<config::Config>,
    pub launcher: Mutex<HashMap<String, u16>>,
    pub active: Mutex<Option<(String, u16)>>,
    pub real: Mutex<HashMap<String, (String, String)>>,
}

impl App {
    /// Copia de la configuración vigente (se recarga al guardar desde el panel).
    pub fn cfg(&self) -> config::Config {
        self.cfg.read().unwrap().clone()
    }
}

fn block_on<F: std::future::Future>(f: F) -> F::Output {
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("runtime")
        .block_on(f)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mode = args.first().map(|s| s.as_str()).unwrap_or("");
    match mode {
        "--version" | "-V" => {
            println!("mcp-browser-bridge {VERSION}");
        }
        "web" => {
            if let Err(e) = block_on(web::run()) {
                eprintln!("error: {e}");
                std::process::exit(1);
            }
        }
        "panel" => {
            if let Err(e) = block_on(panel::serve()) {
                eprintln!("error: {e}");
                std::process::exit(1);
            }
        }
        "mcp" => {
            block_on(async {
                let app = panel::nuevo_app();
                mcp::run(app).await;
            });
        }
        "status" => {
            let app = panel::nuevo_app();
            let cfg = app.cfg();
            let exe = browser::resolve_exe(&cfg).ok();
            println!(
                "{}",
                serde_json::to_string_pretty(&serde_json::json!({
                    "version": VERSION,
                    "data_dir": config::data_dir().display().to_string(),
                    "config_path": config::Config::path().display().to_string(),
                    "browser": cfg.browser,
                    "browser_exe": exe.map(|p| p.display().to_string()),
                    "default_profile": cfg.default_profile,
                    "profiles": cfg.known_profiles(),
                    "site_profiles": cfg.site_profiles
                }))
                .unwrap_or_default()
            );
        }
        "mcp-config" => {
            let exe = std::env::current_exe()
                .map(|p| p.display().to_string())
                .unwrap_or_else(|_| "mcp-browser-bridge".into());
            let cfg = serde_json::json!({"mcpServers": {"browser": {"command": exe, "args": ["mcp"]}}});
            println!("{}", serde_json::to_string_pretty(&cfg).unwrap_or_default());
        }
        _ => iniciar_escritorio(),
    }
}

/// App de escritorio: ventana nativa (Tauri) + panel local en 127.0.0.1:8781.
fn iniciar_escritorio() {
    std::thread::spawn(|| {
        if let Err(e) = block_on(panel::serve()) {
            eprintln!("panel: {e}");
        }
    });
    std::thread::sleep(std::time::Duration::from_millis(300));
    if let Err(e) = tauri::Builder::default().run(tauri::generate_context!()) {
        eprintln!("error de la ventana: {e}");
        std::process::exit(1);
    }
}
