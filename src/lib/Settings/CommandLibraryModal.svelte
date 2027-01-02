<script lang="ts">
  import { onDestroy } from "svelte";
  import { invoke } from "@tauri-apps/api/core";
  import type { OutputTarget, RoutineStep } from "./routing-types";
  import { describeCommand } from "./describe-command";
  import RoutineSteps from "./RoutineSteps.svelte";
  import {
    CATEGORIES,
    LIBRARY,
    buildTarget,
    isAdded,
    routineParts,
    runsOn,
    searchLibrary,
    settingError,
    startingValues,
    takenPhrases,
    type LibraryCommand,
    type Platform,
  } from "./command-library";
  import { config } from "../../stores/config";
  import { system } from "../system.svelte";
  import CustomSelect from "./CustomSelect.svelte";
  import VxModal from "../ui/VxModal.svelte";
  import VxIcon from "../ui/VxIcon.svelte";

  let {
    existingTargets,
    wake,
    onAdd,
    onClose,
  }: {
    existingTargets: OutputTarget[];
    /** "Hey Vox", or "Hey" and the agent's name. */
    wake: string;
    /** Saves the command, after any it needs; rejects when they could not be saved. */
    onAdd: (targets: OutputTarget[]) => Promise<void>;
    onClose: () => void;
  } = $props();

  const platform = $derived<Platform>(system.windows ? "windows" : "linux");
  const here = $derived(LIBRARY.filter((c) => runsOn(c, platform)));

  let query = $state("");
  let category = $state("all");
  const matching = $derived(searchLibrary(here, query));
  const shown = $derived(category === "all" ? matching : matching.filter((c) => c.category === category));
  let justAdded = $state<string | null>(null);

  // ── Customizing one command ────────────────────────────────────────────────

  let picked = $state.raw<LibraryCommand | null>(null);
  let phrase = $state("");
  let alsoSay = $state("");
  let values = $state<Record<string, string>>({});
  let sample = $state("");
  /** A routine's commands: the ones to add with it, and what it runs. */
  let parts = $state.raw<OutputTarget[]>([]);
  let steps = $state<RoutineStep[]>([]);
  let missing = $state<string[][]>([]);
  let showErrors = $state(false);
  let saveError = $state<string | null>(null);
  let trying = $state(false);
  let countdown = $state(0);
  let tried = $state<{ ok: boolean; message: string } | null>(null);
  let timer: ReturnType<typeof setTimeout> | undefined;
  /** Goes up whenever a try is given up, so that its answer is not shown elsewhere. */
  let attempt = 0;

  const split = (list: string) =>
    list
      .split(",")
      .map((p) => p.trim())
      .filter(Boolean);
  const say = $derived([phrase.trim(), ...split(alsoSay)]);
  const phraseError = $derived.by(() => {
    if (!phrase.trim()) return "Enter what you want to say.";
    if (new Set(say.map((p) => p.toLowerCase())).size < say.length) return "The same phrase is there twice.";
    const taken = takenPhrases(say, [...existingTargets, ...newParts]);
    return taken.length > 0 ? `You already have a command for “${taken.join("”, “")}”. Choose other words.` : null;
  });
  const newParts = $derived(parts.filter((p) => steps.some((s) => s.target === p.id)));
  const isRoutine = $derived(picked?.target.delivery === "routine");
  const stepsError = $derived.by(() => {
    if (!isRoutine) return null;
    if (steps.length === 0) return "Add at least one step.";
    const known = [...existingTargets, ...parts];
    const silent = steps.find((s) => known.find((k) => k.id === s.target)?.words === "required" && !s.text?.trim());
    return silent ? `Fill in what to say to “${known.find((k) => k.id === silent.target)?.label}”.` : null;
  });
  const settingErrors = $derived(
    Object.fromEntries((picked?.settings ?? []).map((s) => [s.key, settingError(s, values[s.key] ?? "")])),
  );
  const settingsOk = $derived(Object.values(settingErrors).every((e) => !e));
  const target = $derived.by(() => {
    if (!picked) return null;
    const built = buildTarget(picked, say, values, existingTargets);
    return isRoutine ? { ...built, steps } : built;
  });

  function stopTrying() {
    attempt++;
    clearTimeout(timer);
    trying = false;
    countdown = 0;
    tried = null;
  }
  onDestroy(stopTrying);

  async function pick(command: LibraryCommand) {
    stopTrying();
    picked = command;
    phrase = command.say[0];
    alsoSay = command.say.slice(1).join(", ");
    const ai = $config?.openai;
    values = startingValues(command, ai?.enabled && !ai.on_server ? { ai_server: ai.endpoint, ai_model: ai.model } : {});
    sample = command.sample ?? "";
    const made = routineParts(command, existingTargets);
    parts = Object.values(made).filter((p) => !existingTargets.includes(p));
    steps = (command.target.steps ?? []).map((s) => ({ target: made[s.target].id, text: s.text ?? "" }));
    missing = [];
    showErrors = false;
    saveError = null;
    justAdded = null;
    const groups = command.needs?.[platform] ?? [];
    if (groups.length === 0) return;
    try {
      const absent = await invoke<string[]>("missing_programs", { programs: groups.flat() });
      if (picked === command) missing = groups.filter((g) => g.every((p) => absent.includes(p)));
    } catch (e) {
      console.error("missing_programs:", e);
    }
  }

  function back() {
    stopTrying();
    picked = null;
  }

  function example(command: LibraryCommand): string {
    return `${wake}, ${command.say[0]}${command.sample ? ` ${command.sample}` : ""}`;
  }

  function tryIt() {
    if (!target) return;
    stopTrying();
    if (!settingsOk || stepsError) {
      showErrors = true;
      return;
    }
    trying = true;
    // A shortcut goes to the focused window, so leave time to switch to it.
    countdown = target.delivery === "keys" ? 3 : 0;
    const mine = attempt;
    const tick = () => {
      if (countdown > 0) {
        timer = setTimeout(() => {
          countdown--;
          tick();
        }, 1000);
        return;
      }
      void run(mine);
    };
    tick();
  }

  async function run(mine: number) {
    let result: { ok: boolean; message: string };
    try {
      await invoke("try_output_command", {
        target: $state.snapshot(target),
        text: picked?.sample ? sample.trim() : "",
        parts: isRoutine ? $state.snapshot([...existingTargets, ...parts]) : null,
      });
      result = { ok: true, message: "Sent. Check that it did what you expected." };
    } catch (e) {
      result = { ok: false, message: `That didn't work: ${e}` };
    }
    if (mine !== attempt) return;
    trying = false;
    tried = result;
  }

  async function add() {
    if (!target || !picked) return;
    showErrors = true;
    if (phraseError || !settingsOk || stepsError) return;
    const said = `${wake}, ${phrase.trim()}${picked.sample ? ` ${picked.sample}` : ""}`;
    try {
      await onAdd($state.snapshot([...newParts, target]) as OutputTarget[]);
      back();
      justAdded = said;
    } catch (e) {
      saveError = `It could not be saved: ${e}`;
    }
  }
