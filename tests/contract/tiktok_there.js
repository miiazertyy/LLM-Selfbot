// How the made-up TikTok looks (tiktok_there.py). Its marks are the real one's, and so is what gets in the way there: rows of chats
// that don't say whose they are, cards of videos without a link, hidden copies of its tabs, a cookie banner over the page, buttons
// with the same mark on people it suggests, and posts that somebody pinned above the newest.
const e2e = (mark, name = "div", with_ = {}, ...inside) => el(name, { "data-e2e": mark, ...with_ }, ...inside);
const press = (mark, go, with_ = {}, ...inside) => e2e(mark, "button", { type: "button", on: { click: (e) => { e.stopPropagation(); go(e); } }, ...with_ }, ...inside);
const CDN = "https://p16-sign-va.tiktokcdn.com/v";
// As str.title() in tiktok_there.py.
const called = (who) => state.names[who] || who.replace(/(^|[^a-z])([a-z])/g, (_, a, b) => a + b.toUpperCase());
const face = (who, n = 40) => el("img", { src: `${CDN}/${who}.jpg`, width: n, height: n });
const goes = (to) => { history.pushState({}, "", to); draws(); };
const over = (...inside) => { const d = el("div", { role: "dialog", style: "position:fixed;top:60px;left:380px;width:420px;background:#eee;padding:10px;z-index:9" }, ...inside); document.body.append(d); return d; };
const nameOf = (r) => r.name || called(r.people[0]);
const has = (list, id) => state[list].includes(id);

// ── Messages ──

// What didn't go is in the chat all the same, with why beside it, and only until the page is loaded anew.
let open = "", asks = false, quote = null, parts = null, from = 0, lost = [];
const MOST = 14;
const tells = (words) => { if (path().startsWith("/messages")) lost.push({ room: open, text: last, words }); else over(words).id = "says"; draws(); };
let last = "";

function row(id, r) {
  const m = r.messages.at(-1);
  return e2e("dm-new-conversation-item", "div", { style: "display:flex;gap:8px;width:330px;height:56px;padding:4px;box-sizing:border-box;cursor:pointer", on: { click: () => shows(id) } }, r.people.slice(0, 2).map((p) => face(p, r.people.length > 1 ? 24 : 40)),
    el("div", {}, e2e("dm-new-conversation-nickname", "p", { style: "margin:0" }, nameOf(r)), el("span", { class: "css-1-SpanInfoExtract", style: "display:inline-block;width:160px;overflow:hidden;white-space:nowrap" }, m ? m.text || "sent a photo" : ""), el("span", { class: "css-1-SpanInfoTime" }, "21:43")), r.unread ? e2e("dm-new-conversation-unread", "span", {}, String(+r.unread)) : null);
}
function shows(id) {
  open = id;
  quote = null;
  parts.line = null;
  parts.pane.replaceChildren();
  does("open", { room: id });
  setTimeout(() => { if (open === id) opens(id); }, 80);
}

