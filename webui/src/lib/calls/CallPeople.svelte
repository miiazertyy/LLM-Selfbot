<script lang="ts">
  /** Whose voices it knows, who is in the call, what it calls each, and forgetting them. All of it stays on this PC. */
  import { ask } from "../ask";
  import { play } from "../uisound";
  import Avatar from "../components/Avatar.svelte";
  import Button from "../components/Button.svelte";
  import Empty from "../components/Empty.svelte";
  import Icon from "../components/Icon.svelte";
  import Toggle from "../components/Toggle.svelte";
  import type { CallLive } from "./live.svelte";
  import type { Person } from "./logic";

  let { live }: { live: CallLive } = $props();

  const here = $derived(new Map(live.room.map((p) => [p.id, p])));
  // In the call first, then whoever it heard the most.
  const people = $derived([...live.people].sort((a, b) =>
    Number(here.has(b.account)) - Number(here.has(a.account)) || b.heard - a.heard));
  const unheard = $derived(live.room.filter((r) => !live.people.some((p) => p.account === r.id)));

  let editing = $state<number | null>(null);
  let nick = $state("");

  function edit(p: Person) {
    editing = p.id;
    nick = p.nick || p.name;
  }
  function keep(p: Person) {
    if (editing !== p.id) return;
    editing = null;
    if (nick.trim() !== (p.nick || p.name)) {
      play("ok");
      live.send({ t: "person", id: p.id, nick: nick.trim() });
    }
  }
  async function forget(p: Person | null) {
    const yes = await ask(p ? `Forget ${p.name}'s voice?` : "Forget everyone's voice?", {
      yes: "Forget", danger: true,
      detail: p ? "It will learn it again if they talk in a call." : "Every voice and nickname kept on this PC is deleted.",
    });
    if (!yes) return;
    play("delete");
    live.send(p ? { t: "forget", id: p.id } : { t: "forget" });
  }
</script>

<section class="cp glass">
  <header class="cp-head">
    <div class="min-w-0 flex-1">
      <h3>Tell people apart</h3>
      <p>It learns each voice from Discord's green ring. Voices are kept on this PC only.</p>
    </div>
    <Toggle checked={live.settings?.people ?? false} name="Tell people apart" onchange={(v: boolean) => live.set({ people: v })} />
  </header>

  {#each people as p (p.id)}
    <div class="cp-row">
      <Avatar src={here.get(p.account)?.avatar ?? ""} name={p.name} size={34} />
      <div class="min-w-0 flex-1">
        {#if editing === p.id}
          <!-- svelte-ignore a11y_autofocus -->
          <input class="field cp-nick" bind:value={nick} maxlength="40" autofocus aria-label="What it calls {p.name}"
                 onblur={() => keep(p)}
                 onkeydown={(e) => { if (e.key === "Enter") keep(p); if (e.key === "Escape") editing = null; }} />
        {:else}
          <b>{p.name}</b>
          <small>{[p.nick && p.discord && p.nick !== p.discord ? `${p.discord} on Discord` : "",
                   p.known ? "knows their voice" : "still learning their voice",
                   p.account ? "linked to its memory" : ""].filter(Boolean).join(", ")}</small>
        {/if}
      </div>
      {#if here.has(p.account)}<span class="cp-here">In the call</span>{/if}
      <button type="button" class="cp-tool" onclick={() => edit(p)} title="Give a nickname" aria-label="Give {p.name} a nickname">
        <Icon name="edit" size={13} /></button>
      <button type="button" class="cp-tool is-bad" data-sound="self" onclick={() => forget(p)} title="Forget" aria-label="Forget {p.name}">
        <Icon name="trash" size={13} /></button>
    </div>
  {/each}
  {#each unheard as r (r.id)}
    <div class="cp-row">
      <Avatar src={r.avatar} name={r.name} size={34} />
      <div class="min-w-0 flex-1"><b>{r.name}</b><small>hasn't talked yet</small></div>
      <span class="cp-here">In the call</span>
    </div>
  {/each}
  {#if !people.length && !unheard.length}
    <Empty icon="mic" text="Nobody yet" hint="People show up here once they talk in a call." />
  {:else if people.length}
    <div class="cp-foot"><Button kind="danger" size="sm" onclick={() => forget(null)}>Forget everyone</Button></div>
  {/if}
</section>

<style>
  .cp { display: flex; flex-direction: column; gap: 4px; padding: 18px; }
  .cp-head { display: flex; align-items: center; gap: 14px; margin-bottom: 10px; }
  .cp-head h3 { font-size: 13.5px; font-weight: 650; color: var(--color-ink); }
  .cp-head p { margin-top: 2px; font-size: 12px; color: var(--color-muted); }
  .cp-row { display: flex; min-height: 50px; align-items: center; gap: 11px; padding: 6px 8px; border-radius: 13px;
            transition: background-color 0.15s ease; }
  .cp-row:hover { background: color-mix(in srgb, var(--color-ink) 4%, transparent); }
  .cp-row b { display: block; overflow: hidden; font-size: 13px; font-weight: 600; text-overflow: ellipsis; white-space: nowrap;
              color: var(--color-ink); }
  .cp-row small { font-size: 11.5px; color: var(--color-faint); }
  .cp-nick { max-width: 260px; }
  .cp-here { padding: 3px 9px; border-radius: 999px; font-size: 11px; font-weight: 600; white-space: nowrap; color: var(--color-good);
             background: color-mix(in srgb, var(--color-good) 13%, transparent); }
  .cp-tool { display: grid; place-items: center; width: 30px; height: 30px; border-radius: 9px; color: var(--color-faint);
             transition: color 0.15s ease, background-color 0.15s ease; }
  .cp-tool:hover { color: var(--color-ink); background: color-mix(in srgb, var(--color-ink) 8%, transparent); }
  .cp-tool.is-bad:hover { color: var(--color-bad); background: color-mix(in srgb, var(--color-bad) 12%, transparent); }
  .cp-foot { display: flex; justify-content: flex-end; margin-top: 8px; }
</style>
