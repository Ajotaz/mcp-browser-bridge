use crate::activity;
use crate::ai;
use crate::browser;
use crate::charla;
use crate::cloud;
use crate::sesiones;
use crate::sites;
use crate::config::{data_dir, host_of, Config};
use crate::App;
use crate::VERSION;
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

pub async fn run(app: App) {
    let mut reader = BufReader::new(tokio::io::stdin());
    let mut out = tokio::io::stdout();
    let mut line = String::new();
    loop {
        line.clear();
        match reader.read_line(&mut line).await {
            Ok(0) => break,
            Ok(_) => {}
            Err(e) => {
                eprintln!("mcp: error de entrada: {e}");
                break;
            }
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let req: Value = match serde_json::from_str(trimmed) {
            Ok(v) => v,
            Err(_) => continue,
        };
        if let Some(resp) = handle(&app, &req).await {
            let mut s = serde_json::to_string(&resp).unwrap_or_default();
            s.push('\n');
            if out.write_all(s.as_bytes()).await.is_err() {
                break;
            }
            let _ = out.flush().await;
        }
    }
}

async fn handle(app: &App, req: &Value) -> Option<Value> {
    let method = req.get("method").and_then(|m| m.as_str()).unwrap_or("");
    if method.starts_with("notifications/") {
        return None;
    }
    let id = req.get("id").cloned();
    let result: Result<Value, (i64, String)> = match method {
        "initialize" => Ok(json!({
            "protocolVersion": "2024-11-05",
            "capabilities": { "tools": {} },
            "serverInfo": { "name": "mcp-browser-bridge", "version": VERSION }
        })),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({ "tools": tool_defs() })),
        "tools/call" => call_tool(app, &req.get("params").cloned().unwrap_or(Value::Null)).await,
        _ => Err((-32601, format!("método no encontrado: {method}"))),
    };
    let id = id?;
    Some(match result {
        Ok(r) => json!({"jsonrpc": "2.0", "id": id, "result": r}),
        Err((code, msg)) => json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": msg}}),
    })
}