</script>

<VxModal
  title={picked ? picked.title : "Command Library"}
  eyebrow="// output commands · library"
  titleId="command-library-title"
  maxWidth="920px"
  {onClose}
>
  {#if picked && target}
    <button type="button" class="back" onclick={back}>← All commands</button>
    <p class="about">{picked.about}</p>

    {#if missing.length > 0}
      <div class="vx-banner bad" role="alert">
        <VxIcon name="alert" size={15} />
        <span>
          This needs {missing.map((g) => g.join(" or ")).join(", and ")}, which isn't installed on this computer. Install
          it first, or the command won't do anything.
        </span>
      </div>
    {/if}

    <label class="lib-field">
      <span>What you say</span>
      <input type="text" bind:value={phrase} />
    </label>
    <label class="lib-field">
      <span>Also works</span>
      <input type="text" bind:value={alsoSay} />
      <small>Other phrases for the same command, separated by commas.</small>
    </label>
    {#if phraseError}
      <p class="problem" role="alert">{phraseError}</p>
    {/if}

    {#each picked.settings ?? [] as s (s.key)}
      <div class="lib-field">
        {#if s.options}
          <span>{s.label}</span>
          <CustomSelect bind:value={values[s.key]} options={s.options} />
        {:else}
          <label class="lib-field">
            <span>{s.label}</span>
            <input
              type="text"
              bind:value={values[s.key]}
              placeholder={s.example ? `e.g. ${s.example}` : ""}
              inputmode={s.kind === "number" ? "numeric" : undefined}
            />
          </label>
        {/if}
        {#if s.hint}<small>{s.hint}</small>{/if}
        {#if settingErrors[s.key] && (showErrors || values[s.key])}
          <p class="problem">{settingErrors[s.key]}</p>
        {/if}
      </div>
    {/each}

    {#if isRoutine}
      <div class="lib-field">
        <span>What it does, in order</span>
        <RoutineSteps bind:steps commands={[...existingTargets, ...parts]} />
        {#if stepsError && showErrors}
          <p class="problem" role="alert">{stepsError}</p>
        {/if}
        {#if newParts.length > 0}
          <small>
            Adds {newParts.length === 1 ? "this command" : "these commands"} too, so you can also say
            {newParts.length === 1 ? "it on its own" : "them on their own"}: {newParts.map((p) => p.label).join(", ")}.
          </small>
        {/if}
      </div>
    {/if}

    <div class="summary">
      <p>
        Say <em>“{wake}, {phrase.trim() || "…"}{picked.sample ? ` ${sample.trim() || "…"}` : ""}”</em>
      </p>
      <p class="does" data-testid="does">{describeCommand(target, [...existingTargets, ...parts])}</p>
      <p class="safety">
        <VxIcon name="shield" size={13} />
        {picked.sample
          ? picked.target.delivery === "chat"
            ? "What you say goes to the AI model you chose, and its reply is only ever used as text."
            : "What you say is only ever used as text. It can't run anything else."
          : "It always does this one thing, whatever else you say."}
      </p>
    </div>

    <div class="try">
      {#if picked.sample}
        <label class="lib-field">
          <span>Try it with</span>
          <input type="text" bind:value={sample} />
        </label>
      {/if}
      <button
        type="button"
        class="vx-btn"
        disabled={trying || (!!picked.sample && !sample.trim())}
        onclick={tryIt}
      >
        <VxIcon name="play" size={13} />
        {countdown > 0 ? `Pressing in ${countdown}…` : "Try it now"}
      </button>
    </div>
    <p class="try-note" role="status">
      {#if countdown > 0}
        Click the window where the keys should go.
      {:else if tried}
        <span class:problem={!tried.ok}>{tried.message}</span>
      {:else}
        Trying it does the real thing on this computer. It doesn't add the command.
      {/if}
    </p>
    {#if saveError}
      <p class="problem" role="alert">{saveError}</p>
    {/if}
  {:else}
    {#if justAdded}
      <div class="vx-banner cyan" role="status">
        <VxIcon name="check-circle" size={15} />
        <span>Added. Start dictation and say <strong>“{justAdded}”</strong>.</span>
      </div>
    {/if}
    <label class="search">
      <VxIcon name="search" size={15} />
      <!-- svelte-ignore a11y_autofocus -->
      <input type="search" bind:value={query} placeholder="Search: music, email, screenshot…" aria-label="Search commands" autofocus />
    </label>
    <div class="cats" role="group" aria-label="Categories">
      {#each [{ id: "all", label: "All" }, ...CATEGORIES] as c (c.id)}
        <button type="button" class="cat" aria-pressed={category === c.id} onclick={() => (category = c.id)}>
          {c.label}
          <span>{c.id === "all" ? matching.length : matching.filter((m) => m.category === c.id).length}</span>
        </button>
      {/each}
    </div>

    <div class="grid">
      {#each shown as c (c.id)}
        <button type="button" class="command" onclick={() => pick(c)}>
          <span class="command-top">
            <span class="command-title">{c.title}</span>
            {#if isAdded(c, existingTargets)}
              <span class="vx-pill good">Added</span>
            {/if}
          </span>
          <span class="command-say">“{example(c)}”</span>
          <span class="command-about">{c.about}</span>
        </button>
      {:else}
        <p class="nothing">
          No command matches{query.trim() ? ` “${query.trim()}”` : ""}{category === "all" ? "" : " in this category"}.
          {#if category !== "all" && matching.length > 0}
            <button type="button" class="back" onclick={() => (category = "all")}>Look in all categories</button>
          {/if}
        </p>
      {/each}
    </div>
  {/if}

  {#snippet footer()}
    {#if picked}
      <button type="button" class="vx-btn" onclick={back}>Back</button>
      <button type="button" class="vx-btn vx-primary" onclick={add}>
        <VxIcon name="plus" size={14} /> Add command
      </button>
    {:else}
      <button type="button" class="vx-btn" onclick={onClose}>Done</button>
    {/if}
  {/snippet}
</VxModal>

<style>
  .search {
    display: flex;
    align-items: center;
    gap: 9px;
    padding: 0 12px;
    background: var(--vx-bg-0);
    border: 1px solid var(--vx-line-2);
    border-radius: var(--vx-r-sm);
    color: var(--vx-txt-2);
    flex: none;
  }
  .search:focus-within {
    border-color: var(--vx-cyan-1);
  }
  .search input {
    flex: 1;
    min-width: 0;
    padding: 10px 0;
    background: none;
    border: 0;
    outline: none;
    box-shadow: none;
    color: var(--vx-txt-0);
    font-size: 13.5px;
  }

  .cats {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    flex: none;
  }
  .cat {
    display: flex;
    gap: 6px;
    padding: 5px 11px;
    border-radius: 999px;
    border: 1px solid var(--vx-line-2);
    background: transparent;
    color: var(--vx-txt-1);
    font-size: 12px;
    cursor: pointer;
  }
  .cat span {
    color: var(--vx-txt-2);
    font-variant-numeric: tabular-nums;
  }
  .cat:hover {
    border-color: var(--vx-cyan-1);
  }
  .cat[aria-pressed="true"] {
    border-color: var(--vx-cyan-1);
    color: var(--vx-cyan-1);
  }

  .grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(255px, 1fr));
    gap: 10px;
  }
  .command {
    display: flex;
    flex-direction: column;
    gap: 6px;
    padding: 13px 14px;
    text-align: left;
    background: var(--vx-bg-2);
    border: 1px solid var(--vx-line);
    border-radius: var(--vx-r-md);
    cursor: pointer;
  }
  .command:hover,
  .command:focus-visible {
    border-color: var(--vx-cyan-1);
  }
  .command-top {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
  }
  .command-title {
    font-size: 13.5px;
    font-weight: 600;
    color: var(--vx-txt-0);
  }
  .command-say,
  .summary em {
    font-style: normal;
    font-family: var(--vx-mono);
    font-size: 11.5px;
    line-height: 1.45;
    color: var(--vx-cyan-1);
  }
  .command-about {
    font-size: 12px;
    line-height: 1.45;
    color: var(--vx-txt-2);
  }
  .nothing {
    grid-column: 1 / -1;
    margin: 24px 0;
    text-align: center;
    font-size: 13px;
    color: var(--vx-txt-2);
  }

  .back {
    align-self: flex-start;
    padding: 0;
    background: none;
    border: 0;
    color: var(--vx-cyan-1);
    font-size: 12.5px;
    cursor: pointer;
  }
  .about {
    margin: 0;
    font-size: 13px;
    line-height: 1.5;
    color: var(--vx-txt-1);
  }
  .lib-field {
    display: flex;
    flex-direction: column;
    gap: 5px;
    font-size: 12.5px;
    font-weight: 500;
    color: var(--vx-txt-0);
  }
  .lib-field input {
    width: 100%;
  }
  .lib-field small {
    font-size: 11.5px;
    font-weight: 400;
    color: var(--vx-txt-2);
  }
  .problem {
    margin: 0;
    font-size: 12px;
    color: var(--vx-bad);
  }

  .summary {
    display: flex;
    flex-direction: column;
    gap: 6px;
    padding: 12px 14px;
    background: var(--vx-bg-0);
    border: 1px solid var(--vx-line);
    border-radius: var(--vx-r-md);
    font-size: 12.5px;
    color: var(--vx-txt-1);
  }
  .summary p {
    margin: 0;
    overflow-wrap: anywhere;
  }
  .summary .safety {
    display: flex;
    align-items: center;
    gap: 6px;
    font-size: 12px;
    color: var(--vx-txt-2);
  }

  .try {
    display: flex;
    align-items: flex-end;
    gap: 10px;
  }
  .try .lib-field {
    flex: 1;
    min-width: 0;
  }
  .try .vx-btn {
    flex: none;
  }
  .try-note {
    margin: -6px 0 0;
    font-size: 12px;
    color: var(--vx-txt-2);
  }
</style>
