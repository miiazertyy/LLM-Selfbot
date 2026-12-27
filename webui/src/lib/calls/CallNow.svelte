<script lang="ts">
  /**
   * The call as it goes: who said what, the stream it is watching, and a line to tell it something. A line starting
   * with / is one of its commands, suggested as it is typed; anything else is a question it answers out loud.
   */
  import { tick } from "svelte";
  import { play } from "../uisound";
  import { unroll } from "../unroll";
  import Avatar from "../components/Avatar.svelte";
  import Icon from "../components/Icon.svelte";
  import type { CallLive } from "./live.svelte";
  import { grouped, suggest, type Line } from "./logic";

  let { live }: { live: CallLive } = $props();

  const name = $derived(live.settings?.name || "It");
  const on = $derived(live.state?.state === "on");
  const groups = $derived(grouped(live.events, name));
  const faces = $derived(new Map(live.room.map((p) => [p.id, p.avatar])));
  const streams = $derived(live.state?.screen.streams ?? []);
  const watched = $derived(streams.find((s) => s.watched));

  // ── The list stays at its end, unless you scrolled up to read ──
  let list = $state<HTMLElement | null>(null);
  let atEnd = $state(true);
  $effect(() => {
    void live.events;
    if (atEnd) tick().then(() => list && (list.scrollTop = list.scrollHeight));
  });

  // ── Telling it something ──
  let line = $state("");
  let input = $state<HTMLInputElement | null>(null);
  let at = $state(0);
  let shut = $state(false);
  const hints = $derived(shut || !live.hello ? [] : suggest(line, {
    commands: live.hello.commands, talk: live.hello.talk, models: live.models,
    efforts: live.models.find((m) => m.id === live.settings?.model)?.efforts ?? [],
    voices: [...live.hello.voices, ...live.own], acts: [...live.hello.acts, ...(live.settings?.acts ?? [])],
    people: live.people.map((p) => p.name), streams: streams.filter((s) => !s.watched).map((s) => s.who),
  }));
  $effect(() => {
    void hints;
    at = 0;
  });

  function send(text = line) {
    const t = text.trim();
    if (!t) return;
    play("send");
    live.cmd(t.startsWith("/") ? t : `/ask ${t}`);
    line = "";
    atEnd = true;
  }

  function take(i: number) {
    const h = hints[i];
    if (!h) return;
    if (h.ready) return send(h.fill);
    line = h.fill;
    input?.focus();
  }

  function onkeydown(e: KeyboardEvent) {
    if (hints.length && (e.key === "ArrowDown" || e.key === "ArrowUp")) {
      e.preventDefault();
      at = (at + (e.key === "ArrowDown" ? 1 : hints.length - 1)) % hints.length;
    } else if (hints.length && e.key === "Tab") {
      e.preventDefault();
      line = hints[at].fill;
    } else if (e.key === "Escape" && hints.length) {
      e.preventDefault();
      shut = true;
    } else if (e.key === "Enter") {
      e.preventDefault();
      if (hints.length && line.trim() !== hints[at].fill.trim()) take(at);
      else send();
    }
  }

  /** Under its answers: how long they took, and what it looked at. */
  const about = (l: Line) => [l.secs ? `${l.secs.toFixed(1)} s` : "", l.saw ? `looking at ${l.saw}'s stream` : ""].filter(Boolean).join(", ");
</script>

