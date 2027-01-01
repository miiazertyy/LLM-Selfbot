// How the made-up X looks (x_there.py). Its marks are the real one's, and so is what gets in the way there: a box to write in under
// each thread besides the one that comes up over the page, people it would like one to follow beside each list, a chat that only
// has part of what was said on the page.
const mark = (id, name = "div", with_ = {}, ...inside) => el(name, { "data-testid": id, ...with_ }, ...inside);
const button = (id, press, with_ = {}, ...inside) => mark(id, "button", { type: "button", on: { click: (e) => { e.stopPropagation(); press(e); } }, ...with_ }, ...inside);
const tells = (words) => { document.querySelector('[data-testid="toast"]')?.remove(); const t = mark("toast", "div", { role: "alert", style: "position:fixed;bottom:0;left:0" }, words); document.body.append(t); setTimeout(() => t.remove(), 4000); };
const face = (who, n = 24) => mark(`UserAvatar-Container-${who}`, "div", {}, el("img", { src: `https://pbs.twimg.com/profile_images/1/${who}_normal.jpg`, width: n, height: n }));
// It draws emoji as pictures.
const rich = (text) => el("span", { style: "white-space:pre-wrap" }, text.split(/(\p{Extended_Pictographic}\uFE0F?)/u).filter(Boolean).map((x) => (/\p{Extended_Pictographic}/u.test(x) ? el("img", { alt: x, src: "https://abs-0.twimg.com/emoji/v2/one.png", width: 14, height: 14 }) : x)));
const goes = (to) => { history.pushState({}, "", to); draws(); };

// ── Messages ──

function row(id, r) {
  const last = r.messages.at(-1);
  return mark("conversation", "div", { role: "link", tabindex: 0, style: "display:block;padding:8px", "aria-label": r.unread ? "Unread conversation" : null },
    el("a", { href: `/messages/${id}`, style: "display:block;height:16px", on: { click: (e) => { e.preventDefault(); goes(`/messages/${id}`); } } }), face(r.people[0]),
    el("div", {}, r.people.length > 1 ? r.name : el("a", { href: `/${r.people[0]}` }, r.name)), r.people.map((p) => el("a", { href: `/${p}` }, el("span", {}, `@${p} `))), el("div", {}, last ? last.text || "sent a photo" : ""));
}

function said(m) {
  const mine = m.by === state.me;
  const react = button("messageEntryReaction", () => picks(m), { style: "visibility:hidden" }, "+");
  const e = mark("messageEntry", "div", { style: `display:block;width:300px;padding:16px 4px;${mine ? "margin-left:370px" : ""}` }, mine ? null : face(m.by, 16),
    m.image ? el("img", { src: m.image, width: 60, height: 60, alt: "Image" }) : null, rich(m.text), m.link ? el("a", { href: m.link }, m.link) : null, m.reactions?.length ? mark("messageEntryReactions", "div", {}, m.reactions.map((x) => el("img", { alt: x, width: 14, height: 14 }))) : null, " ", at(m.at), react);
  e.addEventListener("mouseenter", () => { react.style.visibility = ""; });
  e.addEventListener("mouseleave", () => { react.style.visibility = "hidden"; });
  return e;
}
function picks(m) {
  const all = { "👍": "thumbs up", "❤️": "red heart", "😂": "tears of joy" };
  const list = el("div", {}), find = el("input", { type: "text", role: "combobox", placeholder: "Search emojis" });
  const shows = () => list.replaceChildren(...Object.entries(all).filter(([x, name]) => !find.value || x === find.value || name.includes(find.value)).map(([x, name]) => button("emoji", () => { over.remove(); does("react", { id: m.id, emoji: x }); }, { "aria-label": name }, x)));
  const over = el("div", { role: "dialog", style: "position:fixed;top:60px;left:400px;background:#eee" }, find, list);
  find.addEventListener("input", shows);
  shows();
  document.body.append(over);
}

