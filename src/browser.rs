use crate::config::{data_dir, Config};
use crate::App;
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_tungstenite::tungstenite::Message;

/// Busca el ejecutable del navegador según la configuración.
pub fn resolve_exe(cfg: &Config) -> Result<PathBuf, String> {
    if let Some(p) = &cfg.browser_path {
        let p = PathBuf::from(p);
        if p.exists() {
            return Ok(p);
        }
        return Err(format!("browser_path no existe: {}", p.display()));
    }
    let names: Vec<&str> = match cfg.browser.to_ascii_lowercase().as_str() {
        "chrome" => vec!["chrome"],
        "edge" => vec!["edge"],
        "brave" => vec!["brave"],
        "chromium" => vec!["chromium"],
        _ => vec!["chrome", "edge", "brave", "chromium"],
    };
    for n in names {
        if let Some(p) = find_exe(n) {
            return Ok(p);
        }
    }
    Err(format!(
        "no se encontró un navegador compatible ({}) en este equipo; define browser_path en la configuración",
        cfg.browser
    ))
}

fn find_exe(name: &str) -> Option<PathBuf> {
    if cfg!(windows) {
        let rel = match name {
            "chrome" => r"Google\Chrome\Application\chrome.exe",
            "edge" => r"Microsoft\Edge\Application\msedge.exe",
            "brave" => r"BraveSoftware\Brave-Browser\Application\brave.exe",
            "chromium" => r"Chromium\Application\chrome.exe",
            _ => return None,
        };
        let mut bases: Vec<PathBuf> = Vec::new();
        for var in ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"] {
            if let Some(b) = std::env::var_os(var) {
                bases.push(PathBuf::from(b).join(rel));
            }
        }
        if let Some(p) = bases.into_iter().find(|p| p.exists()) {
            return Some(p);
        }
        return None;
    }
    let bin = match name {
        "chrome" => "google-chrome",
        "edge" => "microsoft-edge",
        "brave" => "brave-browser",
        "chromium" => "chromium",
        _ => return None,
    };
    if cfg!(target_os = "macos") {
        let p = match name {
            "chrome" => "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
            "edge" => "/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
            "brave" => "/Applications/Brave Browser.app/Contents/MacOS/Brave Browser",
            "chromium" => "/Applications/Chromium.app/Contents/MacOS/Chromium",
            _ => return None,
        };
        return if std::path::Path::new(p).exists() { Some(PathBuf::from(p)) } else { None };
    }
    if let Some(paths) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&paths) {
            let p = dir.join(bin);
            if p.exists() {
                return Some(p);
            }
        }
    }
    None
}

fn puerto_libre() -> u16 {
    std::net::TcpListener::bind(("127.0.0.1", 0))
        .and_then(|l| l.local_addr())
        .map(|a| a.port())
        .unwrap_or(9222)
}

async fn http_get(port: u16, path: &str) -> Result<String, String> {
    let fut = async {
        let mut s = tokio::net::TcpStream::connect(("127.0.0.1", port))
            .await
            .map_err(|e| e.to_string())?;
        let req = format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n");
        s.write_all(req.as_bytes()).await.map_err(|e| e.to_string())?;
        let mut buf: Vec<u8> = Vec::new();
        let mut tmp = [0u8; 4096];
        let mut header_end: Option<usize> = None;
        let mut content_length: Option<usize> = None;
        let mut chunked = false;
        loop {
            let n = s.read(&mut tmp).await.map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            buf.extend_from_slice(&tmp[..n]);
            if header_end.is_none() {
                if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                    header_end = Some(pos + 4);
                    let head = String::from_utf8_lossy(&buf[..pos]).to_ascii_lowercase();
                    for line in head.lines() {
                        if let Some(v) = line.strip_prefix("content-length:") {
                            content_length = v.trim().parse().ok();
                        }
                        if line.contains("transfer-encoding:") && line.contains("chunked") {
                            chunked = true;
                        }
                    }
                }
            }
            if let Some(he) = header_end {
                let body = &buf[he..];
                if chunked {
                    if let Some(txt) = decode_chunked(&String::from_utf8_lossy(body)) {
                        return Ok(txt);
                    }
                } else if let Some(cl) = content_length {
                    if body.len() >= cl {
                        return Ok(String::from_utf8_lossy(&body[..cl]).to_string());
                    }
                }
            }
        }
        match header_end {
            Some(he) => Ok(String::from_utf8_lossy(&buf[he..]).to_string()),
            None => Err("respuesta HTTP inválida".into()),
        }
    };
    tokio::time::timeout(Duration::from_secs(5), fut)
        .await
        .map_err(|_| "timeout del navegador".to_string())?
}

