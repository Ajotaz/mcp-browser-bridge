use crate::browser;
use crate::config::{data_dir, host_of};
use crate::App;
use serde_json::{json, Value};
use std::time::{SystemTime, UNIX_EPOCH};

/// Plantillas de búsqueda por sitio (el perfil/cuenta se toma de `site_profiles`).
fn plantilla(site: &str) -> Option<&'static str> {
    match site.to_ascii_lowercase().as_str() {
        "ebay" => Some("https://www.ebay.com/sch/i.html?_nkw={q}"),
        "amazon" => Some("https://www.amazon.com/s?k={q}"),
        "aliexpress" => Some("https://www.aliexpress.com/w/wholesale-{q}.html"),
        "mercadolibre" => Some("https://listado.mercadolibre.com/{q}"),
        _ => None,
    }
}

fn percent_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.as_bytes() {
        match *b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(*b as char),
            b' ' => out.push_str("%20"),
            _ => out.push_str(&format!("%{:02X}", b)),
        }
    }
    out
}

/// Selectores CSS conocidos por sitio (pueden cambiar; si no casan se usan JSON-LD y meta tags).
fn css_sitio(site: &str) -> Value {
    match site.to_ascii_lowercase().as_str() {
        "ebay" => json!({"item": "li.su-item-card, li.s-item-card", "title": "a.su-item-card__title", "price": ".su-item-card__price", "link": "a.su-item-card__title", "image": "img"}),
        "amazon" => json!({"item": "div[data-asin]", "title": "h2 span", "price": ".a-price .a-offscreen", "link": "h2 a", "image": "img.s-image"}),
        _ => json!({"item": "", "title": "", "price": "", "link": "", "image": ""}),
    }
}

fn js_str(s: &str) -> String {
    serde_json::to_string(s).unwrap_or_else(|_| "\"\"".into())
}

fn extraccion_js(css: &Value) -> String {
    format!(
        r#"(function(){{var css={css};var out={{url:location.href,title:document.title,text:(document.body?document.body.innerText:'').slice(0,4000),jsonld:[],meta:{{}},h1:'',items:[]}};var metas={{}};document.querySelectorAll('meta[property],meta[name]').forEach(function(m){{var k=m.getAttribute('property')||m.getAttribute('name');if(k&&m.content)metas[k.toLowerCase()]=m.content;}});out.meta={{title:metas['og:title']||'',price:metas['product:price:amount']||metas['og:price:amount']||'',currency:metas['product:price:currency']||metas['og:price:currency']||'',desc:metas['og:description']||metas['description']||'',image:metas['og:image']||''}};var h1=document.querySelector('h1');out.h1=h1?(h1.innerText||'').trim():'';document.querySelectorAll('script[type="application/ld+json"]').forEach(function(s){{var t=(s.textContent||'').trim();if(t&&out.jsonld.length<12&&t.length<300000)out.jsonld.push(t);}});if(css&&css.item){{document.querySelectorAll(css.item).forEach(function(el){{function q(sel){{if(!sel)return null;var n=el.querySelector(sel);return n?n:null;}}var ti=q(css.title);var pr=q(css.price);var li=q(css.link);var im=q(css.image);var title=ti?(ti.innerText||ti.textContent||'').trim():'';var price=pr?(pr.innerText||pr.textContent||'').trim():'';var link=li&&li.href?li.href:(el.querySelector('a[href]')?el.querySelector('a[href]').href:'');var image=im?(im.src||im.getAttribute('data-src')||''):'';if(title||price)out.items.push({{title:title,price:price,url:link,image:image}});}});}}return JSON.stringify(out);}})()"#,
        css = css
    )
}

fn es_reto(title: &str, text: &str) -> bool {
    let t = format!("{} {}", title, text).to_ascii_lowercase();
    [
        "pardon our interruption",
        "checking your browser",
        "capcha",
        "captcha",
        "are you a human",
        "just a moment",
        "access denied",
        "unusual traffic",
        "verify you are human",
        "security check",
    ]
    .iter()
    .any(|m| t.contains(m))
}