const EMOJI = ["❤️", "😂", "👍", "😮", "🍜"];
function said(m, r) {
  const mine = m.by === state.me, e = e2e("dm-new-chat-item", "div", { style: `display:flex;gap:6px;align-items:center;width:600px;min-height:26px;padding:3px 0;${mine ? "flex-direction:row-reverse" : ""}` });
  // Its faces to choose from come up when somebody is on the button, or else when it is pressed.
  const faces = el("span", { style: "display:none" }, EMOJI.map((x) => el("span", { "data-emoji": x, role: "button", style: "padding:3px;cursor:pointer", on: { click: (ev) => { ev.stopPropagation(); faces.style.display = "none"; does("react", { id: m.id, emoji: x }); } } }, x)));
  const react = press("dm-new-reaction-btn", () => { faces.style.display = ""; }, {}, "react");
  if (state.odd !== "pressed") react.addEventListener("mouseenter", () => { faces.style.display = ""; });
  const tools = el("span", { style: "visibility:hidden" }, press("dm-new-reply-btn", () => { quote = m; draws(); }, {}, "reply"), react, faces);
  let card = null;
  if (m.video) {
    const id = m.video.match(/(\d+)$/)[1], by = m.video.match(/@([^/]+)/)[1];
    card = e2e("dm-new-shared-video", "div", { style: `width:120px;height:150px;cursor:pointer;background-image:url("${CDN}/cover.jpg")`, on: { click: () => plays(id, by) } }, el("p", {}, m.title || "a video"));
    // The page that drew it knows which one it is, unless it doesn't.
    if (!m.hidden) card.__reactFiber$x = { memoizedProps: { className: "x" }, return: { memoizedProps: { item: { itemId: id, author: { uniqueId: by } } }, return: null } };
  }
  if (m.live) { card = e2e("dm-new-shared-live", "div", { style: "width:120px;height:60px" }, `${m.live} is LIVE`); card.__reactFiber$x = { memoizedProps: { room: { roomId: "7400000000000000001", owner: { uniqueId: m.live } } }, return: null }; }
  const inside = [m.quote ? e2e("dm-new-ref-message", "div", {}, m.quote) : null, card, m.image ? el("img", { src: m.image, width: 120, height: 120 }) : null, m.clip ? el("video", { src: m.clip, width: 120, height: 120, preload: "none" }) : null,
    m.text ? e2e("dm-new-message-text", "p", { style: "margin:0;white-space:pre-wrap" }, m.text) : null, m.reactions?.length ? e2e("dm-new-reaction-display", "div", {}, m.reactions.map((x) => el("span", {}, x))) : null];
  e.append(el("a", { href: `/@${m.by}?lang=en` }, e2e("chat-avatar", "span", {}, face(m.by, 20))), el("div", { class: "css-1-DivTextContainer" }, ...inside), e2e("dm-warning", "div", { style: "min-width:4px;min-height:4px" }, m.words || ""), tools);
  e.addEventListener("mouseenter", () => { tools.style.visibility = ""; });
  e.addEventListener("mouseleave", () => { tools.style.visibility = "hidden"; faces.style.display = "none"; });
  return e;
}
/** A shared video, wherever this build of its page has it. */
function plays(id, by) {
  if (state.odd === "tab") { window.open(`/@${by}/video/${id}`); return; }
  if (state.odd === "goes") { location.href = `/@${by}/video/${id}`; return; }
  const d = over(el("div", { id: `xgwrapper-4-${id}` }, "it plays"));
  addEventListener("keydown", (e) => { if (e.key === "Escape") d.remove(); }, { once: true });
}