/// Devuelve Some(texto) si el cuerpo chunked está completo; None si falta por leer.
fn decode_chunked(mut body: &str) -> Option<String> {
    let mut out = String::new();
    loop {
        let (line, rest) = body.split_once("\r\n")?;
        let size = usize::from_str_radix(line.trim().split(';').next().unwrap_or(""), 16).ok()?;
        if size == 0 {
            return Some(out);
        }
        if rest.len() < size + 2 {
            return None;
        }
        out.push_str(&rest[..size]);
        body = &rest[size + 2..];
    }
}

pub async fn port_alive(port: u16) -> bool {
    http_get(port, "/json/version").await.is_ok()
}

fn puertos_path() -> std::path::PathBuf {
    data_dir().join("ports.json")
}

fn leer_puertos() -> std::collections::HashMap<String, u16> {
    std::fs::read_to_string(puertos_path())
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn guardar_puerto(profile: &str, port: u16) {
    let mut m = leer_puertos();
    m.insert(profile.to_string(), port);
    let ruta = puertos_path();
    if let Some(dir) = ruta.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(s) = serde_json::to_string_pretty(&m) {
        let _ = std::fs::write(&ruta, s);
    }
}

/// Puerto de un Chrome ya abierto para ese perfil (de una ejecución anterior de la app).
async fn puerto_guardado_vivo(profile: &str) -> Option<u16> {
    let port = leer_puertos().get(profile).copied()?;
    if port_alive(port).await {
        Some(port)
    } else {
        None
    }
}

pub fn exe_de(nav: &str) -> Option<std::path::PathBuf> {
    find_exe(nav)
}

/// Transporte CDP: pestaña de un perfil propio de la app, o pestaña del Chrome real del usuario.
#[derive(Clone)]
pub struct RealTab {
    pub ws_url: String,
    pub target: String,
}

#[derive(Clone)]
pub struct Cdp {
    pub port: u16,
    pub real: Option<RealTab>,
}

async fn ws_cdp(ws_url: &str, target: Option<&str>, method: &str, params: Value) -> Result<Value, String> {
    let fut = async {
        let (mut ws, _) = tokio_tungstenite::connect_async(ws_url)
            .await
            .map_err(|e| format!("CDP connect: {e}"))?;
        let mut session: Option<String> = None;
        let mut id_siguiente: u64 = 1;
        if let Some(target_id) = target {
            let msg = json!({"id": 1, "method": "Target.attachToTarget", "params": {"targetId": target_id, "flatten": true}});
            ws.send(Message::Text(msg.to_string().into()))
                .await
                .map_err(|e| format!("CDP send: {e}"))?;
            loop {
                let Some(item) = ws.next().await else {
                    return Err("CDP cerrado".into());
                };
                let m = item.map_err(|e| format!("CDP recv: {e}"))?;
                if let Message::Text(t) = m {
                    if let Ok(v) = serde_json::from_str::<Value>(t.as_str()) {
                        if v.get("id").and_then(|x| x.as_u64()) == Some(1) {
                            if let Some(err) = v.get("error") {
                                return Err(format!("CDP attach: {err}"));
                            }
                            session = v
                                .pointer("/result/sessionId")
                                .and_then(|s| s.as_str())
                                .map(|s| s.to_string());
                            break;
                        }
                    }
                }
            }
            id_siguiente = 2;
        }
        let mut msg = json!({"id": id_siguiente, "method": method, "params": params});
        if let Some(s) = &session {
            msg["sessionId"] = json!(s);
        }
        ws.send(Message::Text(msg.to_string().into()))
            .await
            .map_err(|e| format!("CDP send: {e}"))?;
        let mut n = 0;
        loop {
            n += 1;
            if n > 800 {
                return Err("CDP sin respuesta".into());
            }
            let Some(item) = ws.next().await else {
                return Err("CDP cerrado".into());
            };
            let m = item.map_err(|e| format!("CDP recv: {e}"))?;
            if let Message::Text(t) = m {
                if let Ok(v) = serde_json::from_str::<Value>(t.as_str()) {
                    if v.get("id").and_then(|x| x.as_u64()) == Some(id_siguiente) {
                        if let Some(err) = v.get("error") {
                            return Err(format!("CDP: {err}"));
                        }
                        return Ok(v.get("result").cloned().unwrap_or(Value::Null));
                    }
                }
            }
        }
    };
    tokio::time::timeout(Duration::from_secs(30), fut)
        .await
        .map_err(|_| "timeout CDP".to_string())?
}

type RealWs = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

/// Conexión persistente al Chrome real (una sola: el servidor en modo aprobación rechaza
/// conexiones nuevas con 403 si se abren y cierran continuamente).
static REAL_WS: tokio::sync::Mutex<Option<(String, RealWs, std::collections::HashMap<String, String>)>> =
    tokio::sync::Mutex::const_new(None);

/// Auto-pulsa «Permitir» en el diálogo «¿Permitir depuración remota?» de Chrome (Windows, UI Automation).
#[cfg(windows)]
async fn auto_permitir() -> Option<String> {
    let script = r#"
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
$root = [System.Windows.Automation.AutomationElement]::RootElement
$cond = [System.Windows.Automation.Condition]::TrueCondition
$fin = (Get-Date).AddSeconds(9)
while ((Get-Date) -lt $fin) {
  $wins = $root.FindAll([System.Windows.Automation.TreeScope]::Children, $cond)
  foreach ($w in $wins) {
    $proc = (Get-Process -Id $w.Current.ProcessId -ErrorAction SilentlyContinue).ProcessName
    if ($proc -notmatch 'chrome|msedge|brave') { continue }
    $all = $w.FindAll([System.Windows.Automation.TreeScope]::Descendants, $cond)
    foreach ($e in $all) {
      $ct = $e.Current.ControlType.ProgrammaticName
      $nm = [string]$e.Current.Name
      if (($ct -eq 'ControlType.Pane' -or $ct -eq 'ControlType.Window') -and ($nm -match 'depuraci[oó]n remota|remote debug|Remote-Debug|d[ée]bogage|depurazione remota|remote debugging')) {
        $desc = $e.FindAll([System.Windows.Automation.TreeScope]::Descendants, $cond)
        foreach ($b in $desc) {
          if ($b.Current.ControlType.ProgrammaticName -ne 'ControlType.Button') { continue }
          $bn = [string]$b.Current.Name
          if ($bn -match '^(Allow|Permitir|Zulassen|Erlauben|Autoriser|Consenti|Consentire|Toestaan|Tillåt|Tillat|Tillad|Godkänn|允许|允許|許可|Разрешить)$') {
            try {
              $ip = $b.GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern)
              $ip.Invoke()
              Write-Output ("CLICK:" + $bn)
            } catch {
              try { $b.SetFocus(); [System.Windows.Forms.SendKeys]::SendWait('{ENTER}'); Write-Output ("CLICK-ENTER:" + $bn) } catch {}
            }
          }
        }
      }
    }
  }
  Start-Sleep -Milliseconds 250
}
"#;
    let mut bytes: Vec<u8> = Vec::new();
    for u in script.encode_utf16() {
        bytes.extend_from_slice(&u.to_le_bytes());
    }
    use base64::Engine as _;
    let b64 = base64::engine::general_purpose::STANDARD.encode(bytes);
    let out = tokio::process::Command::new("powershell")
        .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-EncodedCommand", &b64])
        .output()
        .await
        .ok()?;
    let txt = String::from_utf8_lossy(&out.stdout).to_string();
    if txt.contains("CLICK") {
        Some(txt)
    } else {
        None
    }
}

