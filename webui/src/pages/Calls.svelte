<script lang="ts">
  /**
   * Calls through the real Discord app on this PC (app/voice/discordapp.py): turned on and off here, watched as they go,
   * and set up. Windows only; anywhere else the page says so. Calls over a Discord account's own connection are Settings,
   * Calls.
   */
  import { onDestroy, onMount } from "svelte";
  import { api } from "../lib/api";
  import { play } from "../lib/uisound";
  import { toast } from "../lib/stores";
  import { accountsRes } from "../lib/accounts/state";
  import Button from "../lib/components/Button.svelte";
  import ErrorNote from "../lib/components/ErrorNote.svelte";
  import Icon from "../lib/components/Icon.svelte";
  import NotHere from "../lib/components/NotHere.svelte";
  import Segmented from "../lib/components/Segmented.svelte";
  import Select from "../lib/components/Select.svelte";
  import CallNow from "../lib/calls/CallNow.svelte";
  import CallPeople from "../lib/calls/CallPeople.svelte";
  import CallVoice from "../lib/calls/CallVoice.svelte";
  import CallActs from "../lib/calls/CallActs.svelte";
  import CallOptions from "../lib/calls/CallOptions.svelte";
  import { CallLive } from "../lib/calls/live.svelte";
  import { headline, onFor, type Step } from "../lib/calls/logic";
  import type { Runtime } from "../lib/accounts/condition";

  const live = new CallLive();
  // Words alone: five with icons would be icons alone (Segmented).
  const TABS = [{ id: "call", label: "Call" }, { id: "people", label: "People" }, { id: "voice", label: "Voice" },
                { id: "acts", label: "Style" }, { id: "setup", label: "Setup" }];
  let tab = $state("call");
  let picked = $state<string[]>([]);
  let account = $state("");
  let checked = $state(false);
  let why = $state("");
  let loadError = $state("");

  const accounts = $derived($accountsRes.data.accounts.filter((a: Runtime) => a.platform === "discord"));
  const st = $derived(live.state);
  const on = $derived(st?.state === "on" || st?.state === "loading");
  const head = $derived(headline(st, live.running));
  const left = $derived((st?.steps ?? []).filter((x) => !x.ok));
  /** The list of what is missing: until it all worked once, and after that only when something is wrong while it is on. */
  const showSteps = $derived(!!st && left.length > 0 && (!st.ready || (on && left.some((x) => x.name !== "It hears the call" && x.name !== "It can talk"))));
  const speaker = $derived(account || live.account || picked[0] || accounts[0]?.id || "");

  onMount(async () => {
    accountsRes.refresh({ maxAge: 10_000 });
    try {
      const s = await api.callapp();
      picked = s.picked ?? [];
      why = s.why_not ?? "";
    } catch (e: any) {
      why = loadError = e?.message || "The app did not answer.";
    }
    checked = true;
    if (!why) live.open();
  });
  onDestroy(() => live.close());

  // Levels and pictures are only made while they are on screen.
  let hidden = $state(typeof document !== "undefined" && document.hidden);
  $effect(() => live.look(!hidden && on, !hidden && on && tab === "call" && !!st?.screen.streams.some((x) => x.watched)));

  // A command can lead to one of the program's own pages: the nearest one here.
  const PAGES: Record<string, string> = { call: "call", people: "people", voice: "voice", personality: "acts", model: "setup", screen: "setup", setup: "setup" };
  $effect(() => {
    if (!live.opened) return;
    tab = PAGES[live.opened] ?? tab;
    live.opened = "";
  });

  function turn() {
    play(on ? "off" : "on");
    if (on) live.send({ t: "off" });
    else live.send({ t: "on", account: speaker });
  }

  function fix(s: Step) {
    if (s.fix === "try_model") live.send({ t: "try_model", id: live.settings?.model });
    else if (s.fix === "on") turn();
    else if (s.fix === "test_line") live.cmd("/say Hey, can you hear me?");
    else if (s.fix) tab = PAGES[s.fix] ?? "setup";
  }
  const FIX: Record<string, string> = { try_model: "Try it", on: "Turn it on", test_line: "Say a line in the call" };

  async function pickUp(id: string, yes: boolean) {
    const was = picked;
    picked = yes ? [...picked.filter((x) => x !== id), id] : picked.filter((x) => x !== id);
    try {
      await api.configField("bot.calls.through_app", picked);
    } catch (e: any) {
      picked = was;
      toast(e?.message || "Could not save it.", "err");
    }
  }

  // ── A file: a voice, a way to act, a whole setup ──
  let chooser = $state<HTMLInputElement | null>(null);
  let over = $state(false);
  async function bring(files: FileList | null | undefined) {
    if (!files?.length) return;
    try {
      const r = await api.callappBring([...files]);
      play("ok");
      toast(r.text || "Added.", "ok");
    } catch (e: any) {
      play("err");
      toast(e?.message || "That file could not be used.", "err");
    }
    if (chooser) chooser.value = "";
  }
  const hasFiles = (e: DragEvent) => !!e.dataTransfer?.types.includes("Files");