// Only so many of what was said are on the page: further ones come as it is scrolled.
const MOST = 12;
let room = null, parts = null;
function messages() {
  const where = path().split("/")[2] || "", asks = where === "requests", open = asks ? "" : where;
  if (parts && (parts.odd !== state.odd || parts.asks !== asks)) { parts.all.remove(); parts = null; room = null; }
  if (!parts) {
    parts = { list: el("div", { style: "width:300px" }), pane: el("div", { style: "width:700px" }), odd: state.odd, asks };
    parts.all = mark(state.odd === "page" ? "somewhereElse" : "primaryColumn", "main", { style: "display:flex;width:1000px" }, parts.list, parts.pane);
    document.body.append(parts.all);
  }
  const rows = Object.entries(state.rooms).filter(([, r]) => !!r.invite === asks).sort(([, a], [, b]) => (b.messages.at(-1)?.at || "").localeCompare(a.messages.at(-1)?.at || "")).map(([k, r]) => mark("cellInnerDiv", "div", {}, row(k, r)));
  parts.list.replaceChildren(...(state.odd === "chats" ? [] : rows.length ? rows : [mark("emptyState", "div", {}, "Welcome to your inbox!")]));
  if (room !== open) {
    room = open;
    parts.line = null;
    parts.pane.replaceChildren();
    if (open) { does("open", { room: open }); setTimeout(() => { if (room === open) opens(open); }, 80); }
  }
  lines();
}
function lines(from = null) {
  const all = state.rooms[room]?.messages, pane = parts.line;
  if (!pane || !all) return;
  const end = Math.max(0, all.length - MOST), low = pane.scrollTop + pane.clientHeight >= pane.scrollHeight - 30;
  parts.from = from ?? (low ? end : Math.min(parts.from, end));
  pane.replaceChildren(...all.slice(parts.from, parts.from + MOST).map(said));
  if (from === null && low) pane.scrollTop = pane.scrollHeight;
}
function opens(open) {
  const r = state.rooms[open];
  parts.line = mark("DmScrollerContainer", "div", { style: "height:260px;overflow-y:auto;width:700px" });
  parts.from = Math.max(0, (r?.messages.length || 0) - MOST);
  parts.line.addEventListener("scroll", () => {
    const pane = parts.line, n = state.rooms[room]?.messages.length || 0;
    if (pane.scrollTop < 20 && parts.from > 0) { lines(Math.max(0, parts.from - 7)); pane.scrollTop = 120; }
    else if (pane.scrollTop + pane.clientHeight >= pane.scrollHeight - 2 && parts.from + MOST < n) { lines(n - MOST); pane.scrollTop = pane.scrollHeight; }
  });
  if (r?.invite) {
    const answers = (yes) => async () => { await does("request", { room: open, yes }); location.href = "/messages"; };
    parts.pane.replaceChildren(parts.line, el("button", { on: { click: answers(true) } }, "Accept"), el("button", { on: { click: () => parts.pane.append(button("confirmationSheetConfirm", answers(false), {}, "Delete")) } }, "Delete"));
    return lines();
  }
  const file = mark("dmComposerFileInput", "input", { type: "file" }), send = mark("dmComposerSendButton", "button", { type: "button" }, "send");
  const { box, go } = writes(send, async (text) => {
    const got = await does("send", { room: open, text, file: file.files[0]?.name });
    if (got.says) return false;
    file.value = "";
    if (got.room !== open) goes(`/messages/${got.room}`);
    return true;
  }, { files: [file], slow: 700, "data-testid": "dmComposerTextInput" });
  box.addEventListener("keydown", (e) => { if (e.key === "Enter" && !e.shiftKey) { e.preventDefault(); go(); } });
  parts.pane.replaceChildren(parts.line, mark("dmComposerTextInputContainer", "div", {}, file, box, send));
  lines();
}

// ── Posts ──