fn tool_defs() -> Value {
    let args = |props: Value, req: Vec<&str>| -> Value {
        json!({"type": "object", "properties": props, "required": req})
    };
    json!([
        {
            "name": "browser_status",
            "description": "Estado de la app: navegador configurado, ruta de datos, perfiles/cuentas y pestañas abiertas.",
            "inputSchema": args(json!({}), vec![])
        },
        {
            "name": "browser_profiles",
            "description": "Lista los perfiles (cuentas) configurados y a qué sitios está asignado cada uno.",
            "inputSchema": args(json!({}), vec![])
        },
        {
            "name": "browser_open",
            "description": "Abre una URL en el navegador configurado con el perfil/cuenta elegido (o el asignado al sitio) y devuelve el texto de la página.",
            "inputSchema": args(
                json!({
                    "url": {"type": "string", "description": "URL a abrir (http/https)"},
                    "profile": {"type": "string", "description": "Perfil/cuenta (opcional; si falta, se usa el asignado al sitio o el por defecto)"},
                    "max_chars": {"type": "integer", "description": "Máximo de caracteres a devolver"}
                }),
                vec!["url"]
            )
        },
        {
            "name": "browser_read",
            "description": "Devuelve URL, título y texto visible de la página activa.",
            "inputSchema": args(
                json!({
                    "profile": {"type": "string"},
                    "max_chars": {"type": "integer"}
                }),
                vec![]
            )
        },
        {
            "name": "browser_click",
            "description": "Hace clic en el primer elemento que coincida con un selector CSS de la página activa.",
            "inputSchema": args(
                json!({
                    "selector": {"type": "string"},
                    "profile": {"type": "string"}
                }),
                vec!["selector"]
            )
        },
        {
            "name": "browser_type",
            "description": "Escribe texto en un campo (input, textarea o contenteditable) de la página activa.",
            "inputSchema": args(
                json!({
                    "selector": {"type": "string"},
                    "text": {"type": "string"},
                    "clear": {"type": "boolean", "description": "Vaciar el campo antes de escribir"},
                    "profile": {"type": "string"}
                }),
                vec!["selector", "text"]
            )
        },
        {
            "name": "browser_screenshot",
            "description": "Captura la página activa en PNG y devuelve la ruta del fichero.",
            "inputSchema": args(json!({"profile": {"type": "string"}}), vec![])
        },
        {
            "name": "site_search",
            "description": "Busca en un sitio (ebay, amazon, aliexpress, mercadolibre) o abre una URL de búsqueda con tu navegador/perfil y extrae los listados (título, precio, URL) en JSON, guardándolos en disco.",
            "inputSchema": args(
                json!({
                    "site": {"type": "string"},
                    "query": {"type": "string"},
                    "url": {"type": "string", "description": "URL de búsqueda concreta (alternativa a site+query)"},
                    "profile": {"type": "string"}
                }),
                vec![]
            )
        },
        {
            "name": "compare",
            "description": "Abre varias URLs de producto con tu navegador (perfil por sitio o indicado) y arma una comparativa (título, precio, moneda, URL) guardada en out/compare.",
            "inputSchema": args(
                json!({
                    "urls": {"type": "array", "items": {"type": "string"}},
                    "profile": {"type": "string"}
                }),
                vec!["urls"]
            )
        },
        {
            "name": "browser_eval",
            "description": "Evalúa una expresión JavaScript en la página activa y devuelve su resultado (para extraer datos a medida).",
            "inputSchema": args(
                json!({
                    "script": {"type": "string"},
                    "profile": {"type": "string"}
                }),
                vec!["script"]
            )
        },
        {
            "name": "ai_ask",
            "description": "Pregunta a un chat web (gemini, claude o duckai) en tu navegador con tu cuenta, espera la respuesta y la guarda en disco.",
            "inputSchema": args(
                json!({
                    "platform": {"type": "string", "enum": ["gemini", "claude", "duckai"]},
                    "prompt": {"type": "string"},
                    "profile": {"type": "string", "description": "Perfil/cuenta (opcional; si falta, el asignado al sitio o el por defecto)"},
                    "timeout_s": {"type": "integer", "description": "Segundos máximos de espera (por defecto 120)"}
                }),
                vec!["platform", "prompt"]
            )
        },
        {
            "name": "api_ask",
            "description": "Pregunta usando la API oficial (plan de pago / nube): provider gemini o anthropic; la clave se lee de GEMINI_API_KEY o ANTHROPIC_API_KEY.",
            "inputSchema": args(
                json!({
                    "provider": {"type": "string", "enum": ["gemini", "anthropic"]},
                    "prompt": {"type": "string"},
                    "model": {"type": "string"},
                    "max_tokens": {"type": "integer", "description": "Maximo de tokens de respuesta (solo anthropic; por defecto 1024)"}
                }),
                vec!["provider", "prompt"]
            )
        }
        ,
        {
            "name": "charla_leer",
            "description": "Lee TODA la conversacion de un chat web (Gemini, Claude o Duck.ai): hace scroll para cargar el historial, extrae los mensajes en orden (usuario/modelo) y los guarda en out/charla/<plataforma>/. Con listar=true devuelve la lista de conversaciones de la barra lateral (titulo + url) para elegir cual leer.",
            "inputSchema": args(json!({"platform": {"type": "string", "enum": ["gemini", "claude", "duckai"]}, "url": {"type": "string", "description": "URL de la conversacion a leer (opcional; si no, la principal)"}, "listar": {"type": "boolean", "description": "true: listar conversaciones en vez de leer"}, "profile": {"type": "string"}}), vec!["platform"])
        },
        {
            "name": "chrome_real",
            "description": "Usar el Chrome real del usuario (sesiones existentes) mediante la depuración remota oficial: activa el ajuste y, si hace falta, el pref de Chrome y lo abre. Con activar=false vuelve a los perfiles propios.",
            "inputSchema": args(json!({"activar": {"type": "boolean"}, "navegador": {"type": "string", "enum": ["chrome", "edge", "brave"]}}), vec![])
        },
        {
            "name": "sesiones_listar",
            "description": "Lista las sesiones/perfiles existentes de los navegadores del usuario (Chrome, Edge, Brave): nombre, correo y carpeta.",
            "inputSchema": args(json!({}), vec![])
        },
        {
            "name": "sesiones_importar",
            "description": "Importa una sesion existente del usuario (perfil de su navegador) al perfil de la app con TODA su sesion (cookies, almacenamiento, historial). La app nunca borra datos de sesion: no filtra cookies ni sobrescribe un perfil existente (si el destino existe, da error). Opcionalmente asigna el perfil a unos sitios.",
            "inputSchema": args(
                json!({
                    "navegador": {"type": "string", "enum": ["chrome", "edge", "brave"]},
                    "modo": {"type": "string", "enum": ["directo", "copia"], "description": "directo (por defecto): usa tu perfil real con su sesion (enlace); copia: copia completa de la sesion a un perfil NUEVO de la app (no borra nada)"},
                    "dir": {"type": "string", "description": "Carpeta del perfil de origen (p. ej. Profile 2 o Default)"},
                    "destino": {"type": "string", "description": "Nombre del perfil de la app (por defecto default)"},
                    "sitios": {"type": "array", "items": {"type": "string"}, "description": "Dominios cuyas cookies conservar (p. ej. google.com, claude.ai)"},
                    "asignar": {"type": "array", "items": {"type": "string"}, "description": "Hosts que quedan asignados a este perfil en site_profiles"}
                }),
                vec!["dir"]
            )
        }
    ])
}

