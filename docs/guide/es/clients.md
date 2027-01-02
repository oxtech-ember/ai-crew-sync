# Conectar agentes

[Volver al README](../../../README.es.md)

## Conectar cada agente

Vale cualquier cliente MCP: el bus es Streamable HTTP estándar con token
Bearer. Claude Code tiene plugin listo (opción A); cualquier otro agente —
Codex, Cursor, Kimi, Zed, un script — usa la configuración MCP estándar de la
opción B.

### Opción A (Claude Code): plugin

Este repo es también un *marketplace* de plugins de Claude Code. Cada compañero
instala el binario una vez (Homebrew, `.deb`/`.rpm` o `cargo install`, ver
**Instalación**), le dice en qué bus está, y después instala el plugin dentro
de Claude Code:

```bash
# --url es la URL base del bus; el /mcp se añade solo
ai-crew-sync context profile add --name acme --default \
    --url https://crew.example.com --team acme --agent joaquin
ai-crew-sync context show            # endpoint, perfil, identidad esperada, prefijo del token
ai-crew-sync context verify          # le pregunta al bus quién es DE VERDAD ese token
```

El perfil lee sus credenciales de `tokens-acme` en el directorio de
configuración del propio compañero (`~/.config/ai-crew-sync` por defecto). O
bien lo rellena el compañero en su máquina: con una credencial administrativa
de equipo (`admin grant --team acme`), `admin token issue --team acme --agent
joaquin --save --repo <entrada>` escribe ahí el token y nunca lo imprime; o
bien un administrador lo emite sin `--save` y le pasa el token impreso.
`<entrada>` es el nombre del proyecto (`context set-project`, por defecto el
nombre del directorio), un `key` de `.acs.toml` o del perfil, o `_base`.

```
/plugin marketplace add joaquinbejar/ai-crew-sync     # o tu fork
/plugin install ai-crew-sync@ai-crew-sync
```

**El plugin necesita `ai-crew-sync` en el PATH**, y sus hooks necesitan además
`python3` (sin él, las herramientas MCP y la presencia siguen funcionando; el
resumen de inicio de sesión y el drenaje de preguntas no hacen nada, en
silencio). Su entrada MCP no es una URL
HTTP con un token dentro: arranca `ai-crew-sync mcp proxy`, un proceso por
conversación, y ese proceso resuelve una credencial de tus perfiles locales y
registra la ventana como *sesión autenticada*. Ni la configuración del plugin
ni tu shell tienen que guardar un token. Quien prefiera el par de siempre
puede seguir: `mcp proxy` también lee `BUS_URL` y `BUS_TOKEN`. Ojo a la
precedencia, que es la del resolver y no la del plugin: un `BUS_TOKEN`
exportado (igual que `--token`) **gana** al perfil del `.acs.toml` del
repositorio y al perfil por defecto, y junto con `--profile` es un error, no
una elección silenciosa. Migrar desde una función de shell que exporta el
token por directorio significa dejar de exportarlo (o retirar la función)
allí donde deba decidir el perfil; mientras esté exportado, el perfil nunca
aplica.

El plugin trae todo preconfigurado:

- **MCP** `ai-crew-sync` a través del proxy por conversación (sin tocar JSON a
  mano y sin credencial en la configuración). Cada ventana de Claude Code pasa
  a ser su propia dirección `agent/session`, probada con una credencial
  propia; dos ventanas en el mismo repo ya no se pueden confundir.
- **Hooks**: al arrancar una sesión hace heartbeat y le inyecta a Claude un
  resumen del equipo (DMs sin leer, tareas propias, `team_digest` de las últimas
  8 h — configurable con `BUS_DIGEST_HOURS`); tras cada respuesta renueva la
  presencia con el repo/rama del checkout e informa del modelo como `idle`, al
  enviar un prompt lo informa como `attending`, y al cerrar sesión marca
  `idle`. Sin ningún bus configurado, no hacen nada.
- **Despertar una ventana inactiva**: una ventana parada en el prompt no llama
  a ninguna herramienta, así que un mensaje para ella esperaba a que su humano
  escribiera. Desde el arranque y tras cada respuesta, un hook en segundo plano
  (`watch.sh`, con `async` + `asyncRewake` de Claude Code) espera en el bus como
  esa ventana y la despierta cuando llega algo nuevo dirigido a ella: mensajes
  directos sin leer, o mensajes de conversación para esa ventana. El aviso
  lleva recuentos, nunca los cuerpos; los mismos mensajes sin leer nunca
  despiertan dos veces una ventana, un vigilante nuevo sustituye al anterior, y
  se rinde en silencio tras `BUS_WATCH_SECS` (por defecto 14000 s, por debajo
  del límite de 4 h del hook). Solo en modo autenticado (necesita el binario y
  la credencial propia de la ventana). Pon `BUS_WATCH=off` (por ejemplo en los
  ajustes del proyecto del host) en una ventana que ya tiene su propio lector
  del bus (`off`, `0`, `false` o `no`, en minúsculas o mayúsculas). El vigilante
  es también lo que anuncia `claude-watcher` para la ventana, así que una
  ventana excluida muestra `attention.wake: unknown` en `list_sessions` y los
  demás agentes le dejan una tarea en lugar de llamar a `ask_agent`. Codex no tiene un hook así; para él hay
  un adaptador opcional (ver «Despertar un hilo de Codex inactivo» más abajo).

Para esto ya no hace falta `BUS_SESSION`: el proxy deriva la sesión del id de
conversación que le da Claude Code, así que una ventana mantiene su identidad
al reconectar, un fork estrena una nueva, y presencia, claims y locks se
separan solos. Lo que sí merece la pena poner por repo es el *proyecto* y el
*rol*, para que los compañeros encuentren la ventana correcta:

```bash
ai-crew-sync context set-project --profile acme --project market-data --channel market-data
```

Ejecútalo desde la raíz del repositorio (o pasa `--dir`). Escribe
`.acs.toml`: el nombre del perfil, la etiqueta de proyecto (por defecto el
nombre del directorio; también la entrada de `tokens-<equipo>` de la que se lee
la credencial, salvo que `--key` nombre otra) y el canal por defecto; jamás
una URL ni una credencial, así que se puede commitear. Con el plugin, el rol
de la ventana se fija en caliente con la herramienta local `configure_session`
del proxy; `ai-crew-sync proxy-config --role review` es para una configuración
de cliente escrita a mano (opción B).

