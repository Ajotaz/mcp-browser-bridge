use crate::config::{data_dir, Config};
use crate::App;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

/// Bases de datos de usuario de los navegadores Chromium instalados.
pub(crate) fn fuentes() -> Vec<(String, PathBuf)> {
    let mut out = Vec::new();
    if cfg!(windows) {
        if let Some(base) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) {
            for (nav, rel) in [
                ("chrome", r"Google\Chrome\User Data"),
                ("edge", r"Microsoft\Edge\User Data"),
                ("brave", r"BraveSoftware\Brave-Browser\User Data"),
            ] {
                let p = base.join(rel);
                if p.exists() {
                    out.push((nav.to_string(), p));
                }
            }
        }
    } else if cfg!(target_os = "macos") {
        if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
            for (nav, rel) in [
                ("chrome", "Library/Application Support/Google/Chrome"),
                ("edge", "Library/Application Support/Microsoft Edge"),
                ("brave", "Library/Application Support/BraveSoftware/Brave-Browser"),
            ] {
                let p = home.join(rel);
                if p.exists() {
                    out.push((nav.to_string(), p));
                }
            }
        }
    } else if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
        for (nav, rel) in [
            ("chrome", ".config/google-chrome"),
            ("edge", ".config/microsoft-edge"),
            ("brave", ".config/BraveSoftware/Brave-Browser"),
        ] {
            let p = home.join(rel);
            if p.exists() {
                out.push((nav.to_string(), p));
            }
        }
    }
    out
}

fn leer_local_state(base: &Path) -> Value {
    std::fs::read_to_string(base.join("Local State"))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or(Value::Null)
}

/// Lista las sesiones/perfiles existentes que el usuario puede importar.
pub fn listar() -> Value {
    let mut sesiones: Vec<Value> = Vec::new();
    for (nav, base) in fuentes() {
        let ls = leer_local_state(&base);
        if let Some(ic) = ls.pointer("/profile/info_cache").and_then(|v| v.as_object()) {
            for (dir, info) in ic {
                let carpeta = base.join(dir);
                if !carpeta.exists() {
                    continue;
                }
                let cookies = carpeta.join("Network").join("Cookies");
                sesiones.push(json!({
                    "navegador": nav,
                    "dir": dir,
                    "nombre": info.get("name").and_then(|v| v.as_str()).unwrap_or(dir),
                    "correo": info.get("user_name").and_then(|v| v.as_str()).unwrap_or(""),
                    "tiene_cookies": cookies.exists(),
                    "ruta": base.display().to_string()
                }));
            }
        }
    }
    json!({"ok": true, "sesiones": sesiones})
}

fn copiar_dir(origen: &Path, destino: &Path, profundidad: usize) -> Result<(), String> {
    if profundidad > 6 {
        return Ok(());
    }
    std::fs::create_dir_all(destino).map_err(|e| e.to_string())?;
    for entrada in std::fs::read_dir(origen).map_err(|e| e.to_string())? {
        let Ok(entrada) = entrada else { continue };
        let nombre = entrada.file_name();
        let src = entrada.path();
        // Se ignoran bases de datos bloqueadas y ficheros volátiles.
        let nombre_txt = nombre.to_string_lossy();
        if nombre_txt.ends_with("-journal") || nombre_txt.ends_with("-wal") || nombre_txt.ends_with("-shm") {
            continue;
        }
        let dst = destino.join(&nombre);
        if src.is_dir() {
            copiar_dir(&src, &dst, profundidad + 1)?;
        } else if src.is_file() {
            let _ = std::fs::copy(&src, &dst);
        }
    }
    Ok(())
}

fn contar_y_filtrar_cookies(ruta: &Path, sitios: Option<&[String]>) -> Result<(usize, usize), String> {
    if !ruta.exists() {
        return Ok((0, 0));
    }
    let conn = rusqlite::Connection::open(ruta).map_err(|e| format!("Cookies: {e}"))?;
    let mut stmt = conn
        .prepare("SELECT rowid, host_key FROM cookies")
        .map_err(|e| e.to_string())?;
    let filas: Vec<(i64, String)> = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .map_err(|e| e.to_string())?
        .filter_map(|r| r.ok())
        .collect();
    let total = filas.len();
    let Some(sitios) = sitios.filter(|s| !s.is_empty()) else {
        return Ok((total, total));
    };
    let permitidos: Vec<String> = sitios.iter().map(|s| s.trim().to_ascii_lowercase()).filter(|s| !s.is_empty()).collect();
    let mut conservadas = 0usize;
    for (rowid, host) in &filas {
        let h = host.trim_start_matches('.').to_ascii_lowercase();
        let vale = permitidos.iter().any(|s| {
            h == *s || h.ends_with(&format!(".{s}")) || s.ends_with(&format!(".{h}"))
        });
        if vale {
            conservadas += 1;
        } else {
            let _ = conn.execute("DELETE FROM cookies WHERE rowid = ?1", [rowid]);
        }
    }
    Ok((conservadas, total))
}

