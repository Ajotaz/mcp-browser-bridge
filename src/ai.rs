use crate::browser;
use crate::config::{data_dir, host_of};
use crate::App;
use serde_json::{json, Value};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Selectores medidos (en el repo privado) de cada chat web, incrustados como JSON.
struct Plat {
    id: &'static str,
    home: &'static str,
    editor: &'static str,
    send: &'static str,
    resp: &'static str,
    user: &'static str,
    stop: &'static str,
}

fn plat(id: &str) -> Option<Plat> {
    match id.to_ascii_lowercase().as_str() {
        "gemini" => Some(Plat {
            id: "gemini",
            home: "https://gemini.google.com/app",
            editor: r#"["rich-textarea .ql-editor","rich-textarea [contenteditable=\"true\"]",".ql-editor[contenteditable=\"true\"]","div[contenteditable=\"true\"][role=\"textbox\"]","div[contenteditable=\"true\"]","textarea"]"#,
            send: r#"["button.send-button","button[aria-label*=\"Send\" i]","button[aria-label*=\"Enviar\" i]"]"#,
            resp: r#"["model-response","response-container",".response-container","message-content"]"#,
            user: r#"["user-query",".user-query",".query-text"]"#,
            stop: r#"["button.stop-button","button[aria-label*=\"Stop\" i]","button[aria-label*=\"Detener\" i]"]"#,
        }),
        "claude" => Some(Plat {
            id: "claude",
            home: "https://claude.ai/new",
            editor: r#"["[data-testid=\"chat-input\"]","div[contenteditable=\"true\"][role=\"textbox\"]","div[contenteditable=\"true\"]","textarea"]"#,
            send: r#"["button[data-testid=\"chat-input-send\"]","button[aria-label*=\"Enviar\" i]","button[aria-label*=\"Send\" i]"]"#,
            resp: r#"["[data-testid=\"assistant-message\"]"]"#,
            user: r#"["[data-testid=\"user-message\"]"]"#,
            stop: r#"["button[data-testid=\"chat-input-stop\"]","button[aria-label*=\"Detener\" i]","button[aria-label*=\"Stop\" i]"]"#,
        }),
        "duckai" => Some(Plat {
            id: "duckai",
            home: "https://duck.ai/",
            editor: r#"["textarea[name=\"user-prompt\"]","[data-testid=\"duckai-chat-input\"] textarea","textarea"]"#,
            send: r#"["button[aria-label=\"Solicitar\"]","button[aria-label=\"Enviar\"]","button[aria-label*=\"Solicitar\" i]","button[aria-label*=\"Enviar\" i]"]"#,
            resp: r#"["[data-activeresponse][id*=\"-assistant-message-\"]"]"#,
            user: r#"["[data-testid=\"user-message\"]"]"#,
            stop: r#"["button[aria-label=\"Dejar de generar\"]","button[aria-label*=\"Stop\" i]","button[aria-label*=\"Detener\" i]"]"#,
        }),
        _ => None,
    }
}

const NOISE: &str = r#"["[class*='sr-only']","[class*='visually-hidden']","[class*='screen-reader']","[data-response-heading]","[id^='heading-']","[data-message-actions]","[data-streamdown='code-block-header']","[data-streamdown='code-block-actions']"]"#;

fn estado_js(p: &Plat) -> String {
    format!(
        r#"(function(){{var us={user};var n=0;for(var i=0;i<us.length;i++){{var c=document.querySelectorAll(us[i]).length;if(c>n)n=c;}}var es={editor};var ed=false;for(var i=0;i<es.length;i++){{if(document.querySelector(es[i])){{ed=true;break;}}}}return JSON.stringify({{users:n,editor:ed,ready:document.readyState}});}})()"#,
        user = p.user,
        editor = p.editor
    )
}

