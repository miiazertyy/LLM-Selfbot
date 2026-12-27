<script lang="ts">
  /**
   * How it is in a call, on top of its persona: how much it talks, a way to act (ready made or your own), how to say some
   * words and the ones it never says.
   */
  import { ask } from "../ask";
  import { api } from "../api";
  import { play } from "../uisound";
  import { toast } from "../stores";
  import { saveTextFile } from "../window";
  import Button from "../components/Button.svelte";
  import Icon from "../components/Icon.svelte";
  import Segmented from "../components/Segmented.svelte";
  import Toggle from "../components/Toggle.svelte";
  import type { CallLive } from "./live.svelte";
  import { TALK_NAMES, type Act, type Talk } from "./logic";

  let { live, bring }: { live: CallLive; bring: () => void } = $props();
  const s = $derived(live.settings);
  const acts = $derived([...(live.hello?.acts ?? []), ...(s?.acts ?? [])]);
  const on = (a: Act) => !!s && s.persona.trim() === a.text.trim();
  const talkAbout = $derived(live.hello?.talk.find((t) => s && t[0] === TALK_NAMES[s.chatty])?.[1] ?? "");

  function use(a: Act | null) {
    play("select");
    if (!a) return live.set({ persona: "" });
    live.set({ persona: a.text, ...(a.talks ? { chatty: a.talks } : {}), whole_call: a.whole_call });
  }

  // ── Your own ──
  let draft = $state<{ at: number; act: Act } | null>(null);
  function edit(a?: Act) {
    const at = a && s ? s.acts.findIndex((x) => x.name === a.name) : -1;
    draft = { at, act: a ? { ...a } : { name: "", text: "", talks: null, whole_call: false } };
  }
  function keep() {
    if (!draft || !s || !draft.act.name.trim() || !draft.act.text.trim()) return;
    const act = { ...draft.act, name: draft.act.name.trim(), text: draft.act.text.trim() };
    const used = draft.at >= 0 && on(s.acts[draft.at]);
    const list = draft.at >= 0 ? s.acts.map((x, i) => (i === draft!.at ? act : x)) : [...s.acts, act];
    live.set({ acts: list, ...(used || draft.at < 0 ? { persona: act.text } : {}) });
    play("ok");
    draft = null;
  }
  async function drop(a: Act) {
    if (!s || !(await ask(`Remove ${a.name}?`, { yes: "Remove", danger: true }))) return;
    play("delete");
    live.set({ acts: s.acts.filter((x) => x.name !== a.name), ...(on(a) ? { persona: "" } : {}) });
  }
  async function save(a: Act) {
    try {
      const f = await api.callappExport("act", a.name);
      if (await saveTextFile(f.name, f.text)) toast(`Saved ${f.name}.`, "ok");
    } catch (e: any) {
      toast(e?.message || "It could not be saved.", "err");
    }
  }

  // ── Words ──
  const setWord = (i: number, side: 0 | 1, v: string) =>
    s && live.set({ words: s.words.map((w, k) => (k === i ? (side ? [w[0], v] : [v, w[1]]) : w)) as [string, string][] });
</script>