#[cfg(windows)]
fn crear_enlace(link: &Path, target: &Path) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    if link.exists() {
        let _ = std::fs::remove_dir(link);
    }
    if let Some(p) = link.parent() {
        let _ = std::fs::create_dir_all(p);
    }
    let out = std::process::Command::new("cmd")
        .args([
            "/C",
            "mklink",
            "/J",
            &link.display().to_string(),
            &target.display().to_string(),
        ])
        .creation_flags(0x0800_0000)
        .output()
        .map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(format!("mklink /J falló: {}", String::from_utf8_lossy(&out.stderr)));
    }
    Ok(())
}

#[cfg(not(windows))]
fn crear_enlace(link: &Path, target: &Path) -> Result<(), String> {
    if let Some(p) = link.parent() {
        let _ = std::fs::create_dir_all(p);
    }
    std::os::unix::fs::symlink(target, link).map_err(|e| e.to_string())
}

/// Modo directo: la app usa el User Data real del navegador del usuario (sesión existente, sin
/// copiar cookies) a través de un enlace de directorio, con la subcarpeta del perfil elegido.
fn importar_directo(
    app: &App,
    navegador: &str,
    dir: &str,
    base: &Path,
    origen: &Path,
    destino: &str,
    asignar: Option<&[String]>,
) -> Result<Value, String> {
    let enlace = data_dir().join("vinc").join(destino);
    crear_enlace(&enlace, base)?;
    let mut cfg = app.cfg();
    cfg.profiles.insert(destino.to_string(), enlace.display().to_string());
    cfg.profile_dirs.insert(destino.to_string(), dir.to_string());
    if let Some(hosts) = asignar.filter(|a| !a.is_empty()) {
        for h in hosts {
            let h = h.trim();
            if !h.is_empty() {
                cfg.site_profiles.insert(h.to_string(), destino.to_string());
            }
        }
    }
    cfg.save();
    *app.cfg.write().unwrap() = cfg;
    let _ = origen;
    Ok(json!({
        "ok": true,
        "modo": "directo",
        "navegador": navegador,
        "origen": dir,
        "destino": destino,
        "perfil": enlace.display().to_string(),
        "user_data": base.display().to_string(),
        "nota": "La app usará tu perfil real: cierra Chrome si está abierto y vuelve a abrir el navegador desde la app."
    }))
}

/// Importa un perfil/sesión existente del navegador del usuario al perfil de la app.
pub fn importar(
    app: &App,
    navegador: &str,
    dir: &str,
    destino: &str,
    modo: &str,
    sitios: Option<&[String]>,
    asignar: Option<&[String]>,
) -> Result<Value, String> {
    let nav = navegador.to_ascii_lowercase();
    let Some((_, base)) = fuentes().into_iter().find(|(n, _)| *n == nav) else {
        return Err(format!("navegador no encontrado: {navegador} (chrome, edge o brave)"));
    };
    let origen = base.join(dir);
    if dir.contains("..") || dir.contains('/') || dir.contains('\\') || !origen.is_dir() {
        return Err(format!("perfil de origen no válido: {dir}"));
    }
    // Si el perfil está abierto en el navegador, Windows bloquea la base de cookies: mejor avisar
    // antes de tocar el destino que fallar a mitad de copia.
    let cookies_origen = origen.join("Network").join("Cookies");
    if cookies_origen.exists() {
        if let Err(e) = std::fs::File::open(&cookies_origen) {
            return Err(format!(
                "no se pudo leer la sesión del perfil '{dir}' de {nav} (¿está abierto en el navegador?): {e}. Cierra esa ventana o elige otro perfil."
            ));
        }
    }
    let destino = if destino.trim().is_empty() { "default" } else { destino.trim() };
    if modo == "directo" {
        return importar_directo(app, &nav, dir, &base, &origen, destino, asignar);
    }
    let cfg = app.cfg();
    let dir_destino = cfg.profile_dir(destino);
    let bajo_datos = dir_destino.starts_with(data_dir().join("profiles"));
    if dir_destino.exists() && dir_destino.read_dir().map(|mut d| d.next().is_some()).unwrap_or(false) {
        if !bajo_datos {
            return Err(format!(
                "el perfil de destino '{}' (carpeta configurada por el usuario) ya existe y no está vacío; vacíalo o usa otro nombre",
                destino
            ));
        }
        std::fs::remove_dir_all(&dir_destino).map_err(|e| format!("no se pudo limpiar el destino: {e}"))?;
    }
    std::fs::create_dir_all(&dir_destino).map_err(|e| e.to_string())?;
    // 1) Local State: la clave de cifrado de cookies del navegador del usuario.
    let local_state = base.join("Local State");
    if local_state.is_file() {
        std::fs::copy(&local_state, dir_destino.join("Local State")).map_err(|e| e.to_string())?;
    }
    // 2) Datos del perfil (sin cachés): sesiones, cookies, almacenamiento y preferencias.
    let perfil_dest = dir_destino.join("Default");
    std::fs::create_dir_all(&perfil_dest).map_err(|e| e.to_string())?;
    let archivos = ["Preferences", "Secure Preferences", "Web Data", "Login Data", "History", "Bookmarks"];
    for a in archivos {
        let s = origen.join(a);
        if s.is_file() {
            let _ = std::fs::copy(&s, perfil_dest.join(a));
        }
    }
    for d in ["Network", "Local Storage", "Session Storage", "Service Worker"] {
        let s = origen.join(d);
        if s.is_dir() {
            copiar_dir(&s, &perfil_dest.join(d), 0)?;
        }
    }
    // 3) Filtro de sesiones por sitios: solo se conservan las cookies de los dominios elegidos.
    let cookies = perfil_dest.join("Network").join("Cookies");
    let (conservadas, total) =
        contar_y_filtrar_cookies(&cookies, sitios).map_err(|e| format!("cookies: {e}"))?;
    // 4) Opcional: asignar el perfil importado a unos sitios.
    if let Some(hosts) = asignar.filter(|a| !a.is_empty()) {
        let mut nuevo = app.cfg();
        for h in hosts {
            let h = h.trim();
            if !h.is_empty() {
                nuevo.site_profiles.insert(h.to_string(), destino.to_string());
            }
        }
        nuevo.save();
        *app.cfg.write().unwrap() = nuevo;
    }
    let _ = Config::load();
    Ok(json!({
        "ok": true,
        "navegador": nav,
        "origen": dir,
        "destino": destino,
        "perfil": dir_destino.display().to_string(),
        "cookies_conservadas": conservadas,
        "cookies_totales": total
    }))
}

