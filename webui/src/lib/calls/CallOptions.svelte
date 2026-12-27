<script lang="ts">
  /** What it thinks with, what it hears and talks through, what it may look at, and a whole setup in one file. */
  import { onMount } from "svelte";
  import { api } from "../api";
  import { play } from "../uisound";
  import { settingsSection, toast } from "../stores";
  import { openUrl, saveTextFile } from "../window";
  import { loadProviders, providersLoaded, type Entry } from "../providers";
  import Button from "../components/Button.svelte";
  import Icon from "../components/Icon.svelte";
  import ModelChooser from "../components/ModelChooser.svelte";
  import Segmented from "../components/Segmented.svelte";
  import Select from "../components/Select.svelte";
  import Toggle from "../components/Toggle.svelte";
  import type { Runtime } from "../accounts/condition";
  import type { CallLive } from "./live.svelte";

  let { live, bring, accounts, picked, pickUp }: {
    live: CallLive; bring: () => void; accounts: Runtime[];
    /** The accounts whose DM calls it picks up. */
    picked: string[]; pickUp: (id: string, on: boolean) => void;
  } = $props();

  const s = $derived(live.settings);
  const mine = $derived(!!s && s.model === live.ours);
  const ourModel = $derived(live.models.find((m) => m.id === live.ours));
  const theirs = $derived(live.models.filter((m) => m.id !== live.ours));
  const trial = $derived(s ? live.state?.trials[s.model] : undefined);
  const efforts = $derived(theirs.find((m) => m.id === s?.model)?.efforts ?? []);
  const outputs = $derived((live.state?.outputs ?? []).map((o) => ({ value: o, label: o })));
  const nameOf = (a: Runtime) => a.display_name || a.username || `Discord ${a.account ?? 1}`;

  onMount(() => {
    live.send({ t: "devices" });
    if (!$providersLoaded) loadProviders().catch(() => {});
  });

  let chooser = $state(false);
  let anchor = $state<HTMLElement | null>(null);
  async function think(e: Entry) {
    try {
      await api.configField("bot.calls.think", `${e.provider}:${e.model}`);
      live.send({ t: "refresh" });
    } catch (err: any) {
      toast(err?.message || "Could not save it.", "err");
    }
  }
  function whose(id: string) {
    if (id === "ours") return live.set({ model: live.ours });
    live.send({ t: "load_models", opencode: true });
    opencode = true;
  }
  let opencode = $state(false);
  const showing = $derived(mine && !opencode ? "ours" : "opencode");
  $effect(() => {
    // Back on LLM-Selfbot's own: OpenCode's list is put away.
    if (s && !mine) opencode = false;
  });

  async function saveSetup() {
    try {
      const f = await api.callappExport("setup");
      if (await saveTextFile(f.name, f.text)) toast(`Saved ${f.name}.`, "ok");
    } catch (e: any) {
      toast(e?.message || "It could not be saved.", "err");
    }
  }
  function rules() {
    settingsSection.set("calls");
    location.hash = "/settings";
  }
  const LOOKS = [
    { key: "look", name: "Looks at the stream it's watching", about: "Only the stream is sent to its model, never the rest of Discord." },
    { key: "open_streams", name: "Opens streams by itself", about: "When someone starts one." },
    { key: "react", name: "Says something about what it sees", about: "Now and then, when it changes." },
  ] as const;
</script>

