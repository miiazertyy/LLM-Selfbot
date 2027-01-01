// How the made-up Instagram looks (insta_there.py). Its marks are the real one's, and so is what gets in the way there: rows of chats
// that say neither whose they are nor where they lead, a question about notifications over the page, buttons with the same words on
// people it suggests, a Like beside each comment, and posts that somebody pinned above the newest.
const icon = (label, n = 24) => { const s = document.createElementNS("http://www.w3.org/2000/svg", "svg"); s.setAttribute("aria-label", label); s.setAttribute("width", n); s.setAttribute("height", n); s.style.pointerEvents = "none"; return s; };
const button = (press, with_ = {}, ...inside) => el("div", { role: "button", tabindex: 0, style: "display:inline-block;padding:4px;min-width:14px;min-height:14px", on: { click: (e) => { e.stopPropagation(); press(e); } }, ...with_ }, ...inside);
const dir = (words, name = "span", with_ = {}) => el(name, { dir: "auto", ...with_ }, words);
const tells = (words) => { document.querySelector("#says")?.remove(); const t = el("div", { id: "says", role: "alert", style: "position:fixed;bottom:0;left:0" }, words); document.body.append(t); setTimeout(() => t.remove(), 4000); };
const CDN = "https://scontent-cdg4-1.cdninstagram.com/v";
const face = (who, n = 44) => el("img", { src: `${CDN}/${who}.jpg`, width: n, height: n });
const goes = (to) => { history.pushState({}, "", to); draws(); };
const over = (...inside) => { const d = el("div", { role: "dialog", style: "position:fixed;top:40px;left:360px;width:420px;background:#eee;padding:10px;z-index:9" }, ...inside); document.body.append(d); return d; };
const shuts = (d) => button(() => d.remove(), { "aria-label": "Close" }, icon("Close"));
const called = (who) => state.names[who] || who;

// ── Messages ──

function row(id, r) {
  const last = r.messages.at(-1);
  // Nothing says whose it is, and nothing where it leads.
  return button(() => goes(`/direct/t/${id}/`), { style: "display:flex;gap:8px;width:330px;height:64px;padding:4px;box-sizing:border-box" }, r.people.slice(0, 2).map((p) => face(p, r.people.length > 1 ? 30 : 44)),
    el("div", {}, dir(r.people.length > 1 ? r.name : called(r.people[0]), "div", { style: `font-weight:${r.unread ? 700 : 400}` }), dir(state.calling.includes(r.people[0]) ? "Incoming video call" : last ? last.text || "sent an attachment" : "", "div", { style: "overflow:hidden;white-space:nowrap;width:200px" }), el("span", {}, "2h")), r.unread ? el("div", {}, "Unread") : null);
}

let quote = "";
function said(m, r) {
  // The real one marks each bubble and no row; older builds marked the rows, and the whole pane as one article.
  const mine = m.by === state.me, rows = state.odd === "rows", e = el("div", { role: rows ? "row" : null, style: `display:flex;gap:4px;align-items:center;width:600px;min-height:26px;padding:4px 0;${mine ? "justify-content:flex-end" : ""}` });
  const tools = el("span", { style: "visibility:hidden" }, button(() => picks(m), { "aria-label": `React to message from ${m.by}` }, icon("React", 14)), button(() => { quote = m.text; draws(); }, { "aria-label": `Reply to message from ${m.by}` }, icon("Reply", 14)), button(() => menu(m), { "aria-label": `See more options for message from ${m.by}` }, icon("More", 14)));
  const more = m.link ? el("a", { href: m.link, style: "display:block" }, el("img", { src: `${CDN}/cover.jpg`, width: 120, height: 120 }), m.title || "") : null;
  e.append(...[!mine && r.people.length > 1 ? el("a", { href: `/${m.by}/` }, face(m.by, 18)) : null, el("div", { role: rows ? null : "article" }, m.quote ? el("div", { role: "blockquote" }, m.quote) : null, m.image ? el("img", { src: m.image, width: 120, height: 120 }) : null, m.voice ? el("div", { "aria-label": "Voice message" }, el("audio", { src: m.voice, preload: "none" }), "0:03") : null,
    m.clip ? el("video", { src: m.clip, width: 120, height: 120, preload: "none" }) : null, more, m.text ? dir(m.text, "div", { style: "white-space:pre-wrap" }) : null, m.reactions?.length ? button(() => {}, { "aria-label": `${m.reactions.join("")} reaction, see who reacted to this` }, m.reactions.join("")) : null), tools].filter(Boolean));
  e.addEventListener("mouseenter", () => { tools.style.visibility = ""; });
  e.addEventListener("mouseleave", () => { tools.style.visibility = "hidden"; });
  return e;
}
function menu(m) {
  const d = el("div", { role: "menu", style: "position:fixed;top:80px;left:500px;background:#eee;z-index:9" }, m.by === state.me ? button(() => { d.remove(); const sure = over("Unsend message?", button(() => { sure.remove(); does("unsend", { id: m.id }); }, {}, "Unsend"), button(() => sure.remove(), {}, "Cancel")); }, {}, "Unsend") : null, button(() => d.remove(), {}, "Copy"));
  addEventListener("keydown", (e) => { if (e.key === "Escape") d.remove(); }, { once: true });
  document.body.append(d);
}
function picks(m) {
  const all = { "❤️": "red heart", "😂": "tears of joy", "😮": "wow", "😢": "sad", "😡": "angry", "👍": "thumbs up", "🍜": "steaming bowl" };
  const list = el("div"), find = el("input", { type: "text", placeholder: "Search emoji" });
  const shows = () => list.replaceChildren(...Object.entries(all).filter(([x, name], i) => (find.value ? x === find.value || name.includes(find.value) : i < 6)).map(([x, name]) => button(() => { d.remove(); does("react", { id: m.id, emoji: x }); }, { "aria-label": name }, x)));
  const d = over(find, list);
  find.addEventListener("input", shows);
  shows();
}

