"use strict";
const RIGHTS = [["vedere", "Vedere"], ["connettersi", "Connettersi"], ["password", "Leggere la password"], ["modificare", "Creare e modificare"], ["eliminare", "Eliminare e spostare"]];
const $ = s => document.querySelector(s);
let token = sessionStorage.getItem("token") || "", me = null, state = null, chosen = "", what = "";

function el(tag, props = {}, ...children) {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(props)) k.includes("-") ? e.setAttribute(k, v) : e[k] = v;
  e.append(...children);
  return e;
}
function say(text, bad = false) {
  $("#message").textContent = text;
  $("#message").className = bad ? "bad" : "";
}
async function call(path, body) {
  const r = await fetch(path, { method: body ? "POST" : "GET", headers: { Authorization: "Bearer " + token }, body: body && JSON.stringify(body) });
  const j = await r.json();
  if (!r.ok) {
    if (r.status === 401 && path !== "/api/login") leave();
    throw new Error(j.error);
  }
  return j;
}
const attempt = f => async e => {
  e?.preventDefault?.();
  try { say(""); await f(e); } catch (x) { say(x.message, true); }
};
async function admin(op, done) {
  await call("/api/admin/do", op);
  state = await call("/api/admin/state");
  say(done);
}
function show(...nodes) { $("main").replaceChildren(...nodes); }
function field(label, input) { return el("label", {}, label, input); }
function check(label, checked) {
  const box = el("input", { type: "checkbox", checked });
  return [box, el("label", { className: "line" }, box, label)];
}

function leave() {
  token = ""; me = state = null;
  sessionStorage.clear();
  $("header").hidden = true;
  loginPage();
}

function loginPage() {
  const name = el("input", { autocomplete: "username", required: true }), pass = el("input", { type: "password", autocomplete: "current-password", required: true });
  show(el("h2", {}, "imsRemoteBook"), el("form", { className: "box", onsubmit: attempt(async () => {
    me = await call("/api/login", { user: name.value, password: pass.value });
    token = me.token;
    sessionStorage.setItem("token", token);
    sessionStorage.setItem("me", JSON.stringify({ user: me.user, admin: me.admin, must_change: me.must_change }));
    await enter();
  }) }, field("Utente", name), field("Password", pass), el("button", { className: "main" }, "Entra")));
  name.focus();
}

function passwordPage() {
  const [old, a, b] = ["current-password", "new-password", "new-password"].map(autocomplete => el("input", { type: "password", autocomplete, required: true }));
  show(el("h2", {}, "Cambia la tua password"), el("p", { className: "hint" }, me.must_change ? "La password che hai usato l'ha scelta un altro: scegline una tua per continuare." : "Almeno 10 caratteri."),
    el("form", { className: "box", onsubmit: attempt(async () => {
      if (a.value !== b.value) throw new Error("Le due password nuove sono diverse");
      await call("/api/password", { old: old.value, new: a.value });
      me.must_change = false;
      sessionStorage.setItem("me", JSON.stringify(me));
      await enter();
      say("Password cambiata");
    }) }, field("Password attuale", old), field("Password nuova", a), field("Ripeti la password nuova", b), el("button", { className: "main" }, "Cambia")));
}

