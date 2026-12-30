// Given to Node before a platform's runner: says what the runner was started with, and only stays then.
import fs from "node:fs";
import path from "node:path";

const program = path.basename(process.argv[1] || "");
if (program.endsWith("_runner.js")) {
  const to = process.env.SHOWS_ENV;
  const own = Object.entries(process.env).filter(([k]) => /^(SNAP|WHATSAPP|PUPPETEER)_/.test(k));
  fs.writeFileSync(`${to}.new`, JSON.stringify({ program, at: fs.realpathSync(process.cwd()), env: Object.fromEntries(own) }));
  fs.renameSync(`${to}.new`, to);
  if (process.env.LLMSELFBOT_HELD) process.stdin.on("end", () => process.exit(0)).resume();
  setInterval(() => {}, 1e6);
  await new Promise(() => {});
}