function messages() {
  if (parts && parts.odd !== state.odd) { parts.all.remove(); parts = null; open = ""; }
  if (!parts) {
    const marked = state.odd !== "chats";
    parts = { head: el("div"), list: el("div", { ...(marked ? { "data-e2e": "dm-new-conversation-list" } : {}), style: "width:340px" }), pane: el("div", { style: "width:640px" }), odd: state.odd };
    parts.all = el("main", { style: "display:flex;width:1000px" }, el("div", {}, parts.head, parts.list), parts.pane);
    document.body.append(parts.all);
  }
  const all = Object.entries(state.rooms).sort(([, a], [, b]) => (b.messages.at(-1)?.at || "").localeCompare(a.messages.at(-1)?.at || "")), waiting = all.filter(([, r]) => r.invite);
  parts.head.replaceChildren(...(waiting.length && !asks ? [el("div", { class: "css-1-DivConversationRequestHeader", role: "button", style: "height:30px;cursor:pointer", on: { click: () => { asks = true; draws(); } } }, `Message requests (${waiting.length})`)] : []));
  parts.list.replaceChildren(...(state.odd === "chats" ? [] : all.filter(([, r]) => !!r.invite === asks).map(([k, r]) => row(k, r))));
  const who = new URLSearchParams(location.search).get("u");
  if (who && !open) { open = "-"; does("writes to", { id: who }).then((got) => { shows(got.room); }); }
  lines();
}
function lines(scrolled = false) {
  const r = state.rooms[open], pane = parts?.line;
  if (!pane || !r) return;
  const low = pane.scrollTop + pane.clientHeight >= pane.scrollHeight - 30;
  if (!scrolled && low) from = Math.max(0, r.messages.length - MOST);
  let day = "";
  const all = [...r.messages.slice(from), ...lost.filter((l) => l.room === open).map((l) => ({ id: "", by: state.me, text: l.text, words: l.words, at: new Date().toISOString() }))];
  pane.replaceChildren(...all.flatMap((m) => {
    const [t, today] = [new Date(m.at), new Date()].map((d) => new Date(+d + state.zone * 1000).toISOString()), day_ = new Date(t).toLocaleDateString("en-US", { month: "long", day: "numeric", year: "numeric", timeZone: "UTC" });
    const now = `${t.slice(0, 10) === today.slice(0, 10) ? "" : `${day_} `}${t.slice(11, 16)}`;
    const label = now === day ? [] : [e2e("dm-new-time-separator", "div", { style: "width:600px;text-align:center" }, now)];
    day = now;
    return [...label, said(m, r)];
  }));
  if (!scrolled && low) pane.scrollTop = pane.scrollHeight;
  parts.quote?.replaceChildren(...(quote ? [el("span", {}, `Replying: ${quote.text}`), press("dm-new-ref-close-btn", () => { quote = null; draws(); }, {}, "x")] : []));
}
function opens(id) {
  const r = state.rooms[id];
  if (!r) return;
  parts.line = e2e("dm-new-message-list", "div", { style: "height:300px;overflow-y:auto;width:620px" });
  parts.quote = el("div");
  from = Math.max(0, r.messages.length - MOST);
  parts.line.addEventListener("scroll", () => { if (parts.line.scrollTop < 20 && from > 0) { from = Math.max(0, from - 8); setTimeout(() => { lines(true); parts.line.scrollTop = 150; }, 60); } });
  // Some builds have only a name over the chat.
  const head = e2e("dm-new-chat-header", "div", { style: "height:40px" }, e2e("dm-new-chat-nickname", "p", { style: "margin:0" }, nameOf(r)), r.people.length > 1 || state.odd === "names" ? null : e2e("chat-uniqueid", "p", { style: "margin:0" }, `@${r.people[0]}`));
  if (r.invite) {
    const answers = (yes) => async () => { await does("request", { room: id, yes }); location.href = "/messages?lang=en"; };
    parts.pane.replaceChildren(e2e("dm-new-chatbox", "div", {}, head, parts.line, e2e("dm-new-stranger-accept", "div", {}, el("button", { on: { click: () => { over("Delete this request?", el("button", {}, "Cancel"), el("button", { on: { click: answers(false) } }, "Delete")); } } }, "Delete"), el("button", { on: { click: answers(true) } }, "Accept"))));
    return lines();
  }
  const send = press("dm-new-send-btn", () => {}, {}, "Send"), shown = el("div");
  const { box, go } = writes(send, async (text) => {
    last = text;
    await does("send", { room: id, text, quote: quote?.text || "" });
    quote = null;
    draws();
    return true;
  }, { "data-e2e": "dm-new-input-editor" });
  box.addEventListener("keydown", (e) => { if (e.key === "Enter" && !e.shiftKey) { e.preventDefault(); go(); } });
  // The window to choose a file is opened from a button, and what it is for is nowhere on the page.
  const media = press("dm-new-media-btn", () => {
    const file = el("input", { type: "file", accept: "image/jpeg,image/png,image/webp" });
    file.addEventListener("change", () => shown.replaceChildren(el("span", {}, file.files[0].name), press("dm-new-send-media-btn", async () => { shown.replaceChildren(); last = ""; await does("send", { room: id, text: "", file: file.files[0].name }); }, {}, "Send it")));
    file.click();
  }, {}, "photo");
  parts.pane.replaceChildren(e2e("dm-new-chatbox", "div", {}, head, parts.line, parts.quote, shown, el("div", {}, state.odd === "words only" ? null : media, box, send)));
  lines();
  parts.line.scrollTop = parts.line.scrollHeight;
}

// ── People ──