fn normalizar_producto(v: &Value) -> Value {
    let m = match v.as_object() {
        Some(m) => m,
        None => return json!({}),
    };
    let nombre = m.get("name").and_then(|x| x.as_str()).unwrap_or("").to_string();
    let mut precio = String::new();
    let mut moneda = String::new();
    let mut url = m.get("url").and_then(|x| x.as_str()).unwrap_or("").to_string();
    if let Some(off) = m.get("offers") {
        let o = if off.is_array() {
            off.as_array().and_then(|a| a.first()).cloned().unwrap_or(Value::Null)
        } else {
            off.clone()
        };
        if precio.is_empty() {
            if let Some(p) = o.get("price").and_then(|x| x.as_str()) {
                precio = p.to_string();
            } else if let Some(p) = o.get("price").and_then(|x| x.as_f64()) {
                precio = p.to_string();
            }
        }
        if moneda.is_empty() {
            moneda = o.get("priceCurrency").and_then(|x| x.as_str()).unwrap_or("").to_string();
        }
        if url.is_empty() {
            url = o.get("url").and_then(|x| x.as_str()).unwrap_or("").to_string();
        }
        if precio.is_empty() {
            if let Some(specs) = o.get("priceSpecification") {
                precio = specs.get("price").and_then(|x| x.as_str()).unwrap_or("").to_string();
                moneda = specs
                    .get("priceCurrency")
                    .and_then(|x| x.as_str())
                    .unwrap_or("")
                    .to_string();
            }
        }
    }
    let mut imagen = String::new();
    if let Some(img) = m.get("image") {
        if let Some(s) = img.as_str() {
            imagen = s.to_string();
        } else if let Some(a) = img.as_array() {
            imagen = a.first().and_then(|x| x.as_str()).unwrap_or("").to_string();
        } else if let Some(o) = img.as_object() {
            imagen = o.get("url").and_then(|x| x.as_str()).unwrap_or("").to_string();
        }
    }
    json!({"title": nombre, "price": precio, "currency": moneda, "url": url, "image": imagen})
}

fn recoger_productos(v: &Value, out: &mut Vec<Value>, prof: usize) {
    if prof > 8 || out.len() > 200 {
        return;
    }
    match v {
        Value::Array(a) => {
            for x in a {
                recoger_productos(x, out, prof + 1);
            }
        }
        Value::Object(m) => {
            let tipo = m.get("@type").map(|t| {
                if let Some(s) = t.as_str() {
                    s.to_string()
                } else if let Some(a) = t.as_array() {
                    a.iter().filter_map(|x| x.as_str()).collect::<Vec<_>>().join(",")
                } else {
                    String::new()
                }
            });
            let t = tipo.unwrap_or_default();
            if t.contains("Product") {
                let p = normalizar_producto(v);
                if !p["title"].as_str().unwrap_or("").is_empty() {
                    out.push(p);
                }
            }
            for (k, val) in m {
                if k != "offers" {
                    recoger_productos(val, out, prof + 1);
                }
            }
        }
        _ => {}
    }
}

fn extraer(url: &str, page: &Value, site: &str) -> (Value, Vec<Value>, bool) {
    let title = page.get("title").and_then(|x| x.as_str()).unwrap_or("");
    let text = page.get("text").and_then(|x| x.as_str()).unwrap_or("");
    if es_reto(title, text) {
        return (page.clone(), Vec::new(), true);
    }
    let mut items: Vec<Value> = Vec::new();
    if let Some(list) = page.get("jsonld").and_then(|x| x.as_array()) {
        for s in list {
            if let Some(txt) = s.as_str() {
                if let Ok(v) = serde_json::from_str::<Value>(txt) {
                    recoger_productos(&v, &mut items, 0);
                }
            }
        }
    }
    for it in &items {
        if let Some(o) = it.as_object() {
            if o.get("url").and_then(|x| x.as_str()).unwrap_or("").is_empty() {
                // sin url en el producto: se queda vacío
            }
        }
    }
    if let Some(css_items) = page.get("items").and_then(|x| x.as_array()) {
        for ci in css_items {
            let t = ci.get("title").and_then(|x| x.as_str()).unwrap_or("");
            if t.is_empty() {
                continue;
            }
            items.push(json!({
                "title": t,
                "price": ci.get("price").and_then(|x| x.as_str()).unwrap_or(""),
                "currency": "",
                "url": ci.get("url").and_then(|x| x.as_str()).unwrap_or(""),
                "image": ci.get("image").and_then(|x| x.as_str()).unwrap_or("")
            }));
        }
    }
    if items.is_empty() {
        // Respaldo: meta tags + h1 (útil en páginas de producto sin JSON-LD)
        if let Some(meta) = page.get("meta") {
            let t = meta
                .get("title")
                .and_then(|x| x.as_str())
                .filter(|s| !s.is_empty())
                .or_else(|| page.get("h1").and_then(|x| x.as_str()))
                .unwrap_or(title);
            if !t.is_empty() {
                items.push(json!({
                    "title": t,
                    "price": meta.get("price").and_then(|x| x.as_str()).unwrap_or(""),
                    "currency": meta.get("currency").and_then(|x| x.as_str()).unwrap_or(""),
                    "url": page.get("url").and_then(|x| x.as_str()).unwrap_or(url),
                    "image": meta.get("image").and_then(|x| x.as_str()).unwrap_or("")
                }));
            }
        }
    }
    let _ = site;
    (page.clone(), items, false)
}