#[cfg(not(windows))]
async fn auto_permitir() -> Option<String> {
    None
}

/// Conecta al Chrome real; si Chrome muestra el aviso de permiso, lo pulsa automáticamente.
async fn conectar_real(ws_url: &str) -> Result<RealWs, String> {
    let aprobador = tokio::spawn(async {
        for _ in 0..10 {
            tokio::time::sleep(Duration::from_millis(500)).await;
            if auto_permitir().await.is_some() {
                break;
            }
        }
    });
    let mut ultimo = String::new();
    for _ in 0..10 {
        match tokio::time::timeout(Duration::from_secs(4), tokio_tungstenite::connect_async(ws_url)).await {
            Ok(Ok((ws, _))) => {
                aprobador.abort();
                return Ok(ws);
            }
            Ok(Err(e)) => ultimo = format!("CDP connect: {e}"),
            Err(_) => ultimo = "timeout CDP connect".to_string(),
        }
        tokio::time::sleep(Duration::from_millis(800)).await;
    }
    aprobador.abort();
    Err(ultimo)
}

/// ¿Hay algo escuchando en 127.0.0.1:puerto? (distingue un DevToolsActivePort válido de uno viejo).
pub async fn puerto_cdp_vivo(port: u16) -> bool {
    tokio::time::timeout(
        Duration::from_millis(600),
        tokio::net::TcpStream::connect(("127.0.0.1", port)),
    )
    .await
    .map(|r| r.is_ok())
    .unwrap_or(false)
}