{#if s}
  <div class="co">
    <section class="glass co-card">
      <h3>What it thinks with</h3>
      <Segmented label="What it thinks with" value={showing} options={[{ id: "ours", label: "LLM-Selfbot's models" }, { id: "opencode", label: "OpenCode" }]}
                 onchange={(id) => { opencode = false; whose(id); }} />
      {#if showing === "ours"}
        <div class="co-row">
          <div class="min-w-0 flex-1"><b>{ourModel?.name ?? "The model that writes replies"}</b>
            <span>{ourModel?.sees ? "Can look at a stream." : "Can't look at a stream."} Quick ones are best for calls.</span></div>
          <span bind:this={anchor}><Button kind="ghost" size="sm" onclick={() => (chooser = true)}>Change</Button></span>
        </div>
      {:else}
        <div class="co-row">
          <Select value={s.model} width="min-w-0 flex-1" placeholder={live.state?.reloading ? "Getting your models" : "Pick a model"}
                  options={theirs.map((m) => ({ value: m.id, label: m.name, hint: m.provider + (m.sees ? ", sees pictures" : "") }))}
                  onchange={(v) => live.set({ model: String(v) })} />
          {#if efforts.length}
            <Select value={s.effort[s.model] ?? ""} prefix="Effort" options={[{ value: "", label: "Its own" }, ...efforts.map((e) => ({ value: e, label: e }))]}
                    onchange={(v) => { const effort = { ...s.effort }; if (v) effort[s.model] = String(v); else delete effort[s.model]; live.set({ effort }); }} />
          {/if}
          <Button kind="ghost" size="sm" loading={live.state?.reloading} onclick={() => live.send({ t: "load_models", opencode: true })}>
            <Icon name="refresh" size={12} /> Reload</Button>
        </div>
        {#if live.modelsError}<p class="co-hint is-bad">{live.modelsError}</p>
        {:else}<p class="co-hint">The models of the OpenCode app on this PC, with its own logins.</p>{/if}
      {/if}
      <div class="co-row">
        <p class="co-hint flex-1" class:is-bad={typeof trial === "string"}>{typeof trial === "string" ? `It didn't answer: ${trial}` : ""}</p>
        <Button kind="ghost" size="sm" loading={trial === true} onclick={() => live.send({ t: "try_model", id: s.model })}>Try it</Button>
      </div>
    </section>

    <section class="glass co-card">
      <h3>DM calls</h3>
      <p class="co-hint">Accounts signed in to the Discord app on this PC. When someone rings one, it picks up, by the same rules as any call.</p>
      {#each accounts as a (a.id)}
        <div class="co-row"><div class="min-w-0 flex-1"><b>{nameOf(a)}</b></div>
          <Toggle checked={picked.includes(a.id)} name="Pick up calls on {nameOf(a)}" onchange={(v: boolean) => pickUp(a.id, v)} /></div>
      {:else}<p class="co-hint">No Discord account added yet.</p>{/each}
      <button type="button" class="co-link" onclick={rules}>Who it picks up for, and when<Icon name="chevron" size={11} /></button>
    </section>

    <section class="glass co-card">
      <h3>Sound</h3>
      <div class="co-row"><span class="co-lab">It hears</span>
        <Select value={s.ears} options={outputs} width="min-w-0 flex-1" onchange={(v) => live.set({ ears: String(v) })} /></div>
      <div class="co-row"><span class="co-lab">It talks into</span>
        <Select value={s.mouth} options={outputs} width="min-w-0 flex-1" onchange={(v) => live.set({ mouth: String(v) })} /></div>
      <p class="co-hint">In its Discord, pick the first as the output device and the microphone side of the second as the input. Use two that you don't listen to.</p>
      <div class="co-row"><span class="co-lab">Its Discord</span>
        <Segmented label="Which Discord it is signed in to" size="sm" value={s.discord} onchange={(discord) => live.set({ discord })}
                   options={(live.hello?.discords ?? []).map(([id, label]) => ({ id, label }))} /></div>
    </section>

    <section class="glass co-card">
      <h3>Screen shares</h3>
      {#each LOOKS as l (l.key)}
        <div class="co-row"><div class="min-w-0 flex-1"><b>{l.name}</b><span>{l.about}</span></div>
          <Toggle checked={s[l.key]} disabled={l.key !== "look" && !s.look} name={l.name} onchange={(v: boolean) => live.set({ [l.key]: v })} /></div>
      {/each}
    </section>

    <section class="glass co-card">
      <h3>Your setup in a file</h3>
      <p class="co-hint">Its voice, how it acts and its words, to keep or share. Nobody's voice, no key and no device name is in it.</p>
      <div class="co-row">
        <Button kind="ghost" size="sm" onclick={saveSetup}><Icon name="download" size={12} /> Save</Button>
        <Button kind="ghost" size="sm" onclick={bring}><Icon name="upload" size={12} /> Open one</Button>
        {#if live.state?.can_put_back}
          <Button kind="ghost" size="sm" onclick={() => { play("undo"); live.send({ t: "put_back" }); }}><Icon name="undo" size={12} /> Put mine back</Button>
        {/if}
      </div>
    </section>

    {#if live.hello?.credits}
      <details class="glass co-card">
        <summary>What it's made of</summary>
        <ul>
          {#each live.hello.credits as [name, does, by, licence, url] (name)}
            <li><button type="button" class="co-link" onclick={() => openUrl(url)}>{name}</button>
              <span>{does}. {by}, {licence}.</span></li>
          {/each}
        </ul>
      </details>
    {/if}
  </div>
{/if}

<ModelChooser bind:open={chooser} {anchor} need="chat" title="Thinks on a call" onpick={think} />

<style>
  .co { display: flex; flex-direction: column; gap: 14px; }
  .co-card { display: flex; flex-direction: column; gap: 11px; padding: 18px; }
  h3 { font-size: 13.5px; font-weight: 650; color: var(--color-ink); }
  .co-hint { font-size: 12px; line-height: 1.45; color: var(--color-muted); }
  .co-hint.is-bad { color: var(--color-warn); }
  .co-row { display: flex; flex-wrap: wrap; align-items: center; gap: 10px; }
  .co-row b { display: block; font-size: 12.5px; font-weight: 600; color: var(--color-ink); }
  .co-row div > span { font-size: 11.5px; color: var(--color-faint); }
  summary { font-size: 13.5px; font-weight: 650; color: var(--color-ink); cursor: pointer; }
  ul { display: flex; flex-direction: column; gap: 5px; margin-top: 10px; }
  li { font-size: 12px; color: var(--color-muted); }
  .co-lab { width: 84px; flex-shrink: 0; font-size: 12.5px; color: var(--color-muted); }
  .co-link { display: inline-flex; align-items: center; gap: 4px; align-self: flex-start; font-size: 12px; font-weight: 600; color: var(--color-accent); }
  .co-link:hover { text-decoration: underline; }
</style>