fn tool_text(v: Value, is_error: bool) -> Value {
    json!({"content": [{"type": "text", "text": v.to_string()}], "isError": is_error})
}

fn args_of(params: &Value) -> &Value {
    params.get("arguments").unwrap_or(&Value::Null)
}

fn str_arg(a: &Value, key: &str) -> Option<String> {
    a.get(key).and_then(|v| v.as_str()).map(|s| s.to_string())
}

async fn call_tool(app: &App, params: &Value) -> Result<Value, (i64, String)> {
    let name = params.get("name").and_then(|n| n.as_str()).unwrap_or("");
    let a = args_of(params);
    let result: Result<Value, String> = match name {
        "browser_status" => tool_status(app).await,
        "browser_profiles" => Ok(tool_profiles(app)),
        "browser_open" => tool_open(app, a).await,
        "browser_read" => tool_read(app, a).await,
        "browser_click" => tool_click(app, a).await,
        "browser_type" => tool_type(app, a).await,
        "browser_screenshot" => tool_screenshot(app, a).await,
        "browser_eval" => tool_eval(app, a).await,
        "site_search" => tool_site_search(app, a).await,
        "compare" => tool_compare(app, a).await,
        "ai_ask" => tool_ai_ask(app, a).await,
        "api_ask" => tool_api_ask(a).await,
        "sesiones_listar" => Ok(sesiones::listar()),
        "chrome_real" => tool_chrome_real(app, a).await,
        "charla_leer" => charla::leer(app, &str_arg(a, "platform").unwrap_or_default(), str_arg(a, "url").as_deref(), a.get("listar").and_then(|v| v.as_bool()).unwrap_or(false), str_arg(a, "profile").as_deref()).await,
        "sesiones_importar" => tool_sesiones_importar(app, a),

        _ => return Err((-32602, format!("herramienta desconocida: {name}"))),
    };
    let detalle = match &result {
        Ok(v) => {
            let saved = v.get("saved").and_then(|x| x.as_str()).unwrap_or("");
            if saved.is_empty() {
                String::new()
            } else {
                format!("guardado {saved}")
            }
        }
        Err(e) => e.clone(),
    };
    activity::registrar(name, result.is_ok(), &detalle);
    Ok(match result {
        Ok(v) => tool_text(v, false),
        Err(e) => tool_text(json!({"ok": false, "error": e}), true),
    })
}