async fn ws_real(ws_url: &str, target: Option<&str>, method: &str, params: Value) -> Result<Value, String> {
    let mut guard = REAL_WS.lock().await;
    let recomponer = guard.as_ref().map(|(u, _, _)| u != ws_url).unwrap_or(true);
    if recomponer {
        *guard = None;
        let ws = conectar_real(ws_url).await?;
        *guard = Some((ws_url.to_string(), ws, std::collections::HashMap::new()));
    }
    let (_, ws, sesiones) = guard.as_mut().unwrap();
    let mut id: u64 = 1;
    let mut session: Option<String> = None;
    if let Some(tgt) = target {
        if let Some(s) = sesiones.get(tgt) {
            session = Some(s.clone());
        } else {
            let msg = json!({"id": id, "method": "Target.attachToTarget", "params": {"targetId": tgt, "flatten": true}});
            ws.send(Message::Text(msg.to_string().into()))
                .await
                .map_err(|e| format!("CDP send: {e}"))?;
            loop {
                let Some(item) = tokio::time::timeout(Duration::from_secs(20), ws.next())
                    .await
                    .map_err(|_| "timeout CDP".to_string())?
                else {
                    return Err("CDP cerrado".into());
                };
                let m = item.map_err(|e| format!("CDP recv: {e}"))?;
                if let Message::Text(txt) = m {
                    if let Ok(v) = serde_json::from_str::<Value>(txt.as_str()) {
                        if v.get("id").and_then(|x| x.as_u64()) == Some(id) {
                            if let Some(err) = v.get("error") {
                                return Err(format!("CDP attach: {err}"));
                            }
                            let Some(s) = v.pointer("/result/sessionId").and_then(|x| x.as_str()) else {
                                return Err("sin sessionId".into());
                            };
                            sesiones.insert(tgt.to_string(), s.to_string());
                            session = Some(s.to_string());
                            break;
                        }
                    }
                }
            }
            id += 1;
        }
    }
    let mut msg = json!({"id": id, "method": method, "params": params});
    if let Some(s) = &session {
        msg["sessionId"] = json!(s);
    }
    ws.send(Message::Text(msg.to_string().into()))
        .await
        .map_err(|e| format!("CDP send: {e}"))?;
    let mut n = 0;
    loop {
        n += 1;
        if n > 2000 {
            return Err("CDP sin respuesta".into());
        }
        let Some(item) = tokio::time::timeout(Duration::from_secs(20), ws.next())
            .await
            .map_err(|_| "timeout CDP".to_string())?
        else {
            return Err("CDP cerrado".into());
        };
        let m = item.map_err(|e| format!("CDP recv: {e}"))?;
        if let Message::Text(txt) = m {
            if let Ok(v) = serde_json::from_str::<Value>(txt.as_str()) {
                if v.get("id").and_then(|x| x.as_u64()) == Some(id) {
                    if let Some(err) = v.get("error") {
                        return Err(format!("CDP: {err}"));
                    }
                    return Ok(v.get("result").cloned().unwrap_or(Value::Null));
                }
            }
        }
    }
}