// Only so many of what was said are on the page: further ones come when somebody scrolls up to them.
const MOST = 14;
let room = null, parts = null, from = 0;
function messages() {
  const open = (path().match(/^\/direct\/t\/(\d+)/) || [])[1] || (path().match(/^\/direct\/new\/([^/]+)/) || [])[1] || "", asks = path().startsWith("/direct/requests") || !!state.rooms[open]?.invite;
  if (parts && (parts.odd !== state.odd || parts.asks !== asks)) { parts.all.remove(); parts = null; room = null; }
  if (!parts) {
    parts = { list: el("div", { "aria-label": state.odd === "chats" ? null : "Thread list", style: "width:340px" }), pane: el("div", { style: "width:640px" }), odd: state.odd, asks };
    parts.all = el("main", { style: "display:flex;width:1000px" }, el("div", {}, asks ? null : button(() => note(), {}, state.note || "Your note"), parts.list), parts.pane);
    document.body.append(parts.all);
  }
  const rows = Object.entries(state.rooms).filter(([, r]) => !!r.invite === asks).sort(([, a], [, b]) => (b.messages.at(-1)?.at || "").localeCompare(a.messages.at(-1)?.at || ""));
  parts.list.replaceChildren(...(state.odd === "chats" ? [] : rows.map(([k, r]) => row(k, r))));
  if (room !== open) {
    room = open;
    quote = "";
    parts.line = null;
    parts.pane.replaceChildren();
    if (open) { does("open", { room: open }); setTimeout(() => { if (room === open) opens(open); }, 80); }
  }
  lines();
}
function lines(scrolled = false) {
  const r = state.rooms[room], pane = parts?.line;
  if (!pane || !r) return;
  const low = pane.scrollTop + pane.clientHeight >= pane.scrollHeight - 30;
  if (!scrolled && low) from = Math.max(0, r.messages.length - MOST);
  let day = "";
  pane.replaceChildren(...r.messages.slice(from).flatMap((m) => {
    const t = new Date(m.at), now = `${t.toDateString() === new Date().toDateString() ? "Today" : t.toLocaleDateString("en-US", { month: "short", day: "numeric", year: "numeric" })} ${t.toLocaleTimeString("en-US", { hour: "numeric", minute: "2-digit" })}`;
    const label = now === day ? [] : [el("div", { role: state.odd === "rows" ? "row" : null, style: "width:600px;text-align:center" }, el("span", {}, now))];
    day = now;
    return [...label, said(m, r)];
  }));
  if (!scrolled && low) pane.scrollTop = pane.scrollHeight;
  parts.quote?.replaceChildren(...(quote ? [el("div", {}, "Replying to them", dir(quote)), button(() => { quote = ""; draws(); }, { "aria-label": "Cancel" }, icon("Cancel", 14))] : []));
}
function opens(open) {
  const r = state.rooms[open], who = r ? r.people : [open];
  parts.line = el("div", { style: "height:300px;overflow-y:auto;width:620px" });
  parts.quote = el("div");
  from = Math.max(0, (r?.messages.length || 0) - MOST);
  parts.line.addEventListener("scroll", () => { if (parts.line.scrollTop < 20 && from > 0) { from = Math.max(0, from - 8); setTimeout(() => { lines(true); parts.line.scrollTop = 150; }, 60); } });
  const head = el("div", { style: "height:40px" }, who.length > 1 ? dir(r.name, "h2") : el("a", { href: `/${who[0]}/` }, face(who[0], 20), dir(called(who[0]))));
  if (r?.invite) {
    const answers = (yes) => async () => { await does("request", { room: open, yes }); location.href = "/direct/inbox/"; };
    parts.pane.replaceChildren(head, el("div", { role: state.odd === "rows" ? "article" : null }, parts.line), el("div", { contenteditable: "true", role: "textbox", "aria-label": "Message", style: "display:none" }), button(answers(true), {}, "Accept"), button(() => { over("Delete this chat?", button(answers(false), {}, "Delete")); }, {}, "Delete"));
    return lines();
  }
  const file = el("input", { type: "file", multiple: true, accept: state.odd === "silent" ? ".png,.jpg,.jpeg" : "audio/*,.mp4,.mov,.png,.jpg,.jpeg" });
  const send = button(() => {}, {}, el("div", {}, icon("Send")));
  const { box, go } = writes(send, async (text) => {
    const got = await does("send", { room: open, text, file: file.files[0]?.name, quote });
    if (got.says) return false;
    file.value = ""; quote = "";
    if (got.room !== open) goes(`/direct/t/${got.room}/`);
    return true;
  }, { files: [file], "data-lexical-editor": "true" });
  box.addEventListener("keydown", (e) => { if (e.key === "Enter" && !e.shiftKey) { e.preventDefault(); go(); } });
  parts.pane.replaceChildren(head, el("div", { role: state.odd === "rows" ? "article" : null }, parts.line, parts.quote, el("div", {}, file, box, send)));
  lines();
  if (parts.line) parts.line.scrollTop = parts.line.scrollHeight;
}
function note() {
  const box = el("textarea", { placeholder: "Share a thought..." }), d = over(shuts(el("i")), box, button(async () => { if (!(await does("note", { text: box.value })).says) d.remove(); }, {}, "Share"));
}

