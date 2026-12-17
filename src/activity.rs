use crate::config::data_dir;
use serde_json::{json, Value};
use std::io::Write;

pub fn ruta() -> std::path::PathBuf {
    data_dir().join("activity.log")
}

/// Registra una llamada del agente en el log compartido (MCP escribe, panel de escritorio lee).
pub fn registrar(tool: &str, ok: bool, detalle: &str) {
    let path = ruta();
    if let Some(p) = path.parent() {
        let _ = std::fs::create_dir_all(p);
    }
    let ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let limpio: String = detalle
        .chars()
        .map(|c| if c == '\n' || c == '\r' || c == '\t' { ' ' } else { c })
        .take(200)
        .collect();
    let linea = format!("{ms}\t{tool}\t{}\t{limpio}\n", if ok { "ok" } else { "err" });
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
        let _ = f.write_all(linea.as_bytes());
    }
    if let Ok(meta) = std::fs::metadata(&path) {
        if meta.len() > 400_000 {
            if let Ok(txt) = std::fs::read_to_string(&path) {
                let lineas: Vec<&str> = txt.lines().collect();
                let desde = lineas.len().saturating_sub(400);
                let _ = std::fs::write(&path, lineas[desde..].join("\n") + "\n");
            }
        }
    }
}

pub fn leer(limit: usize) -> Vec<Value> {
    let Ok(txt) = std::fs::read_to_string(ruta()) else {
        return vec![];
    };
    let lineas: Vec<&str> = txt.lines().filter(|l| !l.trim().is_empty()).collect();
    let desde = lineas.len().saturating_sub(limit);
    lineas[desde..]
        .iter()
        .filter_map(|l| {
            let mut p = l.splitn(4, '\t');
            let ms = p.next()?.parse::<u64>().ok()?;
            let tool = p.next()?;
            let ok = p.next()? == "ok";
            let detalle = p.next().unwrap_or("");
            Some(json!({"ms": ms, "tool": tool, "ok": ok, "detalle": detalle}))
        })
        .collect()
}