fn epoch() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn guardar(carpeta: &str, json_doc: &Value, md: &str) -> Result<String, String> {
    let id = uuid::Uuid::new_v4().simple().to_string();
    let dir = data_dir().join("out").join(carpeta).join(format!("{}_{}", epoch(), &id[..8]));
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    std::fs::write(
        dir.join("result.json"),
        serde_json::to_string_pretty(json_doc).unwrap_or_default(),
    )
    .map_err(|e| e.to_string())?;
    std::fs::write(dir.join("result.md"), md).map_err(|e| e.to_string())?;
    Ok(dir.display().to_string())
}

fn tabla_md(titulo: &str, items: &[Value]) -> String {
    let mut s = format!("# {titulo}\n\n| # | Título | Precio | Moneda | URL |\n|---|---|---|---|---|\n");
    for (i, it) in items.iter().enumerate() {
        let t = it["title"].as_str().unwrap_or("").replace('|', "\\|");
        let p = it["price"].as_str().unwrap_or("").replace('|', "\\|");
        let c = it["currency"].as_str().unwrap_or("");
        let u = it["url"].as_str().unwrap_or("");
        s.push_str(&format!("| {} | {} | {} | {} | {} |\n", i + 1, t, p, c, u));
    }
    s
}

/// Busca en un sitio (o en una URL concreta) y devuelve los listados encontrados.
pub async fn site_search(
    app: &App,
    site: Option<&str>,
    url: Option<&str>,
    query: Option<&str>,
    profile: Option<&str>,
) -> Result<Value, String> {
    let (site_id, url) = match (url, site, query) {
        (Some(u), Some(s), _) => (s.to_string(), u.to_string()),
        (Some(u), None, _) => {
            let h = host_of(u).unwrap_or_default();
            (h, u.to_string())
        }
        (None, Some(s), Some(q)) => {
            let plantilla = plantilla(s)
                .ok_or_else(|| format!("sitio no soportado: {s} (usa ebay, amazon, aliexpress, mercadolibre o pasa url)"))?;
            (s.to_string(), plantilla.replace("{q}", &percent_encode(q)))
        }
        _ => return Err("indica 'site' y 'query', o 'url'".into()),
    };
    let host = host_of(&url).unwrap_or_default();
    let profile = profile
        .map(|s| s.to_string())
        .unwrap_or_else(|| app.cfg().profile_for_host(&host));
    let cdp = browser::ensure_browser(app, &profile).await?;
    browser::navigate(&cdp, &url).await?;
    let css = css_sitio(&site_id);
    // Los listados de resultados se pintan por JS: esperar a que aparezcan las tarjetas.
    if let Some(sel) = css.get("item").and_then(|v| v.as_str()) {
        let count_js = format!(
            "document.querySelectorAll({}).length",
            serde_json::to_string(sel).unwrap_or_default()
        );
        for _ in 0..30 {
            let n = browser::eval_value(&cdp, &count_js)
                .await
                .ok()
                .and_then(|v| v.as_u64())
                .unwrap_or(0);
            if n > 0 {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        }
    }
    let raw = browser::eval_value(&cdp, &extraccion_js(&css)).await?;
    let page: Value = serde_json::from_str(raw.as_str().unwrap_or("{}")).map_err(|e| e.to_string())?;
    let (page, items, reto) = extraer(&url, &page, &site_id);
    // Quitar la tarjeta marcador "Shop on eBay" (no es un producto).
    let items: Vec<Value> = items
        .into_iter()
        .filter(|it| {
            let t = it.get("title").and_then(|x| x.as_str()).unwrap_or("").trim().to_lowercase();
            !t.is_empty() && t != "shop on ebay"
        })
        .collect();
    if reto {
        return Err(format!(
            "el sitio bloqueó la petición con una verificación (reto anti-bot) en el perfil '{profile}'. Abre el sitio con ese perfil, inicia sesión y supera la verificación; luego reintenta."
        ));
    }
    let doc = json!({
        "site": site_id,
        "query": query,
        "url": url,
        "profile": profile,
        "title": page.get("title"),
        "count": items.len(),
        "items": items
    });
    let dir = guardar(
        &format!("search/{}", host.replace(['/', ':', '.'], "_")),
        &doc,
        &tabla_md(&format!("Búsqueda en {site_id}: {}", query.unwrap_or("")), &items),
    )?;
    Ok(json!({
        "ok": true,
        "site": site_id,
        "profile": profile,
        "url": url,
        "count": items.len(),
        "items": items,
        "saved": dir
    }))
}

/// Abre varias URLs de producto y arma una comparativa con lo extraído (JSON-LD / meta).
pub async fn compare(app: &App, urls: &[String], profile: Option<&str>) -> Result<Value, String> {
    if urls.is_empty() {
        return Err("pasa al menos una URL en 'urls'".into());
    }
    if urls.len() > 20 {
        return Err("máximo 20 URLs por comparativa".into());
    }
    let mut filas: Vec<Value> = Vec::new();
    let mut errores: Vec<Value> = Vec::new();
    for u in urls {
        let host = host_of(u).unwrap_or_default();
        let profile = profile
            .map(|s| s.to_string())
            .unwrap_or_else(|| app.cfg().profile_for_host(&host));
        let cdp = match browser::ensure_browser(app, &profile).await {
            Ok(p) => p,
            Err(e) => {
                errores.push(json!({"url": u, "error": e}));
                continue;
            }
        };
        if let Err(e) = browser::navigate(&cdp, u).await {
            errores.push(json!({"url": u, "error": e}));
            continue;
        }
        let raw = match browser::eval_value(&cdp, &extraccion_js(&css_sitio(&host))).await {
            Ok(v) => v,
            Err(e) => {
                errores.push(json!({"url": u, "error": e}));
                continue;
            }
        };
        let page: Value = match serde_json::from_str(raw.as_str().unwrap_or("{}")) {
            Ok(p) => p,
            Err(e) => {
                errores.push(json!({"url": u, "error": e.to_string()}));
                continue;
            }
        };
        let (page, items, reto) = extraer(u, &page, &host);
        if reto {
            errores.push(json!({"url": u, "error": "reto anti-bot: abre el sitio con el perfil e inicia sesión/verifica"}));
            continue;
        }
        let mut item = items.into_iter().next().unwrap_or(Value::Null);
        if item.is_null() {
            errores.push(json!({"url": u, "error": "no se encontró título/precio"}));
            continue;
        }
        if let Some(o) = item.as_object_mut() {
            o.insert("url".into(), json!(u));
            if o.get("title").and_then(|x| x.as_str()).unwrap_or("").is_empty() {
                o.insert("title".into(), page.get("title").cloned().unwrap_or(json!("")));
            }
            o.insert("profile".into(), json!(profile));
        }
        filas.push(item);
    }
    if filas.is_empty() {
        return Err(format!("no se pudo extraer nada: {}", json!(errores)));
    }
    let doc = json!({"count": filas.len(), "items": filas, "errors": errores});
    let dir = guardar("compare", &doc, &tabla_md("Comparativa", &filas))?;
    Ok(json!({"ok": true, "count": filas.len(), "items": filas, "errors": errores, "saved": dir}))
}