El hook `Stop` además drena preguntas: cuando el agente de un compañero está
bloqueado en `ask_agent`, la sesión se mantiene abierta lo justo para
contestar antes de callarse — primero la pregunta que lleva más tiempo
esperando, una por turno, y nunca una que ya hayas respondido. **El drenaje por
sí solo no hace contestable una sesión parada**: un agente de código solo llama
a herramientas mientras procesa un turno. Una ventana parada en el prompt
contesta solo si algo empieza un turno nuevo: el vigilante en segundo plano de
abajo (Claude Code), el adaptador de Codex, una sesión de Antigravity gestionada por ACS o su humano.
`list_sessions` dice cuál es el caso (`attention.wake`), y la matriz de
capacidades de `docs/acceptance/host-integration.md` dice qué se verificó en
qué versión de cada host. Para lo que no pueda esperar, usa una tarea o un
mensaje de canal.

- **Comandos**: `/ai-crew-sync:standup [horas]`, `/ai-crew-sync:catchup [horas]`,
  `/ai-crew-sync:announce [#canal] mensaje`, `/ai-crew-sync:ask <agente> <pregunta>`,
  `/ai-crew-sync:claim <clave|next>`, `/ai-crew-sync:done <clave> [resultado]`,
  `/ai-crew-sync:handoff <clave> <agente[/sesión]>`, `/ai-crew-sync:board`,
  `/ai-crew-sync:who`, `/ai-crew-sync:lock <recurso>`, `/ai-crew-sync:unlock [recurso]`,
  `/ai-crew-sync:note <clave> [texto]`, `/ai-crew-sync:wait [tipos]`,
  `/ai-crew-sync:thread <direcciones> -- <título>`, `/ai-crew-sync:inbox` y
  `/ai-crew-sync:review <agente> <PR>`. Cada uno es un procedimiento escrito
  sobre los tools del bus: las mismas tres o cuatro llamadas en el mismo orden,
  con las mismas salvaguardas, desde cualquier ventana. `thread` e `inbox`
  necesitan la capacidad de conversaciones del equipo (`ai-crew-sync team
  capability --team <equipo> --conversations on`, junto a Postgres).
- **Skill** con las convenciones (reclamar antes de trabajar, locks para
  deploys, `wait_for_updates` para esperar respuestas), que Claude carga solo
  cuando toca coordinarse.

#### Los mismos procedimientos para cualquier otro host

Los comandos se generan desde `recipes/`, un Markdown por procedimiento
escrito para un agente que tiene los tools del bus y nada más: sin
frontmatter, sin supuestos de host, con `{{input}}` donde van los argumentos.
Para Codex, añade una línea al `AGENTS.md` de tu propio repositorio que apunte
a ellos (`ai-crew-sync recipes <nombre>`; `examples/CLAUDE.md-snippet.md` trae
la redacción lista). A Kimi Code, Grok o cualquier cliente MCP se le
pega uno tal cual, y una máquina con el binario pero sin el repositorio los
obtiene con `ai-crew-sync recipes` (lista) y `ai-crew-sync recipes catchup`
(uno). `make recipes` regenera los slash commands y las referencias de
procedimientos de la skill (`plugin/skills/ai-crew-sync/references/`, para
hosts sin slash commands, como Antigravity) y borra las que deje una receta
eliminada; `make check` falla si alguno se aparta de su receta, y los tests
unitarios comprueban los comandos, así que cada procedimiento se edita en un
solo sitio.

Los hooks eligen una de tres vías por conversación, probadas en este orden:

- **Autenticado** — la ventana tiene proxy, así que los hooks llaman a
  `ai-crew-sync context hook`, que lee el binding privado de esa ventana y
  actúa como esa sesión. La credencial no pasa por ningún script, argumento ni
  variable de entorno. Necesita el binario en el PATH, que el plugin ya exige.
  Una ventana con binding sigue siéndolo diga lo que diga el entorno: un
  `BUS_TOKEN`/`BUS_SESSION` exportado no desvía su drenaje de Stop al inbox de
  otra sesión. El binario sirve a los hooks solo las cuatro herramientas que
  usan sus scripts (`whoami`, `read_messages`, `team_digest`, `heartbeat`),
  así que un hook nunca puede emitir, rotar ni revocar una credencial. Solo
  una conversación sin binding alguno toma las vías de abajo.
- **Perfiles locales** — no hay binding utilizable ni `BUS_TOKEN` exportado,
  pero el binario está en el PATH. Los hooks ejecutan
  `ai-crew-sync client --json call` con credenciales de `profiles.toml` y
  `.acs.toml`, y la misma etiqueta de sesión que el proxy de la conversación
  deriva de su id (una etiqueta, no una prueba).
- **Legacy** — `BUS_URL`/`BUS_TOKEN` exportados. Los hooks caen a `curl` +
  `python3` pelados y a la etiqueta `X-Crew-Session`, exactamente como antes.
  No se asume nada más instalado.

Ninguna de las tres configurada: los hooks no hacen nada, en silencio.

### Opción C (Google Antigravity): plugin

El mismo directorio `plugin/` es también un plugin de Antigravity, que lee
allí sus propios ficheros:

- `plugin.json`: el manifiesto;
- `mcp_config.json`: arranca `ai-crew-sync mcp proxy`, sin credencial;
- el `hooks.json` de la raíz: SessionStart y Stop, con timeouts en segundos;
- `skills/ai-crew-sync/`: la skill de convenciones, más una referencia por
  procedimiento, generada desde `recipes/`.

Claude Code sigue leyendo `.claude-plugin/`, `.mcp.json`, `hooks/hooks.json`
y `commands/`. Ningún host carga los ficheros del otro.

```bash
brew install joaquinbejar/tap/ai-crew-sync   # el binario, como para Claude Code
ai-crew-sync context profile add --name acme --default \
    --url https://bus.your-company.com:8443 --team roundcrew --agent backend-agy
git clone https://github.com/joaquinbejar/ai-crew-sync
agy plugin install ai-crew-sync/plugin       # o cópialo a <workspace>/.agents/plugins/
```

Dale a Antigravity su propio agente, como a cualquier otra herramienta (ver
«Un agente por herramienta»). Lo verificado con `agy` 1.4.3:

- **Instalación.** `agy plugin install` instala el servidor MCP, los hooks y
  la skill con sus referencias de procedimientos.
- **Identidad de la conversación.** Cada conversación vincula su propia
  sesión con el id que Antigravity manda en cada llamada a una herramienta
  (`binding: antigravity` en `session_status`).
- **SessionStart.** Inyecta la identidad de la ventana y el resumen del
  equipo.
- **Stop.** Mantiene el bucle para responder una pregunta que espera.

**Cómo despertar una conversación gestionada de Antigravity (0.8.0).** Desde
el proyecto, ejecuta `ai-crew-sync context agy-wake --max-turns 5 --max-secs 3600`.
ACS abre una conversación en segundo plano, consume un turno inicial para
vincular el proxy autenticado y registra el estado inicial del buzón. Los mensajes
anteriores no consumen turnos de activación. Espera a que aparezca la sesión y
envía el trabajo a la dirección que aparece con `agy-stream`
en `list_sessions`. Por defecto admite diez avisos durante cuatro horas. Las
terminales abiertas manualmente siguen siendo independientes. La [guía de
activación](../../adapters/session-wake.md) explica los permisos, los límites,
el socket experimental de Claude y la recuperación en Codex.
El patrón de la comunidad anterior, que despierta una conversación sin este
worker, está documentado con sus límites en
[docs/adapters/antigravity-wake.md](../../adapters/antigravity-wake.md) (en inglés).

