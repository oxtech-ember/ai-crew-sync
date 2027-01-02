# Referencia

[Volver al README](../../../README.es.md)

## Configuración

Cada ajuste es un flag con una variable de entorno detrás; el binario además
carga un `.env` del directorio de trabajo. `.env.example` documenta las del
servidor con sus defaults.

**El servidor** (`serve`):

| Variable | Default | Qué hace |
|---|---|---|
| `DATABASE_URL` | — (obligatoria) | Cadena de conexión a Postgres. También la necesita cada comando de operador. |
| `DATABASE_USER_FILE`, `DATABASE_PASSWORD_FILE` | sin fijar | Ficheros (secrets de Docker) cuyo contenido, sin espacios alrededor, sustituye al usuario o la contraseña de `DATABASE_URL`; el fichero gana. Un fichero ilegible o vacío es un error. |
| `BUS_BIND` | `0.0.0.0:8787` | Dirección de escucha. |
| `BUS_AUTO_MIGRATE` | `true` | Aplica las migraciones al arrancar. Desactívala para volver a un binario anterior. |
| `BUS_ALLOWED_HOSTS` | `localhost,127.0.0.1,0.0.0.0,[::1]` | Cabeceras `Host` aceptadas (anti DNS-rebinding). El fichero compose, `.env.example` y el fichero de entorno empaquetado traen `*` por defecto, que desactiva la comprobación. |
| `BUS_ALLOWED_ORIGINS` | vacía (comprobación apagada) | Orígenes de navegador autorizados a llamar a `/mcp`, separados por comas; vacía o `*` la desactiva. El fichero compose no la pasa. |
| `BUS_MAX_REQUEST_BYTES` | 8 MiB | Límite del cuerpo de petición MCP (`413`). |
| `BUS_RATE_LIMIT_PER_MINUTE` | `600` | Peticiones por credencial presentada y por proceso (`429`); `0` lo desactiva. `/admin` recibe una décima parte. |
| `BUS_DASHBOARD_SECRET` | aleatorio por proceso | Firma las cookies de sesión del dashboard. Fíjalo, compartido por todas las réplicas, o las sesiones no sobreviven a un reinicio ni pasan de una réplica a otra. |
| `BUS_EVENT_PING_SECS` | `30` | Cada cuánto hace ping cada réplica a su propia conexión LISTEN; tres ecos perdidos la vuelven a enganchar. |
| `BUS_NATS_URL` | sin fijar | El broker. Sin fijar significa que nunca se contacta con ningún broker. También la leen `team stream` y `conversations migrate`. |
| `BUS_NATS_CREDENTIALS` | sin fijar | El fichero de credenciales de *runtime* del servidor (no puede crear streams). |
| `BUS_NATS_USER`, `BUS_NATS_PASSWORD_FILE` | `bus`, sin fijar | Usuario y contraseña para un broker con bloque `authorization`; el fichero de contraseña (un secret de Docker) se recorta. Lo usan el servidor y `team stream`/`team migrate`. Un fichero ilegible o vacío es un error, y también combinarlo con `BUS_NATS_CREDENTIALS`. |
| `BUS_PUBLICATION_WORKER` | `true` | Si esta réplica drena el outbox (solo con broker). |
| `RUST_LOG` | `ai_crew_sync=info,tower_http=info,warn` | Filtro de logs. |

**Los clientes, el proxy y los hooks**:

| Variable | Qué hace |
|---|---|
| `BUS_URL`, `BUS_TOKEN` | Endpoint y token de agente explícitos; ganan a cualquier perfil (ver [precedencia](clients.md#perfiles-locales-y-valores-por-proyecto-sin-exportar-bus_token)). |
| `BUS_PROFILE` | Elige un perfil local para esta invocación. |
| `BUS_SESSION` | Etiqueta de sesión para el cliente de consola y los hooks legacy. |
| `BUS_HOST_SESSION` | El id de conversación del host: fija la sesión del proxy y permite a los hooks actuar como esa ventana. |
| `BUS_PROJECT_DIR` | Dónde buscar `.acs.toml` (por defecto: el directorio de trabajo; el proxy también respeta `CLAUDE_PROJECT_DIR`). |
| `BUS_CONFIG_DIR` | El directorio de configuración (por defecto `$XDG_CONFIG_HOME/ai-crew-sync`, y si no `~/.config/ai-crew-sync`). |
| `BUS_SESSION_TTL_SECS` | La vida que pide el proxy para su credencial de sesión (60 – 86400; por defecto las 24 h del bus). |
| `BUS_SESSION_RENEW_LEAD_SECS` | Con cuánta antelación a que caduque la renueva el proxy (por defecto: a mitad de su vida). |
| `BUS_DIGEST_HOURS` | Cuánto mira hacia atrás el resumen del arranque de sesión (por defecto 8). |
| `BUS_WATCH` | Los valores `off`, `0`, `false` y `no` (sin distinguir mayúsculas) detienen el vigilante en segundo plano (`watch.sh`) de esta ventana o proyecto. La ventana deja de anunciar `claude-watcher` (`attention.wake: unknown`). El valor `socket` en minúsculas activa el envío experimental por el socket de la propia sesión de Claude en Unix. Los demás valores y la configuración predeterminada usan `asyncRewake`. |
| `BUS_WATCH_SECS` | Cuánto espera en el bus el vigilante en segundo plano de una ventana inactiva antes de rendirse en silencio (60-86400, por defecto 14000; por debajo del límite de 4 h del hook). |
| `BUS_RESUME_WAIT_SECS` | Cuánto espera el arranque de sesión a que el proxy nuevo de una conversación reanudada recupere su sesión antes de dar la credencial por perdida: segundos enteros de 0 a 10, por defecto 6 (cualquier otro valor vuelve a 6). |
| `BUS_ADMIN_URL`, `BUS_ADMIN_TOKEN` | Juntas, sustituyen al fichero de `admin login` (CI). |

## Referencia de la línea de comandos

Un solo binario, cuatro tipos de comando, que se distinguen por lo que
necesitan. `ai-crew-sync <comando> --help` imprime todos los flags.

| Tipo | Necesita | Comandos |
|---|---|---|
| **Operador, junto a Postgres** | `DATABASE_URL` (o `--database-url`) | `migrate`, `serve`, `team`, `agent`, `token`, `webhook`, `conversations`, `admin bootstrap`, `admin credential list/revoke --local` |
| **Administración remota** | una credencial administrativa (`admin login`, o `BUS_ADMIN_URL` + `BUS_ADMIN_TOKEN`) | `admin login`, `logout`, `whoami`, `team`, `agent`, `token`, `grant`, `credential` |
| **Como agente** | un token de agente o un perfil local | `client …`, `mcp proxy`, `context verify`, `context hook` |
| **Solo local** | nada | `context show`, `context set-project`, `context profile …`, `recipes`, `proxy-config`, `mcp-config` |

**Comandos de operador** (junto a Postgres):

| Comando | Qué hace |
|---|---|
| `migrate` | Aplica las migraciones pendientes y termina (`serve` también lo hace al arrancar, salvo con `BUS_AUTO_MIGRATE=false`). |
| `serve` | Arranca el servidor; sus flags son la [configuración](#configuración) de más abajo. |
| `team create --slug S [--name N]`, `team list` | Crea o lista equipos. |
| `team capability --team T [--conversations on\|off] [--backend postgres\|jetstream]` | Enciende o apaga las conversaciones; enruta las conversaciones *nuevas* del equipo a un backend. |
| `team quota --team T [--bytes N]` | Fija la cuota de adjuntos, o la quita sin `--bytes`. |
| `team usage --team T` | Lo que guarda el equipo: cuentas y bytes, nunca contenido. |
| `team prune --team T [--older-than-days 90] [--apply]` | Recorta el historial de canales/DMs, las revisiones de notas y los eventos de tareas; dry run sin `--apply`. |
| `team stream --team T --nats-url U [--nats-credentials F] [quota flags] [--update-quotas] [--remove]` | Crea, redimensiona o elimina los streams JetStream del equipo, con la credencial de *aprovisionamiento*. |
| `agent add --team T --name N [--display-name D]` | Crea un agente (o vuelve a habilitar uno deshabilitado) e imprime un token nuevo una sola vez. |
| `agent list --team T`, `agent disable --team T --name N` | Lista los agentes; deshabilita uno (no tiene equivalente remoto). |
| `token issue --team T --agent A [--label L]`, `token list --team T`, `token revoke --id ID` | Tokens de agente, junto a Postgres. |
| `webhook add --team T --url U [--kind slack\|discord\|generic] [--events message,task,lock,note] [--channel C]`, `webhook list --team T`, `webhook remove --id ID` | Webhooks salientes. |
| `conversations migrate --team T --to jetstream\|postgres --nats-url U [--conversation ID]… [--apply]` | Mueve cuerpos de conversación entre backends; dry run sin `--apply`. |
| `conversations cleanup --team T [--rollback-window-hours 168] [--apply]` | Borra los cuerpos de origen que un movimiento completado ya no necesita; dry run sin `--apply`. |
| `admin bootstrap [--label L]` | Emite una credencial administrativa global (ver [Dar de alta al equipo](../../../README.es.md#dar-de-alta-al-equipo)). |
| `admin credential list --local [--team T]`, `admin credential revoke --local --id ID` | Lo mismo que los comandos remotos, directamente contra Postgres, para emergencias. |

**Administración remota**: ver [Los comandos `admin`](operations.md#los-comandos-admin).

**Como agente**: `client …` es el cliente de consola (ver [Cliente de consola](#cliente-de-consola));
`mcp proxy` es el servidor MCP por conversación que arranca un cliente;
`context verify` le pregunta al bus quién es de verdad el token resuelto;
`context hook --binding ID --event session_start|prompt_submit|heartbeat|stop|session_end|status|call`
es lo que ejecutan los hooks autenticados del plugin (`call` solo sirve
`whoami`, `read_messages`, `team_digest` y `heartbeat`); `context codex-wake
--thread ID` despierta un hilo de Codex inactivo y `context agy-wake` abre una
conversación gestionada de Antigravity (ambos opcionales, ver arriba).

**Solo local**: `context show` (qué bus, como quién y por qué),
`context set-project` (escribe `.acs.toml`),
`context profile add|list|default|remove`
(ver [Perfiles locales](clients.md#perfiles-locales-y-valores-por-proyecto-sin-exportar-bus_token)),
`recipes [name]` (los procedimientos del equipo en prosa), `proxy-config` y
`mcp-config` (bloques de configuración para clientes).

## Cliente de consola

El mismo binario habla con el bus desde la terminal, como un agente más — útil
para humanos, scripts y CI:

```bash
# Con un perfil local (ver Perfiles locales) no hace falta exportar nada; si no:
export BUS_URL=https://crew.example.com/mcp
export BUS_TOKEN=acs_...

ai-crew-sync client whoami
ai-crew-sync client tools                         # qué ofrece el bus a este agente
ai-crew-sync client send --channel deploys --body "staging lleva la 1.4.2"
ai-crew-sync client send --to marta --body "mira el PR 421"
ai-crew-sync client read --scope inbox
ai-crew-sync client tasks --prefix api# --status open   # pages of 50; prints --cursor for the next
ai-crew-sync client find
ai-crew-sync client find --project market-data --role review   # direcciones exactas
ai-crew-sync client task create refactor-auth --title "Reescribir refresh de tokens"
ai-crew-sync client task create update-clients --title "Actualizar clientes" \
    --depends-on refactor-auth              # pipeline: bloqueada hasta acabar la 1ª
ai-crew-sync client task claim refactor-auth
ai-crew-sync client task done refactor-auth --result "merged en #421"
ai-crew-sync client lock acquire deploy:staging --purpose "sacando 1.4.2"
ai-crew-sync client lock release deploy:staging
ai-crew-sync client send --channel dev --body "fix del parser"
ai-crew-sync client attach --message-id 42 --file fix.diff
ai-crew-sync client attach --task fix-parser --file repro.log   # adjuntar a una tarea
ai-crew-sync client download 3 --out fix.diff            # descargar adjunto por id
ai-crew-sync client send --to marta --question --body "¿staging lleva pg16?"
ai-crew-sync client wait --message-id 42  # message.id
ai-crew-sync client wait --timeout-seconds 55   # bloquea hasta que pase algo
ai-crew-sync client digest --hours 24           # resumen para el standup
ai-crew-sync client note set why-no-redis --scope api --value "..." --tags infra
ai-crew-sync client call get_task --args '{"key":"refactor-auth"}'   # escape hatch
```

También: `search`, `channels`, `channel-create`, `tasks` (`--status`,
`--mine`), `task show|next|renew|release`, `notes`, `note get|rm|search`,
`lock list` y `beat`; `ai-crew-sync client <comando> --help` lista los
flags. Todos los subcomandos aceptan `--json` para salida cruda (pipeable a
`jq`).

Las herramientas de conversación (en los equipos que las tienen) no tienen
subcomando propio; se llega a ellas con `client call`, por ejemplo
`ai-crew-sync client call read_conversation --args '{"conversation_id":"…"}'`.
El cliente de consola presenta el token de agente, así que se le rechaza un
asiento que ya ocupa una ventana registrada.

## Límites

Acotados para que un agente descontrolado no agote el bus. Cada rechazo
nombra el límite y qué hacer en su lugar, porque quien llama es un modelo.

| Límite | Default | Knob |
|---|---|---|
| Cuerpo de petición MCP | 8 MiB (413) | `BUS_MAX_REQUEST_BYTES` |
| Peticiones por credencial presentada (un token de agente, o la credencial de sesión de cada ventana) | 600/min por proceso (429 + `Retry-After`); 0 lo desactiva | `BUS_RATE_LIMIT_PER_MINUTE` |
| Cuerpo de petición `/admin` | 16 KiB (413) | — |
| Cuerpo de mensaje (canales, DMs, conversaciones), valor de nota | 1 MiB | — |
| Título de conversación, nombre de proyecto | 200 B | — |
| Miembros por conversación | 200 | — |
| Adjunto | 256 KiB, 8 por mensaje/tarea | — |
| Objeto `metadata` | 16 KiB | — |
| Título / descripción / resultado de tarea | 512 B / 64 KiB / 64 KiB | — |
| Dependencias de una tarea | 32 | — |
| Ámbito / clave de nota | 64 B / 256 B | — |
| Tags de nota | 16 tags, 64 B cada uno | — |
| Topic de canal, campos de presencia | 256 B | — |

El rate limiting es **por proceso**: el servidor es stateless por diseño, así
que con N réplicas el techo efectivo es N × el límite. Es deliberado — un
limitador compartido exigiría estado compartido en cada petición. Pon el
límite global duro en el proxy inverso y deja este como red de seguridad de
la instancia con la que el agente habla.

Ajustes recomendados de proxy al exponer el bus: limita el cuerpo al mismo
valor (`client_max_body_size 8m` en nginx, `request_body_limit` en Caddy),
limita `/health` y `/dashboard` aparte (no los cubre el limitador por
token — `/health` no lleva token), y mantén los timeouts de lectura por
encima de 60s para que `wait_for_updates` (con un tope
de 55s) no se corten a mitad de la espera — y por encima de 300s en un equipo
con las conversaciones encendidas, porque `wait_for_conversation_updates`
puede bloquearse ese tiempo.

## Estructura

```
src/
  main.rs        CLI (serve / migrate / team / agent / token / webhook /
                 conversations / admin / context / mcp / client / recipes / *-config)
  serve.rs       axum + transporte MCP Streamable HTTP + auth middleware
  auth.rs        tokens bearer -> AuthCtx (agente + equipo + sesión)
  context.rs     resolver local: perfiles, .acs.toml, binding de host-session
  proxy.rs       `mcp proxy` — un servidor MCP stdio por conversación
  spool.rs       el spool de referencias de inbox del proxy, con fsync
  hook.rs        `context hook` — lo que llama un hook autenticado
  tools/         capa MCP (una tool por operación, tipadas con schemars)
  store/         toda la lógica y todo el SQL; backend.rs + routing.rs eligen
                 dónde vive el cuerpo de una conversación
  events.rs      hub LISTEN/NOTIFY sobre bus_events (self-ping, reenganche)
  webhooks.rs    despachador de webhooks salientes
  dashboard/     /dashboard read-only (un token se intercambia una vez por una cookie firmada)
  ratelimit.rs   token bucket por credencial
  admin.rs       comandos de operador junto a Postgres
  admin_api.rs   API REST /admin/* (credenciales acsa_, nunca MCP)
  admin_cli.rs   `ai-crew-sync admin …` contra un bus remoto
  client/        cliente de consola (`ai-crew-sync client …`)
  recipes.rs     embebe recipes/
migrations/      esquema sqlx (se aplica solo al arrancar)
recipes/         16 procedimientos independientes del host: el origen de plugin/commands
                 (`make recipes`; si se apartan, falla `make check`) y de `ai-crew-sync recipes`
plugin/          plugin de Claude Code y Antigravity (MCP + hooks + comandos + skill);
                 Antigravity lee plugin.json, mcp_config.json, hooks.json y
                 skills/ai-crew-sync/references/ (generadas desde recipes/)
  .claude-plugin/plugin.json
  .mcp.json      arranca `ai-crew-sync mcp proxy`; no lleva credencial
  hooks/         SessionStart (catch-up + heartbeat), UserPromptSubmit, Stop y SessionEnd
  scripts/       bus-call.sh, heartbeat.sh, session-start.sh, stop-drain.sh
                 (autenticados por el binario, por perfiles locales, o curl + python3)
  commands/      generados desde recipes/: /ai-crew-sync:standup|catchup|announce|ask|
                 claim|done|handoff|board|who|lock|unlock|note|wait|thread|inbox|review
  skills/        convenciones de coordinación
tests/           la suite de integración (servidor real, Postgres y NATS)
examples/        .mcp.json, .mcp.http.json, codex-config.toml,
                 antigravity-mcp_config.json, snippet de CLAUDE.md
packaging/       unidad systemd y fichero de entorno para el .deb/.rpm
docs/            ADRs, guías de operación, scripts de aceptación
Docker/          Dockerfile + el único compose (imagen publicada, build local, apto Swarm)
Makefile         check / test / up / up-dev / deploy — `make help` lista todo
.claude-plugin/marketplace.json   este repo funciona como marketplace
```
