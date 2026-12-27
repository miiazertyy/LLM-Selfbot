<script lang="ts">
  /**
   * A provider of your own: a name, an address, what it can do, and its key.
   *
   * The same form adds one and changes one. The app tries the address as it
   * saves (app/web/routes/models_routes.py) and puts it right where it can, so
   * the front page of a service works as well as its API's own address. The
   * rarer things (another header for the key, headers of its own, models it
   * does not list) stay folded away under More.
   */
  import { slide } from "svelte/transition";
  import { cubicOut } from "svelte/easing";
  import { api } from "../api";
  import { motionEnabled, toast } from "../stores";
  import { loadModels, loadProviders, type Job, type Provider } from "../providers";
  import Button from "./Button.svelte";
  import Icon from "./Icon.svelte";

  let { provider, onsaved, oncancel }: {
    /** The one to change; none to add a new one. */
    provider?: Provider;
    onsaved?: (id: string) => void;
    oncancel?: () => void;
  } = $props();

  const JOBS: { id: Job; name: string; hint: string }[] = [
    { id: "chat", name: "Writes", hint: "Replies and background work" },
    { id: "vision", name: "Sees", hint: "Pictures people send" },
    { id: "stt", name: "Hears", hint: "Voice messages to text" },
    { id: "tts", name: "Speaks", hint: "Voice messages it sends" },
  ];

  // What it is now, read once: the list is asked for again while this is open, and must not wipe what is being typed.
  // svelte-ignore state_referenced_locally
  const was = provider;
  let name = $state(was?.name ?? "");
  let address = $state(was?.base_url ?? "");
  let color = $state(was?.color || "#7c9cff");
  let key = $state("");
  let noKey = $state(!!was?.no_key);
  let jobs = $state<Job[]>(was ? [...was.jobs] : ["chat"]);
  let keyHeader = $state(was?.key_header ?? "");
  let models = $state((was?.models ?? []).join("\n"));
  /** A header already kept has no value here: it never leaves the app, and left blank it stays as it is. */
  let headers = $state((was?.headers ?? []).map((n) => ({ name: n, value: "", kept: true })));
  let more = $state(!!(was?.key_header || was?.headers?.length || was?.models?.length));
  let saving = $state(false);
  let problem = $state("");

  const ready = $derived(!!name.trim() && !!address.trim() && jobs.length > 0);
  const motion = (ms: number) => ($motionEnabled ? ms : 0);

  function flip(j: Job) {
    jobs = jobs.includes(j) ? jobs.filter((x) => x !== j) : [...jobs, j];
  }

  async function save() {
    if (!ready || saving) return;
    saving = true;
    problem = "";
    try {
      const r: any = await api.ownProvider({
        id: was?.id ?? "",
        name, base_url: address, color, key: noKey ? "" : key, no_key: noKey, jobs, key_header: keyHeader, models,
        headers: Object.fromEntries(headers.filter((h) => h.name.trim()).map((h) => [h.name.trim(), h.value])),
      });
      key = "";
      await loadProviders();
      if (r.answered || !r.error) {
        toast(`${name.trim()} is connected${r.models ? `, with ${r.models} model${r.models === 1 ? "" : "s"}` : ""}.`, "ok");
      } else {
        toast(`${name.trim()} is saved, but: ${r.error}`, "info");
      }
      if (r.in_the_open) toast("That address is not encrypted (http), so anyone on the way can read the key.", "info");
      loadModels(r.id, true);
      onsaved?.(r.id);
    } catch (e: any) {
      problem = e?.message || "Could not save it";
    } finally {
      saving = false;
    }
  }

  const onEnter = (e: KeyboardEvent) => e.key === "Enter" && save();
</script>