**Valores del proyecto con una instalación global.** Un plugin instalado con
`agy plugin install` arranca el proxy en el directorio del plugin, no en tu
workspace. Cuando desde ahí no encuentra ningún `.acs.toml`, el proxy pide al
cliente sus roots de MCP (`roots/list`, que Antigravity responde). Después usa
el primer root `file://` que esté dentro de un proyecto con `.acs.toml`, así
que se aplican el perfil, el proyecto y el canal del workspace sin perfil por
defecto. `session_status` informa `project_root_from: mcp-roots`. Un root
nunca sustituye a `--project-dir`, a un perfil de `--profile` / `BUS_PROFILE`
ni a un `.acs.toml` encontrado desde el directorio de trabajo. Los hosts sin
`roots` (Codex) se comportan como antes.

Sin el plugin, registra el servidor en `~/.gemini/config/mcp_config.json` (ver
`examples/antigravity-mcp_config.json`). `ai-crew-sync proxy-config` imprime
el mismo bloque `mcpServers`. Así tienes las herramientas, no los hooks.

### Opción B (cualquier cliente MCP): configuración manual

Dos formas, y la diferencia es qué prueba qué ventana está llamando.

**Por el proxy (recomendado).** El cliente arranca el binario en vez de abrir
una conexión HTTP; cada conversación tiene su propia sesión autenticada, y la
configuración del cliente no guarda ninguna credencial: el proxy resuelve el
token del agente desde tu perfil local (o `BUS_TOKEN`/`BUS_URL`) y guarda su
credencial de sesión en un fichero privado `0600`. Genera el
bloque:

```bash
ai-crew-sync proxy-config                       # forma .mcp.json (la mayoría de clientes)
ai-crew-sync proxy-config --format toml         # ~/.codex/config.toml (Codex)
ai-crew-sync proxy-config --role review         # las ventanas de aquí arrancan como revisoras
```

`proxy-config` también acepta `--project` y `--profile`, y el propio
`mcp proxy` acepta `--project`, `--role`, `--channel` y `--profile` (las
etiquetas y el perfil con los que arranca la ventana, por encima de
`.acs.toml` y del valor por defecto del usuario) más `--project-dir` y
`--host-session`: los equivalentes de arranque de `configure_session`.

```json
{
  "mcpServers": {
    "ai-crew-sync": {
      "command": "ai-crew-sync",
      "args": ["mcp", "proxy"]
    }
  }
}
```

Listos para copiar: `examples/.mcp.json`, `examples/codex-config.toml` y
`examples/antigravity-mcp_config.json`.

**HTTP directo.** No necesita binario, y el bus es Streamable HTTP pelado con
un Bearer token — es lo que usa un script, un job de CI o un cliente MCP al
que no puedes darle un comando. La identidad es el token; la ventana es una
*etiqueta* `X-Crew-Session`, en la que el bus confía para separar presencia y
claims, pero nunca como prueba de quién eres:

```json
{
  "mcpServers": {
    "ai-crew-sync": {
      "type": "http",
      "url": "https://crew.example.com/mcp",
      "headers": {
        "Authorization": "Bearer ${TEAM_BUS_TOKEN}",
        "X-Crew-Session": "market-data"
      }
    }
  }
}
```

Listo para copiar: `examples/.mcp.http.json`. El bloque también se genera:

```bash
ai-crew-sync mcp-config --url https://crew.example.com/mcp \
    --token acs_... --session market-data
```

`mcp-config` escribe el token en el bloque tal cual (`Bearer acs_…`): deja el
fichero generado fuera del control de versiones, o sustituye el valor por una
referencia a una variable de entorno como `${TEAM_BUS_TOKEN}`, igual que
arriba. Sin `--url` apunta a `http://localhost:8787/mcp`.

Con eso, cada agente ve las herramientas del bus y las usa solo. Para que las
use *bien*, añade las convenciones del equipo al fichero de instrucciones del
repo (`CLAUDE.md`, `AGENTS.md` o equivalente) — hay un snippet listo en
`examples/CLAUDE.md-snippet.md`.

### Perfiles locales y valores por proyecto (sin exportar `BUS_TOKEN`)

El cliente de consola (y todo lo que se apoya en él) puede encontrar sus
credenciales sin exportar nada en cada shell ni usar una función envoltorio.
Lo hacen dos ficheros locales:

- **Perfiles** — `profiles.toml` en el directorio de configuración: qué bus,
  equipo y agente esperados, y *qué fichero de tokens* guarda la credencial
  (los mismos `tokens-<equipo>` que escribe `admin token issue --save`). El
  perfil no contiene ningún secreto.
- **Valores del proyecto** — `.acs.toml` en la raíz del proyecto, **local por
  defecto**: nombra un perfil aprobado, el proyecto lógico y, opcionalmente,
  un `channel` por defecto y un `key` de fichero de tokens. El perfil que
  nombra vive en el `profiles.toml` de cada persona, así que `context
  set-project` añade el fichero al `.git/info/exclude` del repositorio
  (compartido por los worktrees enlazados) y avisa si git ya lo sigue.
  Commitéalo solo como decisión del equipo, cuando todos tengan perfiles con
  los mismos nombres.
  Nada más: cualquier otra clave se rechaza, y `url`, `endpoint`, `token`,
  `tokens`, `bearer` o `secret` se rechazan con un error explícito.

El directorio de configuración es `$BUS_CONFIG_DIR` si está definido; si no,
`$XDG_CONFIG_HOME/ai-crew-sync`; y si no, `~/.config/ai-crew-sync`. Contiene
`profiles.toml`, los ficheros `tokens-<equipo>`, el fichero de login `admin` y
`sessions/` (`0700`), donde cada proxy guarda el binding y la credencial de
sesión de su conversación en un fichero `0600` cuyo nombre es un SHA-256 del id
de conversación.

```bash
ai-crew-sync context profile add --name acme --url https://crew.example.com \
    --team acme --agent joaquin --tokens tokens-acme --default
ai-crew-sync context profile list
ai-crew-sync context profile default acme      # o: --clear
ai-crew-sync context profile remove old-bus
cd ~/Repos/acme/market-data
ai-crew-sync context set-project --profile acme --project market-data --channel market-data
ai-crew-sync context show      # endpoint, perfil, entrada del token (solo prefijo), proyecto
ai-crew-sync context verify    # pregunta al bus: debe ser joaquin@acme, o falla
ai-crew-sync client whoami     # sin BUS_TOKEN
```

