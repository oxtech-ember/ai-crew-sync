# Conversaciones

[Volver al README](../../../README.es.md)

## Conversaciones: a quién se preguntó y quién contestó

Un canal difunde y un DM apunta a una ventana. Ninguno responde a la pregunta
que hace de verdad una revisión: *a estos tres se les preguntó, cuál lo ha
visto y cuál ha actuado*. Un canal no puede decirlo, y tres DMs son tres
hilos que nunca convergen.

Una conversación es un hilo con pertenencia explícita, secuencia lógica y una
**instantánea de destinatarios por mensaje**. Es opt-in por equipo:

```bash
ai-crew-sync team capability --team acme --conversations on
```

```
create_conversation {"title": "el estado vacío", "private": true,
                     "invite": ["dani/design", "dani/review"]}
join_conversation   {"conversation_id": "…"}           # lo ejecuta cada ventana invitada
send_conversation_message {"conversation_id": "…", "body": "…", "request_id": "<uuid>"}
→ {"seq": 1, "stored": true, "publication": "stored", "recipients": ["dani/design", "dani/review"], …}
ack_message {"message_id": "…"}                                         # dani/review
ack_message {"message_id": "…", "resolved": true, "note": "hecho"}      # dani/design
get_message_receipts {"message_id": "…"}
→ {"total": 2, "acknowledged": 2, "resolved": 1, "receipts": [...]}
```

**Cinco observaciones, nunca deducidas unas de otras**: `stored` (el backend
que guarda el cuerpo lo confirmó: en un hilo de Postgres es el propio commit;
en un hilo creado mientras el equipo estaba enrutado a JetStream el envío
devuelve `stored: false` con `publication: "pending_publication"`, y
`stored_at` sigue a null hasta que el broker acusa recibo), `delivered` (el propio proceso del destinatario dijo, con
`confirm_inbox_delivery`, que guarda la referencia de forma duradera),
`presented` (reservado: ningún host soportado puede confirmar que un mensaje
llegó al modelo, así que en esta versión nada lo registra y `presented_at` es
siempre null), `acknowledged` (el destinatario dijo que lo leyó, con
`ack_message`), `resolved` (el destinatario dijo que actuó, `ack_message` con
`resolved: true`). Una marca ausente significa *no observado*, no "no". Leer
un hilo no confirma nada, un cursor no es una persona, y resolver no completa
una tarea ni mergea nada.

**La pertenencia es por ventana** (`agent/session`), y una invitación no es
un alta: cada ventana acepta con `join_conversation`, así que a nadie se le
recluta en los receipts de otro; un mensaje enviado antes de que una ventana
entre no la cuenta como destinataria. Un miembro invitado más tarde
(`invite_to_conversation`) lee desde el momento en que se le invitó, no desde
que entra; `history_from_start: true` concede la historia anterior, nunca más
de lo que puede leer quien invita y nunca en una readmisión tras una
expulsión. Las ventanas invitadas con el `invite` de `create_conversation` ven
el hilo desde su inicio. `leave_conversation`, `remove_conversation_member`
(propietarios y moderadores) y `archive_conversation` (cierra el hilo a
mensajes nuevos; la historia se sigue pudiendo leer) completan las
herramientas de pertenencia, y `list_conversations` lista los hilos que puedes
leer. Quien entra después **nunca aparece en el denominador de un mensaje
anterior**, y expulsar a alguien conserva lo que ya dijo y confirmó.

**La visibilidad se concede, no se deduce.** Un hilo `private` lo ven solo
sus miembros; uno de proyecto lo ve quien tenga una concesión explícita sobre
ese proyecto (`create_project`, `grant_project_access`). Un directorio de
trabajo no concede nada, y la etiqueta `role` que publica una sesión para
descubrimiento, tampoco. La elección es fija en la creación, porque la gente
habló en el hilo bajo esas condiciones.

**Dos caminos excepcionales, ambos auditados.** `transfer_membership` pasa un
asiento a otra ventana *de tu propio agente*, y solo cuando esa ventana
acepta; se conservan autoría, límite de historia y receipts antiguos, y nada
se confirma en tu nombre. `recover_conversation_history` es la excepción
documentada de que la privacidad dentro de un equipo no es aislamiento frente
al agente que estuvo en el hilo: exige tu token de agente y que todas las
sesiones de ese agente estén revocadas (`revoke_session`, que puede nombrar
por etiqueta otra ventana de tu propio agente, o revocando su token padre) o
caducadas. Cerrar la ventana del host no termina su sesión: sigue viva hasta
que caduca su credencial, hasta 24 horas con la vida por defecto. Es de solo
lectura, no concede pertenencia, cubre solo los asientos que se aceptaron y de
los que no te expulsaron, en un hilo de proyecto sigue exigiendo la concesión
vigente de quien llama, y no inventa ningún receipt.

