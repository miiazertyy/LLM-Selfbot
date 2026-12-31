/**
 * Linking a WhatsApp number, and staying connected, run for real against a stand-in for the baileys package.
 *
 * The stand-in is as strict as the package is, because each of these once went wrong without anything saying so: it
 * never opens a second connection by itself, it has no connection to ask a code on until WhatsApp has offered a QR
 * code, WhatsApp closes the first connection as soon as the phone agrees, and with a code it refuses a device whose
 * system has a made-up name. What it does on each connection is a line of STORY.
 */
import { execFile } from "child_process";
import fs from "fs";
import os from "os";
import path from "path";
import { fileURLToPath, pathToFileURL } from "url";

const HERE = path.dirname(fileURLToPath(import.meta.url));
const FROM = path.resolve(HERE, "..", "app", "platforms", "snapchat");
const DIR = fs.mkdtempSync(path.join(os.tmpdir(), "wa-connection-"));
const PACKAGE = path.join(DIR, "node_modules", "baileys");

let pass = 0;
const failed = [];
function check(name, cond, extra = "") {
  if (cond) { pass++; console.log(`  PASS  ${name}`); }
  else { failed.push(name); console.log(`  FAIL  ${name}${extra ? `  [${extra}]` : ""}`); }
}

fs.mkdirSync(PACKAGE, { recursive: true });
fs.writeFileSync(path.join(DIR, "package.json"), '{"type":"module"}');
fs.writeFileSync(path.join(PACKAGE, "package.json"), '{"name":"baileys","type":"module","main":"index.js"}');
for (const f of ["whatsapp_link.js", "whatsappbot.js", "runner_core.js"]) fs.copyFileSync(path.join(FROM, f), path.join(DIR, f));
fs.writeFileSync(path.join(PACKAGE, "index.js"), `
import { EventEmitter } from "events";
import fs from "fs";
import path from "path";
export const made = [];
export const story = { lines: JSON.parse(process.env.STORY || "[]") };
export const Browsers = { appropriate: (name) => ["Ubuntu", name, "22.04.4"] };
export const fetchLatestBaileysVersion = async () => ({ version: [2, 3000, 1] });
export async function useMultiFileAuthState(dir) {
  const file = path.join(dir, "creds.json");
  const creds = fs.existsSync(file) ? JSON.parse(fs.readFileSync(file, "utf8")) : {};
  return { state: { creds, keys: {} }, saveCreds: async () => {
    await new Promise((r) => setTimeout(r, 30));
    fs.writeFileSync(file, JSON.stringify(creds));
  } };
}
export default function makeWASocket(config) {
  const ev = new EventEmitter();
  const { creds } = config.auth;
  let open = false, code;
  const sock = { ev, config, user: undefined, asked: new Promise((r) => { code = r; }),
    end() { open = false; ev.removeAllListeners(); },
    async requestPairingCode(number) {
      if (!open) throw new Error("Connection Closed");
      if (!["Ubuntu", "Windows", "Mac OS"].includes(config.browser[0])) throw new Error("bad-request");
      setTimeout(code, 20);
      return "ABCD1234";
    },
    signalRepository: { lidMapping: { getPNForLID: async (jid) => (jid === "777777777@lid" ? "447700900777:0@s.whatsapp.net" : null) } } };
  made.push(sock);
  const steps = story.lines.shift() || [];
  const close = (statusCode) => { open = false; ev.emit("connection.update", { connection: "close", lastDisconnect: { error: { output: { statusCode } } } }); ev.removeAllListeners(); };
  sock.close = close;
  process.nextTick(async () => {
    ev.emit("connection.update", { connection: "connecting" });
    for (const [what, with_] of steps) {
      await new Promise((r) => setTimeout(r, 10));
      if (what === "qr") { open = true; ev.emit("connection.update", { qr: with_ }); }
      if (what === "typed") await sock.asked;
      if (what === "yes") { creds.me = { id: with_, name: "Alicia", lid: "111111111:3@lid" }; ev.emit("creds.update", creds); ev.emit("connection.update", { isNewLogin: true }); }
      if (what === "in") {
        if (!creds.me) { close(401); return; }
        open = true; sock.user = creds.me; ev.emit("connection.update", { connection: "open" });
      }
      if (what === "close") { close(with_); return; }
    }
  });
  return sock;
}
`);