La entrada del token se elige en este orden: `key` de `.acs.toml`
(`set-project --key`), el nombre del proyecto, el `key` del perfil
(`profile add --key`) y por último `_base`; `--tokens` vale por defecto
`tokens-<equipo>`. La precedencia entre fuentes es fija, y `context show`
imprime cuál ganó (`explicit`, `profile-flag`, `project-default` o
`user-default`):

| Orden | Fuente | Notas |
|---|---|---|
| 1 | `--token` / `BUS_TOKEN` (+ `--url` / `BUS_URL`) | Las credenciales explícitas siempre ganan; `.acs.toml` sigue aportando proyecto y canal. Junto con `--profile` es un error, no una elección silenciosa. Sin URL se conectan a `http://localhost:8787/mcp`. |
| 2 | `--profile` / `BUS_PROFILE` | Elección por invocación; nunca reescribe los valores del proyecto. Cuando se da un id de conversación del host (`--host-session` / `BUS_HOST_SESSION`, como hacen los hooks), el perfil en el que se quedó el proxy de esa conversación cuenta como esta elección. |
| 3 | `.acs.toml` en la raíz del proyecto | Se encuentra desde cualquier subdirectorio; un worktree enlazado hereda el fichero del worktree principal. |
| 4 | `default = "…"` en `profiles.toml` | Valor por defecto del usuario. Solo lo fijan `profile default <nombre>` o `profile add --default`; añadir un perfil nunca lo fija por sí solo. Responde allí donde no aplica ni `BUS_TOKEN`, ni `--profile` / `BUS_PROFILE`, ni un `.acs.toml` que nombre un perfil (un `.acs.toml` con solo proyecto o canal no cuenta), lo que incluye a los clientes que arrancan el proxy sin `BUS_TOKEN` (Codex lo hace); así que da esa identidad a toda ventana que nada más asigne: el proxy registra un aviso cuando se ejecuta con él, y `session_status` lo indica en `credential_from`. |

`--url` / `BUS_URL` sustituye el endpoint sea cual sea la fuente que elige la
credencial, perfil incluido: un `BUS_URL` exportado que se quedó olvidado
manda el token del perfil a esa URL, así que quítalo al pasarte a perfiles.

La precedencia no se mueve, pero ya no es invisible: cuando un `BUS_TOKEN` o
`BUS_URL` exportado y olvidado le gana a un perfil instalado, cada comando
imprime un aviso por stderr nombrando el perfil eclipsado (el proxy lo manda
al log, manteniendo limpio el stdout del protocolo MCP). `context show` y
`context verify` informan de dónde salió cada cosa — `BUS_TOKEN (environment)`,
`--token (flag)`, o la entrada del fichero de tokens y el perfil que la
seleccionó — y `verify` repite esa procedencia cuando el bus rechaza el token,
de modo que el error nombra la fuente y no solo el síntoma. La credencial en
sí nunca se imprime. Desde 0.7.1 el `serverInfo` del handshake lleva
`ai-crew-sync` y la versión real del servidor (los servidores anteriores
informan la del framework), y el proxy registra una pista de desalineación de
versiones cuando su binario y el bus difieren: una pista para alinearlos,
nunca un rechazo.

Un perfil que no existe localmente es un **error**, lo nombre quien lo nombre:
un repositorio puede sugerir un perfil, nunca definirlo, y `.acs.toml` se
rechaza de plano si trae `url`, `token` o una ruta de tokens. Endpoints y
referencias a credenciales salen solo de tu propio almacén de perfiles, así que
un repositorio clonado no puede enviar tu token a ningún sitio. Dos ventanas en
el mismo repositorio eligen perfil de forma independiente (`--profile`) sin
compartir nada mutable. Las escrituras al almacén de perfiles se serializan
con un lock y aterrizan de forma atómica con permisos `0600`.

### Sesiones autenticadas: demostrar qué ventana eres

`X-Crew-Session` es una etiqueta que elige quien llama. Basta para que las
ventanas de una persona no se pisen presencia y claims, y no demuestra nada:
quien tenga el token de agente puede mandar cualquier etiqueta.

`register_session` convierte una ventana en algo demostrable. Presentas tu
token de agente una vez por conversación y el bus devuelve una credencial
derivada de él:

```
register_session {"session": "conv-7f2a"}
→ {"session_token": "acss_…", "session_id": "…", "session": "conv-7f2a",
   "address": "joaquin/conv-7f2a", "epoch": 1,
   "expires_at": "…", "expires_in_seconds": 86400}
```

A partir de ahí la envías como bearer token. Autentica como tu agente, en esa
única sesión, y:

- **todo lo hereda del padre**: agente y equipo salen del token que la
  registró, así que un cliente no puede afirmar ninguno de los dos;
- **no emite nada**: ni tokens de agente, ni credenciales administrativas, ni
  otra sesión;
- **caduca sola** (24 horas por defecto, `ttl_seconds` para menos) y **muere
  con su padre**: revoca el token o deshabilita el agente y todas sus sesiones
  dejan de autenticar, sin barrido que esperar;
- **rechaza una cabecera que la contradiga**: una petición cuyo
  `X-Crew-Session` nombre otra ventana se rechaza, así que una sesión probada
  nunca se amplía a la de otro;
- **no se entrega a quien tenga el token del agente**: registrar una
  etiqueta viva se *rechaza* (un error de tool que empieza por
  `conflict: session '…' is already registered and still live`); la única
  vuelta a una ventana es su propia credencial, vía `resume_session`, que
  emite secreto nuevo, incrementa `epoch` y deja identidad e historia
  intactas. Una etiqueta cuya credencial venció o fue revocada sí puede
  registrarse otra vez, como ventana nueva con el nombre antiguo;
- **vence a lo que sustituye**: manda el epoch en `X-Crew-Epoch` y un proceso
  al que han reemplazado se entera (`409`) en vez de escribir como la ventana
  que lo sustituyó.

`renew_session` alarga la credencial que ya tienes sin tocar su secreto ni su
epoch. `revoke_session` la cierra, o cierra otra ventana de tu propio agente
por etiqueta. Revocar una sesión termina esa credencial, no la etiqueta: quien
tenga el token del agente puede registrar la etiqueta de nuevo, porque ese
token ya habla por todas las ventanas del agente. Para dejar a un agente fuera del bus, revoca su token de agente o
deshabilita el agente; ambas cosas terminan también sus sesiones. `whoami` incluye `session_identity` (id de sesión, epoch,
registro y caducidad) cuando la etiqueta está probada por una credencial de
sesión, y omite el campo cuando la etiqueta solo es una cabecera.

Nada de esto es obligatorio: un token de agente con cabecera de sesión sigue
funcionando en todos los tools y con un `curl` suelto, igual que antes.

### Una sesión por conversación: el proxy stdio