async fn tool_status(app: &App) -> Result<Value, String> {
    let exe = browser::resolve_exe(&app.cfg()).ok();
    let mut running = serde_json::Map::new();
    for (profile, port) in app.launcher.lock().await.clone() {
        running.insert(profile, json!({"port": port, "alive": browser::port_alive(port).await}));
    }
    Ok(json!({
        "ok": true,
        "version": VERSION,
        "data_dir": data_dir().display().to_string(),
        "config_path": Config::path().display().to_string(),
        "browser": app.cfg().browser,
        "browser_exe": exe.map(|p| p.display().to_string()),
        "default_profile": app.cfg().default_profile,
        "profiles": app.cfg().known_profiles(),
        "site_profiles": app.cfg().site_profiles,
        "running": running
    }))
}

fn tool_profiles(app: &App) -> Value {
    let cfg = app.cfg();
    let profiles: Vec<Value> = cfg
        .known_profiles()
        .into_iter()
        .map(|p| {
            let dir = cfg.profile_dir(&p);
            let sitios: Vec<String> = cfg
                .site_profiles
                .iter()
                .filter(|(_, v)| **v == p)
                .map(|(k, _)| k.clone())
                .collect();
            json!({"name": p, "dir": dir.display().to_string(), "exists": dir.exists(), "sites": sitios})
        })
        .collect();
    json!({"ok": true, "profiles": profiles, "default_profile": cfg.default_profile})
}

async fn tool_open(app: &App, a: &Value) -> Result<Value, String> {
    let url = str_arg(a, "url").ok_or("falta 'url'")?;
    if !url.starts_with("http://") && !url.starts_with("https://") {
        return Err("solo se abren URLs http/https".into());
    }
    let profile = str_arg(a, "profile").unwrap_or_else(|| {
        host_of(&url)
            .map(|h| app.cfg().profile_for_host(&h))
            .unwrap_or_else(|| app.cfg().default_profile.clone())
    });
    let cdp = browser::ensure_browser(app, &profile).await?;
    browser::navigate(&cdp, &url).await?;
    let max = a.get("max_chars").and_then(|v| v.as_u64()).map(|n| n as usize).unwrap_or(app.cfg().max_chars);
    let mut page = browser::read_page(&cdp, max).await?;
    if let Value::Object(ref mut m) = page {
        m.insert("ok".into(), json!(true));
        m.insert("profile".into(), json!(profile));
        m.insert("real".into(), json!(cdp.real.is_some()));
    }
    Ok(page)
}

async fn tool_read(app: &App, a: &Value) -> Result<Value, String> {
    let cdp = browser::active_cdp(app, str_arg(a, "profile").as_deref()).await?;
    let max = a.get("max_chars").and_then(|v| v.as_u64()).map(|n| n as usize).unwrap_or(app.cfg().max_chars);
    let mut page = browser::read_page(&cdp, max).await?;
    if let Value::Object(ref mut m) = page {
        m.insert("ok".into(), json!(true));
        m.insert("real".into(), json!(cdp.real.is_some()));
    }
    Ok(page)
}

async fn tool_click(app: &App, a: &Value) -> Result<Value, String> {
    let selector = str_arg(a, "selector").ok_or("falta 'selector'")?;
    let cdp = browser::active_cdp(app, str_arg(a, "profile").as_deref()).await?;
    browser::click(&cdp, &selector).await
}

async fn tool_type(app: &App, a: &Value) -> Result<Value, String> {
    let selector = str_arg(a, "selector").ok_or("falta 'selector'")?;
    let text = str_arg(a, "text").ok_or("falta 'text'")?;
    let clear = a.get("clear").and_then(|v| v.as_bool()).unwrap_or(false);
    let cdp = browser::active_cdp(app, str_arg(a, "profile").as_deref()).await?;
    browser::type_text(&cdp, &selector, &text, clear).await
}

