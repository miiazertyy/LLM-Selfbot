<script lang="ts">
  /**
   * Its voice: picked, tuned (higher, lower, through a phone), mixed out of two others, or brought in a file. Hearing one
   * plays it on this PC, never in the call.
   */
  import { ask } from "../ask";
  import { api } from "../api";
  import { play } from "../uisound";
  import { springValue } from "../spring";
  import { toast } from "../stores";
  import { saveTextFile } from "../window";
  import Button from "../components/Button.svelte";
  import Icon from "../components/Icon.svelte";
  import Segmented from "../components/Segmented.svelte";
  import Select from "../components/Select.svelte";
  import type { CallLive } from "./live.svelte";
  import { isHere, mixOf, NATURAL, newMix, type Own, type Tune, type Voice } from "./logic";

  let { live, bring }: { live: CallLive; bring: () => void } = $props();

  const s = $derived(live.settings);
  const have = $derived(live.state?.have ?? []);
  const downloads = $derived(live.state?.downloads ?? {});
  const voices = $derived([...(live.hello?.voices ?? []), ...live.own]);
  const naturals = $derived((live.hello?.voices ?? []).filter((v) => v.file === NATURAL));
  const groups = $derived([
    { name: "Yours", list: live.own },
    ...["Natural", "French", "English"].map((lang) => ({ name: lang, list: (live.hello?.voices ?? []).filter((v) => v.lang === lang) })),
  ].filter((g) => g.list.length));

  const tune = $derived<Tune>(s?.tune[s.voice] ?? { pitch: 0, fx: "none" });
  const mine = $derived<Own | undefined>(s?.voices.find((o) => o.id === s.voice));
  const mix = $derived(mixOf(mine));
  const current = $derived(voices.find((v) => v.id === s?.voice));

  // What a slider shows while it is held; sent when it is let go.
  let held = $state<Record<string, number>>({});
  const at = (k: string, v: number) => held[k] ?? v;
  function letGo(k: string, then: (v: number) => void) {
    return (e: Event) => {
      const v = parseFloat((e.target as HTMLInputElement).value);
      play("tick");
      then(v);
      delete held[k];
    };
  }
  const hold = (k: string) => (e: Event) => (held[k] = parseFloat((e.target as HTMLInputElement).value));
  const fill = (v: number, a: number, b: number) => `--fill: ${Math.round(((v - a) / (b - a)) * 100)}%`;

  function pick(v: Voice) {
    if (!isHere(v, have)) return get(v);
    play("select");
    live.set({ voice: v.id });
  }
  function get(v: Voice) {
    if (typeof downloads[v.file] === "number") return;
    play("tap");
    live.send({ t: "get_voice", file: v.file });
  }
  const hear = (id: string) => live.send({ t: "preview", voice: id, settings: {} });
  const setTune = (t: Partial<Tune>) => s && live.set({ tune: { ...s.tune, [s.voice]: { ...tune, ...t } } });
  const setMix = (m: Partial<{ a: number; b: number; share: number }>) =>
    s && mix && live.set({ voices: s.voices.map((o) => (o.id === s.voice ? { ...o, kind: { mix: { ...mix, ...m } } } : o)) });
  const rename = (name: string) =>
    s && name.trim() && live.set({ voices: s.voices.map((o) => (o.id === s.voice ? { ...o, name: name.trim() } : o)) });

  function make() {
    if (!s) return;
    play("ok");
    const a = current?.file === NATURAL && current.speaker !== undefined && !mine ? current.speaker : 1;
    const own = newMix(a, a === 3 ? 1 : 3, "My mix", crypto.randomUUID());
    live.set({ voices: [...s.voices, own], voice: own.id });
  }
  async function drop(v: Voice) {
    if (!(await ask(`Remove ${v.name}?`, { yes: "Remove", danger: true, detail: "Save it to a file first if you want it back later." }))) return;
    play("delete");
    live.send({ t: "drop_voice", id: v.id });
  }
  async function save(v: Voice) {
    try {
      const f = await api.callappExport("voice", v.id);
      const where = await saveTextFile(f.name, f.text);
      if (where) toast(`Saved ${f.name}.`, "ok");
    } catch (e: any) {
      toast(e?.message || "It could not be saved.", "err");
    }
  }
  const options = $derived(naturals.map((v) => ({ value: v.speaker ?? 0, label: v.name, hint: v.about, badge: true })));