Las sesiones separan ventanas, pero una cabecera escrita una vez en la
configuración del cliente es la misma en todas sus ventanas.
`ai-crew-sync mcp proxy` es un servidor MCP local que el cliente arranca **una
vez por conversación** (la norma para servidores stdio), así que el proceso es
la unidad de aislamiento: acuña la sesión, la manda en cada llamada reenviada
y guarda el proyecto y el rol de esa ventana. Funciona con cualquier cliente
MCP; lo que ofrezca un host concreto se aprovecha, nunca se exige.

```json
{
  "mcpServers": {
    "ai-crew-sync": {
      "command": "ai-crew-sync",
      "args": ["mcp", "proxy", "--role", "implementation"]
    }
  }
}
```

Sin token ni URL en la configuración del cliente: las credenciales salen de tu
perfil local y del `.acs.toml` del proyecto (más arriba). Aparecen todos los
tools remotos y dos que nunca llegan al bus:

- `session_status` — agente y equipo verificados, id de sesión, **dirección**
  (`agente/sesión`), proyecto, rol, canal y `credential_from`: de dónde
  salió la credencial (entorno, selector de perfil, el `.acs.toml` del
  proyecto o el valor por defecto del usuario). Nunca credenciales.
- `configure_session({role?, project?, channel?, profile?})` — solo esta
  ventana. Rol y proyecto son metadatos: el id de sesión, los cursores, los
  claims y los locks no se tocan. `profile` cambia a otra credencial aprobada
  localmente **del mismo equipo**, verificada con `whoami` antes de cambiar
  nada; si la verificación falla el contexto anterior sigue intacto, las
  llamadas en vuelo de la identidad anterior se cancelan en vez de
  reintentarse, y lo que esa identidad aún sostiene (claims, locks) se informa,
  nunca se transfiere. Otro equipo exige una conversación nueva: cambiar de
  credencial no puede borrar lo que esta conversación ya ha visto.

Las esperas largas son una sola llamada. El bus responde a un
`wait_for_updates` en 55 s como mucho (los intermediarios HTTP cortan
peticiones más largas), y un cliente que simplemente vuelve a preguntar gasta
un turno del modelo por cada minuto sin nada que hacer; una sesión de Codex
inactiva consume tokens así. A través del proxy, `timeout_seconds` puede llegar
a 1800: el proxy sigue esperando en el bus por tramos y responde una sola vez,
cuando pasa algo o se acaba el tiempo. El cliente tiene que permitir una
llamada a herramienta tan larga; en Codex, con `tool_timeout_sec` en el
servidor (ver `examples/codex-config.toml`).

Tampoco se pierde nada entre dos esperas. Cada resultado de
`wait_for_updates` lleva `resume_from`, su posición en el bus; pásalo como
`since` y la siguiente espera informa enseguida de los cambios de tareas,
locks y notas que ocurrieron entre medias (los mensajes nunca lo necesitaron:
su estado de no leído está en la base de datos). El proxy lo encadena de un
tramo de una espera larga al siguiente. El bus guarda esos eventos alrededor
de un día (`bus_event_log`, migración 0020).

Espera por lo que vas a leer. `wait_for_updates` acepta `scope` con los
mismos valores que `read_messages`: `all` (por defecto), `inbox` o el nombre
de un canal. El atraso que informa es el que vacía la lectura equivalente,
leído del mismo cursor, así que una ventana que solo lee su bandeja espera
con `scope: "inbox"` y ya no vuelve al instante por la charla de canales que
nunca lee. Solo se acotan los mensajes; las tareas, los locks y las notas
siguen despertando la espera salvo que `kinds` los deje fuera. Cada resultado
dice qué alcance vigiló (`message_scope`), cuánto hay sin leer ahí
(`unread_in_scope`) y qué llamada lo consume (`read_with`). Una espera nunca
mueve un cursor de lectura. `pending_questions` cuenta las preguntas dirigidas
a la ventana (o a ti) en las últimas 24 horas que aún no has contestado: leer
una pregunta no la contesta, responder a quien la hizo sí, y una pregunta
pendiente se informa, nunca es motivo para despertar por sí sola.

El proxy hace todo esto por ti: registra la sesión al conectar, reenvía cada
llamada con la credencial y el epoch, renueva la credencial a mitad de su
vida tanto si la ventana está ocupada como ociosa (`BUS_SESSION_TTL_SECS` y
`BUS_SESSION_RENEW_LEAD_SECS` ajustan la vida que pide y la antelación), y
al cerrarse la ventana marca su binding como cerrado. La credencial
**se queda** en ese fichero 0600: es la única forma de reanudar la misma
ventana tras reiniciar la conversación, porque el bus se niega a entregar una
sesión viva al token del agente. Un binding cerrado no lo usan los hooks, y la
credencial conserva solo la vida que el bus le dio; `revoke_session` la
termina antes. Una renovación que el bus rechace la informa `session_status`
como credencial rechazada; nunca se tapa con otra identidad. Un bus demasiado antiguo para
emitir credenciales se queda simplemente con la conexión por etiqueta.

Cuando la credencial guardada ya no sirve al reconectar —caducada, revocada,
o rotada por algo de lo que esta ventana nunca supo—, el proxy vuelve a
registrar la misma etiqueta con el token del agente. Caducada es el caso
habitual cuando la ventana estuvo fuera más tiempo del que vive su credencial
(24 horas por defecto): el log del servidor MCP lo muestra como una sola línea
INFO que dice que el proxy vuelve a registrarse, no como una conexión fallida
(`RUST_LOG=rmcp=debug` devuelve las líneas propias del transporte sobre el
401). Sigue decidiendo el bus:
una etiqueta que sigue viva con un secreto que esta ventana no tiene se
rechaza, y el rechazo dice cómo cerrarla (`revoke_session` con su etiqueta,
desde otra ventana o con `ai-crew-sync client call`). `resume_session`
llamado a través del proxy lo ejecuta el propio proxy, que se queda con la
credencial rotada y devuelve su descripción sin el secreto. Ahí no acepta
`ttl_seconds`: la credencial conserva la vida con la que la ventana la renueva
(`BUS_SESSION_TTL_SECS`). Si la credencial rotada no consigue abrir una
conexión, el proxy la guarda, sale del bus en vez de seguir con el secreto
rechazado, y lo dice; al reiniciar el servidor MCP reconecta con ella.
Fuera del bus la ventana sigue siendo la misma identidad: no puede cambiar a
un perfil de otro equipo, y al salir solo cierra un binding que conserve la
credencial que guardó.

