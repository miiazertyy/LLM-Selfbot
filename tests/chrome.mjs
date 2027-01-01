/**
 * A headless Chrome for the tests that read saved pages (reddit_logic.mjs, x_logic.mjs), driven over its own protocol
 * with nothing installed.
 *
 * On a busy machine of GitHub's it can take longer than 15 seconds to start, or end again at once (2027-01-01): it gets
 * three tries of 40 seconds, and a port of its own choosing each time.
 */
import { spawn } from "child_process";
import fs from "fs";
import os from "os";
import path from "path";
import { pathToFileURL } from "url";

const PLACES = [
  "C:/Program Files/Google/Chrome/Application/chrome.exe",
  "C:/Program Files (x86)/Google/Chrome/Application/chrome.exe",
  "/usr/bin/google-chrome", "/usr/bin/chromium", "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
];
const exe = PLACES.find((p) => fs.existsSync(p));
export const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

/** The page's address once Chrome is up, or "" when it ended or took too long. */
async function address(chrome, profile) {
  for (const until = Date.now() + 40000; Date.now() < until && chrome.exitCode === null && chrome.signalCode === null;) {
    await sleep(100);
    try {
      const port = fs.readFileSync(path.join(profile, "DevToolsActivePort"), "utf-8").split("\n")[0];
      const list = await (await fetch(`http://127.0.0.1:${port}/json/list`, { signal: AbortSignal.timeout(5000) })).json();
      const page = list.find((t) => t.type === "page");
      if (page) return page.webSocketDebuggerUrl;
    } catch { /* not up yet */ }
  }
  return "";
}

/** `{ send, run, open, stop }`, or null when this machine has no Chrome. `fixtures` is the folder open() opens from. */
export async function startChrome(fixtures) {
  if (!exe) return null;
  for (let attempt = 1; attempt <= 3; attempt++) {
    const profile = fs.mkdtempSync(path.join(os.tmpdir(), "page-logic-"));
    const chrome = spawn(exe, ["--headless=new", "--remote-debugging-port=0", `--user-data-dir=${profile}`, "--no-first-run",
                               "--window-size=1000,700", "--allow-file-access-from-files", "about:blank"], { stdio: "ignore" });
    let broke = "";
    chrome.on("error", (e) => { broke = String(e); });
    const end = async () => {
      chrome.kill();
      await sleep(400);
      try { fs.rmSync(profile, { recursive: true, force: true }); } catch { /* Chrome may hold it a moment */ }
    };
    const at = await address(chrome, profile);
    if (!at) {
      console.log(`  (Chrome did not start, try ${attempt}: ${broke || `exit ${chrome.exitCode ?? chrome.signalCode ?? "none, too slow"}`})`);
      await end();
      continue;
    }
    const ws = new WebSocket(at);
    await new Promise((r, no) => { ws.addEventListener("open", r); ws.addEventListener("error", () => no(new Error("Chrome would not talk"))); });
    let id = 0;
    const waiting = new Map();
    ws.addEventListener("message", (m) => {
      const msg = JSON.parse(m.data);
      if (msg.id && waiting.has(msg.id)) { waiting.get(msg.id)(msg); waiting.delete(msg.id); }
    });
    const send = (method, params = {}) =>
      new Promise((r) => { const n = ++id; waiting.set(n, r); ws.send(JSON.stringify({ id: n, method, params })); });
    const run = async (expression) => {
      const r = await send("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true });
      if (r.result?.exceptionDetails) throw new Error(r.result.exceptionDetails.exception?.description || "threw");
      return r.result?.result?.value;
    };
    const open = async (file) => {
      await send("Page.enable");
      await send("Page.navigate", { url: pathToFileURL(path.join(fixtures, file)).href });
      // Until it is all there, not a set time: a busy Windows runner took longer than 900 ms (2026-12-28).
      const there = `location.href.endsWith(${JSON.stringify(file)}) && document.readyState === "complete"`;
      for (let i = 0; i < 150 && !(await run(there).catch(() => false)); i++) await sleep(100);
      await sleep(200);
    };
    return { send, run, open, stop: async () => { ws.close(); await end(); } };
  }
  throw new Error("Chrome did not start in three tries");
}
