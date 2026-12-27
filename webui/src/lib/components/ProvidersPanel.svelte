<script lang="ts">
  /**
   * Where models come from. One card per provider: what it can do, whether it
   * is connected, and the key box. Connecting one does not change anything on
   * its own; its models become choosable under Models.
   */
  import { onMount } from "svelte";
  import { slide } from "svelte/transition";
  import { cubicOut } from "svelte/easing";
  import { api } from "../api";
  import { motionEnabled, toast, settingsSection } from "../stores";
  import { loadProviders, providerList, providersLoaded, tintOf, type Provider } from "../providers";
  import { domino } from "../domino";
  import Icon from "./Icon.svelte";
  import KeyForm from "./KeyForm.svelte";
  import ProviderTile from "./ProviderTile.svelte";
  import KeyList from "./KeyList.svelte";
  import OwnProvider from "./OwnProvider.svelte";

  onMount(() => {
    loadProviders().catch((e) => toast(e?.message || "Could not load the providers", "err"));
  });

  let open = $state<Record<string, boolean>>({});
  let removing = $state<Record<string, boolean>>({});
  /** The cards with their keys open. */
  let manage = $state<Record<string, boolean>>({});

  /** The form for a new one of your own, and the cards of yours with theirs open. */
  let adding = $state(false);
  let editing = $state<Record<string, boolean>>({});
  /** One of yours is taken away on the second press: there is no dashboard to find its address on again. */
  let sure = $state("");
  const motion = (ms: number) => ($motionEnabled ? ms : 0);

  const CAN: Record<string, string> = { chat: "Writes", vision: "Sees", stt: "Hears", tts: "Speaks" };

  const connected = $derived($providerList.filter((p) => p.ready));
  const others = $derived($providerList.filter((p) => !p.ready));

  async function forget(p: Provider) {
    if (sure !== p.id) {
      sure = p.id;
      setTimeout(() => sure === p.id && (sure = ""), 3000);
      return;
    }
    sure = "";
    removing[p.id] = true;
    try {
      await api.ownProviderRemove(p.id);
      await loadProviders();
      toast(`${p.name} is gone, and its key with it. Anything that used it falls through to the next model.`, "ok");
    } catch (e: any) {
      toast(e?.message || "Could not remove it", "err");
    } finally {
      delete removing[p.id];
      delete editing[p.id];
    }
  }

  async function remove(p: Provider) {
    removing[p.id] = true;
    try {
      await api.providerKey(p.id, "");
      await loadProviders();
      toast(`${p.name} is disconnected. Anything that used it falls through to the next model.`, "ok");
    } catch (e: any) {
      toast(e?.message || "Could not remove it", "err");
    } finally {
      delete removing[p.id];
    }
  }
</script>