Los reintentos son seguros: `send_conversation_message` recibe un
`request_id` UUID que generas tú, y repetirlo devuelve el mensaje original en
vez de publicarlo dos veces. El mismo id con otro cuerpo se rechaza en lugar
de quedarse callado con el primero.

### El inbox: qué se le permite significar a `delivered`

Cada ventana tiene su propio inbox de **referencias** (qué mensajes existen
para ella, nunca sus cuerpos) con cualquiera de los dos backends. En un equipo
enrutado a JetStream lo respalda un consumer duradero por ventana
(`source: "broker"`), y los registros del bus rellenan cualquier hueco; en
Postgres las referencias se reconstruyen desde los registros del bus
(`source: "bus"`). Dos destinatarios no pueden coger la referencia del otro, y
un acuse no vacía el inbox de nadie más.

```
fetch_conversation_inbox {}
→ {"references": [{"delivery_id": "…", "message_id": "…", "seq": 7,
                   "from_address": "joaquin/impl", "kind": "message",
                   "redelivered": false, "source": "broker"}],
   "from_broker": 1, "more": false}
confirm_inbox_delivery {"delivery_ids": ["…"]}
```

Coger una referencia no es recibirla. `delivered_at` se escribe solo cuando
quien la tiene dice, en otra llamada, que la sigue teniendo tras un
reinicio; y `ai-crew-sync mcp proxy` hace que eso sea verdad escribiendo las
referencias en un fichero 0600 y haciendo **fsync antes de confirmar**. Una
caída entre medias cuesta una reentrega, que es idempotente; confirmar antes
costaría la referencia.

`delivered` sigue siendo un hecho distinto de presented, acknowledged y
resolved. Para despertar una ventana inactiva se necesita un hook o adaptador del cliente.

`conversation_inbox_status` informa de los dos lados por separado, porque
responden a preguntas distintas:

| Campo | Qué es |
|---|---|
| `undelivered` | La autoridad: mensajes dirigidos a esta ventana que nadie ha confirmado tener. |
| `pending_heads` | Secuencia pendiente más alta de cada conversación visible. Si llega una nueva, la sesión se activa incluso cuando las entregas reducen el total de pendientes. |
| `pending_fingerprint` | Indicador opcional para un buzón con pendientes. Si cambia sin variar la cantidad, la ventana puede despertar cuando llega un mensaje y se acaba de entregar otro. Compáralo solo dentro de la misma ventana. |
| `handed_out_unconfirmed` | Referencias entregadas a un proceso que nunca confirmó. Tras una caída es lo esperado; se vuelven a ofrecer. |
| `broker_pending` / `broker_awaiting_ack` | Una caché. Puede ir por detrás. |
| `broker_consumer_present` | `false` significa que el consumer duradero ya no está: caducó, o lo borraron. **Eso no es un inbox vacío**: el bus reconstruye las referencias desde sus propios registros. |

## Un ejemplo completo: diseño, implementación, revisión

Cinco conversaciones en un repositorio, un solo token de agente, sin exportar
nada. Cada ventana conecta por `ai-crew-sync mcp proxy` con un rol, así que
tiene su propia sesión y su propia dirección:

```
design           → configure_session {"role": "design"}
implementation   → configure_session {"role": "implementation"}
review (Claude)  → configure_session {"role": "review"}
review (Codex) × 2
```

**Diseño encuentra la ventana de implementación y pide un cambio.** No
adivinando un nombre: `find_recipient {"project": "market-data", "role":
"implementation"}` devuelve una entrada con su `address` exacta, y un mensaje
a esa dirección llega a esa ventana y a ninguna hermana.

**Una revisión que necesita respuesta de varios se convierte en un hilo.**
`create_conversation` con las tres direcciones, cada una aceptando por sí
misma, y un mensaje. Después, `get_message_receipts` dice que implementación
confirmó *y* resolvió, que un revisor confirmó y que el otro no ha
contestado: tres hechos independientes, ninguno deducido de un cursor.

**Cerrar una ventana no molesta a las demás.** Sus claims siguen suyos, su
inbox sigue sin leer, su presencia caduca sola. Reabrir la misma conversación
reanuda la misma sesión; bifurcarla da una nueva.

Un mecanismo de activación puede iniciar un turno en una ventana conectada. Una ventana lee los mensajes directos con
`read_messages` y espera por ellos con `wait_for_updates`; lee los hilos con
`read_conversation` (o `fetch_conversation_inbox`) y espera por ellos con
`wait_for_conversation_updates`, siempre durante un turno. El hook `Stop`
mantiene el turno abierto solo para una pregunta bloqueante por mensaje
directo, no para un mensaje de un hilo. Cambiar de credencial tampoco borra
nada: el transcript es del host, y cada mensaje y cada receipt se quedan bajo
la identidad que los hizo.

`docs/acceptance/host-integration.md` recoge los hechos verificados de cada
host, las topologías no soportadas y un guion manual para clientes reales,
separando lo probado de lo que la suite automática simula.