// Of those who can't be followed it says nothing: the button stays as it is.
const follow = (who, mark = "follow-button") => press(mark, () => { if (who !== "shut_one") does("follow", { id: who }); }, {}, has("follows", who) ? (has("followers", who) ? "Friends" : "Following") : has("followers", who) ? "Follow back" : "Follow");
const grid = (p) => e2e("user-post-item", "div", { style: "display:inline-block;width:110px" }, p.pinned ? el("div", {}, "Pinned") : null, el("a", { href: `/@${p.author}/video/${p.id}?x=1` }, el("img", { src: `${CDN}/${p.id}.jpg`, alt: p.text, width: 100, height: 130 })), e2e("video-views", "strong", {}, "1.2M"));
function profile(who) {
  if (has("gone", who)) return [el("p", {}, "Couldn't find this account")];
  const own = who === state.me, all = state.posts.filter((p) => p.author === who).sort((a, b) => !!b.pinned - !!a.pinned);
  return [el("header", {}, face(who, 77), el("h1", {}, who), el("h2", {}, called(who)), own ? null : follow(who), own || who === "shut_one" ? null : press("message-button", () => goes(`/messages?lang=en&u=${who}`), {}, "Message"),
    el("span", { role: "button", on: { click: () => { if (own) over(el("h1", {}, "Followers"), state.followers.map((w) => el("div", { class: "css-1-DivItem" }, el("a", { href: `/@${w}` }, called(w)), follow(w, null)))).id = "who"; } } }, e2e("followers-count", "strong", {}, "1200"), " Followers")),
    el("div", {}, all.map(grid)), el("aside", {}, "Suggested accounts", ["suggested_1", "suggested_2"].map((w) => el("div", {}, el("a", { href: `/@${w}` }, w), follow(w))))];
}

// ── Videos ──

function item(p, at = null) {
  const pressed = (list) => String(has(list, p.id));
  return e2e("recommend-list-item-container", "article", { style: `height:600px;width:420px;${at === null ? "" : `position:absolute;left:0;top:${at * 620}px`}` }, el("div", { id: `xgwrapper-${at || 0}-${p.id}`, style: "width:300px;height:420px;background:#ccc" }, el("video", { src: `${CDN}/${p.id}.mp4`, width: 300, height: 400, preload: "none" })), e2e("video-author-avatar", "a", { href: `/@${p.author}` }, face(p.author, 20)), e2e("video-desc", "div", {}, p.text),
    press("like-icon", () => does("like", { id: p.id }), { "aria-pressed": pressed("likes") }, "like"), press("comment-icon", () => { talk = !talk; draws(); }, {}, "comments"), press("favorite-icon", () => does("save", { id: p.id }), { "aria-label": has("saves", p.id) ? "Remove from Favorites" : "Add to Favorites. 936 added to Favorites" }, "save"));
}
let talk = false, to = "";
function one(p) {
  const send = press("comment-post", () => {}, {}, "Post");
  const { box } = writes(send, async (text) => { const got = await does("comment", { id: p.id, text, to }); if (!got.says) { to = ""; setTimeout(draws, 20); } return !got.says; });
  const line = (c) => el("div", { class: "css-1-DivCommentObjectWrapper" }, el("a", { href: `/@${c.by}?lang=en` }, e2e("comment-username-1", "p", {}, called(c.by))), e2e("comment-level-1", "span", {}, c.text), e2e("comment-reply-1", "span", { role: "button", on: { click: () => { to = `${c.by}|${c.text}`; box.focus(); } } }, "Reply"));
  return [item(p), talk ? el("section", {}, p.comments.map(line), e2e("comment-input", "div", {}, box), send) : null];
}
let feed = 0;
function foryou() {
  const all = state.posts.filter((p) => p.author !== state.me);
  if (!all.length) return [el("h2", {}, "Nothing to see")];
  return [el("div", { style: "position:relative;height:620px;width:440px;overflow:hidden" }, [0, 1].filter((n) => n < all.length).map((n) => item(all[(feed + n) % all.length], n))), press("arrow-right", () => { feed++; draws(); }, { style: "position:fixed;right:20px;top:300px" }, "next")];
}