<div class="cn" class:has-stream={streams.length > 0}>
  <section class="cn-talk glass">
    <div class="cn-list" bind:this={list} role="log" aria-label="What was said"
         onscroll={() => list && (atEnd = list.scrollHeight - list.scrollTop - list.clientHeight < 40)}>
      {#each groups as g (g.id)}
        {#if g.kind === "quiet" || g.kind === "note"}
          <p class="cn-note">{g.lines[0].text}
            {#if g.lines[0].go}<button type="button" onclick={() => (live.opened = g.lines[0].go ?? "")}>Open it</button>{/if}
          </p>
        {:else}
          <article class="cn-group" class:is-mine={g.mine} class:is-asked={g.kind === "asked"}>
            {#if !g.mine}<Avatar src={faces.get(g.account) ?? ""} name={g.name} size={28} />{/if}
            <div class="cn-said">
              <header><b>{g.name}</b><time>{g.time}</time></header>
              {#each g.lines as l (l.id)}
                <div class="cn-line">
                  <p>{l.text}</p>
                  <span class="cn-more">
                    {#if about(l)}<small>{about(l)}</small>{/if}
                    {#if on && g.mine}<button type="button" onclick={() => live.cmd(`/say ${l.text}`)}>Say again</button>
                    {:else if on && g.kind === "heard"}
                      <button type="button" onclick={() => live.cmd(`/ask ${g.name}: ${l.text}`)}>Answer this</button>
                    {/if}
                  </span>
                </div>
              {/each}
            </div>
          </article>
        {/if}
      {:else}
        <div class="cn-empty">
          <Icon name="chats" size={20} />
          <p>{on ? "Nobody has said anything yet." : "Turn it on, and what everyone says shows up here."}</p>
        </div>
      {/each}
      {#if live.state?.thinking}
        <p class="cn-note is-live"><span class="cn-dots"><i></i><i></i><i></i></span>{name} is thinking</p>
      {:else if live.state?.talking && live.state.saying}
        <p class="cn-note is-live">{name} is saying: {live.state.saying}</p>
      {/if}
    </div>
    {#if !atEnd}
      <button type="button" class="cn-latest latest-btn" onclick={() => { atEnd = true; if (list) list.scrollTop = list.scrollHeight; }}>
        <Icon name="arrowDown" size={12} />Latest</button>
    {/if}

    <div class="cn-tell">
      {#if hints.length}
        <div class="cn-hints unroll is-up" role="listbox" id="cn-hints" use:unroll>
          {#each hints as h, i (h.fill)}
            <button type="button" role="option" aria-selected={i === at} class:is-at={i === at} data-sound="self"
                    onpointermove={() => (at = i)} onclick={() => take(i)}>
              <b>{h.show}</b><span>{h.about}</span>
            </button>
          {/each}
        </div>
      {/if}
      <input class="field" bind:this={input} bind:value={line} {onkeydown} oninput={() => (shut = false)} disabled={!live.running}
             placeholder={on ? `Ask ${name} something out loud, or type /` : "Type / for what it can do"}
             aria-label="Tell it something" role="combobox" aria-expanded={hints.length > 0} aria-controls="cn-hints"
             autocomplete="off" spellcheck="false" />
      <button type="button" class="cn-send" onclick={() => send()} disabled={!line.trim() || !live.running} aria-label="Send">
        <Icon name="send" size={14} />
      </button>
    </div>
  </section>

  {#if streams.length}
    <aside class="cn-stream glass">
      {#if live.picture}
        <img src="data:image/jpeg;base64,{live.picture.jpeg}" alt="{live.picture.who}'s stream, as it sees it" />
      {:else}
        <div class="cn-dark"><Icon name="monitor" size={22} />{watched ? "Waiting for a picture" : "No stream open"}</div>
      {/if}
      <p class="cn-hint">Only the stream itself is sent to its model, never the rest of the window.</p>
      {#each streams as s (s.who)}
        <div class="cn-row">
          <span>{s.who}</span>
          <button type="button" class="cl-btn" onclick={() => live.cmd(s.watched ? "/unwatch" : `/watch ${s.who}`)}>
            {s.watched ? "Close" : "Watch"}</button>
        </div>
      {/each}
    </aside>
  {/if}
</div>

<style>
  .cn { display: grid; gap: 14px; align-items: start; }
  .cn.has-stream { grid-template-columns: minmax(0, 1fr) minmax(240px, 34%); }
  @media (max-width: 860px) { .cn.has-stream { grid-template-columns: minmax(0, 1fr); } }
  /* No room beside a line on a narrow window, and no pointer to hover with on a phone: under it, always there. */
  @media (max-width: 640px) {
    .cn .cn-group { max-width: 94%; }
    .cn .cn-line { flex-direction: column; align-items: flex-start; gap: 3px; }
    .cn .is-mine .cn-line { flex-direction: column; align-items: flex-end; }
    .cn .cn-more { opacity: 1; }
  }
  .cn-talk { position: relative; display: flex; flex-direction: column; min-width: 0; height: min(58vh, 620px); min-height: 320px; }
  .cn-list { display: flex; flex: 1; flex-direction: column; gap: 12px; overflow-y: auto; padding: 16px 16px 10px; }
  .cn-group { display: flex; gap: 10px; max-width: 82%; animation: cn-in 0.32s var(--swift) both; }
  .cn-group.is-mine { align-self: flex-end; }
  .cn-said { display: flex; min-width: 0; flex-direction: column; gap: 4px; }
  .is-mine .cn-said { align-items: flex-end; }
  .cn-said header { display: flex; align-items: baseline; gap: 7px; font-size: 11.5px; color: var(--color-muted); }
  .cn-said header b { font-weight: 650; }
  .cn-said time { font-size: 10.5px; color: var(--color-faint); font-variant-numeric: tabular-nums; }
  .cn-line { display: flex; max-width: 100%; align-items: center; gap: 8px; }
  .is-mine .cn-line { flex-direction: row-reverse; }
  .cn-line p {
    padding: 8px 12px; border-radius: 15px; font-size: 13px; line-height: 1.45; overflow-wrap: anywhere; color: var(--color-ink);
    background: color-mix(in srgb, var(--color-ink) 6%, transparent); animation: cn-in 0.32s var(--swift) both;
  }
  .is-mine .cn-line p { background: color-mix(in srgb, var(--color-accent) 20%, transparent); }
  .is-asked .cn-line p { background: none; box-shadow: inset 0 0 0 1px var(--color-edge); }
  .cn-more { display: flex; flex-shrink: 0; align-items: center; gap: 8px; opacity: 0; transition: opacity 0.15s ease; }
  .cn-line:hover .cn-more, .cn-more:focus-within { opacity: 1; }
  .cn-more small { font-size: 10.5px; color: var(--color-faint); }
  .cn-more button, .cn-note button { font-size: 11px; font-weight: 600; color: var(--color-accent); }
  .cn-more button:hover, .cn-note button:hover { text-decoration: underline; }
  .cn-note { align-self: center; max-width: 90%; font-size: 11.5px; text-align: center; color: var(--color-faint); }
  .cn-note.is-live { display: inline-flex; align-items: center; gap: 7px; align-self: flex-end; color: var(--color-muted); }
  .cn-dots { display: inline-flex; gap: 3px; }
  .cn-dots i { width: 4px; height: 4px; border-radius: 50%; background: currentColor; animation: cn-dot 1s ease-in-out infinite; }
  .cn-dots i:nth-child(2) { animation-delay: 0.14s; }
  .cn-dots i:nth-child(3) { animation-delay: 0.28s; }
  .cn-empty { display: flex; flex: 1; flex-direction: column; align-items: center; justify-content: center; gap: 8px;
              font-size: 12.5px; color: var(--color-faint); }
  .cn-latest { position: absolute; bottom: 66px; left: 50%; display: inline-flex; align-items: center; gap: 5px;
               transform: translateX(-50%); }
  .cn-tell { position: relative; display: flex; gap: 8px; padding: 10px 12px 12px; }
  .cn-tell .field { flex: 1; min-width: 0; }
  .cn-send { display: grid; place-items: center; width: 38px; flex-shrink: 0; border-radius: 11px; color: var(--color-bg);
             background: var(--color-accent); transition: opacity 0.15s ease, transform 0.15s var(--swift); }
  .cn-send:disabled { opacity: 0.35; }
  .cn-send:not(:disabled):active { transform: scale(0.94); }
  .cn-hints { position: absolute; right: 12px; bottom: calc(100% - 4px); left: 12px; z-index: 20; display: flex; flex-direction: column;
              max-height: 264px; overflow-y: auto; padding: 5px; border-radius: 14px; background: var(--color-card);
              box-shadow: 0 0 0 1px var(--color-edge), 0 18px 40px -16px rgb(0 0 0 / 0.6); }
  .cn-hints button { display: flex; align-items: baseline; gap: 10px; padding: 7px 10px; border-radius: 10px; text-align: left; }
  .cn-hints button.is-at { background: color-mix(in srgb, var(--color-accent) 15%, transparent); }
  .cn-hints b { flex-shrink: 0; font-size: 12.5px; font-weight: 600; color: var(--color-ink); }
  .cn-hints span { overflow: hidden; font-size: 11.5px; text-overflow: ellipsis; white-space: nowrap; color: var(--color-faint); }
  .cn-stream { display: flex; flex-direction: column; gap: 8px; padding: 12px; }
  .cn-stream img, .cn-dark { width: 100%; aspect-ratio: 16 / 9; border-radius: 12px; object-fit: contain; background: rgb(0 0 0 / 0.4); }
  .cn-dark { display: flex; flex-direction: column; align-items: center; justify-content: center; gap: 6px; font-size: 11.5px;
             color: var(--color-faint); }
  .cn-hint { font-size: 11px; line-height: 1.4; color: var(--color-faint); }
  .cn-row { display: flex; align-items: center; justify-content: space-between; gap: 8px; font-size: 12.5px; color: var(--color-ink); }
  .cl-btn { padding: 5px 10px; border-radius: 9px; font-size: 12px; font-weight: 600; color: var(--color-ink); }
  @keyframes cn-in { from { opacity: 0; transform: translateY(7px); } }
  @keyframes cn-dot { 50% { transform: translateY(-3px); opacity: 0.5; } }
  :global(:root[data-motion="off"]) :is(.cn-group, .cn-line p, .cn-dots i) { animation: none; }
</style>
