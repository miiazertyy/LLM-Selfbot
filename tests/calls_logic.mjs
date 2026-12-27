/**
 * The Calls page's own thinking (webui/src/lib/calls/logic.ts): what a typed / could become, who said what under one
 * name, a mix of two voices, and the one line saying whether it works.
 */
import { plain, suggest, grouped, newMix, mixOf, headline, isHere } from "../webui/src/lib/calls/logic.ts";

let failed = 0;
const check = (name, ok, got) => {
  console.log(`  ${ok ? "PASS" : "FAIL"}  ${name}${ok || got === undefined ? "" : `  [${JSON.stringify(got)}]`}`);
  if (!ok) failed++;
};
const a = {
  commands: [["stop", ""], ["voice", "name"], ["volume", "0 to 100"], ["call", "who = nickname"], ["ask", "question"]]
    .map(([name, arg]) => ({ name, arg, about: `does ${name}` })),
  talk: [["called", "x"], ["lots", "y"]], models: [{ id: "m1", name: "GPT Big Fast", provider: "OpenAI", sees: true }, { id: "m2", name: "Fast", provider: "X", sees: false }],
  efforts: ["low"], voices: [{ id: "v", name: "Zoé", lang: "Natural", about: "woman" }], acts: [], people: ["Max", "Élodie"], streams: ["Max"],
};
const shows = (l) => suggest(l, a).map((h) => h.show);
check("plain words suggest nothing", suggest("hello /voice", a).length === 0);
check("a / lists every command", shows("/").length === 5);
check("then the ones it could be", shows("/vo").join() === "/voice,/volume", shows("/vo"));
check("one that takes nothing can run as it is, another waits for it",
  suggest("/st", a)[0].ready && !suggest("/vo", a)[0].ready && suggest("/vo", a)[0].fill === "/voice ");
check("accents and capitals don't matter", shows("/voice zoe").join() === "Zoé" && plain("ÉlodIE") === "elodie");
check("the closest name first", shows("/model fast").join() === "Fast,GPT Big Fast", shows("/model fast"));
check("every word typed counts", shows("/model gpt fast").join() === "GPT Big Fast");
check("a nickname is typed after the =", suggest("/call elo", a)[0].fill === "/call Élodie = " && suggest("/call Max = x", a).length === 0);
check("a question suggests nothing", suggest("/ask what time is it", a).length === 0);

const g = grouped([
  { id: 1, kind: "heard", who: "Max", text: "a", time: "" }, { id: 2, kind: "heard", who: "Max", text: "b", time: "" },
  { id: 3, kind: "said", text: "c", time: "" }, { id: 4, kind: "said", by_you: true, text: "d", time: "" },
  { id: 5, kind: "note", text: "n", time: "" }, { id: 6, kind: "note", text: "n2", time: "" }, { id: 7, kind: "heard", who: "", text: "e", time: "" },
], "Ana");
check("what one person says in a row is under one name", g[0].lines.length === 2 && g[0].name === "Max");
check("its own words, and the ones you had it say, apart", g[1].name === "Ana" && g[2].name === "Ana, from you" && g[1].mine);
check("notes stay one by one, and a voice it doesn't know is someone", g.length === 6 && g[5].name === "Someone", g.map((x) => x.name));

const mix = newMix(1, 3, "Élo & Zoé !!", "AB-12-zz-99");
check("a mix's id can be a file's name", /^own-[a-z0-9-]{1,40}$/.test(mix.id) && mix.id.startsWith("own-elo-zoe-"), mix.id);
check("and holds both voices", mixOf(mix).a === 1 && mixOf(mix).b === 3 && mixOf({ ...mix, kind: "style" }) === null);
check("a name with no letters still gets one", /^own-mix-/.test(newMix(1, 2, "★", "abc").id));
check("a voice is there when its file is", isHere({ file: "x" }, ["x"]) && !isHere({ file: "y" }, ["x"]));

const st = (over = {}, screen = {}) => ({ state: "on", detail: "", muted: false, thinking: false, talking: false, ...over,
  screen: { open: true, minimised: false, in_call: true, streams: [], people: [], ...screen } });
check("off", headline(null, false).text === "Off" && headline(st(), false).tone === "off");
check("what is missing is said before anything else", headline(st({}, { minimised: true })).tone !== "good"
  && headline(st({}, { in_call: false }), true).text === "Waiting for a call" && headline(st({}, { open: false }), true).text === "Waiting for the Discord app");
check("then what it is doing", headline(st({ thinking: true }), true).text === "Thinking" && headline(st({ talking: true, thinking: true }), true).text === "Talking"
  && headline(st({ muted: true }), true).text === "Listening, not answering" && headline(st(), true).tone === "good");
check("a problem in its own words", headline(st({ state: "error", detail: "No speaker" }), true).text === "No speaker");
console.log(failed ? `\n${failed} failed` : "\nall passed");
process.exit(failed ? 1 : 0);