// ── People and posts ──

const toggles = (list, id) => state[list].includes(id);
const takes = (who) => el("button", { type: "button", on: { click: () => (who === "shut_one" ? tells("Try again later. We limit how often you can do certain things.") : does("follow", { id: who })) } }, toggles("follows", who) ? "Following" : "Follow");
const person = (who, b = takes(who)) => el("div", { style: "display:flex;gap:6px;padding:4px" }, el("a", { href: `/${who}/` }, face(who, 20)), el("a", { href: `/${who}/` }, dir(who)), b);
const suggested = () => el("div", {}, el("h4", {}, "Suggested for you"), ["suggested_1", "suggested_2"].map((w) => person(w)));
const heart = (on, press, n) => button(press, {}, icon(on ? "Unlike" : "Like", n));

function profile(who) {
  if (state.gone.includes(who)) return [el("h2", {}, "Sorry, this page isn't available.")];
  const room = Object.entries(state.rooms).find(([, r]) => r.people.length === 1 && r.people[0] === who)?.[0];
  const all = state.posts.filter((p) => p.author === who).sort((a, b) => !!b.pinned - !!a.pinned);
  return [el("header", {}, face(who, 77), el("h2", {}, who), dir(called(who)), who === state.me ? null : takes(who), who === state.me || who === "shut_one" ? null : button(() => goes(room ? `/direct/t/${room}/` : `/direct/new/${who}/`), {}, "Message")), suggested(),
    el("div", {}, all.map((p) => el("a", { href: `/${who}/${p.reel ? "reel" : "p"}/${p.id}/`, style: "display:inline-block" }, p.pinned ? icon("Pinned post icon", 12) : null, el("img", { src: `${CDN}/${p.id}.jpg`, alt: p.text, width: 100, height: 100 }))))];
}

function one(p) {
  const box = el("textarea", { "aria-label": "Add a comment…", style: "width:300px" }), words = () => box.value.trim();
  const sends = button(async () => { const text = words(); if (!text) return; const got = await does("comment", { id: p.id, text }); if (!got.says) { box.value = ""; draws(); } }, {}, "Post");
  const line = (c) => el("li", {}, el("a", { href: `/${c.by}/` }, dir(c.by)), " ", dir(c.text), heart(false, () => does("like", { id: c.id }), 12), button(() => { box.value = `@${c.by} `; box.focus(); }, {}, "Reply"));
  return [el("article", {}, el("a", { href: `/${p.author}/` }, dir(p.author)), p.reel ? el("video", { src: `${CDN}/${p.id}.mp4`, width: 300, height: 300, preload: "none" }) : el("img", { src: `${CDN}/${p.id}.jpg`, width: 300, height: 300 }), el("h1", { dir: "auto" }, p.text), el("ul", {}, p.comments.map(line)),
    el("section", {}, heart(toggles("likes", p.id), () => does("like", { id: p.id }), 24), button(() => does("save", { id: p.id }), {}, icon(toggles("saves", p.id) ? "Remove" : "Save")), box, sends)), suggested()];
}

