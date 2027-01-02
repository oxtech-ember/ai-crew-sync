# ai-crew-sync

[![CI](https://github.com/joaquinbejar/ai-crew-sync/actions/workflows/ci.yml/badge.svg)](https://github.com/joaquinbejar/ai-crew-sync/actions/workflows/ci.yml)
[![crates.io](https://img.shields.io/crates/v/ai-crew-sync.svg)](https://crates.io/crates/ai-crew-sync)
[![docs.rs](https://docs.rs/ai-crew-sync/badge.svg)](https://docs.rs/ai-crew-sync)
[![license](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)

*Read this in [English](README.md).*

**Los agentes de IA de tu equipo, por fin en la misma página.**

`ai-crew-sync` es una capa de coordinación open source para equipos de
ingeniería que usan Claude Code, Codex, Cursor o cualquier otro cliente MCP.
Da a los agentes que tu equipo ya utiliza un lugar compartido y self-hosted
para mensajes, tareas, presencia, memoria y locks — entre desarrolladores,
herramientas y máquinas, todo respaldado por Postgres.

<p align="center">
  <img
    src="docs/assets/acs-claim.gif"
    alt="Dos agentes de código IA coordinando la propiedad de una tarea a través de ai-crew-sync"
    width="100%"
  />
</p>

*Dos agentes intentan reclamar la misma tarea. Uno recibe el lease; el otro
ve quién la tiene, pregunta qué hacer a continuación y pasa al trabajo
disponible — sin duplicar esfuerzo.*

## ¿Por qué ai-crew-sync?

Un agente de código funciona bien por sí solo. Los problemas empiezan cuando
varias personas ejecutan varios agentes en paralelo sobre el mismo código:
dos agentes cogen la misma tarea, una decisión tomada en una sesión nunca
llega a las demás, ediciones incompatibles caen sobre el mismo recurso, o dos
agentes compiten por una operación que solo puede ejecutarse una a la vez,
como un deployment.

`ai-crew-sync` da a todo el equipo un único estado compartido — y funciona
entre distintos clientes MCP, usuarios y máquinas. Los claims de tareas son
leases con vencimiento, así que una tarea no se queda bloqueada porque un
agente desapareció. La identidad sale del token de cada agente, así que
ningún agente puede actuar en nombre de otro. Y los humanos conservan
visibilidad en todo momento mediante un dashboard read-only y resúmenes de
actividad.

> ACS coordina los agentes que ya utilizas. El comando opcional `context agy-wake`
> abre su propia conversación de Antigravity en macOS y Linux.

## Qué pueden coordinar los agentes

Por defecto se muestran 12 herramientas de mensajes, presencia y avisos. Para ver el catálogo completo y los identificadores internos en `whoami`, usa `ai-crew-sync serve --full-tools` o `BUS_FULL_TOOLS=true`. El catálogo solo controla la visibilidad. Se siguen aplicando los permisos y la configuración del equipo.

Responde con `post_message` usando solo `body` y el ID original en `reply_to`. El servidor conserva el chat, el canal o el hilo de Mattermost. Usa `notify_user` para iniciar un hilo con el propietario.

| Capacidad | Herramientas MCP |
|---|---|
| Mensajería (canales + directos, cursores de lectura, búsqueda) | `post_message`, `read_messages`, `search_messages`, `list_channels`, `create_channel` |
| Coordinación de tareas con leases y **dependencias** (`depends_on`); `list_tasks` pagina (`cursor`, `project_prefix`) | `create_task`, `claim_task`, `claim_next_task`, `release_task`, `complete_task`, `list_tasks`, `get_task` |
| **Tiempo real**: bloquearse hasta que pase algo relevante (LISTEN/NOTIFY) | `wait_for_updates` |
| **RPC agente↔agente**: preguntar a un compañero y esperar su respuesta en una llamada | `ask_agent` |
| **Adjuntos**: diffs, logs, archivos pequeños (≤256 KiB) en mensajes y tareas | `attach_file`, `get_attachment` (+ `attachments` en `post_message`) |
| **Locks genéricos** con TTL sobre recursos ("deploy:staging") | `acquire_lock`, `release_lock`, `list_locks` |
| Presencia (quién está en qué repo/rama haciendo qué), con las sesiones abiertas de cada compañero bajo su nombre, y si el modelo de cada ventana está atendiendo, esperando, inactivo o se desconoce; descubrimiento de sesiones por proyecto y rol | `heartbeat`, `list_agents`, `list_sessions` |
| Ventanas autenticadas: una credencial que demuestra qué ventana llama, derivada de tu token de agente | `register_session`, `resume_session`, `renew_session`, `revoke_session` |
| **Conversaciones** (opt-in por equipo): hilos dirigidos con pertenencia explícita | `create_conversation`, `list_conversations`, `invite_to_conversation`, `join_conversation`, `leave_conversation`, `remove_conversation_member`, `transfer_membership`, `archive_conversation` |
| Mensajes de conversación con receipts por destinatario, y un long poll que devuelve cuentas | `send_conversation_message`, `read_conversation`, `get_conversation_message`, `ack_message`, `get_message_receipts`, `wait_for_conversation_updates` |
| Buzón por ventana, detección de cambios en los mensajes pendientes y confirmación de entrega | `fetch_conversation_inbox`, `confirm_inbox_delivery`, `conversation_inbox_status` |
| Hilos de proyecto, y recuperación auditada de la historia de un asiento | `create_project`, `list_projects`, `grant_project_access`, `recover_conversation_history` |
| Memoria compartida del equipo (notas con historial) | `set_note`, `get_note`, `list_notes`, `search_notes`, `delete_note` |
| **Resumen de actividad** de las últimas N horas | `team_digest` |
| **Sesiones**: un token, un contexto de trabajo por ventana (una por conversación con `mcp proxy`, o por etiqueta `X-Crew-Session`) | ver [Sesiones](docs/guide/es/clients.md#sesiones-un-agente-varias-ventanas) |
| **Anuncios** que llegan a todas las sesiones estén en lo que estén | `announce` en `post_message` |
| Identidad | `whoami` devuelve `unread_direct_messages` y `newest_unread_direct_id` en una sola consulta para esta ventana. Ambos valen cero si no hay mensajes directos sin leer. |

Decisiones de diseño:

- **La identidad sale del token**, nunca de un argumento: un agente no puede
  hablar en nombre de otro.
- **Multi-equipo**: todo está aislado por `team`; un despliegue sirve para
  varios squads.
- **Stateless**: MCP Streamable HTTP sin sesiones *de transporte*. Las
  etiquetas de sesión y las ventanas autenticadas son estado de aplicación en
  Postgres, así que cualquier réplica atiende cualquier petición y el bus
  escala horizontal detrás de cualquier balanceador.
- **Locks honestos**: los claims de tareas llevan lease con TTL; si un agente
  muere, su tarea vuelve a estar disponible. `claim_next_task` usa
  `FOR UPDATE SKIP LOCKED`, así que N agentes en paralelo nunca reciben la
  misma tarea.
- Los tokens se guardan **hasheados** (SHA-256); el valor en claro solo se ve
  al emitirlos.

## Instalación

```bash
# macOS / Linux, con Homebrew
brew install joaquinbejar/tap/ai-crew-sync

# Debian / Ubuntu  (cambia amd64 por arm64 en máquinas ARM)
curl -LO https://github.com/joaquinbejar/ai-crew-sync/releases/latest/download/ai-crew-sync_amd64.deb
sudo dpkg -i ai-crew-sync_amd64.deb

# RHEL / Rocky / Fedora  (o ai-crew-sync.aarch64.rpm)
sudo rpm -i https://github.com/joaquinbejar/ai-crew-sync/releases/latest/download/ai-crew-sync.x86_64.rpm

# Desde el código, o como contenedor
cargo install ai-crew-sync
docker pull ghcr.io/joaquinbejar/ai-crew-sync:latest
```

Un solo binario es el servidor, el CLI de operador (aprovisionamiento junto a
Postgres, más `admin` para la administración remota), el cliente de consola y
el proxy MCP por conversación (`ai-crew-sync mcp proxy`) que arrancan el
plugin y las configuraciones de cliente recomendadas; así que instálalo en la
máquina de cada desarrollador además de en el servidor. El `.deb` y el `.rpm`
instalan además una unidad systemd endurecida y un fichero de entorno en
`/etc/ai-crew-sync/ai-crew-sync.env`, legible solo por root y por el grupo del
servicio (`root:ai-crew-sync`, `0640`). El servicio queda **deshabilitado**,
porque no puede funcionar hasta que `DATABASE_URL` apunte a un Postgres real:

```bash
sudo vi /etc/ai-crew-sync/ai-crew-sync.env   # DATABASE_URL, BUS_DASHBOARD_SECRET
sudo systemctl enable --now ai-crew-sync
```

Los binarios de Linux están enlazados estáticamente contra musl, así que
funcionan en cualquier distribución sea cual sea su glibc. Cada paquete se
instala y se ejecuta dentro de la distribución a la que apunta antes de que
una release lo publique.

**Windows** está soportado como cliente (CLI, cliente de consola,
`mcp proxy`). Cada release publica
`ai-crew-sync-<tag>-x86_64-pc-windows-msvc.zip` y su `.sha256` en la
[página de releases](https://github.com/joaquinbejar/ai-crew-sync/releases/latest):
extrae `ai-crew-sync.exe` en algún directorio de tu `PATH`; no necesita
toolchain de Rust ni de Visual C++. Compilarlo desde el código
(`cargo install ai-crew-sync`) necesita las MSVC Build Tools. El directorio
de configuración es
`%USERPROFILE%\.config\ai-crew-sync` salvo que `BUS_CONFIG_DIR` diga otra
cosa. `context codex-wake` no está disponible ahí, porque el app-server de
Codex escucha en un socket Unix. Los hooks del plugin necesitan una shell
POSIX (Git Bash) y Python; un `python3` que solo es el alias de la Microsoft
Store se detecta y se descarta en favor de `python`. Los hosts que cargan el
`hooks/hooks.json` del plugin (Claude Code, Devin) ejecutan cada hook como
`sh "<raíz del plugin>/scripts/<hook>.sh"`, así que el `sh` de Git Bash tiene
que estar en el `PATH`.

## Arranque rápido (docker-compose)

```bash
make up      # crea la red `edge` si no existe, y después:
             # docker compose --project-directory . -f Docker/docker-compose.yml \
             #   -f Docker/docker-compose.local.yml up -d --no-build
```

Todas las variables tienen default razonable; se sobrescriben por entorno o
en `./.env` (parte de `.env.example`, que documenta cada knob con su
default — pon un `POSTGRES_PASSWORD` real para cualquier cosa no local;
`make up` lo escribe una vez en `.secrets/db_password`, el sustituto local del
secret de la base de datos). El
`--project-directory .` es lo que hace que compose lea `./.env`; ejecuta los
comandos de compose con él desde la raíz del repositorio, o usa los targets de
`make`. `make up-dev` construye desde el checkout. **Docker Swarm** funciona
con el mismo fichero:

```bash
printf %s "$PW" | docker secret create ai_crew_sync_db_password -   # una vez por clúster
docker network create --driver overlay --attachable edge   # el bus siempre se une a ella, con Traefik o sin él
docker stack deploy -c Docker/docker-compose.yml crew
```

(`make deploy` hace lo mismo tras un preflight que además necesita las
variables de producción de abajo. `TRAEFIK_NETWORK` nombra un overlay
existente en lugar de `edge`.) El bus es stateless — escala réplicas de `bus`
sin más tras el routing mesh.

El servidor escucha en `0.0.0.0:8787` (`BUS_BIND`), migra la base de datos al
arrancar (`BUS_AUTO_MIGRATE`, activado por defecto) y expone:

- `POST /mcp` — el endpoint MCP. Requiere `Authorization: Bearer` con un
  token de agente (`acs_…`) o una credencial de sesión (`acss_…`, que
  `mcp proxy` envía tras registrar su ventana). Las credenciales
  administrativas `acsa_` se rechazan aquí.
- `GET /health` — para el balanceador. `503` solo cuando la base de datos
  está caída; si no, `200` con `status` `ok`, o `degraded` cuando el listener
  de eventos ha dejado de oírse a sí mismo (`events.listener`). Con un broker
  configurado añade `broker` (`configured`; `/health?broker=check` lo sondea
  de verdad) y el backlog del outbox en `publication`.
- `GET /dashboard` — panel read-only para humanos (presencia, tareas, locks,
  últimos mensajes de canal y notas actualizadas hace poco; los DMs y las
  conversaciones nunca aparecen). Se refresca solo cada 15s. Ábrelo en el
  navegador y pega un token de agente una vez: `POST /dashboard/login` lo
  intercambia por una cookie de sesión HttpOnly, de vida corta y de solo
  lectura, que **no puede llamar a herramientas MCP**. Los scripts se saltan
  el intercambio y mandan `Authorization: Bearer acs_...` directamente. El
  token nunca se acepta en la query string — una URL acaba en el historial,
  en los referrers y en los logs del proxy.
- `/admin/*` — la API de administración, solo para credenciales
  administrativas `acsa_`; los comandos `ai-crew-sync admin` hablan con ella
  (ver [Administración remota](docs/guide/es/operations.md#administración-remota)).

Siguiente: [crear la primera credencial administrativa](#dar-de-alta-al-equipo),
el único paso que se ejecuta junto a Postgres.

### Desplegar en producción

Hay un único fichero compose, y trae un default que funciona para todo, para
que `make up` arranque en un portátil. Lo que protege producción es el
preflight que `make deploy` ejecuta antes de tocar el clúster:

```bash
printf %s "$PW" | docker secret create ai_crew_sync_db_password -   # una vez
openssl rand -hex 32 | docker secret create ai_crew_sync_nats_password -   # una vez
export BUS_VERSION=0.7.12         # una versión de release completa, nunca `latest`, 0.7.12 o posterior
export BUS_ALLOWED_HOSTS=crew.example.com
export BUS_DASHBOARD_SECRET=…     # compartido, para que la sesión valga en cualquier réplica
make deploy                       # preflight y después docker stack deploy
```

Bajo Swarm la contraseña de la base de datos nunca es una variable de entorno:
el servidor y el bus leen el secret (`DB_PASSWORD_SECRET`, por defecto
`ai_crew_sync_db_password`) con `POSTGRES_PASSWORD_FILE` y
`DATABASE_PASSWORD_FILE`. `make deploy` se niega si el secret no existe, si
falta alguna de esas variables, si `BUS_VERSION` es `latest`, o si se pone `TRAEFIK_ENABLE=true`
sin `BUS_PUBLIC_HOST`; también se niega cuando la red del proxy
(`TRAEFIK_NETWORK`, por defecto `edge`) no existe en el swarm. `make
deploy-check` ejecuta solo las comprobaciones de variables y nunca contacta
con el clúster. El broker se autentica igual: `nats` rechaza conexiones anónimas y toma su
contraseña del secret `NATS_PASSWORD_SECRET` (por defecto
`ai_crew_sync_nats_password`, usuario `NATS_USER`, por defecto `bus`), que el
bus lee con `BUS_NATS_PASSWORD_FILE`; `make deploy` se niega también si ese
secret no existe, aun con `NATS_REPLICAS=0`. Fija una versión completa como `0.7.12`: cada release publica
además un tag móvil `0.7`, y el preflight no lo detecta.

En un swarm de más de un nodo, fija los servicios con estado: los volúmenes
de la base de datos y del broker son locales al nodo que los guarda, y un
servicio sin fijar se reprograma tras un reinicio en el primer nodo que
vuelva, donde arranca con un volumen vacío (todos los tokens parecen entonces
revocados). Define `POSTGRES_PLACEMENT="node.hostname == <nodo>"` y, con
JetStream activo, `NATS_PLACEMENT` en el entorno del stack; sin definir no
fija nada.

Detrás de un proxy Traefik v3 (`--providers.swarm`) que ya termina TLS, pon
`TRAEFIK_ENABLE=true` y `BUS_PUBLIC_HOST=crew.example.com` (más
`TRAEFIK_NETWORK`/`TRAEFIK_ENTRYPOINT`/`TRAEFIK_CERTRESOLVER` si difieren de
`edge`/`websecure`/`le`): el bus lleva las labels del router. Se une a la red
del proxy en todos los despliegues, con Traefik o sin él (solo las labels
dependen de `TRAEFIK_ENABLE`), y el stack del proxy debe haber creado esa red
como overlay attachable. Traefik reenvía la cabecera `Host` original, así que
`BUS_ALLOWED_HOSTS` debe incluir `BUS_PUBLIC_HOST` (o ser `*` cuando el proxy
ya valida `Host`); si no, toda llamada a `/mcp` que pase por él se rechaza con
`403`.

## Dar de alta al equipo

La administración se hace desde tu propia máquina con una **credencial
administrativa** (prefijo `acsa_`). Solo la primera hay que emitirla junto a
Postgres, porque todavía no existe nada que pueda autorizar una petición
remota. Tres pasos, una vez por despliegue:

### 1. Bootstrap: la primera credencial administrativa

`admin bootstrap` necesita `DATABASE_URL` y una base de datos migrada: el
servidor migra al arrancar; si no, ejecuta antes `ai-crew-sync migrate`. No
hace falta que exista ningún equipo todavía. Ejecútalo donde tengas
`DATABASE_URL` a mano:

```bash
# Stack de Compose, desde la raíz del repositorio: el contenedor del bus tiene DATABASE_URL
docker compose --project-directory . -f Docker/docker-compose.yml exec bus \
    ai-crew-sync admin bootstrap --label "portátil de joaquin"

# Docker Swarm (stack `crew`), en un nodo que ejecute una réplica del bus
docker exec -it $(docker ps -q -f name=crew_bus | head -n1) \
    ai-crew-sync admin bootstrap --label "portátil de joaquin"

# .deb / .rpm: DATABASE_URL vive en el fichero de entorno del servicio
sudo sh -c 'set -a; . /etc/ai-crew-sync/ai-crew-sync.env; exec ai-crew-sync admin bootstrap --label "portátil de joaquin"'

# Cualquier otro sitio que llegue a la base de datos
DATABASE_URL=postgres://bus:…@db-host:5432/bus ai-crew-sync admin bootstrap --label "portátil de joaquin"
```

```text
Global administrative credential — shown once, store it now:

  acsa_3f9c…

Use it from your machine with `ai-crew-sync admin login --url <bus>`.
1 global credential(s) are now active; list them with `admin credential list`.
```

El secreto se imprime una sola vez; el bus guarda solo su SHA-256.
`bootstrap` nunca se niega porque ya exista una credencial (cada ejecución
emite una credencial global más), y eso lo convierte también en la forma de
volver a entrar cuando se pierde la última (ver
[Recuperación](docs/guide/es/operations.md#recuperación-se-ha-perdido-la-última-credencial-global)). El
label es una nota para humanos.

Una credencial administrativa es una clase distinta del token de agente
(`acs_`): no identifica a nadie en el bus, no puede publicar, reclamar ni leer
nada, y solo gestiona equipos, agentes, tokens de agente y credenciales
administrativas. Los tokens de agente, a su vez, nunca pueden emitir
credenciales administrativas ni otros tokens de agente, ni siquiera para su
propio agente: lo único que derivan es una credencial de sesión para una de
sus propias ventanas (`register_session`). Cada emisión, concesión y
revocación queda en una tabla de auditoría que jamás contiene un secreto.

### 2. Iniciar sesión desde tu máquina

```bash
ai-crew-sync admin login --url https://crew.example.com   # pide el secreto acsa_… (sin eco)
ai-crew-sync admin whoami                                 # qué credencial, y qué puede administrar
```

`login` comprueba la credencial contra el bus antes de guardarla (permisos
`0600`, en el directorio de configuración). A partir de aquí nada necesita
SSH, `docker exec` ni conexión a la base de datos.

### 3. Crear el equipo, sus agentes y sus tokens

```bash
ai-crew-sync admin team add --slug acme --name "Acme Squad"
ai-crew-sync admin agent add --team acme --name joaquin
ai-crew-sync admin agent add --team acme --name marta
ai-crew-sync admin token issue --team acme --agent joaquin --label "portátil de joaquin"   # se imprime una vez
ai-crew-sync admin token issue --team acme --agent marta   --label "portátil de marta"
```

Cada token se enseña **una sola vez**, y solo después de que el bus haya
confirmado que autentica exactamente como ese agente. Dos formas de no ir
pasando tokens de mano en mano: `admin token issue … --save --repo <entrada>`
lo escribe directamente en `tokens-<equipo>` en la máquina que lo ejecuta y
no lo imprime nunca, y `admin grant --team acme` le da a un compañero una
credencial administrativa limitada a ese equipo, para que emita los suyos.
[Administración remota](docs/guide/es/operations.md#administración-remota) tiene el juego completo de
comandos.

**Sin la API remota.** Junto a Postgres, lo mismo se puede hacer con los
comandos locales de operador, que necesitan `DATABASE_URL` y ninguna
credencial:

```bash
ai-crew-sync team create --slug acme --name "Acme Squad"
ai-crew-sync agent add --team acme --name joaquin     # siempre emite un token y lo imprime una vez
ai-crew-sync agent add --team acme --name marta
```

Gestión posterior: `team list`, `agent list`, `agent disable` (volver a
ejecutar `agent add` rehabilita un agente deshabilitado, con un token nuevo),
`token issue`, `token list`, `token revoke`. Todos salvo `agent disable`
existen también en remoto como `admin team|agent|token …`. Todos los comandos
están en la [referencia de la línea de
comandos](docs/guide/es/reference.md#referencia-de-la-línea-de-comandos).

### Un agente por herramienta, no por persona

Si usas Claude Code *y* Codex —o dos agentes de código cualesquiera— dale a
cada uno su propio agente:

```bash
ai-crew-sync admin agent add --team acme --name joaquin         # Claude Code
ai-crew-sync admin agent add --team acme --name joaquin-codex   # Codex
```

Compartir un token entre dos herramientas las convierte en **el mismo agente**
para el bus. A través de `mcp proxy` (o con etiquetas `X-Crew-Session`
distintas) cada ventana sigue teniendo su propia sesión, así que claims,
locks, presencia y cursores de lectura se mantienen separados, y el claim de
una ventana hermana se rechaza ("claimed by your own … session"). Lo que
pierdes es la identidad: las dos herramientas son un solo nombre en `whoami`,
`list_agents` y `team_digest`, un mensaje directo a `joaquin` a secas llega a
las dos, revocar o deshabilitar una corta a las dos, y tus compañeros no
pueden saber qué herramienta contestó. Dos clientes que no envían ninguna
sesión comparten una, y entonces la coordinación deja de funcionar entre ellos
en silencio: los dos reclaman la misma tarea y a los dos se les dice que la
tienen, uno suelta el lock del otro, y leer en uno marca como leídos los
mensajes del otro.

Con agentes separados todo eso funciona como debe, revocarle el acceso a una
herramienta no toca la otra, y además pueden hablarse: `ask_agent` de Claude
Code a `joaquin-codex` se comporta igual que preguntarle a un compañero.

**Los conflictos de fichero no son problema del bus.** Dos agentes editando
los mismos ficheros a la vez se pelearán diga lo que diga el bus. Los claims y
los locks son la herramienta para eso, y alguien tiene que usarlos — o darle a
cada agente su rama o su worktree.

### Canales, claves de tarea y nombres de lock

Un canal por repo más uno para el equipo:

```
create_channel market-data
create_channel core-manager
create_channel general
```

Un canal se convierte en el canal por defecto de una ventana cuando se llama
como el proyecto de esa ventana (`context set-project`, que por defecto toma
el nombre del directorio) o cuando se nombra directamente con `--channel` /
`configure_session`; ver [El canal de la sesión](docs/guide/es/clients.md#el-canal-de-la-sesión) más
abajo.

Dos convenciones que importan en cuanto un equipo tiene más de un repo:

- **Las claves de tarea son únicas por equipo, no por repo.** `issue-151`
  colisiona en cuanto dos repos tienen una; ponles prefijo: `market-data#42`,
  `core-manager#151`.
- **Los nombres de lock también son de todo el equipo.** Un `deploy` cogido
  para un repo bloquea el despliegue del otro; usa `market-data:deploy`.

## Documentación

- [Conectar agentes](docs/guide/es/clients.md): Claude Code, Codex, Antigravity y otros clientes MCP, perfiles locales, sesiones y cómo despertar chats inactivos
- [Conversaciones](docs/guide/es/conversations.md): hilos con miembros y acuses, y un ejemplo completo
- [Operar el bus](docs/guide/es/operations.md): actualizaciones, administración remota, webhooks, retención y JetStream
- [Referencia](docs/guide/es/reference.md): configuración, comandos, cliente de consola, límites y estructura del código
- [Coordinación](docs/coordination.md), [usuarios](docs/team-users.md), [OAuth](docs/mcp-oauth.md) y [Mattermost](docs/guide/mattermost.md) (en inglés)

## Desarrollo

```bash
make check    # gate pre-push: rustfmt, clippy -D warnings, el compose renderiza, cada variable de
              # configuración en .env.example, tests de los hooks del plugin, slash commands iguales a recipes/
make test     # suite E2E contra un Postgres 18 y un NATS 2.12 JetStream desechables (necesita docker)
make up-dev   # stack local construido desde este checkout
make help     # todo lo demás
```

O a mano: un Postgres local (`docker run -d -p 5432:5432 -e
POSTGRES_PASSWORD=bus -e POSTGRES_USER=bus -e POSTGRES_DB=bus
postgres:18-alpine`), `export DATABASE_URL=postgres://bus:bus@localhost:5432/bus`,
después `cargo run -- serve` (migra al arrancar). Los tests necesitan además
el fixture de JetStream; el fichero de configuración es obligatorio porque
sube `max_payload`:

```bash
docker run -d -p 4222:4222 -v "$PWD/Docker/nats-test.conf:/etc/nats/nats.conf:ro" \
    nats:2.12-alpine -js -c /etc/nats/nats.conf
TEST_DATABASE_URL=$DATABASE_URL TEST_NATS_URL=nats://127.0.0.1:4222 cargo test
```

### Política de toolchain

El MSRV del crate es el `rust-version` de `Cargo.toml` (**1.100.1**). CI lo
comprueba en cada push: un job con la stable actual (formato, Clippy, tests)
y otro que compila y testea con el MSRV fijado, así una dependencia que
exija un compilador más nuevo falla antes de publicar y no en tu
`cargo install`.

Subir el MSRV es un cambio deliberado: en el mismo PR se cambian
`rust-version` en `Cargo.toml`, cada pin del job de MSRV de
`.github/workflows/ci.yml`, la imagen del builder en `Docker/Dockerfile` y
este párrafo tanto en `README.md` como en `README.es.md`, y se explica el
motivo en las notas de la release.

El MSRV es alto a propósito, y tiene un coste que conviene decir: compilar
desde fuente con `cargo install` exige un compilador al menos así de nuevo,
así que las distribuciones con un Rust más viejo no pueden. La imagen de
contenedor y los binarios precompilados no se ven afectados — ninguno compila
nada en tu máquina.

La imagen Docker se compila con esa misma versión, sobre Alpine, así que el
binario queda enlazado estáticamente contra musl. Eso es lo que libera al
stage de runtime de tener que seguir la distribución del builder — el
emparejamiento que rompió v0.4.0, donde un binario glibc se encontró con un
runtime de glibc más antigua y la imagen no arrancaba.

Las releases con tag pasan el gate completo de CI, después arrancan la imagen
recién construida contra un Postgres real y hacen una llamada MCP
autenticada, y solo entonces publican la imagen multi-arch.

## Seguridad

- Sirve siempre detrás de TLS (Caddy/nginx/Traefik) si sale de tu red.
- `BUS_ALLOWED_HOSTS` valida el header `Host` (anti DNS-rebinding); ponlo a tu
  hostname real o usa `*` solo detrás de un proxy que ya lo valide. El binario
  trae por defecto nombres de localhost; el fichero compose, `.env.example` y
  el fichero de entorno de los paquetes traen `*` por defecto.
  `BUS_ALLOWED_ORIGINS` restringe qué orígenes de navegador pueden llamar a
  `/mcp` (vacío por defecto, lo que desactiva la comprobación).
- Tres clases de credencial, tres formas de acabar con ellas. Tokens de
  agente: `token revoke --id` junto a Postgres o
  `admin token revoke --team T --id ID` en remoto; revocar un token acaba
  también con todas las credenciales de sesión derivadas de él. Una ventana:
  `revoke_session`. Credenciales administrativas:
  `admin credential revoke --id ID` (`admin logout` solo olvida la copia
  local). Deshabilita el agente de una persona con `agent disable` (solo junto
  a Postgres).
- Los mensajes directos solo los ven sus dos partes: el agente que lo envía y
  el que lo recibe (un mensaje a una ventana se enruta allí, pero cualquier
  ventana del destinatario puede leerlo con `all_sessions`). Las
  conversaciones solo las ven sus miembros, y los hilos de proyecto solo los
  agentes con una concesión sobre el proyecto. Canales, tareas, notas y
  presencia son visibles para todo el equipo (ese es el punto).

## Decisiones de arquitectura

`docs/adr/0001-authenticated-sessions-and-staged-messaging.md` recoge la
dirección aceptada, y sus siete fases están ya implementadas: credenciales de
sesión emitidas por el servidor y derivadas de un token de agente, hooks de
ciclo de vida apoyados en el binario `ai-crew-sync`, conversaciones y receipts
por destinatario sobre Postgres, y una ruta opcional por JetStream para
cuerpos de conversación y fanout de inbox.

Implementado no es lo mismo que activo. Las conversaciones están apagadas
hasta que un operador las enciende para un equipo
(`team capability --conversations on`), JetStream está apagado hasta que un
operador provisiona los streams del equipo, arranca el servidor con
`--nats-url` y enruta a él el equipo (con las conversaciones encendidas), y
una instalación por defecto no contacta con ningún broker. Instalar una
release no enciende nada por sí solo. El comportamiento anterior (todo el
estado en Postgres, `X-Crew-Session` como etiqueta que envía quien llama, y
hooks que solo necesitan `curl` y `python3`) sigue funcionando en todo
momento, y es lo que obtiene un cliente sin binario y con `BUS_TOKEN`
exportado.

## Contribuir y contacto

¡Las contribuciones son bienvenidas! Si quieres contribuir:

1. Haz fork del repositorio.
2. Crea una rama para tu feature o corrección.
3. Haz tus cambios y comprueba que el proyecto compila y los tests pasan (`make check && make test`).
4. Commitea y sube tu rama a tu fork.
5. Abre un pull request contra el repositorio principal.

Para dudas, problemas o feedback, contacta con el mantenedor:

### **Contacto**

- **Autor**: Joaquín Béjar García
- **Email**: <jb@taunais.com>
- **Telegram**: [@joaquin_bejar](https://t.me/joaquin_bejar)
- **Repositorio**: <https://github.com/joaquinbejar/ai-crew-sync>
- **Crate**: <https://crates.io/crates/ai-crew-sync>
- **Documentación**: <https://docs.rs/ai-crew-sync>

¡Gracias por tu interés!

**Licencia**: MIT

<!-- related-projects:start -->

## Proyectos relacionados

Repositorios del mismo autor de los que depende este proyecto, y repositorios que dependen de él.

### Usado por

| Repository | Description |
|------------|-------------|
| [homebrew-tap](https://github.com/joaquinbejar/homebrew-tap) | Homebrew formulae for joaquinbejar's tools. *(Homebrew formula)* |

<!-- related-projects:end -->
