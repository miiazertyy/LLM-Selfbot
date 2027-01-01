// How the made-up Reddit looks (reddit_there.py): drawn anew out of its state whenever that changes, in shadow roots where the real
// one has them. What somebody is writing stays where it is.
let state = first;
const path = () => location.pathname;
const el = (name, with_ = {}, ...inside) => {
  const e = document.createElement(name);
  for (const [k, v] of Object.entries(with_)) {
    if (k === "on") for (const [what, f] of Object.entries(v)) e.addEventListener(what, f);
    else if (v === true) e.setAttribute(k, "");
    else if (v !== false && v != null) e.setAttribute(k, v);
  }
  e.append(...inside.flat().filter((x) => x != null));
  return e;
};
const shaded = (name, with_, ...inside) => { const e = el(name, with_); e.attachShadow({ mode: "open" }).append(...inside.flat().filter((x) => x != null)); return e; };
const at = (t) => el("time", { datetime: t }, new Date(t).toTimeString().slice(0, 5));

const toast = (words) => { const t = el("faceplate-toast", { style: "position:fixed;bottom:0;left:0;display:block" }, words); document.body.append(t); setTimeout(() => t.remove(), 4000); };
async function does(what, with_) {
  const r = await (await fetch("/there/do", { method: "POST", body: JSON.stringify({ do: what, ...with_ }) })).json();
  if (r.says) toast(r.says);
  return r;
}

// Somewhere to write, whose button wakes up when there is something to send. `sends` says whether it went.
function writes(name, button, sends, more = []) {
  const box = el("div", { contenteditable: "true", role: "textbox", style: "min-height:20px;width:300px;border:1px solid" });
  const go = async () => { if (button.disabled) return; button.disabled = true; if (await sends(box.innerText.trim())) box.innerText = ""; wakes(); };
  const wakes = () => { button.disabled = !box.innerText.trim() && !more.some((m) => m.files?.length); };
  box.addEventListener("input", () => setTimeout(wakes, 30));
  for (const m of more) m.addEventListener("change", wakes);
  button.addEventListener("click", go);
  wakes();
  return { box, go };
}

// ── Chat ──

function row(id, r) {
  const last = r.messages.at(-1);
  return shaded("rs-rooms-nav-room", { style: "display:block;padding:8px" },
    el("a", { href: `/chat/room/${id}`, style: "display:block", on: { click: (e) => { e.preventDefault(); history.pushState({}, "", `/chat/room/${id}`); chat(); } } },
      el("img", { src: `https://styles.redditmedia.com/${r.people[0]}.png`, width: 24, height: 24 }), "\n", el("span", {}, r.name), "\n", el("div", {}, last ? last.text || "sent a picture" : "")),
    r.people.map((p) => el("a", { href: `/user/${p}/`, style: "font-size:8px" }, "\n")), r.unread ? el("rs-notifications-badge", {}, "1") : null);
}
function said(m) {
  const reacts = el("button", { "aria-label": "React", style: "display:none", on: { click: () => menu.hidden = false } }, "+");
  const menu = el("div", { hidden: true }, ["👍", "❤️", "😂"].map((x) => el("button", { role: "option", on: { click: () => { menu.hidden = true; does("react", { id: m.id, emoji: x }); } } }, x)));
  const mine = m.by === state.me;
  const e = shaded("rs-timeline-event", { "data-event-id": m.id, sender: `@${m.by}:reddit.com`, style: `display:block;width:260px;${mine ? "margin-left:400px" : ""}` },
    el("span", {}, m.by), " ", el("span", {}, m.text), m.image ? el("img", { src: m.image, width: 60, height: 60 }) : null, m.link ? el("a", { href: m.link }, m.link) : null, " ", at(m.at), reacts, menu);
  e.addEventListener("mouseenter", () => { reacts.style.display = "inline"; });
  return e;
}