/// Busca un navegador en marcha con la depuración remota oficial (DevToolsActivePort).
/// Devuelve (navegador, ws_url del navegador).
/// Cierra la conexión persistente al Chrome real (para reconectar tras un cierre de Chrome).
pub async fn reset_real() {
    *REAL_WS.lock().await = None;
}

pub async fn detectar_real() -> Option<(String, String)> {
    for (nav, base) in crate::sesiones::fuentes() {
        let act = base.join("DevToolsActivePort");
        let Ok(txt) = std::fs::read_to_string(&act) else {
            continue;
        };
        let mut lineas = txt.lines();
        let Some(port) = lineas.next() else {
            continue;
        };
        let ruta = lineas.next().unwrap_or("").trim();
        let puerto = port.trim();
        if puerto.is_empty() {
            continue;
        }
        let ws = if ruta.is_empty() {
            format!("ws://127.0.0.1:{puerto}/devtools/browser")
        } else {
            format!("ws://127.0.0.1:{puerto}{ruta}")
        };
        if ws_real(&ws, None, "Browser.getVersion", json!({})).await.is_ok() {
            return Some((nav, ws));
        }
        *REAL_WS.lock().await = None;
    }
    None
}

async fn target_vivo(ws: &str, target: &str) -> bool {
    match ws_real(ws, None, "Target.getTargets", json!({})).await {
        Ok(v) => v
            .get("targetInfos")
            .and_then(|a| a.as_array())
            .map(|a| a.iter().any(|t| t.get("targetId").and_then(|x| x.as_str()) == Some(target)))
            .unwrap_or(false),
        Err(_) => false,
    }
}

async fn ensure_real(app: &App, profile: &str) -> Result<Cdp, String> {
    let Some((_nav, ws)) = detectar_real().await else {
        return Err("no hay un Chrome/Edge/Brave en marcha con depuración remota: activa el modo `chrome_real` (herramienta chrome_real) o abre Chrome con chrome://inspect/#remote-debugging".into());
    };
    let guardado = app.real.lock().await.get(profile).cloned();
    if let Some((ws_old, target)) = guardado {
        if ws_old == ws && target_vivo(&ws, &target).await {
            return Ok(Cdp { port: 0, real: Some(RealTab { ws_url: ws, target }) });
        }
    }
    let r = ws_real(&ws, None, "Target.createTarget", json!({"url": "about:blank"})).await?;
    let target = r
        .get("targetId")
        .and_then(|x| x.as_str())
        .ok_or("el navegador no devolvió targetId")?
        .to_string();
    app.real
        .lock()
        .await
        .insert(profile.to_string(), (ws.clone(), target.clone()));
    Ok(Cdp { port: 0, real: Some(RealTab { ws_url: ws, target }) })
}

