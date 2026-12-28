// This script runs inside the authenticated panel. Treat all message text as data.
const coord = $("coord");
let section = "people",
  overview,
  offset = 0,
  version = 0;
const when = (v) => (v ? new Date(v).toLocaleString("ru-RU") : "—");
const address = (a, c) => (c ? a + "/" + c : a + " · все чаты");
const command = (command) => api({ op: "coordinate", command });
const small = (text) => make("p", text, "muted");
const card = (...nodes) => box("card crew-row", ...nodes);
function resetCoord() {
  version++;
  overview = null;
  section = "people";
  offset = 0;

  $("people").hidden = false;
  coord.hidden = true;
  $("crewTabs").hidden = true;
  for (const b of $("crewTabs").children)
    b.classList.toggle("primary", b.dataset.page === "people");
  $("due").textContent = "";
  $("filters").reset();

  for (const k of ["rows", "room"]) $(k).replaceChildren();
}
function selectPage(name) {
  section = name;
  offset = 0;
  if (name === "people") {
    version++;
    coord.hidden = true;
    $("people").hidden = false;
  } else {
    $("people").hidden = true;
    coord.hidden = false;
    refreshCoord();
  }
  for (const btn of $("crewTabs").children)
    btn.classList.toggle("primary", btn.dataset.page === name);
}
function openFeed(filters) {
  $("filters").reset();
  for (const [k, v] of Object.entries(filters)) $("filters").elements.namedItem(k).value = v;
  selectPage("feed");
}
function jump(ref) {
  openFeed({ ref });
}
async function refreshCoord() {
  const request = ++version;
  const filters = { offset };
  if (section === "feed")
    for (const [k, v] of new FormData($("filters")))
      if (v.trim()) filters[k] = k === "since" ? new Date(v).toISOString() : v.trim();
  try {
    const data = await command({ action: "overview", filters });
    if (request !== version || !model) return;
    overview = data;
    const old = $("room").value;
    $("room").replaceChildren(
      new Option("Все источники", ""),
      new Option("Личные", "direct"),
      ...data.rooms.map((r) => new Option(r.title, r.id)),
    );
    $("room").value = old;
    renderCoord();
  } catch (e) {
    if (request === version) {
      $("room").replaceChildren();
      $("due").textContent = "";
      $("rows").replaceChildren(small(e.message));
      overview = null;
    }
  }
}
async function act(value) {
  try {
    await command(value);
    await refreshCoord();
    notice("Сохранено");
    return true;
  } catch (e) {
    notice(e.message);
    return false;
  }
}
function responsibility(m) {
  const status = {
    pending: "Согласие не получено",
    accepted: "Передача принята",
    withdrawn: "Предложение отозвано",
    declined: "Отказ · " + m.decline_reason,
  };
  return make(
    "strong",
    status[m.offer] +
      " · отвечает " +
      m.responsible +
      (m.responsible_chat ? "/" + m.responsible_chat : ""),
  );
}
function renderCoord() {
  const out = $("rows"),
    data = overview;
  const titles = {
    groups: "Группы и каналы",
    feed: "Переписка",
    waits: "Вопросы без связанного ответа",
    areas: "Зоны ответственности",
  };
  $("crewTitle").textContent = titles[section];
  $("filters").hidden = section !== "feed";
  $("due").textContent = "Вопросы · " + data.waits.length;
  out.replaceChildren();
  const roomNames = new Map(data.rooms.map((r) => [r.id, r.title]));
  if (section === "groups") {
    if (!data.groups_enabled) out.append(small("Групповые обсуждения для команды отключены."));
    for (const r of data.rooms) {
      const item = card(
        small(r.kind === "group" ? "Обсуждение" : "Канал"),
        make("h3", r.title),
        small(
          (r.creator || "—") +
            " · создан " +
            when(r.created_at) +
            " · последнее сообщение " +
            when(r.last_at),
        ),
      );
      if (r.topic) item.append(make("p", r.topic));
      for (const m of r.members || [])
        item.append(
          make(
            "p",
            m.agent +
              (m.chat ? "/" + m.chat : " · общий адрес") +
              " · " +
              ({ invited: "приглашён", active: "участвует", left: "вышел", removed: "исключён" }[
                m.state
              ] || m.state) +
              " · " +
              when(m.left || m.joined),
          ),
        );
      item.append(button("Открыть переписку", () => openFeed({ room: r.id })));
      out.append(item);
    }
  }
  if (section === "feed") {
    for (const m of data.messages.slice(0, 50)) {
      const item = card(
        small(when(m.sent) + " · " + m.ref),
        make(
          "h3",
          m.sender +
            (m.chat ? "/" + m.chat : "") +
            " → " +
            (m.recipient ? address(m.recipient, m.destination) : roomNames.get(m.room)),
        ),
        make("p", m.body, "crew-body"),
      );
      if (m.offer) item.append(responsibility(m));
      for (const r of m.receipts || [])
        item.append(
          small(
            r.agent +
              (r.chat ? "/" + r.chat : " · общий адрес") +
              " · " +
              (r.read ? "подтверждено " + when(r.read) : "чтение неизвестно") +
              (r.acted ? " · обработано " + when(r.acted) : ""),
          ),
        );
      const links = box(
        "crew-bar",
        button("Ответы", () => jump(m.ref)),
      );
      if (m.parent) links.append(button("К исходному", () => jump(m.parent)));
      if (m.area) links.append(button(m.area, () => openFeed({ area: m.area })));
      if (m.question && m.kind !== "channel") item.append(small("Запрошен ответ"));
      item.append(links);
      for (const w of data.waits.filter((w) => w.ref === m.ref && w.reminded_at))
        item.append(small("Напомнил " + w.reminded_by + " · " + when(w.reminded_at)));
      out.append(item);
    }
    const pager = box("crew-bar");
    if (offset)
      pager.append(
        button("Новее", () => {
          offset -= 50;
          refreshCoord();
        }),
      );
    if (data.messages.length > 50)
      pager.append(
        button("Ранее", () => {
          offset += 50;
          refreshCoord();
        }),
      );
    if (pager.childElementCount) out.append(pager);
  }
  if (section === "waits") {
    out.append(
      small(
        "Вопросы без связанного ответа. За решение по-прежнему отвечает инициатор, пока передачу не приняли.",
      ),
    );
    if (!data.waits.length) out.append(small("Нет вопросов без связанного ответа."));
    for (const w of data.waits) {
      const to =
        w.kind === "group" && !w.destination
          ? w.recipient + " · общий адрес"
          : address(w.recipient, w.destination);
      const item = card(
        small(when(w.sent) + " · " + (w.area || "Вопрос")),
        make("h3", w.sender + (w.chat ? "/" + w.chat : "") + " → " + to),
        small(
          w.acknowledged_at
            ? "Чтение подтверждено " + when(w.acknowledged_at)
            : "Чтение неизвестно",
        ),
        button("Открыть вопрос", () => jump(w.ref)),
      );
      if (w.reminded_at)
        item.append(small("Напомнил " + w.reminded_by + " · " + when(w.reminded_at)));
      else if (data.remind)
        item.append(
          button(
            "Напомнить",
            () => {
              if (confirm("Показать напоминание при следующем whoami для " + to + "?"))
                act({
                  action: "remind",
                  message: w.ref,
                  recipient: w.recipient,
                  chat: w.destination,
                });
            },
            "primary",
          ),
        );
      out.append(item);
    }
  }
  if (section === "areas") {
    out.append(
      small(
        "По каждой области показано открытое предложение передачи или последнее уведомление чата. Это не блокировка.",
      ),
    );
    if (!data.areas.length) out.append(small("Пока нет уведомлений с metadata.area."));
    let group;
    for (const a of data.areas) {
      if (group !== a.area) {
        group = a.area;
        out.append(button(group, () => openFeed({ area: a.area })));
      }
      out.append(
        card(
          make("h3", a.sender + (a.chat ? "/" + a.chat : " · общий адрес")),
          small(when(a.sent)),
          ...(a.offer ? [responsibility(a)] : []),
          make("p", a.summary, "crew-body"),
          button("К сообщению", () => jump(a.ref)),
        ),
      );
    }
  }
  if (!out.childElementCount) out.append(small("Пока нет записей по выбранным условиям."));
}
for (const b of $("crewTabs").children) b.onclick = () => selectPage(b.dataset.page);
$("filters").onsubmit = (e) => {
  e.preventDefault();
  offset = 0;
  refreshCoord();
};
$("clearFeed").onclick = () => openFeed({});
$("refreshCoord").onclick = refreshCoord;
$("due").onclick = () => selectPage("waits");
setInterval(() => {
  if (
    model?.observe &&
    !document.hidden &&
    section !== "people" &&
    document.activeElement?.tagName !== "INPUT"
  )
    refreshCoord();
}, 30000);
