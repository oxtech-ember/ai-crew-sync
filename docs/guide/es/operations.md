# Operar el bus

[Volver al README](../../../README.es.md)

## Actualizar

El bus, el CLI y el plugin de Claude Code se mueven por separado. Nada los
coordina por ti, así que actualiza primero el servidor: es la única pieza
dueña del esquema.

**El servidor.** Las migraciones añaden al esquema en vez de reescribirlo, así
que un reinicio rodante es seguro y la release anterior normalmente puede
funcionar contra un esquema más nuevo — pero solo con las migraciones al
arrancar desactivadas. Un binario que migra solo (lo que viene por defecto,
`BUS_AUTO_MIGRATE=true`) se niega a arrancar contra una base que tiene
migraciones que no conoce ("migration N was previously applied but is missing
in the resolved migrations"). Para volver atrás, pon
`BUS_AUTO_MIGRATE=false` (en el entorno del stack, o en
`/etc/ai-crew-sync/ai-crew-sync.env` para el servicio empaquetado) antes de
arrancar la versión anterior.

```bash
export BUS_VERSION=0.7.10
make deploy                                    # Swarm; o, desde la raíz del repositorio:
docker compose --project-directory . -f Docker/docker-compose.yml pull && make up
```

Un bus anterior a 0.7.11 no lee `DATABASE_PASSWORD_FILE`, y este fichero de
compose guarda la contraseña solo en el secret, así que el Makefile actual
rechaza esa versión y `make up` monta el secret. Volver tan atrás necesita el
fichero de compose Y el Makefile de esa release a la vez, con
`POSTGRES_PASSWORD` exportada (el mismo valor que el secret):

```bash
git checkout v0.7.10 -- Docker/docker-compose.yml Makefile
export POSTGRES_PASSWORD=…  BUS_VERSION=0.7.10
make deploy                  # o: make up
```

El contenedor migra al arrancar, y el servicio empaquetado también — los dos
traen `BUS_AUTO_MIGRATE=true` — así que actualizar por `.deb` o `.rpm` es el
paquete más un reinicio:

```bash
sudo dpkg -i ai-crew-sync_amd64.deb            # o: sudo rpm -U ai-crew-sync.x86_64.rpm
sudo systemctl restart ai-crew-sync
```

Si lo has desactivado y migras a propósito, carga tú el fichero de entorno:
`DATABASE_URL` vive en `/etc/ai-crew-sync/ai-crew-sync.env`
(`root:ai-crew-sync`, `0640`), que systemd carga para la unidad y que ninguna
shell carga por ti.

```bash
sudo systemctl stop ai-crew-sync
sudo sh -c 'set -a; . /etc/ai-crew-sync/ai-crew-sync.env; exec ai-crew-sync migrate'
sudo systemctl start ai-crew-sync
```

Homebrew instala solo el binario — sin usuario de servicio, sin unidad y sin
nada que migrar. Ahí `brew upgrade` actualiza tu cliente y tu CLI, que es la
sección siguiente.

**El cliente de consola y el CLI de operador** son el mismo binario que el
servidor:

```bash
brew upgrade joaquinbejar/tap/ai-crew-sync     # o cargo install ai-crew-sync
ai-crew-sync --version
```

**El plugin de Claude Code.** Desde la 0.7.0 su servidor MCP es
`ai-crew-sync mcp proxy` y sus hooks autenticados ejecutan
`ai-crew-sync context hook`, así que el plugin ejecuta el binario que haya en
el PATH: actualiza el binario junto con el plugin. Si vienes de un plugin
0.6.x (HTTP directo), instala primero el binario y añade un perfil local
(`ai-crew-sync context profile add …`), o sigue exportando
`BUS_URL`/`BUS_TOKEN`. Los marketplaces de terceros tienen la
autoactualización **desactivada** por defecto, así que refréscalo tú y recarga:

```
/plugin marketplace update ai-crew-sync
/reload-plugins
```

Quien no haga ninguna de las dos cosas se queda con la versión que instaló:
Claude Code solo ofrece actualización cuando cambia el campo `version` del
plugin, así que una release que añade hooks o cambia un comando no le llega a
nadie hasta que se refresca el marketplace. Si prefieres no pensar en ello,
activa la autoactualización en `/plugin` → **Marketplaces**.

**Los demás clientes MCP** —Codex, Cursor, Zed, un script—. Las herramientas
viven en el servidor, así que una herramienta o un argumento nuevos aparecen
la próxima vez que el cliente reconecta, sin nada que actualizar. Dos
excepciones viven en la configuración del cliente y hay que cambiarlas a mano:
las **cabeceras** nuevas, como `X-Crew-Session`, y el **proxy** — un cliente
configurado con `command: ai-crew-sync` ejecuta el binario que haya en el
PATH, así que ese se actualiza con el binario, no con el servidor.

## Administración remota

Con una credencial global creada ([bootstrap](../../../README.es.md#dar-de-alta-al-equipo)), **los
equipos, los agentes, los tokens de agente y las credenciales
administrativas** se gestionan desde tu propia máquina: sin SSH, sin
`docker exec`, sin conexión a la base de datos, con los comandos `admin` o con
la API `/admin/*` que tienen debajo. Todo lo demás es un comando de operador que
sigue ejecutándose junto a Postgres con `DATABASE_URL`:
`team capability|quota|stream|usage|prune`, `agent disable`,
`webhook add|list|remove` y `conversations migrate|cleanup` (`team stream`
necesita además la credencial de aprovisionamiento del broker). Consulta la
[referencia de la línea de comandos](reference.md#referencia-de-la-línea-de-comandos).

### Agente, token, label, sesión

Cinco palabras fáciles de confundir que el bus trata de forma muy distinta:

| | Qué es | De dónde sale |
|---|---|---|
| **agente** | Una identidad en el bus: quien publica, reclama, sostiene locks. Uno por herramienta de código y persona (`joaquin`, `joaquin-codex`, `backend`). | `admin agent add` |
| **token** | Una credencial que *es* un agente. Varios tokens pueden pertenecer al mismo agente; revocar uno deja los demás funcionando. | `admin token issue` |
| **label** | Una nota en un token para humanos (`"repo backend"`, `"portátil de dani"`). Solo para mostrar: nunca decide quién es el token. | `--label` |
| **etiqueta de sesión** | Qué ventana de un agente *dice* estar llamando, según la cabecera `X-Crew-Session`. Separa presencia, claims y locks. El bus se fía de ella para separar, jamás como prueba. | `BUS_SESSION` / `--session` |
| **sesión autenticada** | Una credencial derivada del token de agente que *prueba* qué ventana está llamando. Una vez registrada una ventana, el asiento que ocupe en una conversación pertenece a esa credencial: ni el token de agente padre ni una ventana hermana que mande la misma etiqueta pueden usarlo, ni siquiera cuando la ventana ya esté revocada o caducada (`recover_conversation_history` es el camino auditado). Una etiqueta que nunca se registró sigue obteniendo un asiento legacy que se empareja solo por la etiqueta. | `ai-crew-sync mcp proxy` (o `register_session`) |

Un token por repositorio es la forma que todo lo de abajo da por sentada: el
token dice *quién*, la sesión dice *dónde*. La etiqueta bastaba mientras
"dónde" solo tenía que separar presencia y claims; en cuanto una ventana puede
ser destinataria y responder de un receipt que otra no debe poder falsificar,
dejó de bastar — de ahí la credencial. Las dos siguen funcionando, y la
etiqueta no se va a ninguna parte.

### Los comandos `admin`

```bash
ai-crew-sync admin login --url https://crew.example.com   # pide la acsa_… (sin eco)
ai-crew-sync admin whoami                                 # la credencial guardada y su ámbito
ai-crew-sync admin logout                                 # solo olvida la copia local

ai-crew-sync admin team add --slug roundcrew --name "RoundCrew"    # solo global
ai-crew-sync admin team list                                       # una credencial de equipo ve el suyo
ai-crew-sync admin agent add --team roundcrew --name backend --display-name "Backend"
ai-crew-sync admin agent list --team roundcrew                     # tokens activos, [disabled]
ai-crew-sync admin token issue --team roundcrew --agent backend --label "repo backend"
ai-crew-sync admin token list --team roundcrew                     # nunca muestra un secreto
ai-crew-sync admin token revoke --team roundcrew --id <uuid>

ai-crew-sync admin grant --team roundcrew --label dani         # credencial para el admin de roundcrew
ai-crew-sync admin grant --global --label "portátil de ops"    # otra credencial global
ai-crew-sync admin credential list [--team roundcrew]
ai-crew-sync admin credential revoke --id <uuid>
```

| Comando | Credencial global | Credencial de equipo |
|---|---|---|
| `whoami`, `login`, `logout` | ✓ | ✓ |
| `team add` | ✓ | — |
| `team list` | ✓ todos los equipos | su propio equipo |
| `agent add`, `agent list` | ✓ | dentro de su equipo |
| `token issue`, `token list`, `token revoke` | ✓ | dentro de su equipo |
| `grant --team` / `grant --global` | ✓ | — |
| `credential list` | ✓ las de todos los equipos | las de su propio equipo |
| `credential revoke` | ✓ | las de su propio equipo |

`grant` necesita exactamente uno de `--team` o `--global`. `admin agent add`
crea el agente (o vuelve a habilitar uno deshabilitado) y no emite ningún
token: eso lo hace `token issue`. No hay `agent disable` remoto; ese se
ejecuta junto a Postgres.

`login` nunca recibe el secreto como argumento: lo pide sin eco, o lo lee de
stdin con `--token-stdin` para scripts. Primero llama al bus y solo si
responde guarda endpoint y credencial, en el fichero `admin` dentro del
directorio de configuración (`$BUS_CONFIG_DIR`; si no, `$XDG_CONFIG_HOME/ai-crew-sync`;
si no, `~/.config/ai-crew-sync`) con permisos `0600`. `BUS_ADMIN_URL` y
`BUS_ADMIN_TOKEN`, definidas **las dos**, sustituyen al fichero en CI.
`logout` solo borra la copia local: la credencial sigue siendo válida en el
bus hasta `admin credential revoke`.

**Cada token emitido se verifica antes de que lo veas.** `token issue`
presenta el token nuevo a `/mcp`, llama a `whoami` y exige que la respuesta
sea exactamente el agente y el equipo que pediste. Ante cualquier
discrepancia el token se revoca y no se imprime ni se guarda nada; el label no
interviene: la identidad es lo que dice el servidor, nunca lo que decía la
petición.

La forma de cada día escribe el token directamente en el fichero del equipo y
no lo imprime nunca:

```bash
ai-crew-sync admin token issue --team roundcrew --agent backend \
    --label "repo backend" --save --repo backend
# token for backend@roundcrew verified and saved to ~/.config/ai-crew-sync/tokens-roundcrew as backend=…
```

`tokens-<equipo>` es una línea `nombre=token` por repositorio (sin comillas ni
espacios), más `_base=` para la raíz de la organización. `--save` sustituye
solo la línea `backend=`: todas las demás sobreviven, `_base` incluida, la
escritura es atómica y `0600`, un `backend=` duplicado por una edición a mano
se funde en uno, y el token anterior de esa entrada **no** se revoca (revócalo
tú cuando la ventana vieja haya desaparecido). `--repo` es una sola palabra
segura; la ruta del fichero sale del slug del equipo, nunca del flag. El
fichero se escribe en la máquina que ejecuta el comando. Para usarlo, añade
un perfil local una vez por bus (`ai-crew-sync context profile add`, que lee
este mismo fichero) y `ai-crew-sync context set-project --profile … --project <nombre>`
en cada repositorio (el nombre del proyecto, o `--key`, elige la entrada de
`--repo`), y después arranca `ai-crew-sync mcp proxy` desde el cliente. Un
`BUS_TOKEN` exportado por directorio sigue funcionando como vía de
compatibilidad, pero gana a cualquier perfil.

### Recuperación: se ha perdido la última credencial global

Nada impide revocar la última credencial global, y una que se pierde no se
puede recuperar: solo sustituir. Con acceso a la base de datos:

```bash
# Junto a Postgres (con DATABASE_URL), como en el paso de bootstrap:
ai-crew-sync admin bootstrap --label "recuperación"          # una credencial global nueva
ai-crew-sync admin credential list --local                   # busca el id de la perdida
ai-crew-sync admin credential revoke --local --id <uuid>     # retírala
```

`--local` hace que `credential list` y `credential revoke` hablen directamente
con Postgres en lugar de con el bus, que es lo que necesita una emergencia;
`bootstrap` y estos dos son los únicos comandos `admin` que lo hacen. Mientras
quede una credencial global que funcione, `admin grant --global` emite otra en
remoto y nada de esto hace falta.

### La API de debajo (`/admin/*`)

La CLI es un cliente fino sobre una API JSON en el propio bus, usable con un
`curl` suelto. A propósito **no** es MCP: la administración nunca aparece en
el catálogo de tools de un agente, y un token de agente presentado aquí se
rechaza con un mensaje que dice qué usar en su lugar.

```bash
export ADMIN=acsa_...
B=https://crew.example.com

curl -s $B/admin/whoami -H "Authorization: Bearer $ADMIN"
curl -s $B/admin/teams -H "Authorization: Bearer $ADMIN" \
     -H "Content-Type: application/json" -d '{"slug":"roundcrew","name":"RoundCrew"}'
curl -s $B/admin/teams/roundcrew/agents -H "Authorization: Bearer $ADMIN" \
     -H "Content-Type: application/json" -d '{"name":"backend"}'
curl -s $B/admin/teams/roundcrew/tokens -H "Authorization: Bearer $ADMIN" \
     -H "Content-Type: application/json" -d '{"agent":"backend","label":"repo backend"}'
     # → {"token":{"id":"…","token":"acs_…","agent":"backend","team":"roundcrew",…}}  (el secreto, una sola vez)
curl -s $B/admin/teams/roundcrew/tokens -H "Authorization: Bearer $ADMIN"           # listado, sin secretos
curl -s -X DELETE $B/admin/teams/roundcrew/tokens/<id> -H "Authorization: Bearer $ADMIN"
curl -s $B/admin/credentials -H "Authorization: Bearer $ADMIN" \
     -H "Content-Type: application/json" -d '{"team":"roundcrew","label":"dani"}'   # administrador de equipo
curl -s $B/admin/credentials -H "Authorization: Bearer $ADMIN" \
     -H "Content-Type: application/json" -d '{"label":"portátil de ops"}'          # sin equipo: una global
curl -s -X DELETE $B/admin/credentials/<id> -H "Authorization: Bearer $ADMIN"
```

| Ruta | Global | Credencial de equipo |
|------|--------|----------------------|
| `GET /admin/whoami` | ✓ | ✓ (su ámbito) |
| `GET/POST /admin/teams` | ✓ | ve solo su equipo; no puede crear |
| `GET/POST /admin/teams/{team}/agents` | ✓ | ✓ dentro de su equipo |
| `GET/POST /admin/teams/{team}/tokens` | ✓ | ✓ dentro de su equipo |
| `DELETE /admin/teams/{team}/tokens/{id}` | ✓ | ✓ dentro de su equipo |
| `GET/POST /admin/credentials` | ✓ | lista las de su equipo; no puede conceder |
| `DELETE /admin/credentials/{id}` | ✓ | solo las de su equipo |

Cada comprobación la hace el servidor a partir de la credencial y nada más.
Una credencial de equipo que pide otro equipo recibe `403`, exista o no ese
equipo; un id de token de otro equipo es `404`; el cuerpo de la petición
nunca amplía el ámbito. Cada emisión, concesión y revocación queda auditada
con la credencial que actuó, y la única respuesta que contiene un secreto es
la que lo emite.

Tres techos: `/admin` funciona a una décima parte de `BUS_RATE_LIMIT_PER_MINUTE`,
el cuerpo de una petición tiene un tope de 16 KiB, y un agente puede tener
como máximo 100 tokens activos (revoca antes los que no uses).

## Webhooks salientes (puente a humanos)

El bus puede avisar a Slack/Discord (o a cualquier endpoint JSON) cuando pasan
cosas: mensaje en canal, tarea que cambia de estado, lock adquirido (una
adquisición nueva; hacerse con un lock caducado no se notifica) o liberado
(una liberación explícita; la caducidad no se notifica), nota creada o
actualizada (los borrados no se notifican). **Los mensajes directos y los
mensajes de conversación nunca se reenvían**; solo se reenvían los mensajes de
canal y los eventos de tareas, locks y notas de todo el equipo. Los comandos
`webhook` se ejecutan junto a Postgres (`DATABASE_URL`); no hay equivalente
remoto en `admin` ni en `/admin`.

```bash
ai-crew-sync webhook add --team acme \
  --url https://hooks.slack.com/services/T000/B000/XXXX \
  --kind slack --events message,task --channel deploys   # --channel opcional
ai-crew-sync webhook list --team acme
ai-crew-sync webhook remove --id <uuid>
```

La entrega es **at-least-once y segura con réplicas**. Un trigger de base de
datos encola una fila por (evento, webhook que coincide) al confirmarse el
cambio — una vez, corran las réplicas que corran — y cada réplica reclama
trabajo con `FOR UPDATE SKIP LOCKED`. Un receptor que da timeout o 500 se
reintenta con backoff exponencial hasta seis veces; el que sigue fallando
queda aparcado como `failed` en `webhook_deliveries` con su último error,
para que un operador lo vea. Un 4xx que no sea 408/429 se considera
permanente y no se reintenta. Las entregas enviadas se purgan al día, las
fallidas a la semana.

El despachador corre dentro de `serve`; no hay nada más que desplegar.

## Capacidad y retención

Los adjuntos se guardan en Postgres, así que la base de datos es el almacén
de objetos — dimensiona su disco en consecuencia. Las cuotas son opt-in por
equipo e ilimitadas por defecto:

```bash
ai-crew-sync team quota --team acme --bytes 1073741824   # 1 GiB de adjuntos
ai-crew-sync team quota --team acme                      # quitarla
ai-crew-sync team usage --team acme                      # cuentas y bytes, nunca contenido
ai-crew-sync team prune --team acme --older-than-days 90  # dry run: solo informa
ai-crew-sync team prune --team acme --older-than-days 90 --apply
```

`usage` avisa al 80%. Una subida que cruzaría la cuota se rechaza con un
error accionable y no deja nada a medias — la comprobación y el INSERT
comparten transacción, así que dos subidas simultáneas no pueden ocupar
ambas el último hueco.

`prune` recorta **historial**: mensajes de canal y directos (y los adjuntos
que cuelgan de ellos), revisiones de notas y eventos de tareas más antiguos
que la ventana. Los hilos de conversación, sus receipts y su auditoría no se
purgan. Las notas y las tareas nunca se purgan — son la memoria durable del
equipo, y solo se recorta el historial de detrás. Es dry run salvo que pases
`--apply`, y los números del dry run son los de verdad: ejecuta los DELETE en
una transacción y hace rollback.

Respalda el volumen de Postgres como el sistema de registro que es; no hay
una segunda copia de un adjunto en ningún sitio. En un equipo enrutado a
JetStream, los cuerpos de conversación salen de Postgres en cuanto el broker
los confirma, así que respalda los dos juntos (`pg_dump` más
`nats stream backup` de los streams del equipo); el simulacro de
restauración está en `docs/operations/jetstream.md`.

## Publicación asíncrona (equipos enrutados fuera de Postgres)

Lo normal es síncrono: el cuerpo de un mensaje de conversación, sus
destinatarios y sus receipts hacen commit en una transacción de Postgres, así
que `stored: true` significa que esa transacción hizo commit y no hay nada
que reconciliar. Nada de lo de abajo ralentiza ni cambia eso.

Un hilo usa en su lugar un **outbox** cuando su equipo está enrutado a otro
backend en el momento en que se crea el hilo (`team capability --backend
jetstream`), o después de que `conversations migrate --apply` lo lleve allí;
un hilo que vuelve a Postgres recupera el modo síncrono en el cambio. El
outbox es la forma que introduce cualquier almacén externo: aceptación y
persistencia pasan a ser dos eventos, y el segundo puede fallar, agotar su
tiempo, o salir bien sin que quien llamó se entere.

```
stored                el backend confirmó, con un locator canónico
pending_publication   aceptado, aún no confirmado — y se dice así
failed                no se confirmará; el hueco se queda, explícito
```

Un envío por ese camino devuelve `stored: false` con `publication:
"pending_publication"`, la misma palabra que usa una lectura del mensaje, y
los receipts no llevan `stored_at` hasta que el backend confirma. Esa
respuesta significa aceptado y registrado, no perdido: enviarlo otra vez
publicaría un duplicado. Repetir la llamada con el mismo `request_id` es
seguro y devuelve el estado actual del mensaje, `stored` cuando el backend
lo ha confirmado o `failed` si nunca lo hará. Los huecos se arriendan (60 s), se
vencen por generación para que un worker que vuelve tras caducar su lease no
escriba nada, se reintentan con backoff hasta ocho veces, y tienen tope de
tamaño. El trabajo de red ocurre fuera de toda transacción: una publicación
que tarda un minuto cuesta un lease, no un lock.

Una finalización incierta (puede que la escritura llegara y la confirmación
se perdiera) se resuelve presentando otra vez el mismo sobre bajo la misma
clave de publicación, nunca adivinando y nunca con un sondeo vacío. Los
reintentos también presentan la misma clave, así que una escritura física
duplicada acaba en un único locator canónico y no en dos mensajes. Una
publicación que quedó en `failed` es terminal: la reconciliación nunca la
revierte.

Postgres es el backend por defecto, y el único que usa una instalación que
no toque nada. Cambiar la ruta de un equipo, en cualquiera de los dos
sentidos, se rechaza mientras alguno de sus mensajes siga pendiente de
publicar, porque si no el hilo se queda con un hueco que nadie cierra.

## JetStream: enrutar los cuerpos de conversación de un equipo

Detrás de la frontera de backends hay un adaptador de JetStream, y un equipo
puede enrutarse a él. **Una instalación por defecto no contacta jamás con un
broker**: `teams.default_backend` es `postgres`, los equipos normales siguen
en el camino síncrono, y NATS no necesita estar levantado. Instalar,
mergear o actualizar no mueve los datos de nadie.

Lo que hay, probado contra un broker real en la suite:

- **Dos streams por equipo**, en disco y acotados, con el nombre derivado del
  id del equipo, así que renombrar un equipo no mueve nada y ningún slug llega
  al broker: los cuerpos (`ACS_T_<id del equipo>`: retención por límites y
  `DiscardNew`, así que un stream lleno rechaza escrituras nuevas en vez de
  tirar historia por lo bajo) y las referencias de inbox
  (`ACS_I_<id del equipo>`: se eliminan con el acuse, se descartan las más
  antiguas primero cuando está lleno y a los siete días, y se pueden
  reconstruir desde Postgres).
- **Aprovisionar es una acción de operador con su propia credencial.** La
  credencial de runtime publica y lee, y no puede crear ni borrar streams.
  Enrutar no comprueba que los streams existan: un equipo enrutado a JetStream
  sin ellos sigue aceptando envíos, que se quedan en `pending_publication` (sus
  cuerpos se siguen sirviendo desde la copia local), y una réplica que ejecuta
  el worker de publicación anota en el log el stream que falta en cada pasada.
  Aprovisiona primero.
- **NATS es interno.** Ningún subject, stream o consumer es jamás un
  argumento de cliente, y ACS comprueba él mismo cada ACL.
- **`stored` sigue significando confirmado.** El adaptador espera el PubAck;
  una publicación sin confirmar no está almacenada y no se reporta como tal.
- **Idempotencia** por `Nats-Msg-Id` con la clave del outbox, así que un
  reintento dentro de la ventana de deduplicación devuelve la secuencia
  original. Fuera de ella, la reconciliación vuelve a presentar el sobre
  completo bajo la misma clave, nunca un sondeo vacío que se quedaría con la
  clave que el cuerpo necesitaba.

### El contrato de 1 MiB necesita subir dos límites, no uno

El `max_message_size` del stream no basta: el `max_payload` del **servidor**
vale 1 MiB por defecto, y un cuerpo de 1 MiB más sus cabeceras de sobre son
unos 1.048.800 bytes, que se rechazan por un par de cientos de bytes. Un
despliegue que suba solo el límite del stream rechaza exactamente los mensajes
que el contrato permite.

`nats-server` solo acepta `max_payload` en su fichero de configuración (no
existe el flag; `--max_payload` hace que la imagen fijada `nats:2.12-alpine`
no arranque), así que el broker se arranca con un fichero:

```text
# nats.conf
max_payload: 2MB
jetstream {
    store_dir: /data
}
```

```sh
nats-server -c nats.conf
```

`Docker/nats-test.conf` es el fixture que ejecuta `make test`; el servicio
`nats` de `Docker/docker-compose.yml` escribe su propia configuración con el
mismo `max_payload: 2MB` antes de arrancar (más `store_dir: /data` y
`max_file_store: 8GB`, el presupuesto contra el que se reservan las cuotas de
los streams). Con él, un cuerpo en el techo del contrato no lo rechaza ninguno
de los dos límites. Un cuerpo por encima del límite del broker falla **fatal**
en vez de reintentarse para siempre, igual que un stream lleno o una
autorización denegada; un timeout o una conexión caída siguen siendo
reintentables.

La suite de integración exige un broker real: `make test` levanta un NATS 2.12
con JetStream, y una ejecución sin `TEST_NATS_URL` falla de forma visible en
vez de saltarse los tests. Un test de broker que se salta a sí mismo no prueba
nada y parece un pase.

### Enrutar un equipo, y lo que enrutar NO hace

Tres pasos independientes, en este orden. Ninguno implica el siguiente, los
dos primeros no cambian nada por sí solos, y enrutar no los comprueba. Todos
son comandos de operador junto a Postgres, y el equipo tiene que tener las
conversaciones activadas (`team capability --conversations on`):

```bash
# 1. Los streams. Acción de operador con la credencial de APROVISIONAMIENTO:
#    la del servidor no puede crear streams, a propósito.
#    Las cuotas se reservan contra el max_file_store del broker al crearlos,
#    se usen o no (por defecto: cuerpos 2 GiB / 100.000 mensajes,
#    referencias de inbox 256 MiB / 100.000). Dimensiónalas para el broker
#    que tienes.
ai-crew-sync team stream --team acme --nats-url nats://broker:4222 \
    --nats-credentials ./provision.creds --max-bytes 512MiB --inbox-max-bytes 32MiB
# Repetirlo conserva los límites de un stream que ya existe y lo dice;
# cambiarlos es explícito, y se rechaza por debajo de lo que el stream ya
# guarda:
ai-crew-sync team stream --team acme --nats-url nats://broker:4222 \
    --nats-credentials ./provision.creds --max-bytes 1GiB --update-quotas

# 2. El servidor tiene que llegar al broker, con la credencial de RUNTIME. En
#    el stack de compose eso es NATS_REPLICAS=1 y BUS_NATS_URL=nats://nats:4222,
#    que arranca el broker que el stack ya lleva (a cero réplicas hasta que lo
#    pidas):
ai-crew-sync serve --nats-url nats://broker:4222 \
                   --nats-credentials /etc/ai-crew-sync/runtime.creds

# 3. La ruta. Desde ahora, las conversaciones NUEVAS de este equipo guardan
#    sus cuerpos en el broker.
ai-crew-sync team capability --team acme --backend jetstream
```

`team stream … --remove` borra los dos streams y todos los cuerpos y
referencias que guardan; se rechaza mientras el equipo siga enrutando
conversaciones nuevas a JetStream o alguna de sus conversaciones siga teniendo
allí sus cuerpos.

**Enrutar no migra nada por sí solo.** Una conversación guarda el backend en
el que nació, y cada mensaje guarda dónde está *su* cuerpo; volver a
Postgres afecta solo a las conversaciones nuevas, y se rechaza mientras
quede algo pendiente de publicar.

Mover un hilo existente es una operación aparte y supervisada:

```bash
ai-crew-sync conversations migrate --team acme --to jetstream \
    --conversation <id> --nats-url nats://broker:4222          # simulacro: solo informa
ai-crew-sync conversations migrate --team acme --to jetstream \
    --conversation <id> --nats-url nats://broker:4222 --apply  # el movimiento
```

`--conversation` se puede repetir; si lo omites se mueve el equipo entero, que
rara vez es lo que quieres en una primera ejecución. `--nats-credentials` va
con un broker que exija autenticación.

Pausa las escrituras **de ese único hilo** (las lecturas siguen funcionando, y
el resto del bus no se toca), copia todos los cuerpos, vuelve a leer cada uno
desde el destino y compara checksums, y solo entonces hace el cambio, en una
transacción que además levanta la pausa. Un fallo no cambia nada y levanta la
pausa; si esa limpieza también falla, el hilo se queda pausado bajo su
movimiento abierto hasta que vuelvas a ejecutar el mismo comando, que lo
reanuda sin copiar nada dos veces. Ids, autoría, pertenencias y cada receipt
observado quedan intactos, y jamás se inventa un acuse. La vuelta atrás es el
mismo comando con `--to postgres` (la URL del broker sigue haciendo falta: los
cuerpos se leen del broker). Los cuerpos de origen siguen ahí hasta que
ejecutes `conversations cleanup --team acme --apply`; sin `--apply` solo
informa. Borra las copias en Postgres de los movimientos a JetStream que
terminaron hace más de `--rollback-window-hours` (168 por defecto); nunca
borra nada en el broker.

**`docs/operations/jetstream.md`** tiene la topología de producción, las
credenciales, las cuotas y el dimensionado, las alertas, los simulacros de
restauración y de caída de nodo, y los límites; empezando por el que más
conviene saber: un cuerpo en el broker no está en ningún índice de Postgres,
así que esta versión no lo busca.

Un equipo enrutado a JetStream en un servidor arrancado sin `--nats-url` no
cae de vuelta a Postgres en silencio — eso partiría la historia. Los cuerpos
que siguen guardados en local se siguen sirviendo; un cuerpo que solo vive en
el broker se lee como un marcador vacío con `unavailable` diciendo que su
backend no se puede alcanzar ahora mismo. La causa (este servidor no tiene
`--nats-url`) va al log del servidor para el operador, no a quien lee.

### Qué se le cuenta a quien lee mientras un cuerpo está en vuelo

Por este camino `stored` no es lo mismo que aceptado, y una lectura dice
cuál de las dos cosas es. Cada mensaje lleva un `publication`:

| `publication` | Qué significa |
|---|---|
| `stored` | El broker lo confirmó. El cuerpo es duradero. |
| `pending_publication` | Aceptado, aún sin confirmar. El cuerpo se lee todavía de su copia local temporal; el `stored_at` de los receipts es nulo, porque no está almacenado. |
| `failed` | No se va a publicar. El mensaje conserva su hueco, y su cuerpo se sigue sirviendo desde la copia que nunca salió de Postgres: lo que falta es durabilidad en el backend, no el texto. |
| `tombstoned` | El backend ya no tiene el cuerpo (retención, o un operador). El mensaje conserva su secuencia, sus destinatarios y sus receipts; `unavailable` dice por qué. |

Un cuerpo que el backend actual no puede servir no tumba la página: el mensaje
mantiene su sitio y cuenta qué le pasó. Todo mensaje lleva `unavailable`:
`null` cuando `body` es el texto real, y una frase de motivo cuando no lo es:
un backend inalcanzable ahora mismo, un cuerpo que nunca se almacenó, o uno
que el backend ya no guarda. Entonces `body` es un marcador vacío, nunca un
mensaje vacío, y el motivo no nombra internos del broker (esos van al log del
servidor). El orden del hilo
es la secuencia,
jamás el orden en que el broker fue confirmando, y el cursor de quien lee no
puede saltarse un mensaje que sigue en vuelo.

El acceso se vuelve a comprobar en el momento de servir el cuerpo, no solo
cuando se envió el mensaje: una pertenencia que terminó mientras había una
publicación en vuelo deja de leer en la llamada siguiente.

### Drenar, y drenar desde otro sitio

Toda réplica de `serve` arrancada con `--nats-url` ejecuta el worker de
publicación por defecto (`--publication-worker` / `BUS_PUBLICATION_WORKER`);
sin broker no se arranca nada. Además de drenar el outbox, resuelve las
publicaciones inciertas (cada 30 s), publica las referencias de inbox, y
descarta la copia local de un cuerpo solo cuando el broker confirma que guarda
exactamente ese cuerpo. Un intento que termina sin respuesta se anota como
**incierto** (ni almacenado ni fallido: cualquiera de las dos sería una
suposición), y la reconciliación presenta el mismo sobre con la misma clave de
idempotencia: dentro de la ventana de deduplicación del broker eso devuelve la
secuencia original, y fuera de ella el cuerpo aterriza entonces. Un único
mensaje lógico en ambos casos.

Un drenador dedicado es una réplica normal de `serve` con `--nats-url` y la
credencial de runtime. Arranca las réplicas que atienden peticiones con
`--publication-worker false`, y deja al menos una réplica con él activado.
