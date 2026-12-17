use crate::browser;
use crate::config::{data_dir, host_of};
use crate::App;
use serde_json::{json, Value};
use std::time::Duration;

fn home(platform: &str) -> Option<&'static str> {
    match platform {
        "gemini" => Some("https://gemini.google.com/app"),
        "claude" => Some("https://claude.ai/new"),
        "duckai" => Some("https://duck.ai/"),
        _ => None,
    }
}

fn jstr(s: &str) -> String {
    serde_json::to_string(s).unwrap_or_else(|_| "\"\"".into())
}

async fn evalj(cdp: &browser::Cdp, js: &str) -> Result<Value, String> {
    let v = browser::eval_value(cdp, js).await?;
    let s = v.as_str().unwrap_or("{}");
    serde_json::from_str(s).map_err(|e| format!("respuesta JS inválida: {e}"))
}

const JS_LISTAR: &str = r#"(function(){
  var plat = __PLAT__;
  var re = plat==='gemini' ? /\/app\/[A-Za-z0-9_-]{6,}/ : (plat==='claude' ? /\/chat\/[A-Za-z0-9-]{6,}/ : /\/chats?\/[A-Za-z0-9-]{4,}/);
  var out = []; var seen = {};
  document.querySelectorAll('a[href]').forEach(function(a){
    var h = a.getAttribute('href') || '';
    var m = h.match(re);
    if(!m) return;
    var abs; try { abs = new URL(h, location.origin).href; } catch(e) { return; }
    if(seen[abs]) return; seen[abs] = 1;
    var t = (a.innerText || a.textContent || '').replace(/\s+/g,' ').trim().slice(0,120);
    if(!t) t = abs;
    out.push({titulo:t, url:abs});
  });
  return JSON.stringify({url:location.href, total:out.length, conversaciones:out});
})()"#;

const JS_SCROLL: &str = r#"(function(){
  var m=0; document.querySelectorAll('*').forEach(function(e){
    if(e.scrollHeight>e.clientHeight+200 && e.scrollHeight>1200){ e.scrollTop=0; m++; }
  });
  window.scrollTo(0,0);
  return JSON.stringify({scrolled:m});
})()"#;

const JS_CUENTA: &str = r#"(function(){
  var plat=__PLAT__; var n=0;
  if(plat==='gemini'){ n=document.querySelectorAll('user-query').length + document.querySelectorAll('model-response').length; }
  else if(plat==='claude'){ n=document.querySelectorAll('[data-testid="user-message"]').length + document.querySelectorAll('[data-testid="assistant-message"]').length; }
  else { n=document.querySelectorAll('[data-testid*="message"]').length; }
  return JSON.stringify({n:n, url:location.href});
})()"#;

const JS_EXTRAER: &str = r#"(function(){
  var plat = __PLAT__;
  var NOISE = ["[class*='sr-only']","[class*='visually-hidden']","[class*='screen-reader']","[data-response-heading]","[id^='heading-']","[data-message-actions]","[data-streamdown='code-block-header']","[data-streamdown='code-block-actions']","button"];
  function limpiar(node){
    if(!node) return '';
    var c = node.cloneNode(true);
    for(var i=0;i<NOISE.length;i++){ try{ c.querySelectorAll(NOISE[i]).forEach(function(x){x.remove();}); }catch(e){} }
    c.querySelectorAll('code').forEach(function(cd){ var sp=cd.querySelectorAll('span.block'); if(sp.length>1){ var t=''; sp.forEach(function(s){ t += s.innerText + '\n'; }); cd.textContent = t.replace(/\n$/,''); } });
    var host=document.createElement('div'); host.style.cssText='position:absolute;left:-10000px;top:0;width:1000px;overflow:hidden;opacity:0;pointer-events:none'; host.appendChild(c); document.body.appendChild(host);
    var txt=(host.innerText||'').trim(); host.remove();
    txt=String(txt||'').replace(/[\uE000-\uF8FF]/g,'').replace(/\r/g,'');
    txt=txt.replace(/^(Has dicho|You said|Dijiste|Tú dijiste)\s*/i,'').replace(/^(Gemini ha dicho|Gemini said|Claude ha respondido|Claude responded)\s*/i,'');
    txt=txt.split('\n').map(function(l){return l.trim();}).filter(function(l){return l && !/^(ahora|now|just now|hace \d+.*|\d{1,2}:\d{2}(\s+\d{1,2}:\d{2})?)$/i.test(l);}).join('\n');
    var parts=txt.split(/\n{2,}/); var out=[];
    for(var j=0;j<parts.length;j++){ var p=parts[j].trim(); if(!p) continue; if(out.length && out[out.length-1].toLowerCase()===p.toLowerCase()) continue; out.push(p); }
    return out.join('\n\n').trim();
  }
  var msgs=[];
  if(plat==='gemini'){
    document.querySelectorAll('user-query, model-response').forEach(function(n){
      var esU = n.tagName.toLowerCase()==='user-query';
      var t = esU ? limpiar(n.querySelector('.query-text') || n) : limpiar(n);
      if(t) msgs.push({rol: esU ? 'usuario' : 'modelo', texto: t});
    });
  } else if(plat==='claude'){
    document.querySelectorAll('[data-testid="user-message"], [data-testid="assistant-message"]').forEach(function(n){
      var esU = n.getAttribute('data-testid')==='user-message';
      var t=limpiar(n); if(t) msgs.push({rol: esU ? 'usuario' : 'modelo', texto: t});
    });
  } else {
    document.querySelectorAll('[data-testid*="message"]').forEach(function(n){
      var id=(n.getAttribute('data-testid')||'').toLowerCase();
      var rol = /user|human|prompt/.test(id) ? 'usuario' : 'modelo';
      var t=limpiar(n); if(t) msgs.push({rol:rol, texto:t});
    });
  }
  return JSON.stringify({url:location.href, title:document.title, mensajes:msgs});
})()"#;