// What is new, in a panel. Its tabs are on the page twice, and one of each can't be seen.
let news = "";
function panel() {
  const tab = (what) => e2e(what, "button", { on: { click: () => { news = what; draws(); } } }, what);
  const rows = news === "followers" ? state.followers.map((w) => [w, "started following you.", follow(w, "follow-back")]) : state.mentions.map((m) => [m.by, `mentioned you in a comment: ${m.text}`, el("a", { href: `/@${m.of}/video/${m.video}?x=1` }, "video")]);
  return [el("div", { style: "display:none" }, ["comments", "mentions", "followers"].map(tab)), el("div", {}, ["comments", "mentions", "followers"].map(tab)), e2e("inbox-list", "div", {}, (news === "all" ? [] : rows).map(([w, text, more]) => e2e("inbox-list-item", "div", {}, el("a", { href: `/@${w}?lang=en` }, e2e("inbox-title", "p", {}, called(w))), e2e("inbox-content", "p", {}, text), more)))];
}

// ── LIVEs ──

let stream = null;
const event = (x) => e2e({ chat: "chat-message", join: "enter-message", gift: "gift-message" }[x.kind] || "social-message", "div", {}, el("a", { href: `/@${x.by}` }, face(x.by, 12)), e2e("message-owner-name", "span", {}, called(x.by)), " ", x.text);
function live(host) {
  const on = state.lives[host];
  if (stream && stream.host === host && stream.on === !!on) { if (on) stream.chat.replaceChildren(...on.slice(-60).map(event)); return; }
  stream?.all.remove();
  stream = { host, on: !!on, all: el("main", {}), chat: e2e("live-chat-container", "div", { style: "height:300px;overflow-y:auto;width:300px" }) };
  document.body.append(stream.all);
  if (!on) { stream.all.append("LIVE has ended"); return; }
  const send = press("room-chat-send-btn", () => {}, {}, "send");
  const { box, go } = writes(send, async (text) => !(await does("says", { host, text })).says, { "data-e2e": "room-chat-input-field" });
  if (state.odd !== "pressed") box.addEventListener("keydown", (e) => { if (e.key === "Enter") { e.preventDefault(); go(); } });
  stream.all.append(e2e("room-header-anchor-name", "h1", {}, called(host)), press("room-header-follow-btn", () => does("follow", { id: host }).then(() => { stream.on = null; draws(); }), {}, has("follows", host) ? "Following" : "Follow"), el("video", { width: 300, height: 200 }), stream.chat, box, send, press("room-chat-like-btn", () => does("heart", { host }), {}, "heart"));
  live(host);
}
const channels = () => ["Following", "Suggested LIVE creators"].map((title, i) => e2e("live-side-nav-channel", "div", {}, e2e("live-side-nav-channel-title", "h3", {}, title), (i ? ["somebody_else"] : Object.keys(state.lives).filter((w) => has("follows", w))).map((w) => el("a", { href: `/@${w}/live` }, called(w)))));

// ── TikTok Studio, and the rest ──

function studio() {
  const file = el("input", { type: "file", accept: "video/*" }), all = el("div", {}, file, press("select_video_button", () => {}, {}, "Select video"));
  file.addEventListener("change", () => {
    const name = file.files[0].name, box = el("div", { contenteditable: "true", role: "combobox", style: "min-height:20px;border:1px solid" }, name.replace(/\.\w+$/, ""));
    let who = "Everyone";
    const see = el("button", { role: "combobox", on: { click: () => { const d = el("div", { role: "listbox" }, ["Everyone", "Friends", "Only you"].map((w) => el("div", { role: "option", on: { click: () => { who = w; see.innerText = w; d.remove(); } } }, el("p", {}, w), "Who that is"))); see.after(d); } } }, who);
    const post = press("post_video_button", async () => { if (!(await does("post", { file: name, text: box.innerText.trim(), who })).says) location.href = "/tiktokstudio/content"; }, { disabled: true }, "Post"), how = el("p", {}, "Uploading 12%");
    const drop = press("discard_post_button", () => { const d = over(el("p", {}, "Discard this post?"), el("button", { on: { click: () => d.remove() } }, "Continue editing"), el("button", { on: { click: () => { d.remove(); does("drop", { file: name }); all.replaceChildren(file); } } }, "Discard")); }, {}, "Discard");
    all.replaceChildren(how, e2e("caption_container", "div", {}, box), e2e("video_visibility_container", "div", {}, see), post, drop);
    setTimeout(() => { how.innerText = "Uploaded (1.9MB)"; post.disabled = false; const d = over(el("p", {}, "Turn on automatic content checks?"), el("button", { on: { click: () => d.remove() } }, "Cancel"), el("button", { on: { click: () => { d.remove(); does("checks on"); } } }, "Turn on")); }, 250);
  });
  return [all];
}