function usersPage() {
  const form = u => {
    const name = el("input", { value: u.name, required: true, autocomplete: "off" }), pass = el("input", { type: "text", autocomplete: "off", placeholder: u.id ? "lascia vuoto per non cambiarla" : "almeno 10 caratteri" });
    const [adm, admLine] = check("Amministratore: può fare tutto e gestire gli utenti", u.admin), [off, offLine] = check("Disattivato: non può entrare", u.disabled);
    const groups = state.groups.map(g => [g.id, ...check(g.name, u.groups.includes(g.id))]);
    show(el("h2", {}, u.id ? "Utente " + u.name : "Nuovo utente"), el("form", { className: "box", onsubmit: attempt(async () => {
      await admin({ op: "save_user", id: u.id, name: name.value, admin: adm.checked, disabled: off.checked, groups: groups.filter(g => g[1].checked).map(g => g[0]), password: pass.value }, "Utente salvato");
      usersPage();
    }) }, field("Nome", name), field("Password iniziale (la cambierà al primo accesso)", pass), admLine, offLine,
      ...(groups.length ? [el("strong", {}, "Gruppi"), ...groups.map(g => g[2])] : []),
      el("div", { className: "row" }, el("button", { className: "main" }, "Salva"), el("button", { type: "button", onclick: usersPage }, "Annulla"))));
    name.focus();
  };
  const groupName = el("input", { placeholder: "Nome del gruppo", required: true, "aria-label": "Nome del gruppo" });
  const named = id => state.groups.find(g => g.id === id)?.name;
  show(el("h2", {}, "Utenti"),
    el("div", { className: "wide" }, el("table", {}, el("tr", {}, ...["Nome", "Gruppi", "", ""].map(t => el("th", {}, t))), ...state.users.map(u => el("tr", {},
      el("td", {}, u.name), el("td", {}, u.groups.map(named).join(", ")), el("td", {}, [u.admin && "amministratore", u.disabled && "disattivato"].filter(Boolean).join(", ")),
      el("td", { className: "row" }, el("button", { onclick: () => form(u) }, "Modifica"), el("button", { onclick: attempt(async () => {
        if (confirm(`Eliminare l'utente "${u.name}"?`)) { await admin({ op: "delete_user", id: u.id }, "Utente eliminato"); usersPage(); }
      }) }, "Elimina")))))),
    el("p", {}, el("button", { className: "main", onclick: () => form({ id: "", name: "", admin: false, disabled: false, groups: [] }) }, "Nuovo utente")),
    el("h2", {}, "Gruppi"),
    el("p", { className: "hint" }, "Servono a dare gli stessi permessi a più persone."),
    el("div", { className: "wide" }, el("table", {}, ...state.groups.map(g => el("tr", {}, el("td", {}, g.name), el("td", { className: "row" },
      el("button", { onclick: attempt(async () => {
        const name = prompt("Nome del gruppo", g.name);
        if (name) { await admin({ op: "save_group", id: g.id, name }, "Gruppo rinominato"); usersPage(); }
      }) }, "Rinomina"), el("button", { onclick: attempt(async () => {
        if (confirm(`Eliminare il gruppo "${g.name}" e i suoi permessi?`)) { await admin({ op: "delete_group", id: g.id }, "Gruppo eliminato"); usersPage(); }
      }) }, "Elimina")))))),
    el("form", { className: "row", onsubmit: attempt(async () => { await admin({ op: "save_group", id: "", name: groupName.value }, "Gruppo creato"); usersPage(); }) }, groupName, el("button", {}, "Aggiungi gruppo")));
}

