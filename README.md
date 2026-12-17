# MCP Browser Bridge

Tu navegador. Tus cuentas. Un solo puente para tu agente y para ti.

Aplicación de escritorio en Rust que abre **tu** navegador (Chrome, Edge, Brave o Chromium) con
**tu** perfil y **tu** sesión, y expone la página como herramientas MCP: abrir, leer, hacer clic,
escribir y capturar. El navegador y el perfil de cada sitio se configuran por el usuario; cada
perfil es una cuenta con su sesión ya iniciada.

## Uso

Al abrir el ejecutable sin argumentos se inicia la **app de escritorio**: ventana nativa
(MCP Browser Bridge) y panel local en <http://127.0.0.1:8791/>. En Windows hay un instalador
NSIS (`MCP Browser Bridge_<version>_x64-setup.exe`) en las *Releases*: instala la app por usuario y
crea el acceso directo; no hay pasos adicionales.

```
mcp-browser-bridge           app de escritorio (ventana + panel local)
mcp-browser-bridge mcp       servidor MCP por stdio (para tu cliente MCP)
mcp-browser-bridge mcp-config  imprime el JSON de configuración MCP con la ruta de este ejecutable
mcp-browser-bridge web       versión web con login y plan de pago
mcp-browser-bridge panel     solo el panel local (sin ventana)
mcp-browser-bridge status    estado y configuración
mcp-browser-bridge --version
```

El panel local muestra la configuración MCP lista para copiar («Configura tu cliente MCP»).


Ejemplo de configuración en un cliente MCP:

```json
{
  "mcpServers": {
    "browser": {
      "command": "<ruta-del-ejecutable>",
      "args": ["mcp"]
    }
  }
}
```

## Configuración

Archivo `config.json` en la carpeta de datos de la aplicación (`%LOCALAPPDATA%\mcp-browser-bridge`
en Windows; se puede cambiar con la variable `MBB_DATA_DIR`):

```json
{
  "browser": "auto",
  "browser_path": null,
  "default_profile": "default",
  "profiles": { "trabajo": "trabajo" },
  "site_profiles": { "ebay.com": "trabajo" },
  "max_chars": 100000
}
```

- `browser`: `auto`, `chrome`, `edge`, `brave` o `chromium` (o ruta en `browser_path`).
- `profiles`: perfil/cuenta → carpeta de datos del navegador (absoluta o relativa a `profiles/`).
- `site_profiles`: host → perfil/cuenta; al abrir un sitio se usa el perfil asignado.
- El navegador se lanza con `--remote-debugging-port` y su propio `--user-data-dir`; no se inyectan
  cookies ni credenciales.
- El panel local (`http://127.0.0.1:8791/`) permite **editar `config.json`** (navegador, perfiles y
  perfil por sitio) y copiar la configuración MCP lista para el cliente.

## Herramientas MCP