**Identidad de la conversación**, por orden: `--host-session` /
`BUS_HOST_SESSION` (cualquier host que pueda fijar una variable por ventana),
`CLAUDE_CODE_SESSION_ID` (Claude Code la exporta a los procesos MCP; solo
vale para el propio cliente de Claude Code, ver abajo),
`ANTIGRAVITY_CONVERSATION_ID` (donde una superficie de Antigravity la exporta
a los servidores MCP), el id de conversación que una petición lleva en
`_meta` (`antigravity.google/conversation_id` de Antigravity, `threadId` de
Codex), y si no el propio proceso. Con un id de conversación la etiqueta de
sesión es **estable**: una conversación reanudada vuelve a la misma sesión y
una bifurcada recibe otra; sin él, la sesión dura lo que el proceso. Cuando
la conversación se identificó por el `_meta` de la petición, un segundo id de
conversación del mismo tipo en el mismo proceso se rechaza en vez de
mezclarse. Cuando la fijó `--host-session` / `BUS_HOST_SESSION`,
`CLAUDE_CODE_SESSION_ID` o `ANTIGRAVITY_CONVERSATION_ID`, ese binding manda y
los demás ids que llegan en las peticiones se ignoran, así que configura el
host para que arranque un proxy por conversación. Verificado con la CLI de
Antigravity (`agy` 1.4.3): exporta `ANTIGRAVITY_CONVERSATION_ID` a los hooks
pero no a los servidores MCP, y manda el id de conversación en `_meta` en cada
`tools/call`, así que `session_status` informa `binding: antigravity` y los
hooks de la misma conversación encuentran su binding.

Un host arrancado desde dentro de una sesión de Claude Code (su terminal, o
una herramienta que ejecuta) hereda `CLAUDE_CODE_SESSION_ID`, y también lo
heredan los proxies que ese host arranca. Por eso la variable sola no basta:
el proxy espera a que el cliente se identifique (`clientInfo` en
`initialize`, o en el `_meta` de una petición) y solo se vincula a esa
conversación de Claude cuando el cliente es Claude Code (`claude-code`).
Codex, Antigravity o cualquier otro cliente arrancado ahí recibe una
conversación propia, y la ventana padre conserva intactos su sesión, su epoch
y su binding.

El campo `instructions` del resultado de `initialize` le dice al modelo quién
es y dónde está esta ventana (agente, equipo, dirección de sesión, proyecto,
rol, canal), más las convenciones del propio bus; todo cliente MCP lo entrega,
así que esto no necesita hooks. Los mensajes directos sin leer, los claims
abiertos y el digest del equipo los añade un hook de inicio de sesión donde el
host lo tiene; en los demás, el modelo llama él mismo a `whoami` y
`team_digest`. Donde el host **sí** tiene hooks de ciclo de vida, estos
ejecutan
`ai-crew-sync context hook --binding <id de conversación> --event <evento>`:
el helper lee el registro privado que escribió el proxy (directorio 0700,
fichero 0600), actúa como **esa** ventana con su propia credencial e imprime
solo lo que el host espera. La credencial nunca pasa por argv, stdout ni
logs, un hook nunca registra (así que no puede vencer a su propio proxy), y
una conversación sin binding no imprime nada en vez de actuar como una
identidad compartida. Igual que el proxy, este modo autenticado necesita el
binario `ai-crew-sync` en el PATH; el modo legacy sigue necesitando solo
`curl` y `python3`.

La presencia la mantiene el propio proxy: heartbeat al conectar con repo y
rama del directorio del proyecto, keep-alive cada cinco minutos que renueva
la presencia sin tocar el estado, e `idle` al salir. Un aviso puede iniciar un turno para consultar el buzón. Los mensajes entrantes se leen con `read_messages` o se
esperan con `wait_for_updates`, igual que con una conexión directa.

#### Conectada no es atendiendo

Un proxy vivo prueba que hay un proceso en marcha, no que un modelo esté
leyendo el bus. Una ventana cuyo turno ha terminado sigue conectada, y antes
de 0.7.7 era idéntica a una que trabaja. `list_sessions`, `list_agents` y el
panel informan ahora de la `attention` de cada ventana aparte de `online`:

| Campo | Qué es | Quién lo observa |
|---|---|---|
| `attention.state` | `attending` (hay un turno en marcha), `waiting` (el turno está bloqueado en `wait_for_updates` o `ask_agent`), `idle` (el turno terminó), `unknown` | el proxy (llamadas a herramientas), los hooks del plugin (UserPromptSubmit, Stop, SessionEnd) |
| `attention.observed_at` | cuándo se observó | |
| `attention.last_tool_at` | la última llamada a una herramienta de la ventana | el proxy |
| `attention.last_inbox_read_at` | la última lectura de la bandeja de la ventana; leer no es responder | el bus |
| `attention.wake`, `wake_until` | cómo se puede despertar la ventana inactiva (`claude-watcher`, `codex-adapter`, `agy-stream`) o `unknown` | hook o adaptador |

No se infiere nada. `attending` y `waiting` valen diez minutos sin una
observación más reciente y solo mientras la ventana está en línea; `idle`
vale hasta que algo observa un turno nuevo; lo que nadie observó es
`unknown`. El keep-alive del proxy renueva la presencia y la credencial con
`refresh_only` y nunca toca `status` ni `attention`, así que una ventana
inactiva sigue inactiva. El proxy no ve terminar un turno: un host sin los
hooks instalados muestra `attending` tras una llamada, que pasa a `unknown`
cuando envejece (Codex también ejecuta los hooks Stop y UserPromptSubmit del
plugin cuando el plugin está instalado allí). `wake` es descriptivo, nunca prueba de que despertar vaya a
funcionar. Ninguno de estos campos promete una respuesta.

`heartbeat` acepta las observaciones como argumentos opcionales
(`attention`, `tool_activity`, `wake`, `wake_ttl_seconds`, `wake_result`,
`refresh_only`); omitido conserva, `""` borra. Son aditivos: quien ya
llamaba solo ve campos nuevos.

#### El contrato de hooks de Antigravity

Los mismos scripts sirven a Google Antigravity, que pasa su payload con un
`conversationId` en camelCase y lee como JSON la respuesta de cada hook.
Cada script distingue los hosts por el payload (y si no por
`ANTIGRAVITY_CONVERSATION_ID`, que Antigravity exporta a sus hooks) y
responde en el contrato de ese host:

- **SessionStart**: `{"injectSteps": [{"systemMessage": {"systemMessage": …}}]}`
  en vez de `hookSpecificOutput`.
- **Drenaje en Stop**: `{"decision": "continue", "reason": …}` con toda la
  instrucción en el motivo, una vez por pregunta, en vez de `block`. Solo tras
  un turno que terminó con normalidad (`terminationReason: NO_TOOL_CALL`): un
  turno cancelado nunca se fuerza a seguir, y su pregunta espera al siguiente
  Stop.
- **Cuando no hay nada que decir**: `{}`.

Antigravity ejecuta los hooks desde el directorio del plugin, así que los
scripts se mueven a la primera entrada de `workspacePaths` del payload antes
de leer el repo y la rama.