function rightsPage() {
  const all = [...state.groups.map(g => [g.id, "Gruppo: " + g.name]), ...state.users.filter(u => !u.admin).map(u => [u.id, "Utente: " + u.name])];
  if (!all.length) return show(el("h2", {}, "Permessi"), el("p", { className: "hint" }, "Crea prima un gruppo o un utente che non sia amministratore: gli amministratori possono già fare tutto."));
  if (!all.some(a => a[0] === chosen)) chosen = all[0][0];
  const pick = el("select", { "aria-label": "Di chi", onchange: () => { chosen = pick.value; say(""); rightsPage(); } }, ...all.map(([value, text]) => el("option", { value, selected: value === chosen }, text)));
  // Ogni plugin del server ha i suoi permessi e le sue cartelle; senza plugin c'è una scelta sola.
  const plugin = state.plugins.find(p => p.name === what);
  what = plugin?.name || "";
  const { rights, grants, folders } = plugin || { rights: RIGHTS, grants: state.grants, folders: state.folders };
  const subject = el("select", { "aria-label": "Su che cosa", onchange: () => { what = subject.value; say(""); rightsPage(); } }, el("option", { value: "" }, "Connessioni"), ...state.plugins.map(p => el("option", { value: p.name, selected: p.name === what }, p.title)));
  const own = f => grants.find(g => g.who === chosen && g.folder === f)?.can;
  const table = el("table", {}, el("tr", {}, el("th", {}, "Cartella"), ...rights.map(r => el("th", {}, r[1])), el("th", {}, "")));
  const row = (id, name, depth, above) => {
    const mine = own(id), can = mine || above;
    const save = (list, text) => attempt(async () => {
      try { await admin({ op: "grant", plugin: what, who: chosen, folder: id, can: list }, text); } finally { rightsPage(); }
    })();
    const first = el("td", {}, name);
    first.style.paddingLeft = 10 + depth * 22 + "px";
    table.append(el("tr", { className: mine ? "" : "inherited" }, first, ...rights.map(([key, label]) => el("td", { className: "on" },
      el("input", { type: "checkbox", checked: can.includes(key), "aria-label": `${label}: ${name}`, onchange: e => {
        // Senza vedere non si può fare altro, e chi può fare altro vede.
        const on = e.target.checked;
        save(key === "vedere" && !on ? [] : on ? [...can, key] : can.filter(c => c !== key), "Permessi salvati");
      } }))),
      el("td", {}, mine ? el("button", { onclick: () => save(null, "Vale di nuovo la scelta più in alto") }, depth ? "Come sopra" : "Azzera") : "")));
    for (const f of folders.filter(f => f.parent === id)) row(f.id, f.name, depth + 1, can);
  };
  if (plugin) folders.filter(f => !f.parent).forEach(f => row(f.id, f.name, 0, []));
  else row("", "Tutte le connessioni", 0, []);
  show(el("h2", {}, "Permessi"), el("p", { className: "hint" }, "Ogni cartella segue quella che la contiene (in grigio) finché non cambi qualcosa. I permessi di più gruppi si sommano; se ne dai a un utente, per lui valgono quelli al posto dei gruppi."),
    el("p", { className: "row" }, pick, ...(state.plugins.length ? [subject] : [])), el("div", { className: "wide" }, table),
    el("p", { className: "hint" }, plugin ? "I comandi riservati agli amministratori non compaiono qui: non si possono dare ad altri."
      : "Per collegarsi in RDP o SSH la password arriva comunque sul PC: togliere \"Leggere la password\" la nasconde nel programma, ma un esperto potrebbe recuperarla."));
}

async function logPage() {
  const lines = await call("/api/admin/log");
  show(el("h2", {}, "Registro"), el("p", { className: "hint" }, "Le ultime 500 operazioni, dalla più recente."),
    el("div", { className: "wide" }, el("table", {}, el("tr", {}, ...["Quando", "Chi", "Da", "Che cosa"].map(t => el("th", {}, t))),
      ...lines.map(l => el("tr", {}, el("td", {}, new Date(l.quando * 1000).toLocaleString("it")), el("td", {}, l.chi), el("td", {}, l.da), el("td", {}, l.cosa))))));
}

async function enter() {
  $("header").hidden = false;
  $("#me").textContent = me.user;
  $("nav").replaceChildren();
  if (me.must_change) return passwordPage();
  const pages = [["Password", passwordPage]];
  if (me.admin) {
    state = await call("/api/admin/state");
    pages.unshift(["Utenti e gruppi", usersPage], ["Permessi", rightsPage], ["Registro", logPage]);
  }
  const open = (button, page) => attempt(async () => {
    $("nav").querySelectorAll("button").forEach(b => b.removeAttribute("aria-current"));
    button.setAttribute("aria-current", "page");
    if (me.admin) state = await call("/api/admin/state");
    await page();
  })();
  for (const [text, page] of pages) {
    const b = el("button", {}, text);
    b.onclick = () => open(b, page);
    $("nav").append(b);
  }
  $("nav").firstChild.click();
}

$("#logout").onclick = attempt(async () => { try { await call("/api/logout", {}); } finally { leave(); } });
if (token && sessionStorage.getItem("me")) {
  me = JSON.parse(sessionStorage.getItem("me"));
  attempt(enter)();
} else loginPage();