</script>

{#if s}
  <div class="cv">
    <section class="glass cv-now">
      <header>
        <div class="min-w-0 flex-1">
          {#if mine}
            <input class="cv-name" value={mine.name} maxlength="30" aria-label="This voice's name" spellcheck="false"
                   onchange={(e) => rename((e.target as HTMLInputElement).value)} />
          {:else}<h3>{current?.name ?? "No voice"}</h3>{/if}
          <p>{current?.about ?? "Pick one below."}</p>
        </div>
        <Button kind="ghost" size="sm" onclick={() => hear(s.voice)}><Icon name="play" size={12} /> Hear it</Button>
        {#if current?.file === NATURAL}
          <Button kind="ghost" size="sm" onclick={() => save(current)}><Icon name="download" size={12} /> Save it</Button>
        {/if}
      </header>
      {#if mix}
        <div class="cv-mix">
          <Select value={mix.a} {options} onchange={(v) => setMix({ a: Number(v) })} />
          <div class="cv-row" data-slider-row>
            <input type="range" class="slider" min="0" max="1" step="0.05" value={at("share", mix.share)}
                   style={fill(at("share", mix.share), 0, 1)} aria-label="How much of the second voice" use:springValue
                   oninput={hold("share")} onchange={letGo("share", (share) => setMix({ share }))} />
            <span class="slider-value">{Math.round(at("share", mix.share) * 100)}%</span>
          </div>
          <Select value={mix.b} {options} onchange={(v) => setMix({ b: Number(v) })} />
        </div>
      {/if}
      <div class="cv-row" data-slider-row>
        <span>Volume</span>
        <input type="range" class="slider" min="0" max="100" step="1" value={at("volume", s.volume)} style={fill(at("volume", s.volume), 0, 100)}
               aria-label="How loud it is in the call" use:springValue oninput={hold("volume")}
               onchange={letGo("volume", (volume) => live.set({ volume }))} />
        <span class="slider-value">{at("volume", s.volume)}</span>
      </div>
      <div class="cv-row" data-slider-row>
        <span>Speed</span>
        <input type="range" class="slider" min="0.6" max="1.6" step="0.05" value={at("speed", s.speed)} style={fill(at("speed", s.speed), 0.6, 1.6)}
               aria-label="How fast it talks" use:springValue oninput={hold("speed")}
               onchange={letGo("speed", (speed) => live.set({ speed }))} />
        <span class="slider-value">{at("speed", s.speed).toFixed(2)}x</span>
      </div>
      <div class="cv-row" data-slider-row>
        <span>Pitch</span>
        <input type="range" class="slider" min="-6" max="6" step="0.5" value={at("pitch", tune.pitch)} style={fill(at("pitch", tune.pitch), -6, 6)}
               aria-label="How high its voice is" use:springValue oninput={hold("pitch")}
               onchange={letGo("pitch", (pitch) => setTune({ pitch }))} />
        <span class="slider-value">{at("pitch", tune.pitch) > 0 ? "+" : ""}{at("pitch", tune.pitch)}</span>
      </div>
      <div class="cv-row">
        <span>Effect</span>
        <Segmented label="Effect" size="sm" value={tune.fx} onchange={(fx) => setTune({ fx })}
                   options={(live.hello?.effects ?? []).map(([id, label]) => ({ id, label }))} />
      </div>
    </section>

    <div class="cv-make">
      <Button kind="ghost" size="sm" onclick={make} disabled={!have.includes(NATURAL)}><Icon name="plus" size={12} /> Mix two voices</Button>
      <Button kind="ghost" size="sm" onclick={bring} loading={live.state?.bringing}><Icon name="upload" size={12} /> Bring your own</Button>
      <span>A Piper voice (.onnx with its .onnx.json), or a voice saved from here.</span>
    </div>

    {#each groups as g (g.name)}
      <section>
        <h4>{g.name}</h4>
        <div class="cv-grid">
          {#each g.list as v (v.id)}
            {@const got = isHere(v, have)}
            {@const how = downloads[v.file]}
            <div class="cv-voice" class:is-on={v.id === s.voice}>
              <button type="button" class="cv-pick" data-sound="self" aria-pressed={v.id === s.voice} onclick={() => pick(v)}>
                <b>{v.name}</b>
                <small class:is-bad={typeof how === "string"}>{typeof how === "number" ? `Downloading, ${how}%` : typeof how === "string" ? how
                  : got ? v.about : `${v.about ? `${v.about}, ` : ""}not downloaded`}</small>
                {#if typeof how === "number"}<i class="cv-bar" style="width: {how}%"></i>{/if}
              </button>
              {#if got}
                <button type="button" class="cv-tool" onclick={() => hear(v.id)} title="Hear it" aria-label="Hear {v.name}"><Icon name="play" size={12} /></button>
              {:else if typeof how !== "number"}
                <button type="button" class="cv-tool" data-sound="self" onclick={() => get(v)} title="Download" aria-label="Download {v.name}"><Icon name="download" size={12} /></button>
              {/if}
              {#if g.name === "Yours"}
                <button type="button" class="cv-tool" data-sound="self" onclick={() => drop(v)} title="Remove" aria-label="Remove {v.name}"><Icon name="trash" size={12} /></button>
              {/if}
            </div>
          {/each}
        </div>
      </section>
    {/each}
  </div>
{/if}

<style>
  .cv { display: flex; flex-direction: column; gap: 16px; }
  .cv-now { display: flex; flex-direction: column; gap: 12px; padding: 18px; }
  .cv-now header { display: flex; flex-wrap: wrap; align-items: center; gap: 8px; }
  .cv-now h3, .cv-name { font-size: 17px; font-weight: 650; letter-spacing: -0.01em; color: var(--color-ink); }
  .cv-name { width: 100%; background: none; outline: none; border-bottom: 1px dashed var(--color-edge); }
  .cv-name:focus { border-color: var(--color-accent); }
  .cv-now p { font-size: 12px; color: var(--color-muted); }
  .cv-row { display: flex; align-items: center; gap: 12px; font-size: 12.5px; color: var(--color-muted); }
  .cv-row > span:first-child { width: 58px; flex-shrink: 0; }
  .cv-row .slider { flex: 1; min-width: 0; }
  .slider-value { width: 46px; flex-shrink: 0; text-align: right; color: var(--color-ink); font-variant-numeric: tabular-nums; }
  .cv-mix { display: grid; grid-template-columns: minmax(120px, 170px) minmax(0, 1fr) minmax(120px, 170px); align-items: center; gap: 12px; }
  @media (max-width: 640px) { .cv-mix { grid-template-columns: minmax(0, 1fr); } }
  .cv-make { display: flex; flex-wrap: wrap; align-items: center; gap: 8px; font-size: 11.5px; color: var(--color-faint); }
  h4 { margin-bottom: 7px; font-size: 12px; font-weight: 600; color: var(--color-muted); }
  .cv-grid { display: grid; grid-template-columns: repeat(auto-fill, minmax(190px, 1fr)); gap: 7px; }
  .cv-voice { position: relative; display: flex; align-items: center; overflow: hidden; padding-right: 6px; border-radius: 13px;
              background: color-mix(in srgb, var(--color-ink) 4%, transparent); transition: background-color 0.25s var(--swift); }
  .cv-voice:hover { background: color-mix(in srgb, var(--color-ink) 7%, transparent); }
  .cv-voice.is-on { background: color-mix(in srgb, var(--color-accent) 17%, transparent); }
  .cv-pick { display: flex; min-width: 0; flex: 1; flex-direction: column; align-items: flex-start; padding: 9px 4px 9px 12px; text-align: left; }
  .cv-pick b { font-size: 12.5px; font-weight: 600; color: var(--color-ink); }
  .cv-pick small { overflow: hidden; max-width: 100%; font-size: 11px; text-overflow: ellipsis; white-space: nowrap; color: var(--color-faint); }
  .cv-pick small.is-bad { color: var(--color-warn); }
  .cv-bar { position: absolute; bottom: 0; left: 0; height: 2px; background: var(--color-accent); transition: width 0.3s var(--swift); }
  .cv-tool { display: grid; place-items: center; width: 28px; height: 28px; flex-shrink: 0; border-radius: 9px; color: var(--color-faint);
             transition: color 0.15s ease, background-color 0.15s ease; }
  .cv-tool:hover { color: var(--color-ink); background: color-mix(in srgb, var(--color-ink) 8%, transparent); }
</style>