{#if s}
  <div class="ca">
    <section class="glass ca-card">
      <h3>How much it talks</h3>
      <Segmented label="How much it talks" value={s.chatty} onchange={(id) => live.set({ chatty: id as Talk })}
                 options={[{ id: "named", label: "When called" }, { id: "normal", label: "Normal" }, { id: "lots", label: "A lot" }]} />
      <p class="ca-hint">{talkAbout}.</p>
    </section>

    <section class="glass ca-card">
      <header>
        <div class="min-w-0 flex-1"><h3>How it acts</h3><p class="ca-hint">On top of its persona, in calls only.</p></div>
        <Button kind="ghost" size="sm" onclick={bring}><Icon name="upload" size={12} /> Import</Button>
        <Button size="sm" onclick={() => edit()}><Icon name="plus" size={12} /> Your own</Button>
      </header>
      <div class="ca-grid">
        <button type="button" class="ca-act" class:is-on={!s.persona.trim()} data-sound="self" onclick={() => use(null)}>
          <b>Just its persona</b><span>As it is in chats, out loud.</span></button>
        {#each acts as a, i (a.name + i)}
          {@const own = i >= (live.hello?.acts.length ?? 0)}
          <div class="ca-act" class:is-on={on(a)}>
            <button type="button" class="ca-pick" data-sound="self" onclick={() => use(a)}><b>{a.name}</b><span>{a.text}</span></button>
            {#if own}
              <div class="ca-tools">
                <button type="button" onclick={() => edit(a)} title="Edit" aria-label="Edit {a.name}"><Icon name="edit" size={12} /></button>
                <button type="button" onclick={() => save(a)} title="Save to a file" aria-label="Save {a.name}"><Icon name="download" size={12} /></button>
                <button type="button" data-sound="self" onclick={() => drop(a)} title="Remove" aria-label="Remove {a.name}"><Icon name="trash" size={12} /></button>
              </div>
            {/if}
          </div>
        {/each}
      </div>
      {#if draft}
        <div class="ca-draft pop">
          <input class="field" placeholder="Its name" maxlength="30" bind:value={draft.act.name} aria-label="Name" />
          <textarea class="field" rows="4" maxlength="2000" bind:value={draft.act.text} aria-label="How it acts"
                    placeholder="You're a sports commentator. Everything that happens is the final of the World Cup."></textarea>
          <Segmented label="How much it talks with this" size="sm" value={draft.act.talks ?? ""}
                     onchange={(id) => draft && (draft.act.talks = (id || null) as Talk | null)}
                     options={[{ id: "", label: "Leave how much it talks" }, { id: "named", label: "When called" }, { id: "normal", label: "Normal" }, { id: "lots", label: "A lot" }]} />
          <div class="ca-end">
            <Button kind="ghost" size="sm" onclick={() => (draft = null)}>Cancel</Button>
            <Button size="sm" onclick={keep} disabled={!draft.act.name.trim() || !draft.act.text.trim()}>Save</Button>
          </div>
        </div>
      {/if}
    </section>

    <section class="glass ca-card">
      <h3>Its name in calls</h3>
      <div class="ca-two">
        <input class="field" value={s.name} maxlength="40" aria-label="Its name" onchange={(e) => live.set({ name: (e.target as HTMLInputElement).value })} />
        <input class="field" value={s.aliases} placeholder="It also answers to, with commas" aria-label="Other names"
               onchange={(e) => live.set({ aliases: (e.target as HTMLInputElement).value })} />
      </div>
      <div class="ca-row"><div class="min-w-0 flex-1"><b>Says hello</b><span>As it joins, when you turn it on.</span></div>
        <Toggle checked={s.greet} name="Says hello" onchange={(v: boolean) => live.set({ greet: v })} /></div>
      {#if s.greet}
        <input class="field" value={s.greeting} placeholder="Empty: it finds its own words" aria-label="What it says"
               onchange={(e) => live.set({ greeting: (e.target as HTMLInputElement).value })} />
      {/if}
      <div class="ca-row"><div class="min-w-0 flex-1"><b>Keeps the whole call in mind</b><span>Good for notes. Uses more of its model.</span></div>
        <Toggle checked={s.whole_call} name="Keeps the whole call in mind" onchange={(v: boolean) => live.set({ whole_call: v })} /></div>
    </section>

    <section class="glass ca-card">
      <header><div class="min-w-0 flex-1"><h3>Words</h3><p class="ca-hint">How to say the ones it gets wrong.</p></div>
        <Button kind="ghost" size="sm" onclick={() => live.set({ words: [...s.words, ["", ""]] })}><Icon name="plus" size={12} /> Add</Button></header>
      {#each s.words as w, i (i)}
        <div class="ca-word">
          <input class="field" value={w[0]} placeholder="GG" aria-label="Word" onchange={(e) => setWord(i, 0, (e.target as HTMLInputElement).value)} />
          <span>is said</span>
          <input class="field" value={w[1]} placeholder="djee djee" aria-label="How to say it" onchange={(e) => setWord(i, 1, (e.target as HTMLInputElement).value)} />
          <button type="button" class="ca-x" aria-label="Remove {w[0]}" onclick={() => live.set({ words: s.words.filter((_, k) => k !== i) })}><Icon name="close" size={11} /></button>
        </div>
      {/each}
      <input class="field" value={s.never} placeholder="Never says, with commas" aria-label="Words it never says"
             onchange={(e) => live.set({ never: (e.target as HTMLInputElement).value })} />
    </section>
  </div>
{/if}

<style>
  .ca { display: flex; flex-direction: column; gap: 14px; }
  .ca-card { display: flex; flex-direction: column; gap: 11px; padding: 18px; }
  .ca-card header { display: flex; flex-wrap: wrap; align-items: center; gap: 8px; }
  h3 { font-size: 13.5px; font-weight: 650; color: var(--color-ink); }
  .ca-hint { font-size: 12px; color: var(--color-muted); }
  .ca-grid { display: grid; grid-template-columns: repeat(auto-fill, minmax(220px, 1fr)); gap: 8px; }
  .ca-act { position: relative; display: flex; flex-direction: column; min-height: 74px; border-radius: 14px; text-align: left;
            background: color-mix(in srgb, var(--color-ink) 4%, transparent); transition: background-color 0.25s var(--swift); }
  button.ca-act, .ca-pick { padding: 11px 13px; }
  .ca-act:hover { background: color-mix(in srgb, var(--color-ink) 7%, transparent); }
  .ca-act.is-on { background: color-mix(in srgb, var(--color-accent) 17%, transparent); }
  .ca-pick { display: flex; flex: 1; flex-direction: column; text-align: left; }
  .ca-act b { font-size: 12.5px; font-weight: 600; color: var(--color-ink); }
  .ca-act span { display: -webkit-box; overflow: hidden; margin-top: 2px; font-size: 11.5px; line-height: 1.4; color: var(--color-faint);
                 -webkit-line-clamp: 2; line-clamp: 2; -webkit-box-orient: vertical; }
  .ca-tools { position: absolute; top: 6px; right: 6px; display: flex; gap: 2px; }
  .ca-tools button, .ca-x { display: grid; place-items: center; width: 26px; height: 26px; flex-shrink: 0; border-radius: 8px; color: var(--color-faint); }
  .ca-tools button:hover, .ca-x:hover { color: var(--color-ink); background: color-mix(in srgb, var(--color-ink) 8%, transparent); }
  .ca-draft { display: flex; flex-direction: column; gap: 9px; padding: 13px; border-radius: 15px; background: color-mix(in srgb, var(--color-ink) 4%, transparent); }
  .ca-draft textarea { resize: vertical; }
  .ca-end { display: flex; justify-content: flex-end; gap: 8px; }
  .ca-two { display: grid; grid-template-columns: minmax(0, 1fr) minmax(0, 2fr); gap: 8px; }
  .ca-row { display: flex; align-items: center; gap: 12px; }
  .ca-row b { display: block; font-size: 12.5px; font-weight: 600; color: var(--color-ink); }
  .ca-row span { font-size: 11.5px; color: var(--color-faint); }
  .ca-word { display: flex; align-items: center; gap: 9px; font-size: 12px; color: var(--color-faint); }
  .ca-word span { flex-shrink: 0; }
</style>
