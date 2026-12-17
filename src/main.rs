mod ai;
mod browser;
mod config;
mod mcp;
mod web;

use std::collections::HashMap;
use tokio::sync::Mutex;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

pub struct App {
    pub cfg: config::Config,
    pub launcher: Mutex<HashMap<String, u16>>,
    pub active: Mutex<Option<(String, u16)>>,
}

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mode = args.first().map(|s| s.as_str()).unwrap_or("");
    if mode == "--version" || mode == "-V" {
        println!("mcp-browser-bridge {VERSION}");
        return;
    }
    if mode == "web" {
        if let Err(e) = web::run().await {
            eprintln!("error: {e}");
            std::process::exit(1);
        }
        return;
    }
    let app = App {
        cfg: config::Config::load(),
        launcher: Mutex::new(HashMap::new()),
        active: Mutex::new(None),
    };
    if mode == "mcp" {
        mcp::run(app).await;
        return;
    }
    if mode == "status" {
        let exe = browser::resolve_exe(&app.cfg).ok();
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "version": VERSION,
                "data_dir": config::data_dir().display().to_string(),
                "config_path": config::Config::path().display().to_string(),
                "browser": app.cfg.browser,
                "browser_exe": exe.map(|p| p.display().to_string()),
                "default_profile": app.cfg.default_profile,
                "profiles": app.cfg.known_profiles(),
                "site_profiles": app.cfg.site_profiles
            }))
            .unwrap_or_default()
        );
        return;
    }
    println!("MCP Browser Bridge {VERSION}");
    println!("uso: mcp-browser-bridge mcp     servidor MCP por stdio (configúralo en tu cliente MCP)");
    println!("     mcp-browser-bridge web     versión web con login");
    println!("     mcp-browser-bridge status  estado y configuración");
}