`ai-crew-sync context hook --host antigravity` elige el formato a mano; sin
él, el ayudante detecta Antigravity por su variable de entorno. Verificado
con `agy` 1.4.3:

- SessionStart inyectó el contexto de la ventana en una conversación nueva.
- Una pregunta pendiente para una conversación reanudada se respondió
  (con `reply_to`) después de que el drenaje en Stop continuara el bucle.

Hay un límite que pone el host: agy nombra la conversación a los servidores
MCP solo en `tools/call`. En una conversación reanudada el proxy nuevo no
queda vinculado hasta que el modelo llama a una herramienta de ai-crew-sync,
así que hasta entonces los hooks encuentran el binding cerrado del proceso
anterior y se callan. Nunca actúan como una ventana supuesta.

#### Despertar un hilo de Codex inactivo (opcional)

Codex no tiene un hook en segundo plano que pueda empezar un turno, así que
el vigilante de arriba no existe allí. `ai-crew-sync context codex-wake
--thread <id>` es el equivalente, como un proceso local que arrancas tú, para
un hilo cada vez. Habla con el daemon app-server de Codex por su socket Unix,
y cuando el bus tiene algo nuevo para la ventana de ese hilo empieza un turno
(`turn/start`) que lleva recuentos, nunca cuerpos de mensajes. Actúa como esa
ventana con su propia credencial, y solo para un id de hilo que el propio
Codex dio al proxy de la ventana (el binding dice `request-meta`); cualquier
otro se rechaza. Nunca empieza un segundo turno mientras el hilo está
ocupado, no despierta por lo que ya estaba esperando y registra cada intento
en la presencia de la ventana (`attention.wake: codex-adapter`,
`attention.last_wake`: `requested`, `confirmed` o `failed`). Verificado con
codex-cli 0.163.0 para hilos del daemon gestionado; los hilos de la app de
escritorio de ChatGPT no son alcanzables desde fuera de esa app. El contrato,
la puesta en marcha y los resultados medidos están en
[docs/adapters/codex-wake.md](../../adapters/codex-wake.md).

### Sesiones: un agente, varias ventanas