/// Activa la depuración remota oficial de Chrome (pref `devtools.remote_debugging.user-enabled`)
/// y lanza el navegador si no está abierto, para poder usar la sesión real del usuario.
pub async fn activar_depuracion(navegador: &str) -> Result<Value, String> {
    let nav = navegador.to_ascii_lowercase();
    let Some((_, base)) = fuentes().into_iter().find(|(n, _)| *n == nav) else {
        return Err(format!("navegador no encontrado: {navegador} (chrome, edge o brave)"));
    };
    let ls = base.join("Local State");
    let mut perfil_usado: Option<String> = None;
    if ls.exists() {
        let texto = std::fs::read_to_string(&ls).map_err(|e| format!("Local State: {e}"))?;
        let mut estado: Value = serde_json::from_str(&texto).map_err(|e| format!("Local State: {e}"))?;
        perfil_usado = estado
            .pointer("/profile/last_used")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string());
        let ya = estado
            .pointer("/devtools/remote_debugging/user-enabled")
            .and_then(|v| v.as_bool());
        if ya == Some(false) {
            return Err("la depuración remota está desactivada a propósito: actívala en chrome://inspect/#remote-debugging".into());
        }
        if ya != Some(true) {
            if let Some(obj) = estado.as_object_mut() {
                let dev = obj.entry("devtools").or_insert_with(|| json!({}));
                if let Some(d) = dev.as_object_mut() {
                    let rd = d.entry("remote_debugging").or_insert_with(|| json!({}));
                    if let Some(r) = rd.as_object_mut() {
                        r.insert("user-enabled".into(), json!(true));
                    }
                }
            }
            let bak = base.join("Local State.mgbak");
            if !bak.exists() {
                let _ = std::fs::copy(&ls, &bak);
            }
            std::fs::write(&ls, serde_json::to_string(&estado).unwrap_or_default())
                .map_err(|e| format!("no se pudo escribir Local State: {e}"))?;
        }
    }
    let act = base.join("DevToolsActivePort");
    let mut lanzado = false;
    if act.exists() {
        let puerto = std::fs::read_to_string(&act)
            .ok()
            .and_then(|txt| txt.lines().next().map(|l| l.trim().parse::<u16>().ok()))
            .flatten()
            .unwrap_or(0);
        let escucha = if puerto > 0 {
            crate::browser::puerto_cdp_vivo(puerto).await
        } else {
            false
        };
        if !escucha {
            let _ = std::fs::remove_file(&act);
        }
    }
    if !act.exists() {
        if let Some(exe) = crate::browser::exe_de(&nav) {
            let mut cmd = std::process::Command::new(exe);
            // Abrir directamente la ventana de navegador del último perfil usado (evita el
            // selector de perfiles, donde Chrome no tiene "last active browser" y deniega la conexión).
            if let Some(perfil) = perfil_usado.filter(|p| !p.trim().is_empty()) {
                cmd.arg(format!("--profile-directory={perfil}"));
            }
            let _ = cmd.spawn();
            lanzado = true;
            for _ in 0..40 {
                tokio::time::sleep(std::time::Duration::from_millis(500)).await;
                if act.exists() {
                    break;
                }
            }
        }
    }
    let ws = crate::browser::detectar_real().await.map(|(_, w)| w);
    Ok(json!({
        "ok": ws.is_some(),
        "navegador": nav,
        "lanzado": lanzado,
        "endpoint": ws,
        "nota": if ws.is_some() { "Chrome real listo con depuración remota; la app usará su sesión." } else { "Chrome debe estar abierto; si no aparece el endpoint, abre chrome://inspect/#remote-debugging y marca «Allow remote debugging for this browser instance»." }
    }))
}
