/**
 * The Calls page's line to the program behind it: one WebSocket (app/web/routes/callapp_routes.py), a snapshot first and
 * then each change. Open only while the page is, since the program closes once nobody needs it.
 */
import { play } from "../uisound";
import { toast } from "../stores";
import type { Hello, InRoom, Line, Model, Person, Settings, State, Voice } from "./logic";

const KEEP = 300;

export class CallLive {
  connected = $state(false);
  running = $state(false);
  whyNot = $state("");
  error = $state("");
  account = $state("");
  /** The id LLM-Selfbot's own model goes by there. */
  ours = $state("");
  hello = $state.raw<Hello | null>(null);
  state = $state.raw<State | null>(null);
  settings = $state.raw<Settings | null>(null);
  own = $state.raw<Voice[]>([]);
  people = $state.raw<Person[]>([]);
  room = $state.raw<InRoom[]>([]);
  models = $state.raw<Model[]>([]);
  /** Why OpenCode's models could not be read, when they were asked for. */
  modelsError = $state("");
  events = $state.raw<Line[]>([]);
  level = $state.raw({ call: 0, bot: 0 });
  /** Whose tile is lit in Discord. */
  ringed = $state.raw<string[]>([]);
  picture = $state.raw<{ who: string; jpeg: string } | null>(null);
  /** The page the program wants open, after a command that leads somewhere. */
  opened = $state("");

  #ws: WebSocket | null = null;
  #again = 0;
  #closed = false;
  #look = { on: false, picture: false };

  open() {
    this.#closed = false;
    const ws = new WebSocket(`${location.protocol === "https:" ? "wss" : "ws"}://${location.host}/api/callapp/ws`);
    this.#ws = ws;
    ws.onopen = () => {
      this.connected = true;
      this.look(this.#look.on, this.#look.picture);
    };
    ws.onmessage = (e) => this.#take(JSON.parse(e.data));
    ws.onclose = () => {
      if (this.#ws !== ws) return;
      this.connected = false;
      if (!this.#closed) this.#again = window.setTimeout(() => this.open(), 1500);
    };
  }

  close() {
    this.#closed = true;
    clearTimeout(this.#again);
    this.#ws?.close();
    this.#ws = null;
  }

  send(msg: Record<string, unknown>) {
    if (this.#ws?.readyState === WebSocket.OPEN) this.#ws.send(JSON.stringify(msg));
  }

  set(settings: Partial<Settings>) {
    // On the page at once; what comes back is what was kept.
    if (this.settings) this.settings = { ...this.settings, ...settings };
    this.send({ t: "set", settings });
  }

  cmd(line: string) {
    this.send({ t: "cmd", line });
  }

  /** Levels and pictures are only made while they are on screen. */
  look(on: boolean, picture: boolean) {
    this.#look = { on, picture };
    if (!picture) this.picture = null;
    this.send({ t: "look", on, picture });
  }

  #take(m: any) {
    switch (m.t) {
      case "snapshot":
        this.running = !!m.running;
        this.whyNot = m.why_not ?? "";
        this.error = m.error ?? "";
        this.account = m.account ?? "";
        this.ours = m.model ?? "";
        this.hello = m.hello ?? null;
        this.state = m.state ?? null;
        this.#settings(m.settings);
        this.people = m.people?.list ?? [];
        this.room = m.room ?? [];
        this.#models(m.models);
        this.events = m.events ?? [];
        break;
      case "hello": this.hello = m; break;
      case "state": this.state = m; break;
      case "settings": this.#settings(m); break;
      case "people": this.people = m.list ?? []; break;
      case "room": this.room = m.room ?? []; break;
      case "models": this.#models(m); break;
      case "event": this.events = [...this.events, m as Line].slice(-KEEP); break;
      case "level": this.level = { call: m.call ?? 0, bot: m.bot ?? 0 }; break;
      case "ringed": this.ringed = [m.who ?? []].flat(); break;
      case "picture": this.picture = m.jpeg ? { who: m.who, jpeg: m.jpeg } : null; break;
      case "open": this.opened = m.page ?? ""; break;
      case "account": this.account = m.account ?? ""; break;
      case "error":
        play("err");
        toast(m.text || "That did not work.", "err");
        break;
    }
  }

  #settings(m: any) {
    this.settings = m?.settings ?? null;
    this.own = m?.voices ?? [];
  }

  #models(m: any) {
    this.modelsError = m?.error || m?.opencode || "";
    if (m?.list) this.models = m.list;
  }
}