let room = null, parts = null;
function chat() {
  const [, , where, id] = path().split("/");
  const invites = where === "invites";
  const open = where === "room" ? decodeURIComponent(id) : where === "user" ? `new:${id}` : "";
  if (parts && parts.odd !== state.odd) { document.querySelector("rs-app").remove(); parts = null; room = null; }
  if (!parts) {
    parts = { list: el(state.odd === "chats" ? "somewhere-else" : "rs-rooms-nav", { style: "display:block;width:240px" }), pane: el("div"), odd: state.odd };
    parts.list.attachShadow({ mode: "open" });
    document.body.append(shaded("rs-app", {}, el("div", { style: "display:flex" }, parts.list, parts.pane)));
  }
  parts.list.shadowRoot.replaceChildren(...Object.entries(state.rooms).filter(([, r]) => r.invite === invites).sort(([, a], [, b]) => (b.messages.at(-1)?.at || "").localeCompare(a.messages.at(-1)?.at || "")).map(([k, r]) => row(k, r)));
  if (room !== open) {
    room = open;
    parts.pane.replaceChildren();
    if (open) { does("open", { room: open }); setTimeout(() => { if (room === open) opens(open); }, 80); }
  }
  if (parts.line && state.rooms[open]) parts.line.shadowRoot.replaceChildren(...state.rooms[open].messages.map(said));
}
function opens(open) {
  const r = state.rooms[open];
  if (r?.invite) {
    const says = (yes) => async () => { await does("invite", { room: open, yes }); location.href = "/chat/"; };
    return parts.pane.replaceChildren(el("button", { on: { click: says(true) } }, "Accept"), el("button", { on: { click: says(false) } }, "Ignore"));
  }
  parts.line = shaded("rs-timeline", { style: "display:block;width:680px" }, (r?.messages || []).map(said));
  const file = el("input", { type: "file", accept: "image/*" }), send = el("button", { "aria-label": "Send message" }, "send");
  const { box, go } = writes("rs", send, async (text) => {
    const got = await does("send", { room: open, text, file: file.files[0]?.name });
    if (got.says) return false;
    file.value = "";
    if (got.room !== open) { history.pushState({}, "", `/chat/room/${got.room}`); setTimeout(chat, 50); }
    return true;
  }, [file]);
  box.addEventListener("keydown", (e) => { if (e.key === "Enter" && !e.shiftKey) { e.preventDefault(); go(); } });
  parts.pane.replaceChildren(parts.line, shaded("rs-message-composer", {}, box, file, send));
}

// ── Everything else ──

const post = (p) => {
  const e = el("shreddit-post", { id: `t3_${p.id}`, author: p.author, "post-title": p.title, permalink: `/r/${p.sub}/comments/${p.id}/made_up/`, "subreddit-prefixed-name": `r/${p.sub}`, score: p.score ?? 20, "comment-count": state.comments.filter((c) => c.post === p.id).length, "created-timestamp": p.at, locked: p.locked ? "true" : null, promoted: p.promoted ? "true" : null, style: "display:block" },
    el("a", { slot: "title", href: `/r/${p.sub}/comments/${p.id}/made_up/` }, p.title), el("div", { slot: "text-body" }, p.text || ""));
  const press = (what) => () => does(what, { id: p.id });
  e.attachShadow({ mode: "open" }).append(el("slot", { name: "title" }), el("slot", { name: "text-body" }), el("button", { upvote: true, on: { click: press("upvote") } }, "up"), el("button", { "aria-label": "Save", on: { click: press("save") } }, "Save"));
  return e;
};
const field = (under, post_) => {
  const send = el("button", { slot: "submit-button", type: "button" }, "Comment");
  const { box } = writes("c", send, async (text) => { const got = await does("comment", { post: post_, under, text }); return !got.says; });
  return el("shreddit-composer", { style: "display:block" }, box, send);
};
const comment = (c) => {
  const e = el("shreddit-comment", { thingid: `t1_${c.id}`, author: c.author, depth: c.under ? 1 : 0, score: 3, permalink: `/r/x/comments/${c.post}/made_up/${c.id}/`, "created-timestamp": c.at, style: "display:block;margin-left:10px" }, el("div", { slot: "comment" }, c.text));
  const reply = el("button", { slot: "reply-button", on: { click: () => { if (!e.querySelector("shreddit-composer")) e.append(field(c.id, c.post)); } } }, "Reply");
  e.append(reply);
  return e;
};

