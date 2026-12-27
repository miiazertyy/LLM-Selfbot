/**
 * Calls through the Discord app: what the program behind them says (app/voice/discordapp.py, callbot/src/bridge.rs),
 * and the few things the page works out from it. No state here, so tests/calls_logic.mjs can run it as it is.
 */
export type Talk = "named" | "normal" | "lots";
export type Command = { name: string; arg: string; about: string };
export type Voice = { id: string; file: string; name: string; lang: string; about: string; speaker?: number };
export type Act = { name: string; text: string; talks: Talk | null; whole_call: boolean };
export type Tune = { pitch: number; fx: string };
export type Made = { mix: { a: number; b: number; share: number } } | "style" | { piper: unknown };
export type Own = { id: string; name: string; about: string; kind: Made };
export type Step = { name: string; ok: boolean; help: string; fix: string | null };
export type Model = { id: string; name: string; provider: string; sees: boolean; efforts?: string[] };
export type Person = { id: number; name: string; discord: string; nick: string; account: string; heard: number; known: boolean };
export type InRoom = { id: string; name: string; known: boolean; avatar: string };
export type Line = {
  id: number; time: string; text: string; kind: "heard" | "said" | "asked" | "quiet" | "note";
  who?: string; person?: number; account?: string; by_you?: boolean; secs?: number; saw?: string | null; go?: string | null;
};
export type Settings = {
  name: string; aliases: string; persona: string; model: string; chatty: Talk; voice: string; speed: number; volume: number;
  ears: string; mouth: string; greet: boolean; greeting: string; effort: Record<string, string>;
  look: boolean; open_streams: boolean; react: boolean; people: boolean; discord: string; whole_call: boolean;
  voices: Own[]; tune: Record<string, Tune>; acts: Act[]; words: [string, string][]; never: string; ready: boolean;
};
export type State = {
  state: "off" | "loading" | "on" | "error"; detail: string; muted: boolean; thinking: boolean; talking: boolean;
  saying: string; on_for: number | null; steps: Step[]; ready: boolean; outputs: string[]; rang: string | null;
  on_call: unknown; have: string[]; downloads: Record<string, number | string>; trials: Record<string, true | string>;
  reloading: boolean; bringing: boolean; can_put_back: boolean;
  screen: { open: boolean; minimised: boolean; in_call: boolean; streams: { who: string; watched: boolean }[]; people: string[] };
};
export type Hello = {
  version: string; commands: Command[]; talk: [string, string][]; discords: [string, string][]; effects: [string, string][];
  acts: Act[]; voices: Voice[];
  /** What it is made of: name, what it does, who made it, licence, address. */
  credits?: [string, string, string, string, string][];
};

/** Its settings keep how much it talks under other names than /talk takes. */
export const TALK_NAMES: Record<Talk, string> = { named: "called", normal: "normal", lots: "lots" };
/** The natural voices, the only ones that can be mixed, share one download. */
export const NATURAL = "supertonic3";

export type Around = {
  commands: Command[]; talk: [string, string][]; models: Model[]; efforts: string[]; voices: Voice[]; acts: Act[];
  people: string[]; streams: string[];
};
export type Hint = { fill: string; show: string; about: string; /** Can run as it is. */ ready: boolean };

/** Without capitals or accents: "Zoé" is found by typing "zoe". */
export const plain = (s: string) => s.normalize("NFD").replace(/[\u0300-\u036f]/g, "").toLowerCase();

/** Every word typed is somewhere in the name; the ones that start with it first, then the shortest. */
function find<T>(list: T[], typed: string, name: (x: T) => string): T[] {
  const q = plain(typed).trim();
  const words = q.split(/\s+/).filter(Boolean);
  const hits = list.map((x) => ({ x, n: plain(name(x)) })).filter((h) => words.every((w) => h.n.includes(w)));
  if (words.length) hits.sort((a, b) => (a.n.startsWith(q) ? 0 : a.n.length) - (b.n.startsWith(q) ? 0 : b.n.length));
  return hits.map((h) => h.x);
}