{#snippet mine(p: Provider)}
  <button class="pp-link" onclick={() => (editing[p.id] = true)}><Icon name="settings" size={11} />Change</button>
  <button class="pp-link pp-danger" onclick={() => forget(p)} disabled={!!removing[p.id]}>
    <Icon name="trash" size={11} />{sure === p.id ? "Press again to remove" : "Remove"}
  </button>
{/snippet}

{#snippet card(p: Provider)}
  <!-- Lit in its own colour, a check on its mark once connected. -->
  <div class="pp-card" class:is-ready={p.ready} style="--tint: {tintOf(p.id, p)}">
    <div class="flex items-start gap-3">
      <span class="pp-tile">
        <ProviderTile id={p.id} size={40} />
        {#if p.ready}<span class="pp-ok"><Icon name="check" size={10} /></span>{/if}
      </span>
      <div class="min-w-0 flex-1">
        <div class="flex flex-wrap items-center gap-x-2 gap-y-1">
          <span class="text-[14px] font-semibold text-ink">{p.name}</span>
          {#if p.ready}
            <span class="pp-pill is-good">
              <span class="pp-dot"></span>
              {p.id === "local" ? "on this computer" : p.keys > 1 ? `${p.keys} keys` : "connected"}
            </span>
          {/if}
        </div>
        <p class="mt-0.5 text-[12px] leading-relaxed text-muted">{p.blurb}</p>
        <div class="mt-2 flex flex-wrap gap-1">
          {#each p.jobs as j}<span class="pp-can">{CAN[j]}</span>{/each}
        </div>
      </div>
    </div>

    <div class="mt-3">
      {#if p.own && editing[p.id]}
        <div transition:slide={{ duration: motion(260), easing: cubicOut }}>
          <OwnProvider provider={p} onsaved={() => (editing[p.id] = false)} oncancel={() => (editing[p.id] = false)} />
        </div>
      {:else if p.id === "local"}
        <button class="pp-link" onclick={() => settingsSection.set("groq/local")}>
          Find a server and download models <Icon name="chevron" size={11} />
        </button>
      {:else if !p.ready}
        <KeyForm provider={p} label="Connect" />
      {:else if open[p.id]}
        <KeyForm provider={p} label="Add key" onsaved={() => (open[p.id] = false)} />
      {:else}
        <div class="flex flex-wrap items-center gap-1">
          {#if p.own}{@render mine(p)}{/if}
          {#if !p.no_key}
            <button class="pp-link" onclick={() => (open[p.id] = true)}>
              <Icon name="plus" size={11} />Add another key
            </button>
            <button class="pp-link" onclick={() => (manage[p.id] = !manage[p.id])}>
              <Icon name="edit" size={11} />{manage[p.id] ? "Hide keys" : "Manage keys"}
            </button>
          {/if}
          <!-- With several, one wrong press should not lose them all: they go one at a time, under Manage keys. -->
          {#if p.keys <= 1}{#if !p.own}
            <button class="pp-link pp-danger" onclick={() => remove(p)} disabled={!!removing[p.id]}>
              <Icon name="trash" size={11} />Disconnect
            </button>
          {/if}{/if}
          {#if !p.own}
            <a class="pp-link ml-auto" href={p.site} target="_blank" rel="noopener noreferrer">
              Dashboard <Icon name="external" size={10} />
            </a>
          {/if}
        </div>
      {/if}
      {#if p.own && !p.ready && !editing[p.id]}
        <div class="mt-2 flex flex-wrap items-center gap-1">{@render mine(p)}</div>
      {/if}
      {#if p.in_the_open && !editing[p.id]}
        <p class="mt-2 text-[11.5px] text-warn">Not encrypted (http): anyone on the way can read its key and your messages.</p>
      {/if}
      {#if p.ready && manage[p.id] && p.id !== "local"}
        <div class="mt-3 rounded-xl bg-black/20 p-3">
          <p class="mb-2 text-[11.5px] text-faint">
            When a key hits its limit, the next key takes over.
          </p>
          <KeyList name={p.id} accounts={false} stamp={p.keys} onchange={() => loadProviders()} />
        </div>
      {/if}
    </div>
  </div>
{/snippet}

{#if !$providersLoaded}
  <div class="grid gap-3 sm:grid-cols-2">
    {#each Array(6) as _}<div class="h-40 animate-pulse rounded-2xl bg-white/[0.03]"></div>{/each}
  </div>
{:else}
  <!-- The cards come in one after another as the tab opens, a soft note each (lib/domino.ts). -->
  {#if connected.length}
    <h3 class="pp-h">Connected <span>{connected.length}</span></h3>
    <div class="grid gap-3 lg:grid-cols-2 domino" class:items-start={Object.values(editing).some(Boolean)} use:domino={{ step: 32, sound: "pluck", level: 0.5, once: true }}>
      {#each connected as p (p.id)}{@render card(p)}{/each}
    </div>
  {/if}

  <h3 class="pp-h mt-6">Add a provider <span>{others.length}</span></h3>
  <p class="-mt-1 mb-3 text-[12px] text-muted">
    Keys stay in .env on this computer.
  </p>
  <!-- With the form open its neighbour stays its own size, rather than growing as tall. -->
  <div class="grid gap-3 lg:grid-cols-2 domino" class:items-start={adding} use:domino={{ step: 24, sound: "wind", level: 0.45, once: true }}>
    <!-- Your own, first: a card like the rest, which opens into its form. -->
    <div class="pp-card pp-own" class:is-open={adding}>
      <button class="flex w-full items-center gap-3 text-left" aria-expanded={adding} onclick={() => (adding = !adding)}>
        <span class="pp-plus" class:is-open={adding}><Icon name="plus" size={18} /></span>
        <span class="min-w-0 flex-1">
          <span class="block text-[14px] font-semibold text-ink">Add your own</span>
          <span class="mt-0.5 block text-[12px] leading-relaxed text-muted">Any service or server that speaks the OpenAI API.</span>
        </span>
      </button>
      {#if adding}
        <div class="mt-3" transition:slide={{ duration: motion(280), easing: cubicOut }}>
          <OwnProvider onsaved={() => (adding = false)} oncancel={() => (adding = false)} />
        </div>
      {/if}
    </div>
    {#each others as p (p.id)}{@render card(p)}{/each}
  </div>
{/if}

<style>
  .pp-h {
    display: flex;
    align-items: center;
    gap: 8px;
    margin-bottom: 10px;
    font-size: 11px;
    font-weight: 600;
    letter-spacing: 0.14em;
    text-transform: uppercase;
    color: var(--color-faint);
  }
  .pp-h span {
    padding: 0 6px;
    border-radius: 999px;
    font-size: 10.5px;
    letter-spacing: 0;
    background: rgb(255 255 255 / 0.06);
  }
  .pp-card {
    padding: 14px;
    border-radius: 16px;
    background:
      radial-gradient(90% 120% at 0% 0%, color-mix(in srgb, var(--tint) 7%, transparent), transparent 60%),
      rgb(255 255 255 / 0.022);
    box-shadow: inset 0 0 0 1px color-mix(in srgb, var(--color-edge) 80%, transparent);
    transition: box-shadow 0.2s ease, background-color 0.18s ease, transform 0.3s var(--jelly);
  }
  .pp-card:hover { transform: translateY(-1px); box-shadow: inset 0 0 0 1px color-mix(in srgb, var(--tint) 35%, var(--color-edge)); }
  /* Connected: its own colour comes up through it. */
  .pp-card.is-ready {
    background:
      radial-gradient(90% 130% at 0% 0%, color-mix(in srgb, var(--tint) 18%, transparent), transparent 65%),
      rgb(255 255 255 / 0.03);
    box-shadow: inset 0 0 0 1px color-mix(in srgb, var(--tint) 30%, var(--color-edge)),
                0 14px 32px -22px var(--tint);
  }
  .pp-own { --tint: var(--color-accent); align-self: start; }
  .pp-plus {
    display: grid;
    flex-shrink: 0;
    place-items: center;
    width: 40px;
    height: 40px;
    border-radius: 11px;
    color: var(--color-accent);
    background: color-mix(in srgb, var(--color-accent) 16%, transparent);
  }
  /* The plus leans over into the cross that closes it. */
  .pp-plus :global(svg) { transition: transform 0.45s var(--jelly); }
  .pp-plus.is-open :global(svg) { transform: rotate(45deg); }
  :global(:root[data-motion="off"]) .pp-plus :global(svg) { transition: none; }
  .pp-tile { position: relative; flex-shrink: 0; }
  .pp-ok {
    position: absolute;
    right: -4px;
    bottom: -4px;
    display: grid;
    place-items: center;
    width: 18px;
    height: 18px;
    border-radius: 999px;
    color: var(--color-bg);
    background: var(--color-good);
    box-shadow: 0 0 0 2px var(--color-card);
    animation: pp-ok-in 0.45s var(--jelly) 0.25s backwards;
  }
  @keyframes pp-ok-in { from { transform: scale(0); } }
  :global(:root[data-motion="off"]) .pp-ok { animation: none; }
  .pp-pill {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    padding: 1px 8px;
    border-radius: 999px;
    font-size: 10.5px;
  }
  .pp-pill.is-good { color: var(--color-good); background: color-mix(in srgb, var(--color-good) 12%, transparent); }
  .pp-dot { width: 6px; height: 6px; border-radius: 999px; background: currentColor; }
  .pp-can {
    padding: 1px 7px;
    border-radius: 999px;
    font-size: 10.5px;
    color: var(--color-muted);
    background: rgb(255 255 255 / 0.05);
  }
  .pp-link {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    padding: 5px 9px;
    border-radius: 8px;
    font-size: 11.5px;
    color: var(--color-muted);
    transition: color 0.14s ease, background-color 0.14s ease;
  }
  .pp-link:hover:not(:disabled) { color: var(--color-ink); background: rgb(255 255 255 / 0.06); }
  .pp-danger:hover:not(:disabled) { color: var(--color-bad); background: color-mix(in srgb, var(--color-bad) 12%, transparent); }
</style>
