<script lang="ts">
  import { open as openExternal } from "@tauri-apps/plugin-shell";
  import { parseNotes, type Inline } from "./release-notes";

  let { notes }: { notes: string } = $props();

  const blocks = $derived(parseNotes(notes));

  async function openLink(url: string) {
    try {
      await openExternal(url);
    } catch (e) {
      console.error("Could not open the link:", e);
    }
  }
</script>

{#snippet words(inline: Inline[])}
  {#each inline as part}
    {#if part.type === "strong"}<strong>{part.text}</strong>
    {:else if part.type === "em"}<em>{part.text}</em>
    {:else if part.type === "code"}<code>{part.text}</code>
    {:else if part.type === "link"}<button type="button" class="link" onclick={() => openLink(part.url)}>{part.text}</button>
    {:else}{part.text}{/if}
  {/each}
{/snippet}

{#each blocks as block}
  {#if block.type === "version"}
    <h3 class="version">{block.text}</h3>
  {:else if block.type === "heading"}
    <h4 class:large={block.level <= 2}>{@render words(block.inline)}</h4>
  {:else if block.type === "item"}
    <div class="item" style="margin-left: {block.depth * 16}px">
      <span class="marker">{block.marker}</span>
      <div>{@render words(block.inline)}</div>
    </div>
  {:else if block.type === "code"}
    <pre>{block.text}</pre>
  {:else}
    <p class:quote={block.type === "quote"}>{@render words(block.inline)}</p>
  {/if}
{/each}

<style>
  p,
  pre {
    margin: 0 0 10px;
  }

  strong {
    font-weight: 600;
    color: var(--vx-txt-0);
  }

  .version {
    margin: 18px 0 8px;
    font-family: var(--vx-mono);
    font-size: 14px;
    font-weight: 600;
    letter-spacing: normal;
    text-transform: none;
    color: var(--vx-cyan-1);
  }

  .version:first-child {
    margin-top: 0;
  }

  h4 {
    margin: 14px 0 6px;
    font-size: 13.5px;
    font-weight: 600;
    color: var(--vx-txt-0);
  }

  h4.large {
    font-size: 15px;
  }

  .item {
    display: flex;
    gap: 8px;
    margin-bottom: 6px;
  }

  .item + p {
    margin-top: 12px;
  }

  .item > div {
    min-width: 0;
  }

  .marker {
    flex: none;
    color: var(--vx-cyan-2);
  }

  .quote {
    padding-left: 10px;
    border-left: 2px solid var(--vx-line);
    color: var(--vx-txt-2);
  }

  code,
  pre {
    font-family: var(--vx-mono);
    font-size: 0.92em;
  }

  code {
    padding: 1px 4px;
    border-radius: 4px;
    background: var(--vx-bg-4);
  }

  pre {
    padding: 8px 10px;
    border-radius: 6px;
    background: var(--vx-bg-0);
    white-space: pre-wrap;
  }

  .link {
    display: inline;
    padding: 0;
    border: 0;
    background: none;
    font: inherit;
    text-align: left;
    color: var(--vx-cyan-1);
    text-decoration: underline;
    cursor: pointer;
  }
</style>