</script>

<svelte:document onvisibilitychange={() => (hidden = document.hidden)} />

{#if checked && why}
  <NotHere feature="discord_app" />
  <ErrorNote text={loadError} />
  <p class="cs-why">Calls over a Discord account's own connection are in Settings, Calls.</p>
{:else if checked}
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <div class="cs" class:is-over={over}
       ondragover={(e) => { if (hasFiles(e)) { e.preventDefault(); over = true; } }}
       ondragleave={(e) => { if (!(e.currentTarget as HTMLElement).contains(e.relatedTarget as Node)) over = false; }}
       ondrop={(e) => { if (hasFiles(e)) { e.preventDefault(); over = false; bring(e.dataTransfer?.files); } }}>
    <section class="cs-hero glass" data-tone={head.tone}>
      <span class="cs-mark" style="--loud: {Math.min(1, Math.max(live.level.call, live.level.bot))}"><Icon name="phone" size={20} /></span>
      <div class="min-w-0 flex-1">
        <h2>{live.settings?.name || "Calls"}</h2>
        <p role="status">{live.error && !live.running ? live.error : head.text}{st?.state === "on" ? onFor(st.on_for) : ""}</p>
      </div>
      {#if accounts.length > 1}
        <Select size="sm" value={speaker} onchange={(v) => (account = String(v))}
                options={accounts.map((a: Runtime) => ({ value: a.id, label: a.display_name || a.username || `Discord ${a.account ?? 1}`, badge: true }))} />
      {/if}
      {#if st?.on_call || st?.screen.in_call}
        <Button kind="danger" size="sm" onclick={() => live.send({ t: "hang_up" })}>Hang up</Button>
      {/if}
      {#if st?.state === "on"}
        <Button kind="ghost" size="sm" onclick={() => live.cmd(st.muted ? "/unmute" : "/mute")}>
          <Icon name={st.muted ? "mic" : "micOff"} size={13} /> {st.muted ? "Let it answer" : "Quiet"}</Button>
        {#if st.talking}<Button kind="ghost" size="sm" onclick={() => live.cmd("/stop")}><Icon name="stop" size={12} /> Stop</Button>{/if}
      {/if}
      <Button size="sm" kind={on ? "ghost" : "primary"} loading={!live.connected || (!live.running && !live.error)} onclick={turn}>{on ? "Turn off" : "Turn on"}</Button>
    </section>

    {#if showSteps && st}
      <section class="cs-steps glass">
        <h3>{st.ready ? "Something needs you" : "Getting started"}</h3>
        {#each st.steps as s (s.name)}
          {@const next = s === left[0]}
          <div class="cs-step" class:is-ok={s.ok} class:is-next={next}>
            <span class="cs-tick">{#if s.ok}<Icon name="check" size={11} />{/if}</span>
            <div class="min-w-0 flex-1"><b>{s.name}</b>{#if next && s.help}<p>{s.help}</p>{/if}</div>
            {#if s.fix && !s.ok}<Button kind="ghost" size="sm" onclick={() => fix(s)}>{FIX[s.fix] ?? "Open Setup"}</Button>{/if}
          </div>
        {/each}
      </section>
    {/if}

    <div class="cs-tabs"><Segmented label="Part of the call" options={TABS} bind:value={tab} /></div>
    {#key tab}
      <div class="cs-tab">
        {#if tab === "call"}<CallNow {live} />
        {:else if tab === "people"}<CallPeople {live} />
        {:else if tab === "voice"}<CallVoice {live} bring={() => chooser?.click()} />
        {:else if tab === "acts"}<CallActs {live} bring={() => chooser?.click()} />
        {:else}<CallOptions {live} {accounts} {picked} {pickUp} bring={() => chooser?.click()} />{/if}
      </div>
    {/key}
    <input type="file" accept=".json,.onnx" multiple hidden bind:this={chooser} onchange={() => bring(chooser?.files)} />
    {#if over}<div class="cs-drop"><Icon name="download" size={20} />Drop it to add it</div>{/if}
  </div>
{/if}

<style>
  .cs { position: relative; display: flex; flex-direction: column; gap: 14px; }
  .cs-why { margin-top: 12px; font-size: 12.5px; color: var(--color-muted); }
  .cs-hero { --tone: var(--color-faint); display: flex; flex-wrap: wrap; align-items: center; gap: 12px; padding: 18px; }
  .cs-hero[data-tone="good"] { --tone: var(--color-good); }
  .cs-hero[data-tone="warn"] { --tone: var(--color-warn); }
  .cs-hero[data-tone="bad"] { --tone: var(--color-bad); }
  .cs-mark {
    display: grid; place-items: center; width: 46px; height: 46px; flex-shrink: 0; border-radius: 16px; color: var(--tone);
    background: color-mix(in srgb, var(--tone) 15%, transparent);
    box-shadow: 0 0 0 calc(var(--loud) * 9px) color-mix(in srgb, var(--tone) 18%, transparent);
    transition: box-shadow 0.12s linear, color 0.3s ease, background-color 0.3s ease;
  }
  h2 { overflow: hidden; font-size: 17px; font-weight: 650; letter-spacing: -0.01em; text-overflow: ellipsis; white-space: nowrap; color: var(--color-ink); }
  .cs-hero p { font-size: 12.5px; color: var(--color-muted); }
  .cs-steps { display: flex; flex-direction: column; gap: 2px; padding: 16px 18px; }
  .cs-steps h3 { margin-bottom: 6px; font-size: 13.5px; font-weight: 650; color: var(--color-ink); }
  .cs-step { display: flex; min-height: 34px; align-items: center; gap: 11px; font-size: 12.5px; color: var(--color-faint); }
  .cs-step b { font-weight: 600; }
  .cs-step.is-ok, .cs-step.is-next { color: var(--color-ink); }
  .cs-step p { margin: 1px 0 6px; line-height: 1.45; color: var(--color-muted); }
  .cs-tick { display: grid; place-items: center; width: 18px; height: 18px; flex-shrink: 0; border-radius: 50%;
             box-shadow: inset 0 0 0 1.5px var(--color-edge); transition: background-color 0.3s var(--swift), box-shadow 0.3s var(--swift); }
  .is-next .cs-tick { box-shadow: inset 0 0 0 1.5px var(--color-accent); }
  .is-ok .cs-tick { color: var(--color-bg); background: var(--color-good); box-shadow: none; animation: cs-tick 0.4s var(--jelly); }
  .cs-tabs { display: flex; }
  .cs-tab { animation: cs-in 0.28s var(--swift); }
  .cs-drop { position: absolute; inset: -6px; z-index: 30; display: flex; flex-direction: column; align-items: center; justify-content: center;
             gap: 8px; border: 2px dashed var(--color-accent); border-radius: 20px; font-size: 13px; font-weight: 600; color: var(--color-ink);
             background: color-mix(in srgb, var(--color-bg) 82%, transparent); pointer-events: none; }
  @keyframes cs-in { from { opacity: 0; transform: translateY(6px); } }
  @keyframes cs-tick { from { transform: scale(0.5); } }
  :global(:root[data-motion="off"]) :is(.cs-tab, .cs-tick) { animation: none; }
</style>