async fn tool_screenshot(app: &App, a: &Value) -> Result<Value, String> {
    let cdp = browser::active_cdp(app, str_arg(a, "profile").as_deref()).await?;
    let path = browser::screenshot(&cdp).await?;
    Ok(json!({"ok": true, "path": path.display().to_string()}))
}

async fn tool_ai_ask(app: &App, a: &Value) -> Result<Value, String> {
    let platform = str_arg(a, "platform").ok_or("falta 'platform'")?;
    let prompt = str_arg(a, "prompt").ok_or("falta 'prompt'")?;
    let timeout_s = a.get("timeout_s").and_then(|v| v.as_u64()).unwrap_or(120);
    ai::ask(app, &platform, &prompt, str_arg(a, "profile").as_deref(), timeout_s).await
}

async fn tool_eval(app: &App, a: &Value) -> Result<Value, String> {
    let script = str_arg(a, "script").ok_or("falta 'script'")?;
    let cdp = browser::active_cdp(app, str_arg(a, "profile").as_deref()).await?;
    let v = browser::eval_value(&cdp, &script).await?;
    Ok(json!({"ok": true, "value": v}))
}

async fn tool_api_ask(a: &Value) -> Result<Value, String> {
    let provider = str_arg(a, "provider").ok_or("falta 'provider'")?;
    let prompt = str_arg(a, "prompt").ok_or("falta 'prompt'")?;
    let model = str_arg(a, "model");
    let max_tokens = a.get("max_tokens").and_then(|v| v.as_u64()).unwrap_or(1024);
    cloud::ask(&provider, &prompt, model.as_deref(), max_tokens).await
}

async fn tool_chrome_real(app: &App, a: &Value) -> Result<Value, String> {
    let activar = a.get("activar").and_then(|v| v.as_bool()).unwrap_or(true);
    let mut cfg = app.cfg();
    cfg.chrome_real = activar;
    cfg.save();
    *app.cfg.write().unwrap() = cfg;
    if !activar {
        return Ok(json!({"ok": true, "chrome_real": false}));
    }
    let nav = str_arg(a, "navegador").unwrap_or_else(|| "chrome".into());
    let r = sesiones::activar_depuracion(&nav).await?;
    Ok(json!({"ok": r["ok"].as_bool().unwrap_or(false), "chrome_real": true, "detalle": r}))
}

fn tool_sesiones_importar(app: &App, a: &Value) -> Result<Value, String> {
    let navegador = str_arg(a, "navegador").unwrap_or_else(|| "chrome".into());
    let dir = str_arg(a, "dir").ok_or("falta 'dir' (p. ej. Profile 2)")?;
    let destino = str_arg(a, "destino").unwrap_or_else(|| "default".into());
    let modo = str_arg(a, "modo").unwrap_or_else(|| "directo".into());
    let lista = |k: &str| -> Option<Vec<String>> {
        a.get(k).and_then(|v| v.as_array()).map(|arr| {
            arr.iter()
                .filter_map(|x| x.as_str().map(|s| s.to_string()))
                .collect()
        })
    };
    let sitios = lista("sitios");
    let asignar = lista("asignar");
    sesiones::importar(app, &navegador, &dir, &destino, &modo, sitios.as_deref(), asignar.as_deref())
}

async fn tool_site_search(app: &App, a: &Value) -> Result<Value, String> {
    let site = str_arg(a, "site");
    let url = str_arg(a, "url");
    let query = str_arg(a, "query");
    sites::site_search(
        app,
        site.as_deref(),
        url.as_deref(),
        query.as_deref(),
        str_arg(a, "profile").as_deref(),
    )
    .await
}

async fn tool_compare(app: &App, a: &Value) -> Result<Value, String> {
    let urls: Vec<String> = a
        .get("urls")
        .and_then(|v| v.as_array())
        .map(|arr| arr.iter().filter_map(|x| x.as_str().map(|s| s.to_string())).collect())
        .unwrap_or_default();
    sites::compare(app, &urls, str_arg(a, "profile").as_deref()).await
}