function tweet(p) {
  const on = (list) => state[list].includes(p.id), n = (what) => ({ "aria-label": `${what}` });
  const press = (what) => () => does(what, { id: p.id });
  const repost = () => { const over = el("div", { role: "menu" }, button(on("reposts") ? "unretweetConfirm" : "retweetConfirm", () => { over.remove(); does("repost", { id: p.id }); }, {}, on("reposts") ? "Undo repost" : "Repost")); e.append(over); };
  const e = mark("tweet", "article", { style: "display:block;padding:8px;border-bottom:1px solid #ccc" }, p.to?.length ? el("div", {}, "Replying to ", p.to.map((w) => el("a", { href: `/${w}` }, `@${w}`))) : null,
    mark("User-Name", "div", {}, el("a", { href: `/${p.author}`, style: "display:block" }, p.author), " ", el("a", { href: `/${p.author}/status/${p.id}` }, at(p.at))), face(p.author), mark("tweetText", "div", {}, rich(p.text)),
    button("reply", () => composer(p), n(`${state.posts.filter((x) => x.under === p.id).length} replies`), "r"), button(on("reposts") ? "unretweet" : "retweet", repost, n("3 reposts"), "s"), button(on("likes") ? "unlike" : "like", press("like"), n("40 likes"), "l"));
  return mark("cellInnerDiv", "div", {}, e);
}

/** Where to write a post, or an answer to one. `over`: over the page, and not in it. */
function composer(to = null, over = true) {
  const file = mark("fileInput", "input", { type: "file", multiple: true }), send = mark(over ? "tweetButton" : "tweetButtonInline", "button", { type: "button" }, to ? "Reply" : "Post");
  const more = [], all = [];
  file.addEventListener("change", () => all.push(...[...file.files].map((f) => f.name)));
  const { box } = writes(send, async (text) => {
    const got = await does(to ? "reply" : "post", to ? { id: to.id, text } : { texts: [text, ...more.map((b) => b.innerText.trim())], files: all.length });
    if (got.says) return false;
    if (over) { form.remove(); tells("Your post was sent."); if (path().startsWith("/compose")) goes("/home"); }
    return true;
  }, { files: [file], slow: 900, "data-testid": "tweetTextarea_0" });
  const add = to ? null : button("addButton", () => { const b = el("div", { contenteditable: "true", role: "textbox", "data-testid": `tweetTextarea_${more.length + 1}`, style: "min-height:20px;border:1px solid" }); more.push(b); form.insertBefore(b, file); b.focus(); }, {}, "+");
  const form = el("div", over ? { role: "dialog", style: "position:fixed;top:40px;left:300px;width:420px;background:#eee;padding:10px;z-index:9" } : {}, box, file, add, send);
  if (over) document.body.append(form);
  return form;
}

function takes(who) {
  const on = state.follows.includes(who);
  return button(`${who.length}77-${on ? "unfollow" : "follow"}`, () => (state.shut.includes(who) ? tells("You are unable to follow more people at this time.") : does("follow", { id: who })), { "aria-label": `${on ? "Following" : "Follow"} @${who}` }, on ? "Following" : "Follow");
}
const person = (who) => mark("UserCell", "div", {}, face(who), el("a", { href: `/${who}` }, el("div", {}, who)), el("a", { href: `/${who}` }, `@${who}`), takes(who));

function login() {
  const wrong = el("div"), ask = el("div"), form = el("div", { role: "dialog" }, ask, wrong);
  const steps = {
    name: ["Sign in to X", { autocomplete: "username", name: "text" }, () => el("button", {}, "Next")], email: ["Enter your phone number or email address. There was unusual login activity on your account.", { name: "text", "data-testid": "ocfEnterTextTextInput" }, () => mark("ocfEnterTextNextButton", "button", {}, "Next")],
    password: ["Enter your password", { name: "password", type: "password" }, () => mark("LoginForm_Login_Button", "button", {}, "Log in")], digits: ["Enter your verification code. Use your authentication app.", { name: "text", "data-testid": "ocfEnterTextTextInput" }, () => mark("ocfEnterTextNextButton", "button", {}, "Next")],
  };
  const shows = (step) => {
    const [words, with_, next] = steps[step], box = el("input", with_), b = next();
    b.addEventListener("click", async () => {
      const got = await does("login", { step, says: box.value });
      if (got.in) location.href = "/home"; else if (got.next) { wrong.replaceChildren(); shows(got.next); } else wrong.replaceChildren(el("div", { role: "alert" }, got.error));
    });
    ask.replaceChildren(el("h1", {}, words), box, b);
  };
  shows("name");
  return [form];
}