| Herramienta | Qué hace |
|---|---|
| `browser_status` | Estado, navegador detectado, perfiles y pestañas abiertas |
| `browser_profiles` | Perfiles (cuentas) configurados y sitios asignados |
| `browser_open` | Abre una URL con el perfil/cuenta indicado y devuelve el texto de la página |
| `browser_read` | URL, título y texto visible de la página activa |
| `browser_click` | Clic en un selector CSS |
| `browser_type` | Escribe en un campo (input, textarea o contenteditable) |
| `browser_screenshot` | Captura la página en PNG y devuelve la ruta |
| `browser_eval` | Evalúa JavaScript en la página activa y devuelve el resultado |
| `site_search` | Busca en `ebay`, `amazon`, `aliexpress` o `mercadolibre` (o en una URL) con tu perfil y extrae listados: título, precio, moneda y URL (JSON-LD, meta tags o selectores CSS); guarda `out/search/...` |
| `compare` | Abre varias URLs de producto y arma una comparativa guardada en `out/compare/...` (`result.json` y `result.md`) |
| `ai_ask` | Pregunta a un chat web (`gemini`, `claude` o `duckai`) en tu navegador, espera la respuesta y la guarda en `out/` |
| `chrome_real` | Usar el **Chrome real** del usuario (su sesión ya iniciada) mediante la depuración remota oficial de Chrome (`chrome_real: true` en la config); `activar: false` vuelve a los perfiles propios |
| `sesiones_listar` | Lista las sesiones existentes de Chrome/Edge/Brave del usuario (perfil, nombre, correo) |
| `sesiones_importar` | Importa una sesión existente (perfil de tu navegador) al perfil de la app con TODA su sesión; la app nunca borra datos de sesión (no filtra cookies ni sobrescribe perfiles); asignación opcional a sitios |
| `charla_leer` | Lee **toda la conversación** de un chat web (Gemini/Claude/Duck.ai): hace scroll para cargar el historial, devuelve los mensajes en orden (usuario/modelo) y guarda `transcript.md` en `out/charla/<plataforma>/`. Con `listar: true` devuelve las conversaciones de la barra lateral (título + URL) |
| `api_ask` | Pregunta por la **API oficial** (plan de pago / nube): `provider` `gemini` o `anthropic`; clave en `GEMINI_API_KEY` o `ANTHROPIC_API_KEY`; guarda en `out/api/` |

## Versión web

`mcp-browser-bridge web` sirve una web con registro/login, sesión por cookie y plan gratuito/de
pago. Variables:

| Variable | Para qué |
|---|---|
| `MBB_WEB_ADDR` | Dirección de escucha (por defecto `127.0.0.1:8090`) |
| `MBB_WEB_DB` | Ruta de la base SQLite |
| `MBB_PUBLIC_URL` | URL pública (para las vueltas de Stripe) |
| `MBB_STRIPE_SECRET` | Clave secreta de Stripe (`sk_...`) |
| `MBB_STRIPE_PRICE` | Precio de suscripción de Stripe (`price_...`) |
| `MBB_STRIPE_WEBHOOK_SECRET` | Secreto del webhook (`whsec_...`); el endpoint es `POST /api/stripe/webhook` |
| `MBB_CHECKOUT_URL` | Alternativa sin API: enlace de pago |
| `MBB_PAID_CODE` | Código de activación manual del plan de pago |

Con Stripe configurado, el panel muestra «Pagar y pasar a pago»: crea una sesión de Checkout
(suscripción) y el webhook `checkout.session.completed` pasa la cuenta a `paid`.

## Licencia

Comercial propietaria / EULA, titular **Ajotaz**. Ver [LICENSE](LICENSE).

## API oficial (alternativa de pago)

Además de los chats web con tus cuentas, `api_ask` usa las API oficiales:

| Proveedor | Variable de entorno | Modelo por defecto |
|---|---|---|
| Gemini | `GEMINI_API_KEY` (o `GOOGLE_API_KEY`) | `gemini-2.5-flash` |
| Anthropic | `ANTHROPIC_API_KEY` | `claude-sonnet-4-5` |

Parámetros: `provider`, `prompt`, `model` (opcional) y `max_tokens` (solo Anthropic, 1024 por defecto).
Cada respuesta se guarda en `out/api/<proveedor>/<id>/`.

## Sesiones existentes (importar tus cuentas)

La app puede usar las sesiones que ya tienes iniciadas en tu Chrome, Edge o Brave: `sesiones_listar`
muestra los perfiles (nombre y correo) y `sesiones_importar` copia al perfil de la app el que elijas
(`navegador`, `dir`, `destino`), con sus cookies y almacenamiento. Parámetros opcionales:

- `modo` (por defecto `directo`): `directo` usa tu **perfil real** del navegador (enlace de directorio + `--profile-directory`) con tu sesión ya iniciada, sin copiar cookies; `copia` copia la sesión al perfil de la app y admite filtro por sitios.
- `sitios`: se acepta por compatibilidad pero ya no se usa: la copia conserva todas las cookies (regla de producto: la app nunca borra datos de sesión).
- Si el perfil de destino ya existe y no está vacío, `sesiones_importar` devuelve error en vez de borrarlo; elige otro nombre de destino.

**Regla de producto:** la app nunca borra datos de sesión (cookies, perfiles, almacenamiento): el usuario puede no recordar sus credenciales.
- `asignar`: hosts que quedan asignados a ese perfil en `site_profiles` (p. ej. `["gemini.google.com", "claude.ai"]`).

En modo `directo` el perfil de origen debe estar cerrado en el navegador mientras lo use la app (Chrome no abre dos instancias de depuración del mismo perfil).

**Aviso:** en Chrome reciente para Windows, las cookies se cifran con App-Bound Encryption ligada a la ruta del perfil; al abrir un perfil importado (copia o enlace) las sesiones pueden no reconocerse. Si eso pasa, inicia sesión una vez en el perfil propio de la app (`browser_open` a la web) y quedará guardada ahí.

El mismo flujo está en el panel local (tarjeta «Sesiones existentes de tu navegador»). El perfil de
origen no se toca; tus sesiones se quedan en tu equipo. Si el perfil de origen estaba abierto, cierra
y reabre el navegador lanzado por la app para que lea los datos importados.

## Chrome real (sesiones que ya tienes iniciadas)

La vía fiable para usar tus sesiones reales es la **depuración remota oficial de Chrome (144+)**:
la app escribe el pref `devtools.remote_debugging.user-enabled` en el `Local State` del navegador
(con copia de seguridad `.mgbak`), abre Chrome y se conecta por el WebSocket que Chrome publica en
`DevToolsActivePort`. La primera conexión de cada ejecución puede mostrar un aviso **«Allow remote
debugging?»** en Chrome: hay que pulsarlo una vez. Después, `chrome_real: true` hace que todas las
herramientas (`ai_ask`, `browser_*`, `site_search`, `compare`) trabajen sobre tu Chrome y tus
sesiones reales. Las herramientas `sesiones_listar`/`sesiones_importar` (modos `directo` y `copia`)
siguen disponibles como alternativa, pero con el cifrado App-Bound de Chrome pueden no conservar
las sesiones.

### Cómo usarlo sin extensión (resumen)

1. Abre la app de escritorio (o llama a la herramienta `chrome_real` con `activar: true`): activa el interruptor de depuración remota de Chrome, abre Chrome con el último perfil usado si hace falta y se conecta.
2. **No hay que pulsar nada**: la app pulsa automáticamente **«Permitir»** en el aviso «¿Permitir depuración remota?» de Chrome (UI Automation de Windows). En otros sistemas el aviso se pulsa a mano.
3. Mientras la app de escritorio siga abierta mantiene una **conexión testigo**, así que reiniciar el cliente MCP ya no vuelve a preguntar. Si Chrome se reinicia, la app vuelve a lanzarlo y a aceptar el aviso sola.
4. Si se prefiere cero avisos también en otros sistemas: usar un perfil propio de la app (iniciar sesión una vez en ese perfil) o una extensión.

## Segundo plano e interfaz

La app de escritorio (o el modo `mcp`) es lo que usa el agente; la app de escritorio **sigue en
segundo plano** cuando se cierra la ventana: se oculta a la bandeja del sistema (icono con menú
«Mostrar interfaz» / «Salir»), y mientras tanto mantiene la conexión testigo con Chrome y el panel
local en `http://127.0.0.1:8791/`. El usuario puede ver la interfaz en cualquier momento desde la
ventana (icono de bandeja) o desde el panel en el navegador, que incluye la tarjeta **«Actividad del
agente»** con las últimas llamadas MCP registradas (`activity.log` en la carpeta de datos).
