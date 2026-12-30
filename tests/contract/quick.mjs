// For bridge_check.py, in front of a real runner: chance is always the same, and it waits a fraction as long.
const wait = globalThis.setTimeout, part = Number(process.env.LLMSELFBOT_WAITS);
Math.random = () => 0.5;
globalThis.setTimeout = (what, ms = 0, ...a) => wait(what, ms * part, ...a);