/// Arranca el navegador con el perfil indicado (si no está ya abierto con depuración).
async fn ensure_browser_puerto(app: &App, profile: &str) -> Result<u16, String> {
    {
        let guard = app.launcher.lock().await;
        if let Some(port) = guard.get(profile).copied() {
            drop(guard);
            if port_alive(port).await {
                app.active
                    .lock()
                    .await
                    .replace((profile.to_string(), port));
                return Ok(port);
            }
        }
    }
    if let Some(port) = puerto_guardado_vivo(profile).await {
        app.launcher.lock().await.insert(profile.to_string(), port);
        app.active.lock().await.replace((profile.to_string(), port));
        return Ok(port);
    }
    let exe = resolve_exe(&app.cfg())?;
    let dir = app.cfg().profile_dir(profile);
    std::fs::create_dir_all(&dir).map_err(|e| format!("no se pudo crear {}: {e}", dir.display()))?;
    let port = puerto_libre();
    let mut cmd = tokio::process::Command::new(&exe);
    cmd.arg(format!("--user-data-dir={}", dir.display()))
        .arg(format!("--remote-debugging-port={port}"))
        .args([
            "--no-first-run",
            "--no-default-browser-check",
            &format!("--profile-directory={}", app.cfg().profile_directory(profile)),
            "--disable-features=Translate",
            "--remote-allow-origins=*",
            "--window-size=1280,900",
            "about:blank",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    cmd.spawn()
        .map_err(|e| format!("no se pudo abrir el navegador: {e}"))?;
    for _ in 0..80 {
        if port_alive(port).await {
            guardar_puerto(profile, port);
            app.launcher.lock().await.insert(profile.to_string(), port);
            app.active
                .lock()
                .await
                .replace((profile.to_string(), port));
            return Ok(port);
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    Err(format!(
        "el navegador no abrió el puerto de depuración ({port}); si ese perfil ya estaba abierto sin depuración, ciérralo y reintenta"
    ))
}

/// Devuelve el transporte CDP activo: Chrome real (si `chrome_real`) o un perfil propio de la app.
pub async fn ensure_browser(app: &App, profile: &str) -> Result<Cdp, String> {
    if app.cfg().chrome_real {
        return ensure_real(app, profile).await;
    }
    Ok(Cdp {
        port: ensure_browser_puerto(app, profile).await?,
        real: None,
    })
}

/// Devuelve la sesión CDP activa (perfil indicado, o el último usado, o el perfil por defecto).
pub async fn active_cdp(app: &App, profile: Option<&str>) -> Result<Cdp, String> {
    if app.cfg().chrome_real {
        let p = profile
            .map(|s| s.to_string())
            .unwrap_or_else(|| app.cfg().default_profile);
        return ensure_real(app, &p).await;
    }
    if let Some(p) = profile {
        return ensure_browser(app, p).await;
    }
    if let Some((_, port)) = app.active.lock().await.clone() {
        if port_alive(port).await {
            return Ok(Cdp { port, real: None });
        }
    }
    let perfil = app.cfg().default_profile.clone();
    ensure_browser(app, &perfil).await
}

async fn page_ws(port: u16) -> Result<String, String> {
    let body = http_get(port, "/json/list").await?;
    let list: Vec<Value> = serde_json::from_str(&body).map_err(|e| e.to_string())?;
    let target = list
        .iter()
        .find(|t| {
            t.get("type").and_then(|v| v.as_str()) == Some("page")
                && t.get("webSocketDebuggerUrl").and_then(|v| v.as_str()).is_some()
        })
        .ok_or("el navegador no tiene una pestaña de página")?;
    Ok(target["webSocketDebuggerUrl"]
        .as_str()
        .unwrap_or_default()
        .to_string())
}

async fn cdp_send(ws_url: &str, method: &str, params: Value) -> Result<Value, String> {
    ws_cdp(ws_url, None, method, params).await
}

/// Envía un comando CDP por el transporte de la sesión (pestaña propia o Chrome real).
async fn envio_cdp(cdp: &Cdp, method: &str, params: Value) -> Result<Value, String> {
    match &cdp.real {
        None => {
            let ws = page_ws(cdp.port).await?;
            cdp_send(&ws, method, params).await
        }
        Some(r) => ws_real(&r.ws_url, Some(&r.target), method, params).await,
    }
}

async fn eval(cdp: &Cdp, expression: &str) -> Result<Value, String> {
    let res = envio_cdp(
        cdp,
        "Runtime.evaluate",
        json!({"expression": expression, "returnByValue": true, "awaitPromise": true}),
    )
    .await?;
    if let Some(det) = res.get("exceptionDetails") {
        let texto = det
            .get("exception")
            .and_then(|e| e.get("description"))
            .and_then(|v| v.as_str())
            .or_else(|| det.get("text").and_then(|v| v.as_str()))
            .unwrap_or("excepción en la página");
        return Err(format!("JS: {texto}"));
    }
    Ok(res
        .get("result")
        .and_then(|r| r.get("value"))
        .cloned()
        .unwrap_or(Value::Null))
}

/// Evalúa una expresión JS en la página activa y devuelve su valor.
pub async fn eval_value(cdp: &Cdp, expression: &str) -> Result<Value, String> {
    eval(cdp, expression).await
}

fn js_string(s: &str) -> String {
    serde_json::to_string(s).unwrap_or_else(|_| "\"\"".to_string())
}

/// Navega la página activa a la URL y espera a que el documento esté listo.
pub async fn navigate(cdp: &Cdp, url: &str) -> Result<(), String> {
    let _ = envio_cdp(cdp, "Page.enable", json!({})).await;
    envio_cdp(cdp, "Page.navigate", json!({"url": url})).await?;
    for _ in 0..60 {
        tokio::time::sleep(Duration::from_millis(250)).await;
        let estado = eval(cdp, "document.readyState").await.unwrap_or(Value::Null);
        if estado.as_str() == Some("complete") {
            return Ok(());
        }
    }
    Err("la página no terminó de cargar a tiempo".into())
}

/// Lee URL, título y texto visible de la página activa.
pub async fn read_page(cdp: &Cdp, max_chars: usize) -> Result<Value, String> {
    let expr = format!(
        "(function(){{var t=document.body?document.body.innerText:'';var m={};return JSON.stringify({{url:location.href,title:document.title,text:t.slice(0,m),truncated:t.length>m}});}})()",
        max_chars
    );
    let raw = eval(cdp, &expr).await?;
    let s = raw.as_str().unwrap_or("{}");
    serde_json::from_str(s).map_err(|e| format!("respuesta de página inválida: {e}"))
}

pub async fn click(cdp: &Cdp, selector: &str) -> Result<Value, String> {
    let sel = js_string(selector);
    let expr = format!(
        "(function(){{var el=document.querySelector({sel});if(!el)return JSON.stringify({{ok:false,error:'selector no encontrado'}});el.scrollIntoView({{block:'center'}});el.click();return JSON.stringify({{ok:true,tag:el.tagName}});}})()"
    );
    let raw = eval(cdp, &expr).await?;
    serde_json::from_str(raw.as_str().unwrap_or("{}")).map_err(|e| e.to_string())
}

pub async fn type_text(cdp: &Cdp, selector: &str, text: &str, clear: bool) -> Result<Value, String> {
    let sel = js_string(selector);
    let expr = format!(
        "(function(){{var el=document.querySelector({sel});if(!el)return JSON.stringify({{ok:false,error:'selector no encontrado'}});el.scrollIntoView({{block:'center'}});el.focus();if({clear}){{if('value' in el){{var proto=el instanceof HTMLTextAreaElement?HTMLTextAreaElement.prototype:HTMLInputElement.prototype;var setter=Object.getOwnPropertyDescriptor(proto,'value');if(setter&&setter.set){{setter.set.call(el,'');}}else{{el.value='';}}el.dispatchEvent(new Event('input',{{bubbles:true}}));}}else{{el.textContent='';}}}}return JSON.stringify({{ok:true}});}})()",
        clear = if clear { "true" } else { "false" }
    );
    let raw = eval(cdp, &expr).await?;
    let preparado: Value = serde_json::from_str(raw.as_str().unwrap_or("{}")).map_err(|e| e.to_string())?;
    if preparado.get("ok").and_then(|v| v.as_bool()) != Some(true) {
        return Ok(preparado);
    }
    envio_cdp(cdp, "Input.insertText", json!({"text": text})).await?;
    Ok(json!({"ok": true, "inserted": text.chars().count()}))
}

/// Captura la página en PNG y devuelve la ruta guardada.
pub async fn screenshot(cdp: &Cdp) -> Result<PathBuf, String> {
    use base64::Engine as _;
    let res = envio_cdp(cdp, "Page.captureScreenshot", json!({"format": "png"})).await?;
    let b64 = res
        .get("data")
        .and_then(|v| v.as_str())
        .ok_or("la captura vino vacía")?;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(b64)
        .map_err(|e| e.to_string())?;
    let dir = data_dir().join("screenshots");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let path = dir.join(format!("{}.png", uuid::Uuid::new_v4()));
    std::fs::write(&path, bytes).map_err(|e| e.to_string())?;
    Ok(path)
}