<div class="op" style="--tint: {color}">
  <div class="flex items-center gap-2">
    <label class="op-color" title="Its colour">
      <input type="color" bind:value={color} aria-label="Its colour" />
    </label>
    <input class="field min-w-0 flex-1" bind:value={name} onkeydown={onEnter} maxlength="40"
           placeholder="Name" aria-label="Name" autocomplete="off" />
  </div>

  <input class="field font-mono text-[12px]" bind:value={address} onkeydown={onEnter} type="url"
         placeholder="https://api.example.com/v1" aria-label="Address" autocomplete="off" spellcheck="false" />

  {#if !noKey}
    <div transition:slide={{ duration: motion(200), easing: cubicOut }}>
      <input class="field font-mono text-[12px]" type="password" bind:value={key} onkeydown={onEnter}
             placeholder={was?.keys ? "Its key is kept. Paste another to add it" : "Paste the API key"}
             aria-label="API key" autocomplete="off" spellcheck="false" />
    </div>
  {/if}

  <div class="flex flex-wrap items-center gap-1.5" role="group" aria-label="What it can do">
    {#each JOBS as j (j.id)}
      <button class="op-job" class:is-on={jobs.includes(j.id)} aria-pressed={jobs.includes(j.id)} title={j.hint}
              onclick={() => flip(j.id)}>
        <span class="op-tick"><Icon name="check" size={9} /></span>{j.name}
      </button>
    {/each}
    <button class="op-more" aria-expanded={more} onclick={() => (more = !more)}>
      More <span class="op-chev" class:is-open={more}><Icon name="chevron" size={11} /></span>
    </button>
  </div>

  {#if more}
    <div class="flex flex-col gap-3" transition:slide={{ duration: motion(240), easing: cubicOut }}>
      <label class="op-check"><input type="checkbox" bind:checked={noKey} /> It needs no key</label>
      {#if !noKey}
        <label class="op-l">
          <span>Send the key in</span>
          <input class="field font-mono text-[12px]" bind:value={keyHeader} placeholder="Authorization: Bearer (the usual)"
                 autocomplete="off" spellcheck="false" />
        </label>
      {/if}
      <div class="op-l">
        <span>Headers to add</span>
        {#each headers as h, i (h)}
          <div class="flex items-center gap-2">
            <input class="field min-w-0 flex-1 font-mono text-[12px]" bind:value={h.name} placeholder="Name"
                   aria-label="Header name" autocomplete="off" spellcheck="false" />
            <input class="field min-w-0 flex-1 font-mono text-[12px]" type="password" bind:value={h.value}
                   placeholder={h.kept ? "Kept" : "Value"} aria-label="Header value" autocomplete="off" />
            <button class="op-x" onclick={() => headers.splice(i, 1)} aria-label="Remove this header"><Icon name="close" size={12} /></button>
          </div>
        {/each}
        <button class="op-more self-start" onclick={() => headers.push({ name: "", value: "", kept: false })}>
          <Icon name="plus" size={11} />Add a header
        </button>
      </div>
      <label class="op-l">
        <span>Models it does not list, one per line</span>
        <textarea class="field font-mono text-[12px]" rows="2" bind:value={models} spellcheck="false"></textarea>
      </label>
    </div>
  {/if}

  {#if problem}<p class="text-[12px] text-bad" role="alert">{problem}</p>{/if}

  <div class="flex items-center gap-2">
    <Button size="sm" onclick={save} loading={saving} disabled={!ready}>{was ? "Save" : "Add it"}</Button>
    {#if oncancel}<Button size="sm" kind="ghost" onclick={() => oncancel?.()}>Cancel</Button>{/if}
  </div>
</div>

<style>
  .op { display: flex; flex-direction: column; gap: 10px; }
  .op-color {
    position: relative;
    flex-shrink: 0;
    width: 32px;
    height: 32px;
    border-radius: 999px;
    cursor: pointer;
    background: var(--tint);
    box-shadow: inset 0 0 0 1px rgb(255 255 255 / 0.18), 0 6px 16px -8px var(--tint);
    transition: transform 0.35s var(--jelly);
  }
  .op-color:hover { transform: scale(1.08); }
  .op-color:active { transform: scale(0.94); }
  .op-color:focus-within { outline: 2px solid var(--color-accent); outline-offset: 2px; }
  .op-color input { position: absolute; inset: 0; width: 100%; height: 100%; opacity: 0; cursor: pointer; }
  .op-job {
    display: inline-flex;
    align-items: center;
    padding: 4px 11px;
    border-radius: 999px;
    font-size: 11.5px;
    color: var(--color-muted);
    background: rgb(255 255 255 / 0.05);
    transition: color 0.16s ease, background-color 0.16s ease, transform 0.35s var(--jelly);
  }
  .op-job:hover { color: var(--color-ink); }
  .op-job:active { transform: scale(0.94); }
  .op-job.is-on { color: var(--color-ink); background: color-mix(in srgb, var(--tint) 26%, transparent); }
  /* The tick grows in, and pushes the word along as it does. */
  .op-tick {
    display: inline-grid;
    width: 0;
    overflow: hidden;
    transform: scale(0);
    transition: width 0.2s var(--swift), transform 0.4s var(--jelly);
  }
  .op-job.is-on .op-tick { width: 14px; transform: none; }
  .op-more {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    padding: 4px 8px;
    border-radius: 8px;
    font-size: 11.5px;
    color: var(--color-muted);
    transition: color 0.14s ease, background-color 0.14s ease;
  }
  .op-more:hover { color: var(--color-ink); background: rgb(255 255 255 / 0.06); }
  .op-chev { display: inline-grid; transition: transform 0.3s var(--jelly); }
  .op-chev.is-open { transform: rotate(90deg); }
  .op-l { display: flex; flex-direction: column; gap: 6px; font-size: 11.5px; color: var(--color-muted); }
  .op-check { display: inline-flex; align-items: center; gap: 7px; font-size: 12px; color: var(--color-muted); cursor: pointer; }
  .op-check input { accent-color: var(--color-accent); }
  .op-x { flex-shrink: 0; padding: 6px; border-radius: 8px; color: var(--color-muted); }
  .op-x:hover { color: var(--color-bad); background: color-mix(in srgb, var(--color-bad) 12%, transparent); }
  :global(:root[data-motion="off"]) :is(.op-color, .op-job, .op-tick, .op-chev) { transition: none; }
</style>
