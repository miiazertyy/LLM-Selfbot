// What the made-up sites draw with (web_there.py): drawn anew out of the state whenever that changes. What somebody is writing stays
// where it is. Each of them has a `draws`, and says how it tells that something went wrong: `tells`.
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

async function does(what, with_) {
  const r = await (await fetch("/there/do", { method: "POST", body: JSON.stringify({ do: what, ...with_ }) })).json();
  if (r.says) tells(r.says);
  return r;
}

// Somewhere to write, whose button wakes up when there is something to send. `sends` says whether it went.
// A file takes `slow` ms to go up, and nothing is sent before.
function writes(button, sends, { files = [], slow = 0, ...with_ } = {}) {
  const box = el("div", { contenteditable: "true", role: "textbox", style: "min-height:20px;width:300px;border:1px solid", ...with_ });
  let up = 0;
  const go = async () => { if (button.disabled) return; button.disabled = true; if (await sends(box.innerText.trim())) box.innerText = ""; wakes(); };
  const wakes = () => { button.disabled = up > 0 || !box.innerText.trim() && !files.some((f) => f.files.length); };
  box.addEventListener("input", () => setTimeout(wakes, 30));
  for (const f of files) f.addEventListener("change", () => { up++; wakes(); setTimeout(() => { up--; wakes(); }, slow); });
  button.addEventListener("click", go);
  wakes();
  return { box, go };
}

function runs() {
  draws();
  addEventListener("popstate", draws);
  (async () => {
    for (;;) {
      try { state = await (await fetch(`/there/wait?n=${state.version}`)).json(); draws(); } catch { await new Promise((r) => setTimeout(r, 300)); }
    }
  })();
}