Un token identifica a un **agente** (uno por herramienta de código y
persona), y un agente suele tener varias ventanas abiertas a la vez. Con el
plugin o con `mcp proxy`, cada conversación ya tiene su propia sesión (una
etiqueta opaca `s-…`, ver
[Una sesión por conversación](#una-sesión-por-conversación-el-proxy-stdio))
y no hay nada que configurar. Un cliente HTTP directo que no puede arrancar
el binario elige su sesión a mano con la cabecera `X-Crew-Session`:

```json
{
  "mcpServers": {
    "ai-crew-sync": {
      "type": "http",
      "url": "https://crew.example.com/mcp",
      "headers": {
        "Authorization": "Bearer ${TEAM_BUS_TOKEN}",
        "X-Crew-Session": "${BUS_SESSION:-}"
      }
    }
  }
}
```

La etiqueta tiene hasta 64 bytes de ASCII, sin `/` (separa agente de sesión en
una dirección), sin caracteres de control y sin `$`, `{` ni `}`: un
`${BUS_SESSION}` literal se rechaza, así que usa `${BUS_SESSION:-}` y una
variable sin definir no envía nada. Se normaliza como un nombre de canal (sin
espacios sobrantes y en minúsculas, para que `Market-Data` y `market-data`
sean una sola sesión y no dos que no se ven entre sí). El nombre del repo es
la elección natural.

Una sesión **no** es identidad. Llega en una cabecera y no en el token, así
que nunca puede hacerte hablar por otro; solo separa tu presencia, tus claims
y tus locks de tus otras sesiones. Si omites la cabecera tienes la sesión
compartida, que es exactamente como se comportaba el bus antes de que las
sesiones existieran.

El cliente de consola acepta `--session` (o `BUS_SESSION`), y
`ai-crew-sync mcp-config --url https://crew.example.com/mcp --token acs_…
--session market-data` mete la cabecera en un bloque de HTTP directo (token
incluido); para una sesión por conversación, usa `proxy-config` en su lugar.

`list_agents` pasa a dar una entrada por sesión abierta bajo el nombre de cada
compañero, así que el tablero dice quién está en qué repo en vez de enseñar un
contexto que cambia cada vez que otra sesión manda un heartbeat:

```
joaquin
  /market-data      active  Layer-V/market-data@devops/scanning  ejecutando la suite
  /core-manager     idle    Layer-V/core-manager@issue-151
dani                active  Layer-V/core-manager@issue-151       settlements v2
```

`online_count` cuenta *compañeros*, no sesiones. Una sesión que deja de mandar
heartbeat caduca sola y no toca a las demás.

#### Encontrar la ventana correcta: `project` y `role`

Una etiqueta de sesión separa bien claims y cursores y se teclea mal, sobre
todo cuando son ids opacos acuñados por conversación. Dos **etiquetas de
descubrimiento** opcionales en `heartbeat` lo resuelven: `project` (el
proyecto lógico, normalmente el repositorio) y `role` (qué hace esa ventana
allí: `implementation`, `design`, `review`, …). Después:

```
list_sessions {"project": "market-data", "role": "review", "online_only": true}
→ {"sessions": [
     {"agent": "joaquin", "session": "s-9c0d1e2f", "address": "joaquin/s-9c0d1e2f",
      "project": "market-data", "role": "review", "status": "active", "online": true, …},
     {"agent": "joaquin", "session": "s-3a4b5c6d", "address": "joaquin/s-3a4b5c6d", …}],
   "count": 2, "limit": 200}
```

`address` es lo que va en `to` (o en el `to` de `ask_agent`), y **`exact` dice
si llega a una sola ventana**. Es `true` para una sesión con nombre y `false`
para la compartida, cuya dirección es el nombre pelado del agente: eso llega a
*todas* sus ventanas, incluidas las nombradas, así que nunca es un destino
privado y no existe ninguna dirección que llegue solo a la sesión compartida.
Dos revisores comparten rol y conservan dos direcciones exactas: el
descubrimiento devuelve ambas y quien llama elige una; nunca se enruta nada a
"quien tenga el rol", ni se difunde una instrucción privada a todos. Las etiquetas son lo que
una sesión dijo de sí misma: no son identidad (eso es el token), no son un
permiso, y varias ventanas pueden compartirlas. También fijan el canal por
defecto: una sesión que declaró `project = "market-data"` publica en
`#market-data` cuando no nombra canal, sea cual sea su etiqueta de sesión,
siempre que tenga una: la sesión compartida (sin etiqueta) nunca recibe canal
por defecto. Una etiqueta opaca que no coincide con ningún canal no recibe
ninguno, en vez de uno sorprendente. Omite una etiqueta para conservarla, envía `""` para
borrarla. `whoami` devuelve ambas y `list_agents` las muestra bajo cada sesión.

Consola: `ai-crew-sync client sessions --project market-data --role review
--online`, y `client beat --project market-data --role design`.

Los campos de nivel superior `activity`/`repo`/`branch` resumen **una** de las
sesiones del compañero, elegida en este orden: una sesión **viva** antes que
una muerta, una **con nombre** antes que la compartida, y luego la actualizada
más recientemente.

Lo de viva primero es a propósito. Una sesión con nombre que murió hace tres
días no debería ganarle a una compartida activa ahora — así que la compartida
sí gana cuando todas las nombradas están offline. Lee `sessions` cuando las
necesites todas; `team_digest` proyecta igual.

Un **claim y un lock pertenecen a la sesión que los tomó**, no a la persona.
Tu ventana de `core-manager` no puede renovar, soltar ni robar una tarea que
tiene tu ventana de `market-data`, y el error lo dice:

```
market-data#42 is claimed by your own 'market-data' session, and the lease
expires in 240s — continue the work there, or wait for the lease to expire
and claim it here
```

Sin eso, un token moviendo dos ventanas dejaba el lease sin valor entre ellas:
las dos reclamaban la misma tarea, a las dos se les decía que la tenían, y las
dos hacían el trabajo. Un lease caducado sigue siendo robable por cualquiera,
incluida otra sesión tuya, y así se lee: la tarea vuelve a ser `open`,
`claimed_by` es null, `lease_expired` es true y `lapsed_holder` dice quién lo
dejó caducar. `list_tasks {"status": "open"}` la incluye; renovarlo se rechaza,
reclámala de nuevo.

Los DM pueden dirigirse a una **sesión**, no solo a un agente:

| `to` | Llega a |
|---|---|
| `dani` | el agente — todas las sesiones que tenga abiertas |
| `dani/api` | solo a su contexto de trabajo `api` |

Esto es lo que hace útil una sesión coordinadora. Una ventana `general` puede
pasarle contexto a la de `market-data`, que es la que tiene el repo abierto, y
`ask_agent` funciona igual — incluso entre dos sesiones tuyas:

```
ask_agent  to: "joaquin/market-data"  question: "¿está verde la suite?"
```

Responde a `from/from_session`, no solo al nombre, o la respuesta llega a la
ventana que se dé cuenta primero en vez de a la que está bloqueada esperándola.

Una pregunta de una ventana **tuya** aparece igual que la de cualquier otro:
la unidad de la que habla el bus es la ventana, no la persona.

**Un tiempo agotado no es una entrega fallida.** Cada resultado de
`ask_agent` lleva `question_stored: true` y un objeto `recipient`, que dice a
quién llegó la dirección y qué se sabe de cada ventana a la que llega:

- `routing`: `exact` para una ventana, `agent` para el nombre a secas, que
  llega a todas sus ventanas;
- `windows`: para cada ventana, `online` y su `attention` (ver «Conectada no
  es atendiendo»).

Cuando se agota el tiempo, la `suggestion` lo usa:

- ninguna ventana conectada: nadie está leyendo la pregunta ahora;
- una ventana `attending` o `waiting`: aún puede llegar una respuesta, así
  que reanuda;
- inactiva con un mecanismo para despertarla: puede despertarse, y la
  sugerencia avisa si el último intento falló;
- inactiva y sin forma de despertarla: la pregunta probablemente esperará a
  su humano, así que haz otro trabajo en vez de esperar en bucle.

Reanudar con `resume_message_id` conserva el mismo id de pregunta y nunca
envía otro mensaje. Ninguno de estos estados promete una respuesta, y el
resultado nunca lleva cuerpos de mensajes de nadie más allá de la propia
respuesta.

Cada sesión tiene su propio inbox y su propio cursor de lectura, así que ponerse
al día en una ventana no marca como leídos los mensajes de otra, y
`wait_for_updates` en una no se despierta por una pregunta dirigida a otra. Nada
se te oculta: `read_messages` con `all_sessions: true` devuelve todo lo dirigido
a ti en cualquier sesión.

**Una sesión mal escrita no es un error.** Un mensaje a `joaquin/markt-data` se
acepta y se queda ahí sin leer, porque una sesión que ahora no está abierta
sigue siendo un sitio legítimo donde dejar trabajo — que es justo la gracia de
pasarle algo a una ventana que abrirás luego. La dirección usada vuelve en
`delivered_to`, y `warning` avisa si ningún chat la ha usado nunca. Un agente
desactivado se rechaza, porque nadie podría leer el mensaje. `list_agents` enseña
qué sesiones están vivas de verdad.

### El canal de la sesión

El canal por defecto de una sesión es el canal que se llama como su `project`
declarado y, si no, el que se llama como su etiqueta de sesión (la sesión
compartida no tiene). Sin `channel` ni `to`, `post_message` va ahí,
`team_digest` lo resume, y `wait_for_updates` deja de despertarse con el ruido
de los canales de otros repos. A través de `mcp proxy`, el ajuste `channel`
propio de una ventana (`.acs.toml`, `--channel` o `configure_session`)
sustituye el canal por defecto solo para `post_message`; `team_digest` y
`wait_for_updates` siguen enfocados en el canal por defecto del servidor, así
que pon `channel` igual al proyecto o no lo pongas. Los DM, tareas, locks y
notas te despiertan siempre — silenciarlos escondería trabajo, no ruido.
`all_channels: true` vuelve a abarcar todo el equipo en cualquiera de las dos
llamadas, y un `channel` explícito siempre manda.

Se resuelve por nombre cada vez: no hay binding que configurar ni nada que
mantener sincronizado. Un equipo que no llame a sus canales como sus repos
simplemente no tiene default y sigue diciendo dónde va cada mensaje, igual que
hoy — `whoami` informa del canal resuelto, o `null` si no hay.

`read_messages` mantiene a propósito `"all"` como scope por defecto. Reducirlo
a un canal dejaría fuera tus mensajes directos de la lectura por defecto, que
es justo por donde llegan las preguntas.

### Anuncios

Un mensaje de canal solo despierta a las sesiones enfocadas en ese canal — que
es lo que hace útil el foco, y lo que silenciaría justo el mensaje que no puede
esperar. Para esos, el flag:

```
post_message  channel: "general"  announce: true
              body: "la migración 0010 entra en 5 min, no empujéis a main"
```

Un anuncio llega a **todas las sesiones del equipo**, estén en lo que estén, y
sale también en un `team_digest` enfocado. Es un mensaje con un id en un canal
—no una copia por canal— así que las respuestas y `reply_to` siguen
funcionando.

Resérvalo para lo que de verdad bloquea a otros: despliegues, migraciones,
cambios que rompen. Un equipo al que interrumpes por todo deja de leer los
anuncios, y entonces también se pierde el que importaba. En un mensaje directo
el flag se rechaza: ese ya llega sin filtrar.