function page() {
  const p = path(), part = p.split("/").filter(Boolean), tops = state.posts.filter((x) => !x.under), mine = state.me.toLowerCase();
  const about = (x) => x.author !== mine && (x.to || []).includes(mine) || x.author !== mine && x.text.toLowerCase().includes(`@${mine}`);
  const empty = (all) => (all.length ? all : [mark("emptyState", "div", {}, "Nothing to see here - yet")]);
  if (p === "/notifications/mentions") return empty(state.posts.filter(about).map(tweet));
  if (part[1] === "status") {
    const one = state.posts.find((x) => x.id === part[2]), up = one && state.posts.find((x) => x.id === one.under);
    // What it answers stands above it.
    return one ? [up && tweet(up), tweet(one), el("div", {}, composer(one, false)), ...state.posts.filter((x) => x.under === one.id).map(tweet)] : [mark("error-detail", "div", {}, "Hmm...this page doesn't exist.")];
  }
  if (part[1] === "followers") return empty(state.followers.map((f) => mark("cellInnerDiv", "div", {}, person(f))));
  if (part.length === 1 && !["home", "compose"].includes(part[0])) {
    const who = part[0];
    return [mark("UserName", "div", {}, el("span", {}, `${who[0].toUpperCase()}${who.slice(1)}`), mark("icon-verified", "i")), face(who, 60), mark("UserDescription", "div", {}, `I am ${who}`), el("a", { href: `/${who}/following` }, "12 Following"), " ", el("a", { href: `/${who}/verified_followers` }, "1.2K Followers"),
      who === mine ? null : takes(who), who === mine || state.shut.includes(who) ? null : button("sendDMFromProfile", () => goes(`/messages/${Object.entries(state.rooms).find(([, r]) => r.people.length === 1 && r.people[0] === who)?.[0] || who}`), {}, "Message"),
      ...empty([...tops, ...state.posts.filter((x) => x.under)].filter((x) => x.author === who).sort((a, b) => !!b.pinned - !!a.pinned).map(tweet))];
  }
  return [composer(null, false), ...tops.map(tweet)];
}

let drawn = "";
function draws() {
  document.querySelector("#arkose")?.remove();
  if (state.captcha) document.body.append(el("div", { id: "arkose", style: "position:fixed;top:100px;left:100px;width:320px;height:200px;background:#eee" }, "Pick the odd one"));
  if (state.locked) return document.body.replaceChildren(el("h1", {}, "Your account has been locked."));
  if (path().startsWith("/i/flow/login")) { if (!drawn) { drawn = "login"; document.body.append(...login()); } return; }
  if (!state.me) return document.body.replaceChildren(el("a", { "data-testid": "loginButton", href: "/i/flow/login" }, "Sign in"));
  if (!document.querySelector("nav")) document.body.append(el("nav", {}, mark("AppTabBar_Home_Link", "a", { href: "/home" }, "Home"), mark("SideNav_AccountSwitcher_Button", "button", {}, `@${state.me}`), button("SideNav_NewTweet_Button", () => composer(), {}, "Post")));
  const chats = path().startsWith("/messages");
  if (!chats && parts) { parts.all.remove(); parts = null; room = null; }
  if (chats) { document.querySelector("#page")?.remove(); drawn = ""; return messages(); }
  const now = JSON.stringify([path(), state.posts, state.followers, state.follows, state.likes, state.reposts, state.odd]);
  if (drawn === now || drawn && [...document.querySelectorAll("#page [contenteditable]")].some((b) => b.innerText.trim())) return;
  drawn = now;
  document.querySelector("#page")?.remove();
  document.body.append(el("div", { id: "page", style: "display:flex" }, mark("primaryColumn", "main", { style: "width:600px" }, page()), mark("sidebarColumn", "aside", { style: "width:300px" }, ["suggested_1", "suggested_2"].map(person))));
  if (path().startsWith("/compose") && !document.querySelector("[role=dialog]")) composer();
}