fn inyectar_js(p: &Plat, prompt: &str) -> String {
    let t = serde_json::to_string(prompt).unwrap_or_else(|_| "\"\"".into());
    format!(
        r#"(function(){{var sels={editor};var el=null;for(var i=0;i<sels.length;i++){{var n=document.querySelector(sels[i]);if(n){{el=n;break;}}}}if(!el)return JSON.stringify({{ok:false,error:'editor no encontrado'}});el.scrollIntoView({{block:'center'}});el.focus();var t={prompt};if('value' in el){{try{{document.execCommand('selectAll',false,null);document.execCommand('insertText',false,t);}}catch(e){{}}if(el.value===t){{el.dispatchEvent(new Event('input',{{bubbles:true}}));return JSON.stringify({{ok:true,how:'textarea-insertText',len:el.value.length}});}}var proto=el instanceof HTMLTextAreaElement?HTMLTextAreaElement.prototype:HTMLInputElement.prototype;var setter=Object.getOwnPropertyDescriptor(proto,'value');if(setter&&setter.set){{setter.set.call(el,t);}}else{{el.value=t;}}el.dispatchEvent(new Event('input',{{bubbles:true}}));return JSON.stringify({{ok:true,how:'textarea-setter',len:el.value.length}});}}try{{document.execCommand('selectAll',false,null);document.execCommand('insertText',false,t);}}catch(e){{}}var txt=(el.innerText||'').trim();if(txt.length>0){{return JSON.stringify({{ok:true,how:'contenteditable-insertText',len:txt.length}});}}el.textContent=t;el.dispatchEvent(new InputEvent('input',{{bubbles:true,inputType:'insertText',data:t}}));return JSON.stringify({{ok:true,how:'contenteditable-textContent',len:el.textContent.length}});}})()"#,
        editor = p.editor,
        prompt = t
    )
}

fn enviar_js(p: &Plat) -> String {
    format!(
        r#"(function(){{var sels={send};var btn=null;for(var i=0;i<sels.length;i++){{var ns=document.querySelectorAll(sels[i]);for(var j=ns.length-1;j>=0;j--){{var n=ns[j];var r=n.getBoundingClientRect();if(r.width>0&&r.height>0){{btn=n;break;}}}}if(btn)break;}}if(!btn)return JSON.stringify({{ok:false,error:'botón enviar no encontrado'}});if(btn.disabled||btn.getAttribute('aria-disabled')==='true')return JSON.stringify({{ok:false,error:'botón enviar deshabilitado'}});btn.click();return JSON.stringify({{ok:true}});}})()"#,
        send = p.send
    )
}

fn respuesta_js(p: &Plat) -> String {
    format!(
        r#"(function(){{var sels={resp};var cnt=0;for(var i=0;i<sels.length;i++){{var c=document.querySelectorAll(sels[i]).length;if(c>cnt)cnt=c;}}var resp=null;for(var i=0;i<sels.length;i++){{var ns=document.querySelectorAll(sels[i]);if(ns.length){{resp=ns[ns.length-1];break;}}}}var ss={stop};var hasStop=false;for(var i=0;i<ss.length;i++){{var ns=document.querySelectorAll(ss[i]);for(var j=0;j<ns.length;j++){{var n=ns[j];var r=n.getBoundingClientRect();var st=getComputedStyle(n);if(r.width>0&&r.height>0&&st.visibility!=='hidden'&&st.display!=='none'&&!n.disabled){{hasStop=true;break;}}}}if(hasStop)break;}}var txt='';if(resp){{var c=resp.cloneNode(true);var ns={noise};for(var i=0;i<ns.length;i++){{c.querySelectorAll(ns[i]).forEach(function(x){{x.remove();}});}}c.querySelectorAll('code').forEach(function(cd){{var sp=cd.querySelectorAll('span.block');if(sp.length>1){{var t='';sp.forEach(function(s){{t+=s.innerText+'\n';}});cd.textContent=t.replace(/\n$/,'');}}}});var host=document.createElement('div');host.style.cssText='position:absolute;left:-10000px;top:0;width:1000px;overflow:hidden;opacity:0;pointer-events:none';host.appendChild(c);document.body.appendChild(host);txt=(host.innerText||'').trim();host.remove();txt=String(txt||'').replace(/[\uE000-\uF8FF]/g,'').split('\n').map(function(l){{return l.trim();}}).filter(function(l){{return l && !/^(ahora|now|just now|hace \d+.*|\d{{1,2}}:\d{{2}}(\s+\d{{1,2}}:\d{{2}})?)$/i.test(l);}}).join('\n').replace(/\n{{3,}}/g,'\n\n').trim();}}return JSON.stringify({{responses:cnt,hasStop:hasStop,text:txt}});}})()"#,
        resp = p.resp,
        stop = p.stop,
        noise = NOISE
    )
}

async fn evalj(cdp: &browser::Cdp, js: &str) -> Result<Value, String> {
    let v = browser::eval_value(cdp, js).await?;
    let s = v.as_str().unwrap_or("{}");
    serde_json::from_str(s).map_err(|e| format!("respuesta JS inválida: {e}"))
}