// ── Stories and Reels ──

let plays = null;
function story(who, id) {
  const all = state.stories[who] || [];
  if (!all.length) return [el("h2", {}, "No stories")];
  const i = Math.max(0, all.findIndex((s) => s.id === id)), s = all[i];
  if (!id) history.replaceState({}, "", `/stories/${who}/${s.id}/`);
  // It asks first, for they will see it.
  if (plays !== who) return [el("div", {}, `View as ${state.me}?`, button(() => { plays = who; draws(); }, {}, "View story"))];
  const next = () => (all[i + 1] ? goes(`/stories/${who}/${all[i + 1].id}/`) : goes("/"));
  const box = el("textarea", { placeholder: `Reply to ${who}...` }), send = el("button", { type: "submit" }, "Send");
  const sends = async () => { if (box.value.trim() && !(await does("story", { id: s.id, text: box.value })).says) { box.value = ""; } };
  box.addEventListener("keydown", (e) => { if (e.key === "Enter") { e.preventDefault(); sends(); } });
  send.addEventListener("click", sends);
  return [el("section", {}, el("a", { href: `/${who}/` }, dir(who)), s.video ? el("video", { src: `${CDN}/s${s.id}.mp4`, width: 300, height: 400, preload: "none" }) : el("img", { src: `${CDN}/s${s.id}.jpg`, width: 300, height: 400 }), dir(s.words || ""), box, send, button(() => does("story", { id: s.id, like: true }), { "aria-label": "Like" }, icon("Like")), button(next, { "aria-label": "Next" }, icon("Next")))];
}
let reel = 0;
function reels() {
  const all = state.posts.filter((p) => p.reel), p = all[reel % all.length];
  if (!all.length) return [el("h2", {}, "No reels")];
  if (reel) history.replaceState({}, "", `/reels/${p.id}/`);
  const of = (x, far) => el("div", { style: `position:absolute;top:${far * 620}px;left:0` }, el("div", {}, el("video", { src: `${CDN}/${x.id}.mp4`, width: 320, height: 560, preload: "none" })), el("a", { href: `/${x.author}/` }, dir(x.author)), dir(x.text), heart(toggles("likes", x.id), () => does("like", { id: x.id })), el("a", { href: "/reels/audio/123456789/" }, "the sound"));
  return [el("div", { style: "position:relative;height:600px" }, [of(p, 0), all.length > 1 ? of(all[(reel + 1) % all.length], 1) : null])];
}
addEventListener("keydown", (e) => { if (e.key === "ArrowDown" && path().startsWith("/reels")) { reel++; draws(); } });

// ── What it puts up, and the rest ──

function makes() {
  const file = el("input", { type: "file", accept: "image/jpeg,image/png,video/mp4,video/quicktime" }), d = over(el("h1", {}, "Create new post"), file, el("button", {}, "Select from computer"));
  d.append(shuts(d));
  const then = (...inside) => d.replaceChildren(shuts(d), ...inside);
  file.addEventListener("change", () => then("Crop", button(() => then("Edit", button(() => {
    const box = el("div", { contenteditable: "true", role: "textbox", "aria-label": "Write a caption...", style: "min-height:20px;border:1px solid" });
    then("Create new post", box, button(async () => { const got = await does("post", { file: file.files[0].name, text: box.innerText.trim() }); if (!got.says) then("Your post has been shared."); }, {}, "Share"));
  }, {}, "Next")), {}, "Next")));
}
function phone() {
  const file = el("input", { type: "file", accept: "image/jpeg,image/png", hidden: true }), what = el("div");
  file.addEventListener("change", () => what.replaceChildren(button(async () => { if (!(await does("put up", { file: file.files[0].name })).says) what.replaceChildren("Shared to your story"); }, {}, "Add to story")));
  return [state.odd === "stories" ? null : file, what];
}
function login() {
  const wrong = el("div"), ask = el("form", { on: { submit: (e) => e.preventDefault() } }), form = el("div", {}, ask, wrong);
  const sends = async (step, says) => {
    const got = await does("login", { step, says });
    if (got.in) { location.href = "/accounts/onetap/"; return; }
    wrong.replaceChildren(...(got.error ? [el("div", { role: "alert" }, got.error)] : []));
    if (!got.next) return;
    history.replaceState({}, "", got.next === "app" ? "/accounts/login/two_step_verification/" : "/challenge/action/");
    // Its box says nothing about itself.
    const box = el("input", got.next === "app" ? { type: "text" } : { type: "text", name: "security_code" });
    ask.replaceChildren(el("h2", {}, got.next === "app" ? "Go to your authentication app. Enter the 6-digit code." : "Check your email. We sent a code to a***@b.example."), box, el("label", {}, el("input", { type: "checkbox" }), "Trust this device"), button(() => sends("digits", box.value), {}, "Continue"));
  };
  const name = el("input", { type: "text", name: "username" }), pass = el("input", { type: "password", name: "password" });
  ask.append(name, pass, el("button", { type: "submit", on: { click: () => sends("password", [name.value, pass.value]) } }, "Log in"));
  return form;
}