function page() {
  const p = path(), part = p.split("/").filter(Boolean);
  if (p.startsWith("/tiktokstudio/upload")) return studio();
  if (p.startsWith("/tiktokstudio")) return [el("h1", {}, "Your posts")];
  if (p.startsWith("/setting")) return state.odd === "status" ? [] : [el("div", {}, el("p", {}, "Activity status"), el("div", {}, el("input", { type: "checkbox", role: "switch", checked: state.active, on: { change: (e) => does("active", { on: e.target.checked }) } })))];
  if (p === "/live") return channels();
  if (part[1] === "video") { const it = state.posts.find((x) => x.id === part[2]); return it ? one(it) : [el("p", {}, "Video currently unavailable")]; }
  if (part[0]?.startsWith("@")) return profile(decodeURIComponent(part[0]).slice(1));
  return foryou();
}

let drawn = "";
function draws() {
  document.querySelector("#captcha_container")?.remove();
  if (state.captcha) document.body.append(el("div", { id: "captcha_container", style: "position:fixed;top:100px;left:100px;width:320px;height:200px;background:#eee" }, "Drag the slider to fit the puzzle"));
  if (!state.me) {
    if (!path().startsWith("/login")) location.href = "/login";
    else if (!drawn) { drawn = "login"; document.body.append(el("h1", {}, "Log in to TikTok")); }
    return;
  }
  if (!document.querySelector("nav")) document.body.append(el("nav", {}, el("a", { href: "/foryou" }, "For You"), " ", press("nav-activity", () => { news = news ? "" : "all"; draws(); }, {}, "Activity"), " ", el("a", { href: `/@${state.me}?lang=en`, "data-e2e": "nav-profile" }, "Profile")));
  // Asked the first time somebody comes, over the page.
  if (!localStorage.asked) { localStorage.asked = 1; const b = shaded("tiktok-cookie-banner", { style: "position:fixed;inset:0;background:#eee;z-index:9" }, el("button", { on: { click: () => b.remove() } }, "Decline optional cookies"), el("button", { on: { click: () => b.remove() } }, "Allow all")); document.body.append(b); }
  const chats = path().startsWith("/messages"), host = (path().match(/^\/@([^/]+)\/live$/) || [])[1];
  if (!chats && parts) { parts.all.remove(); parts = null; open = ""; }
  if (chats || host) document.querySelector("#page")?.remove();
  if (!chats && !host) {
    const now = JSON.stringify([path(), feed, talk, state.posts, state.followers, state.follows, state.likes, state.saves, state.active, state.odd, state.gone, state.lives]);
    const writing = [...document.querySelectorAll("#page [contenteditable]")].some((b) => b.innerText.trim());
    if (drawn !== now && !(drawn && writing)) { drawn = now; document.querySelector("#page")?.remove(); document.querySelector("#who")?.remove(); document.body.append(el("main", { id: "page", style: "width:640px" }, page())); }
  }
  const was = document.querySelector("#news"), all = JSON.stringify([news, state.mentions, state.followers, state.follows]);
  if (was?.title !== all) { was?.remove(); if (news) document.body.append(el("div", { id: "news", title: all, style: "position:fixed;top:30px;right:0;width:360px;background:#eee;z-index:8" }, panel())); }
  if (chats) messages();
  if (host) live(host);
}