/// Pregunta a un chat web (gemini, claude o duckai) y devuelve la respuesta guardada.
pub async fn ask(
    app: &App,
    platform: &str,
    prompt: &str,
    profile: Option<&str>,
    timeout_s: u64,
) -> Result<Value, String> {
    let p = plat(platform).ok_or_else(|| {
        format!("plataforma no soportada: {platform} (usa gemini, claude o duckai)")
    })?;
    let host = host_of(p.home).unwrap_or_default();
    let profile = profile
        .map(|s| s.to_string())
        .unwrap_or_else(|| app.cfg().profile_for_host(&host));
    let cdp = browser::ensure_browser(app, &profile).await?;
    browser::navigate(&cdp, p.home).await?;
    let mut listo = false;
    for _ in 0..40 {
        if let Ok(v) = evalj(&cdp, &estado_js(&p)).await {
            if v.get("editor").and_then(|x| x.as_bool()) == Some(true) {
                listo = true;
                break;
            }
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    if !listo {
        return Err(format!(
            "no apareció el campo de escritura de {} (¿sesión iniciada en el perfil '{}' o DOM cambiado?)",
            p.id, profile
        ));
    }
    let base = evalj(&cdp, &estado_js(&p))
        .await
        .ok()
        .and_then(|v| v.get("users").and_then(|x| x.as_u64()))
        .unwrap_or(0);
    let inj = evalj(&cdp, &inyectar_js(&p, prompt)).await?;
    if inj.get("ok").and_then(|x| x.as_bool()) != Some(true) {
        return Err(format!("no se pudo escribir el prompt: {inj}"));
    }
    let mut enviado = false;
    let mut ultimo_error = String::new();
    for _ in 0..40 {
        match evalj(&cdp, &enviar_js(&p)).await {
            Ok(v) if v.get("ok").and_then(|x| x.as_bool()) == Some(true) => {
                enviado = true;
                break;
            }
            Ok(v) => {
                ultimo_error = v
                    .get("error")
                    .and_then(|x| x.as_str())
                    .unwrap_or("botón enviar no disponible")
                    .to_string();
            }
            Err(e) => ultimo_error = e,
        }
        tokio::time::sleep(Duration::from_millis(400)).await;
    }
    if !enviado {
        return Err(format!("no se pudo pulsar enviar: {ultimo_error}"));
    }
    let inicio = Instant::now();
    let mut ultimo = String::new();
    let mut estables = 0u32;
    let mut visto_stop = false;
    while inicio.elapsed().as_secs() < timeout_s {
        tokio::time::sleep(Duration::from_millis(700)).await;
        let Ok(st) = evalj(&cdp, &respuesta_js(&p)).await else {
            continue;
        };
        let count = st.get("responses").and_then(|x| x.as_u64()).unwrap_or(0);
        let texto = st.get("text").and_then(|x| x.as_str()).unwrap_or("").to_string();
        let has_stop = st.get("hasStop").and_then(|x| x.as_bool()).unwrap_or(false);
        if has_stop {
            visto_stop = true;
        }
        if count > base && !texto.is_empty() {
            if texto == ultimo {
                estables += 1;
            } else {
                ultimo = texto;
                estables = 0;
            }
            if !has_stop && estables >= 2 && (visto_stop || inicio.elapsed().as_secs() >= 2) {
                break;
            }
        }
    }
    if ultimo.trim().is_empty() {
        return Err(format!(
            "sin respuesta de {} en {} s (¿captcha, límite o selector cambiado?)",
            p.id, timeout_s
        ));
    }
    let secs = inicio.elapsed().as_secs_f64();
    let epoch = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let id = uuid::Uuid::new_v4().simple().to_string();
    let dir = data_dir().join("out").join(p.id).join(format!("{epoch}_{}", &id[..8]));
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    std::fs::write(dir.join("answer.md"), &ultimo).map_err(|e| e.to_string())?;
    let meta = json!({
        "platform": p.id,
        "prompt": prompt,
        "answer": ultimo,
        "profile": profile,
        "seconds": secs,
        "created_at": epoch
    });
    std::fs::write(
        dir.join("meta.json"),
        serde_json::to_string_pretty(&meta).unwrap_or_default(),
    )
    .map_err(|e| e.to_string())?;
    Ok(json!({
        "ok": true,
        "platform": p.id,
        "profile": profile,
        "answer": ultimo,
        "seconds": (secs * 10.0).round() / 10.0,
        "saved": dir.display().to_string()
    }))
}