function login() {
  const name = el("input", { name: "username" }), pass = el("input", { name: "password", type: "password" }), digits = el("input", { name: "otp" }), wrong = el("div");
  const go = async (e) => {
    e.preventDefault();
    const got = await (await fetch("/there/do", { method: "POST", body: JSON.stringify({ do: "login", name: name.value, password: pass.value, digits: digits.isConnected ? digits.value : "" }) })).json();
    if (got.in) location.href = "/";
    else if (got.digits) form.prepend(digits);
    else wrong.replaceChildren(el("div", { role: "alert" }, got.error));
  };
  const form = el("form", { on: { submit: go } }, name, pass, el("button", { type: "submit" }, "Log In"), wrong);
  return [form];
}

function submit(to) {
  const title = el("textarea", { name: "title" }), body = el("div", { contenteditable: "true", role: "textbox", style: "min-height:40px;width:300px;border:1px solid" }), file = el("input", { type: "file" });
  const go = el("button", { id: "submit-post-button", disabled: true, on: { click: async () => { const got = await does("post", { to, title: title.value, text: body.innerText.trim(), file: file.files[0]?.name }); if (got.at) location.href = got.at; } } }, "Post");
  title.addEventListener("input", () => setTimeout(() => { go.disabled = !title.value.trim(); }, 50));
  return [title, body, file, go];
}

function page() {
  const p = path(), part = p.split("/").filter(Boolean);
  const takes = (word, done, who, what) => { const on = state.follows.includes(who); return el("button", { "aria-label": on ? done : word, on: { click: () => does(what, { who }) } }, on ? done : word); };
  if (part[0] === "login") return login();
  if (part[0] === "notifications") return state.inbox.map((n) => el("shreddit-notification", { id: `t1_${n.id}`, type: n.kind || "comment_reply", author: n.by, unread: true, "created-timestamp": n.at, style: "display:block" }, el("a", { href: `/r/${n.sub || "soup"}/comments/${n.post}/made_up/${n.id}/` }, n.text)));
  if (part.includes("submit")) return submit(part[0] === "r" ? part[1] : "");
  if (part[2] === "comments") return [...state.posts.filter((x) => x.id === part[3]).map(post), state.me ? field("", part[3]) : null, ...state.comments.filter((c) => c.post === part[3]).map(comment)];
  if (part[0] === "r") return [takes("Join", "Joined", part[1], "join"), ...state.posts.filter((x) => x.sub === part[1]).map(post)];
  if (part[0] === "user" && part[2]) return state.posts.filter((x) => x.author === part[1]).map(post);
  if (part[0] === "user") return [el("img", { alt: `u/${part[1]} avatar`, src: `https://styles.redditmedia.com/${part[1]}.png`, width: 64, height: 64 }), el("span", { "data-testid": "karma" }, "1,234"), el("time", { "data-testid": "cake-day", datetime: "2021-01-15T00:00:00Z" }, "Jan 15, 2021"), part[1] === state.me ? null : takes("Follow", "Following", part[1], "follow")];
  return state.posts.map(post);
}

let drawn = "";
function draws() {
  document.querySelector("#px-captcha")?.remove();
  if (state.captcha) document.body.append(el("div", { id: "px-captcha", style: "position:fixed;top:100px;left:100px;width:320px;height:200px;background:#eee" }, "Press and hold"));
  if (path().startsWith("/chat")) return chat();
  // A form, and what somebody writes, is left alone.
  const now = JSON.stringify([state.posts, state.comments, state.inbox, state.follows, state.odd]);
  if (drawn && (drawn === now || /login|submit/.test(path()) || [...document.querySelectorAll("[contenteditable]")].some((b) => b.innerText.trim()))) return;
  drawn = now;
  document.querySelector("shreddit-app")?.remove();
  document.body.append(el("shreddit-app", { "user-logged-in": state.me ? "true" : "false" }, state.me ? el("button", { id: "expand-user-drawer-button" }, "me") : el("a", { href: "/login/" }, "Log In"), el("shreddit-feed", { style: "display:block" }, page())));
}

draws();
addEventListener("popstate", draws);
(async () => {
  for (;;) {
    try { state = await (await fetch(`/there/wait?n=${state.version}`)).json(); draws(); } catch { await new Promise((r) => setTimeout(r, 300)); }
  }
})();