const wait = (ms) => new Promise((r) => setTimeout(r, ms));

/** The linking script, run as the app runs it: everything it said, a line of JSON each, and the keys it left. */
function link(way, story, more = {}) {
  const auth = fs.mkdtempSync(path.join(DIR, "auth-"));
  return new Promise((done) => {
    const env = { ...process.env, STORY: JSON.stringify(story), WHATSAPP_LINK_AUTH: auth, WHATSAPP_LINK_WAY: way,
                  WHATSAPP_LINK_NUMBER: way === "code" ? "447711111111" : "", WHATSAPP_LINK_TIMEOUT_MS: "20000",
                  WHATSAPP_PROXY: "", ...more };
    const p = execFile(process.execPath, [path.join(DIR, "whatsapp_link.js")], { env, timeout: 30000 }, (_err, out) => {
      const file = path.join(auth, "creds.json");
      done({ said: String(out).split("\n").filter((l) => l.startsWith("{")).map((l) => JSON.parse(l)),
             keys: fs.existsSync(file) ? JSON.parse(fs.readFileSync(file, "utf8")) : null });
    });
    p.stdin.on("error", () => {});
  });
}

try {
  const ME = "447711111111:5@s.whatsapp.net";
  const [code, qr, slow, no, dropped, late] = await Promise.all([
    link("code", [[["qr", "Q1"], ["typed"], ["yes", ME], ["close", 515]], [["in"]]]),
    link("qr", [[["qr", "Q1"], ["qr", "Q2"], ["yes", ME], ["close", 515]], [["in"]]]),
    link("qr", [[["qr", "Q1"], ["close", 408]], [["qr", "Q3"], ["yes", ME], ["close", 515]], [["close", 428]], [["in"]]]),
    link("qr", [[["qr", "Q1"], ["close", 401]]]),
    link("code", [[["qr", "Q1"], ["typed"], ["close", 428]]]),
    link("qr", [[["qr", "Q1"]]], { WHATSAPP_LINK_TIMEOUT_MS: "600" }),
  ]);
  const last = (r) => r.said[r.said.length - 1] || {};
  console.log("== linking ==");
  check("with a code: it is given, and the link is finished on a second connection",
        code.said.some((s) => s.code === "ABCD-1234") && last(code).linked === true && last(code).number === "447711111111",
        JSON.stringify(code.said));
  check("and the keys are on the disk by then", code.keys?.me?.id === ME, JSON.stringify(code.keys));
  check("with a code, no QR code is shown as well", !code.said.some((s) => s.qr));
  check("with a QR code: each new one is shown, and it is linked under the number the phone has",
        JSON.stringify(qr.said.filter((s) => s.qr).map((s) => s.qr)) === '["Q1","Q2"]' && last(qr).number === "447711111111"
        && last(qr).name === "Alicia", JSON.stringify(qr.said));
  check("when the QR codes run out there are more, and a connection lost at the last step is made again",
        slow.said.some((s) => s.qr === "Q3") && last(slow).linked === true, JSON.stringify(slow.said));
  check("refused is said, not tried again", /refused/.test(last(no).error || ""), JSON.stringify(no.said));
  check("a code whose connection is gone is said to be no good any more", /code doesn't work/.test(last(dropped).error || ""),
        JSON.stringify(dropped.said));
  check("and nobody waits for ever", /Timed out/.test(last(late).error || ""), JSON.stringify(late.said));

  console.log("\n== staying connected ==");
  const { made, story } = await import(pathToFileURL(path.join(PACKAGE, "index.js")).href);
  const m = await import(pathToFileURL(path.join(DIR, "whatsappbot.js")).href);
  fs.mkdirSync(path.join(DIR, "config", "whatsapp-447711111111-auth"), { recursive: true });
  fs.writeFileSync(path.join(DIR, "config", "whatsapp-447711111111-auth", "creds.json"), JSON.stringify(code.keys));
  story.lines = [[["in"]], [["close", 428]], [["in"]], [["in"]]];
  const bot = new m.default({ number: "447711111111", dataDir: DIR });
  const states = [], got = [], calls = [];
  bot.onState = (s) => states.push(s);
  bot.onMessage = (msg) => got.push(msg);
  bot.onCall = (c) => calls.push(c);
  await bot.connect();
  await wait(100);
  check("it connects", bot.live && states.join() === "ready" && bot.me === "447711111111", states.join());
  made[0].close(515);
  await wait(200);
  check("a connection that closes is opened again", made.length === 2 && !bot.live && states.join() === "ready,logged-out", states.join());
  await wait(2300);
  check("and again, a little later each time, until it is back", made.length === 3 && bot.live && states.at(-1) === "ready", states.join());
  check("not faster than that", m.waitBefore(0) === 2000 && m.waitBefore(3) === 16000 && m.waitBefore(50) === 60000);

  console.log("\n== people whose number WhatsApp hides ==");
  const say = (key, message, more = {}) => ({ key: { id: `M${Math.random()}`, fromMe: false, ...key }, message, pushName: "Theo", ...more });
  made[2].ev.emit("messages.upsert", { type: "notify", messages: [
    say({ remoteJid: "555555555@lid", remoteJidAlt: "447700900123@s.whatsapp.net" }, { conversation: "beside it" }),
    say({ remoteJid: "777777777@lid" }, { conversation: "known from before" }),
    say({ remoteJid: "888888888@lid" }, { conversation: "never told" }),
    say({ remoteJid: "777777777@lid", remoteJidAlt: ME, fromMe: true }, { conversation: "from the phone" }),
    say({ remoteJid: "120363045@g.us", participant: "555555555@lid", participantAlt: "447700900123@s.whatsapp.net" },
        { extendedTextMessage: { text: "@111111111 you there?", contextInfo: { mentionedJid: ["111111111@lid"] } } }),
    say({ remoteJid: "120363045@g.us", participant: "888888888@lid" },
        { extendedTextMessage: { text: "yes", contextInfo: { participant: "111111111@lid", quotedMessage: { conversation: "is it?" } } } }),
    say({ remoteJid: "status@broadcast", participant: "777777777@lid" }, { conversation: "at the beach" }),
  ] });
  await wait(50);
  const [beside, before, never, phone, at, answer, status] = got;
  check("the number beside it is who it is", beside?.chat === "wa_447700900123" && beside.author === "447700900123", JSON.stringify(beside));
  check("and so is the one WhatsApp said before", before?.chat === "wa_447700900777", JSON.stringify(before));
  check("without one they still have a chat, and an answer goes back to them",
        never?.chat === "wa_0888888888" && m.CHAT_ID.test(never.chat) && m.jidOf(never.chat) === "888888888@lid", JSON.stringify(never));
  check("what is written on the phone is in the other person's chat, not its own", phone?.mine && phone.chat === "wa_447700900777",
        JSON.stringify(phone));
  check("they arrive in the order they were said", got.map((g) => g.text).join("|").startsWith("beside it|known from before|never told"));
  check("an @ at it in a group is for it", at?.author === "447700900123" && m.forUs(at, "Alicia", bot.me), JSON.stringify(at));
  check("and so is an answer to what it said there", answer?.author === "0888888888" && m.forUs(answer, "Alicia", bot.me), JSON.stringify(answer));
  check("a status is still nobody's chat", status?.status === true && status.chat === "" && status.author === "447700900777", JSON.stringify(status));
  check("what goes back to WhatsApp to react or answer is the message's own key", beside?.key.remoteJid === "555555555@lid");
  made[2].ev.emit("call", [{ id: "C1", status: "offer", from: "555555555@lid", callerPn: "447700900123@s.whatsapp.net" },
                           { id: "C1", status: "terminate", from: "555555555@lid" }]);
  check("a call is one from the person, declined under the id it came with",
        calls.length === 1 && calls[0].from === "447700900123" && calls[0].jid === "555555555@lid", JSON.stringify(calls));

  console.log("\n== and when to stop ==");
  made[2].close(401);
  await wait(100);
  check("a phone that unlinked it is not knocked at again", states.at(-1) === "needs-you" && bot.gone && made.length === 3, states.join());
  story.lines = [[["in"]]];
  const other = new m.default({ number: "447711111111", dataDir: DIR });
  await other.connect();
  await wait(50);
  await other.close();
  made.at(-1).close(428);
  await wait(50);
  check("closed on purpose stays closed", other.ended && !other.timer, String(other.timer));
} finally {
  fs.rmSync(DIR, { recursive: true, force: true });
}

console.log(`\n${pass} passed, ${failed.length} failed`);
process.exit(failed.length ? 1 : 0);
