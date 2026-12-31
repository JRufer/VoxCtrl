<script lang="ts">
  import { onMount } from "svelte";
  import { invoke } from "@tauri-apps/api/core";
  import { config } from "../../stores/config";
  import { agentUnlocked, wakeName } from "../../stores/agentAccess";
  import { describeCommand } from "../Settings/describe-command";
  import type { OutputTarget } from "../Settings/routing-types";
  import VxTopbar from "../ui/VxTopbar.svelte";
  import VxIcon from "../ui/VxIcon.svelte";

  /** "What can I say?" (also tray → What you can say): every phrase that does something here. */

  interface Line {
    say: string;
    also: string[];
    does: string;
  }

  let targets = $state<OutputTarget[] | null>(null);
  let error = $state("");
  let query = $state("");

  const agentName = $derived(wakeName($config?.agent, $agentUnlocked));
  const agentOn = $derived($agentUnlocked && !!$config?.agent?.enabled);
  const wake = $derived(`Hey ${agentName}`);

  const yours = $derived<Line[]>(
    (targets ?? [])
      .filter((t) => t.id !== "default" && t.delivery !== "command")
      .map((t) => ({
        say: `${wake}, ${t.label || t.id}${t.words === "none" ? "" : " …"}`,
        also: t.also_say ?? [],
        does: describeCommand(t, targets ?? []),
      })),
  );
  const always = $derived<Line[]>([
    { say: "Scratch that", also: [], does: "Takes back the last thing you dictated" },
    ...(agentOn ? [{ say: `${wake}, …`, also: [], does: `Asks ${agentName} anything else` }] : []),
    ...Object.keys($config?.features?.snippets ?? {}).map((name) => ({
      say: $config.features.snippets_without_insert ? name : `Insert ${name}`,
      also: [],
      does: "Types the text you saved under that name",
    })),
  ]);

  function matching(lines: Line[]): Line[] {
    const words = query.toLowerCase().split(/\s+/).filter(Boolean);
    return lines.filter((l) => {
      const all = [l.say, l.does, ...l.also].join(" ").toLowerCase();
      return words.every((w) => all.includes(w));
    });
  }
  const groups = $derived(
    [
      { title: "Your commands", lines: matching(yours) },
      { title: "Always there", lines: matching(always) },
    ].filter((g) => g.lines.length > 0),
  );

  async function load() {
    try {
      targets = (await invoke<OutputTarget[]>("get_targets")) ?? [];
      error = "";
    } catch (e) {
      error = `Your commands could not be read: ${e}`;
    }
  }

  onMount(() => {
    void load();
    // Commands may have been added in Settings while this was open.
    window.addEventListener("focus", load);
    return () => window.removeEventListener("focus", load);
  });
</script>

<main class="vx-win commands-root">
  <VxTopbar scope="what you can say">
    {#snippet right()}
      <button type="button" class="vx-btn vx-sm" onclick={() => invoke("open_settings_tab", { tab: "commands" })}>
        <VxIcon name="plus" size={13} /> Add commands
      </button>
    {/snippet}
  </VxTopbar>

  <div class="shell">
    <p class="intro">Start dictation with your shortcut, then say one of these.</p>
    <label class="search">
      <VxIcon name="search" size={15} />
      <!-- svelte-ignore a11y_autofocus -->
      <input type="search" bind:value={query} placeholder="Search your commands" aria-label="Search your commands" autofocus />
    </label>

    {#if error}
      <div class="vx-banner bad" role="alert"><VxIcon name="alert" size={15} /> <span>{error}</span></div>
    {/if}

    <div class="list">
      {#each groups as group (group.title)}
        <h2>{group.title}</h2>
        <ul>
          {#each group.lines as line}
            <li>
              <span class="say">“{line.say}”</span>
              <span class="does">{line.does}</span>
              {#if line.also.length > 0}
                <span class="also">Also: {line.also.join(", ")}</span>
              {/if}
            </li>
          {/each}
        </ul>
      {/each}
      {#if query.trim() && groups.length === 0}
        <p class="empty">None of your commands match “{query.trim()}”.</p>
      {:else if targets && yours.length === 0 && !query.trim()}
        <p class="empty">
          You have no commands of your own yet. “Add commands” opens the library, with ready-made ones to pick from.
        </p>
      {/if}
    </div>
  </div>
</main>

<style>
  .shell {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
    gap: 12px;
    padding: 16px 18px;
  }
  .intro {
    margin: 0;
    font-size: 13px;
    color: var(--vx-txt-1);
  }
  .search {
    display: flex;
    align-items: center;
    gap: 9px;
    padding: 0 12px;
    background: var(--vx-bg-1);
    border: 1px solid var(--vx-line-2);
    border-radius: var(--vx-r-sm);
    color: var(--vx-txt-2);
  }
  .search:focus-within {
    border-color: var(--vx-cyan-1);
  }
  .search input {
    flex: 1;
    min-width: 0;
    padding: 9px 0;
    background: none;
    border: 0;
    outline: none;
    box-shadow: none;
    color: var(--vx-txt-0);
    font-size: 13.5px;
  }
  .list {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
  }
  h2 {
    margin: 10px 0 4px;
    font-size: 13px;
    font-weight: 600;
    color: var(--vx-txt-1);
  }
  ul {
    margin: 0;
    padding: 0;
    list-style: none;
  }
  li {
    display: flex;
    flex-direction: column;
    gap: 3px;
    padding: 9px 2px;
    border-bottom: 1px solid var(--vx-line);
    overflow-wrap: anywhere;
  }
  .say {
    font-family: var(--vx-mono);
    font-size: 13px;
    color: var(--vx-cyan-1);
  }
  .does {
    font-size: 12.5px;
    color: var(--vx-txt-1);
  }
  .also {
    font-size: 12px;
    color: var(--vx-txt-2);
  }
  .empty {
    margin: 24px 0;
    font-size: 13px;
    line-height: 1.5;
    color: var(--vx-txt-2);
  }
</style>