/// Lee toda la conversación de un chat web (o lista las conversaciones si `listar`).
pub async fn leer(
    app: &App,
    platform: &str,
    url: Option<&str>,
    listar: bool,
    profile: Option<&str>,
) -> Result<Value, String> {
    let home_url = home(platform)
        .ok_or_else(|| format!("plataforma no soportada: {platform} (usa gemini, claude o duckai)"))?;
    let host = host_of(home_url).unwrap_or_default();
    let profile = profile
        .map(|s| s.to_string())
        .unwrap_or_else(|| app.cfg().profile_for_host(&host));
    let cdp = browser::ensure_browser(app, &profile).await?;
    let destino = url.unwrap_or(home_url);
    browser::navigate(&cdp, destino).await?;
    tokio::time::sleep(Duration::from_millis(2000)).await;
    let plat_json = jstr(platform);

    if listar {
        let js = JS_LISTAR.replace("__PLAT__", &plat_json);
        let v = evalj(&cdp, &js).await?;
        return Ok(json!({
            "ok": true,
            "platform": platform,
            "url": v.get("url").and_then(|x| x.as_str()).unwrap_or(destino),
            "total": v.get("total").and_then(|x| x.as_u64()).unwrap_or(0),
            "conversaciones": v.get("conversaciones").cloned().unwrap_or(json!([]))
        }));
    }

    // Cargar el historial: subir hasta arriba varias veces hasta que el nº de mensajes se estabilice.
    let cuenta_js = JS_CUENTA.replace("__PLAT__", &plat_json);
    let mut prev = -1i64;
    let mut estables = 0;
    for _ in 0..15 {
        let _ = evalj(&cdp, JS_SCROLL).await;
        tokio::time::sleep(Duration::from_millis(700)).await;
        let n = evalj(&cdp, &cuenta_js)
            .await
            .ok()
            .and_then(|v| v.get("n").and_then(|x| x.as_i64()))
            .unwrap_or(0);
        if n == prev {
            estables += 1;
            if estables >= 3 {
                break;
            }
        } else {
            estables = 0;
            prev = n;
        }
    }

    let extract = JS_EXTRAER.replace("__PLAT__", &plat_json);
    let raw = evalj(&cdp, &extract).await?;
    let url_real = raw.get("url").and_then(|x| x.as_str()).unwrap_or(destino).to_string();
    let titulo = raw.get("title").and_then(|x| x.as_str()).unwrap_or("").to_string();
    let mensajes = raw.get("mensajes").cloned().unwrap_or(json!([]));
    let total = mensajes.as_array().map(|a| a.len()).unwrap_or(0);
    if total == 0 {
        return Err(format!(
            "no se encontraron mensajes en la conversación ({platform}); ¿la URL es de un chat abierto y con sesión iniciada?"
        ));
    }

    // Guardar transcripción en out/charla/<platform>/<ts>_<id>/transcript.md + meta.json
    let dir = data_dir()
        .join("out")
        .join("charla")
        .join(platform)
        .join(format!("{}_{}", unix_now(), &uuid::Uuid::new_v4().to_string()[..8]));
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let nombre_plataforma = match platform {
        "gemini" => "Gemini",
        "claude" => "Claude",
        "duckai" => "Duck.ai",
        _ => platform,
    };
    let mut md = String::new();
    md.push_str(&format!("# {titulo}\n\n{url_real}\n\n"));
    let mut caracteres = 0usize;
    for m in mensajes.as_array().cloned().unwrap_or_default() {
        let rol = m.get("rol").and_then(|x| x.as_str()).unwrap_or("");
        let texto = m.get("texto").and_then(|x| x.as_str()).unwrap_or("");
        let quien = if rol == "usuario" { "Usuario".to_string() } else { nombre_plataforma.to_string() };
        caracteres += texto.chars().count();
        md.push_str(&format!("## {quien}\n\n{texto}\n\n"));
    }
    std::fs::write(dir.join("transcript.md"), md).map_err(|e| e.to_string())?;
    let meta = json!({
        "url": url_real,
        "title": titulo,
        "platform": platform,
        "total": total,
        "caracteres": caracteres,
        "ts": unix_now()
    });
    std::fs::write(dir.join("meta.json"), serde_json::to_string_pretty(&meta).unwrap_or_default())
        .map_err(|e| e.to_string())?;

    Ok(json!({
        "ok": true,
        "platform": platform,
        "url": url_real,
        "title": titulo,
        "total": total,
        "caracteres": caracteres,
        "mensajes": mensajes,
        "saved": dir.display().to_string()
    }))
}

fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}