/** What a line being typed could become: the commands, then what the picked one takes. Nothing for plain words. */
export function suggest(line: string, a: Around): Hint[] {
  if (!line.startsWith("/")) return [];
  const m = /^\/(\S*)(\s+)?(.*)$/s.exec(line);
  if (!m) return [];
  const [, name, gap, rest] = m;
  if (!gap) {
    return a.commands.filter((c) => c.name.startsWith(name.toLowerCase()))
      .map((c) => ({ fill: `/${c.name}${c.arg ? " " : ""}`, show: `/${c.name}`, about: c.arg ? `${c.about} (${c.arg})` : c.about,
                     ready: !c.arg }));
  }
  const cmd = name.toLowerCase();
  const pick = <T>(list: T[], n: (x: T) => string, about: (x: T) => string, tail = ""): Hint[] =>
    find(list, rest, n).slice(0, 12)
      .map((x) => ({ fill: `/${cmd} ${n(x)}${tail}`, show: n(x), about: about(x), ready: !tail }));
  switch (cmd) {
    case "model": return pick(a.models, (x) => x.name, (x) => x.provider + (x.sees ? ", sees pictures" : ""));
    case "effort": return pick(a.efforts, (x) => x, () => "");
    case "voice": return pick(a.voices, (x) => x.name, (x) => [x.lang, x.about].filter(Boolean).join(", "));
    case "talk": return pick(a.talk, (x) => x[0], (x) => x[1]);
    case "act": return pick(a.acts, (x) => x.name, (x) => x.text.slice(0, 80));
    case "watch": return pick(a.streams, (x) => x, () => "Streaming now");
    case "call": return rest.includes("=") ? [] : pick(a.people, (x) => x, () => "Then the nickname", " = ");
    default: return [];
  }
}

/** Lines of the same person one after another, under one name. */
export type Group = { id: number; mine: boolean; name: string; account: string; kind: Line["kind"]; time: string; lines: Line[] };
export function grouped(events: Line[], me: string): Group[] {
  const out: Group[] = [];
  for (const e of events) {
    const name = e.kind === "said" ? (e.by_you ? `${me}, from you` : me) : e.kind === "asked" ? "You asked" : e.who || "Someone";
    const last = out[out.length - 1];
    if (last && last.kind === e.kind && last.name === name && e.kind !== "quiet" && e.kind !== "note") {
      last.lines.push(e);
      continue;
    }
    out.push({ id: e.id, mine: e.kind === "said", name, account: e.account ?? "", kind: e.kind, time: e.time, lines: [e] });
  }
  return out;
}

/** Whether a voice can talk right now: its file is there. */
export const isHere = (v: Voice, have: string[]) => have.includes(v.file);

/** After "Listening": ", on for 12 min". Nothing in its first minute. */
export const onFor = (minutes: number | null) => (minutes ? `, on for ${minutes} min` : "");

/** A mix of two natural voices, ready to go in the settings. Its id is a file's name too: plain letters and numbers. */
export function newMix(a: number, b: number, name: string, seed: string): Own {
  const id = `own-${plain(name).replace(/[^a-z0-9]+/g, "-").replace(/^-+|-+$/g, "").slice(0, 24) || "mix"}-${seed.toLowerCase().replace(/[^a-z0-9]/g, "").slice(0, 6)}`;
  return { id, name, about: "", kind: { mix: { a, b, share: 0.5 } } };
}
export const mixOf = (o: Own | undefined) => (o && typeof o.kind === "object" && "mix" in o.kind ? o.kind.mix : null);

/** The one-line answer to "is it working?", from the state. */
export function headline(s: State | null, running: boolean): { text: string; tone: "good" | "warn" | "bad" | "off" } {
  if (!s || !running || s.state === "off") return { text: "Off", tone: "off" };
  if (s.state === "loading") return { text: s.detail || "Getting ready", tone: "warn" };
  if (s.state === "error") return { text: s.detail || "Something went wrong", tone: "bad" };
  if (s.screen.minimised) return { text: "Discord is minimised, so it can't see the call", tone: "warn" };
  if (!s.screen.open) return { text: "Waiting for the Discord app", tone: "warn" };
  if (!s.screen.in_call) return { text: "Waiting for a call", tone: "warn" };
  if (s.muted) return { text: "Listening, not answering", tone: "warn" };
  return { text: s.talking ? "Talking" : s.thinking ? "Thinking" : "Listening", tone: "good" };
}
