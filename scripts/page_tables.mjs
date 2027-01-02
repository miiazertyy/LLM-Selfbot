/**
 * What the Rust app reads the socials' pages with, written from the Node runners' own code: the functions that run inside a
 * page, the list of what to look for, and the words a site puts on things. There is one of each that way, and a page that
 * changed is corrected in one place.
 *
 *   node scripts/page_tables.mjs          writes rust/src/sites/<platform>.json
 *   node scripts/page_tables.mjs check    says whether they are up to date
 */
import fs from "fs";
import path from "path";
import { fileURLToPath } from "url";

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const BOTS = path.join(ROOT, "app", "platforms", "snapchat");
const SITES = { reddit: "redditbot.js", x: "xbot.js", instagram: "instagrambot.js", tiktok: "tiktokbot.js" };

/** What browser.js asks a page with: whether a check is on the screen. */
async function shared() {
  const { checkShown } = await load("browser.js", /^import[\s\S]*?;$|^puppeteer\.use\(.*$/gm);
  return { checkShown: small(await checkShown({ evaluate: async (f) => f }, [])) };
}

/** A bot without what it imports: none of that is needed to read its functions, and Puppeteer may not be installed. */
async function load(file, without = /^import[\s\S]*?from "\.\/[a-z_]+\.js";$/gm) {
  const code = fs.readFileSync(path.join(BOTS, file), "utf-8").replace(/\r\n/g, "\n").replace(without, "");
  return import(`data:text/javascript;base64,${Buffer.from(code).toString("base64")}`);
}

/** A function as it is sent to a page: without what is only there for who reads the code. */
function small(f) {
  const out = f.toString().split("\n").map((l) => l.trim()).filter((l) => l && !l.startsWith("//")).join("\n");
  const same = (code) => Function(`return (${code})`)().toString().replace(/\s+/g, "");
  if (same(out) !== f.toString().replace(/^\s*\/\/.*$/gm, "").replace(/\s+/g, "")) throw new Error(`${f.name} would not be the same`);
  return out;
}

const said = (re) => [re.source, re.flags];

async function table(file) {
  const bot = await load(file);
  const run = Object.entries(bot).filter(([name, f]) => typeof f === "function" && name.endsWith("InPage"));
  return {
    run: Object.fromEntries(run.map(([name, f]) => [name.slice(0, -"InPage".length), small(f)])),
    sel: bot.SEL,
    say: Object.fromEntries(Object.entries(bot.SAY).map(([name, re]) => [name, said(re)])),
    warnings: bot.WARNINGS.map(([re, line]) => [...said(re), line]),
  };
}

let old = 0;
for (const [id, file] of [["shared", "browser.js"], ...Object.entries(SITES)]) {
  const to = path.join(ROOT, "rust", "src", "sites", `${id}.json`);
  const now = JSON.stringify(id === "shared" ? await shared() : await table(file), null, 1) + "\n";
  const was = fs.existsSync(to) ? fs.readFileSync(to, "utf-8").replace(/\r\n/g, "\n") : "";
  if (was === now) continue;
  old += 1;
  if (process.argv[2] === "check") console.error(`rust/src/sites/${id}.json is not what ${file} says: node scripts/page_tables.mjs`);
  else fs.writeFileSync(to, now);
}
if (process.argv[2] === "check") process.exitCode = old ? 1 : 0;
else console.log(`${old} written`);
