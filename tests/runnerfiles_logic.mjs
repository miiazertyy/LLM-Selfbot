/**
 * The files the Node runners share with the bridge (writeJson and putInPlace in app/platforms/snapchat/runner_core.js):
 * Windows refuses to replace one while something reads it. One such moment lost an account's "ready", and the page said
 * "starting" for as long as it ran.
 */
import fs from "fs";
import os from "os";
import path from "path";
import { writeJson } from "../app/platforms/snapchat/runner_core.js";

let pass = 0, fail = 0;
const check = (name, ok, detail = "") => {
  console.log(`  ${ok ? "PASS" : "FAIL"}  ${name}${ok ? "" : `  [${detail}]`}`);
  ok ? pass++ : fail++;
};
const dir = fs.mkdtempSync(path.join(os.tmpdir(), "runnerfiles-"));
const file = path.join(dir, "state.json");
const holds = () => JSON.parse(fs.readFileSync(file, "utf-8")).state;
const real = fs.renameSync;
let refusals = 0, asked = 0;
fs.renameSync = (from, to) => {
  asked++;
  if (refusals-- > 0) throw Object.assign(new Error("in use"), { code: "EPERM" });
  return real(from, to);
};

writeJson(file, { state: "starting" });
check("a file is written whole", holds() === "starting" && asked === 1, asked);

refusals = 3; asked = 0;
writeJson(file, { state: "ready" });
check("refused for a moment, it is tried again", holds() === "ready" && asked === 4, `${holds()}, ${asked}`);

refusals = Infinity;
let why = "";
try { writeJson(file, { state: "gone" }); } catch (e) { why = e.code; }
check("refused for good, it says so and the old one is whole", why === "EPERM" && holds() === "ready", why);
check("and nothing is left beside it", fs.readdirSync(dir).join() === "state.json", fs.readdirSync(dir).join());

fs.renameSync = real;
fs.rmSync(dir, { recursive: true, force: true });
console.log(`\n${pass} passed, ${fail} failed`);
process.exit(fail ? 1 : 0);