function page() {
  const p = path(), part = p.split("/").filter(Boolean);
  if (part[0] === "stories") return story(part[1], part[2]);
  if (part[0] === "reels" && part[1] !== "audio") return reels();
  const at = part.findIndex((x) => ["p", "reel"].includes(x));
  if (at >= 0) { const it = state.posts.find((x) => x.id === part[at + 1]); return it ? one(it) : [el("h2", {}, "Sorry, this page isn't available.")]; }
  if (p.startsWith("/accounts/onetap")) return [el("button", { on: { click: () => goes("/") } }, "Save info"), button(() => goes("/"), {}, "Not now")];
  if (p.startsWith("/accounts/activity_status")) return state.odd === "status" ? [] : [el("label", {}, el("input", { type: "checkbox", checked: state.active, on: { change: (e) => does("active", { on: e.target.checked }) } }), "Show activity status")];
  if (p.startsWith("/accounts/activity")) return state.asks.map((w) => person(w, el("span", {}, button(() => does("let in", { id: w }), {}, "Confirm"), button(() => {}, {}, "Delete"))));
  if (part.length && part[0] !== "accounts") return profile(part[0]);
  return /iPhone/.test(navigator.userAgent) ? phone() : state.posts.slice(0, 3).map((x) => el("article", {}, dir(x.author)));
}

let drawn = "";
function draws() {
  document.querySelector("#recaptcha")?.remove();
  if (state.captcha) document.body.append(el("div", { id: "recaptcha", style: "position:fixed;top:100px;left:100px;width:320px;height:200px;background:#eee" }, "Pick the odd one"));
  if (state.shut) return document.body.replaceChildren(el("h1", {}, "We suspended your account, a.b"));
  if (!state.me) {
    if (!/^\/(accounts\/login|challenge)/.test(path())) location.href = "/accounts/login/";
    else if (!drawn) { drawn = "login"; document.body.append(login()); }
    return;
  }
  if (!document.querySelector("nav")) document.body.append(el("nav", {}, el("a", { href: "/", role: "link" }, "Home"), " ", el("a", { href: "#", role: "link", on: { click: (e) => { e.preventDefault(); makes(); } } }, "Create"), " ", el("a", { href: `/${state.me}/`, role: "link" }, "Profile")));
  // Asked the first time somebody comes, over the page.
  if (!sessionStorage.asked && path().startsWith("/direct/inbox")) { sessionStorage.asked = 1; const d = el("div", { role: "dialog", style: "position:fixed;inset:0;background:#eee;z-index:9" }, el("h2", {}, "Turn on Notifications"), button(() => d.remove(), {}, "Turn On"), button(() => d.remove(), {}, "Not Now")); document.body.append(d); }
  const chats = path().startsWith("/direct/");
  if (!chats && parts) { parts.all.remove(); parts = null; room = null; }
  if (chats) { document.querySelector("#page")?.remove(); drawn = ""; return messages(); }
  const now = JSON.stringify([path(), plays, reel, state.posts, state.followers, state.follows, state.likes, state.saves, state.asks, state.stories, state.active, state.odd, state.gone]);
  if (drawn === now || drawn && [...document.querySelectorAll("#page textarea")].some((b) => b.value.trim())) return;
  drawn = now;
  document.querySelector("#page")?.remove();
  document.body.append(el("main", { id: "page", style: "width:640px" }, page()));
  if (/^\/[^/]+\/followers/.test(path())) { document.querySelector("#who")?.remove(); const d = over(el("h1", {}, "Followers"), state.followers.map((w) => person(w, toggles("follows", w) ? el("button", {}, "Remove") : takes(w))), suggested()); d.id = "who"; }
}
