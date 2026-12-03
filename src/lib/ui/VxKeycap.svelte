<script lang="ts">
  let {
    keys,
    size = "md",
    hot = false,
    formatEvdev = false,
  }: {
    keys: string[];
    size?: "sm" | "md" | "lg";
    hot?: boolean;
    formatEvdev?: boolean;
  } = $props();

  function formatKey(raw: string): string {
    if (!formatEvdev) return raw;
    return raw.replace(/^KEY_/, "");
  }
</script>

<span class="vx-kbd-group">
  {#each keys as key, i}
    <kbd class="vx-kbd {size}" class:hot>{formatKey(key)}</kbd>
    {#if i < keys.length - 1}
      <span class="vx-kbd-plus" aria-hidden="true">+</span>
    {/if}
  {/each}
</span>

<style>
  .vx-kbd-group {
    display: inline-flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 5px;
  }

  .vx-kbd {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    min-width: 28px;
    height: 26px;
    padding: 0 8px;
    border-radius: var(--vx-r-sm);
    font-family: var(--vx-mono);
    font-size: 11.5px;
    font-weight: 600;
    color: var(--vx-txt-0);
    background: linear-gradient(180deg, var(--vx-bg-3), var(--vx-bg-2));
    border: 1px solid var(--vx-line-2);
    box-shadow: 0 2px 0 var(--vx-bg-0), inset 0 1px 0 rgba(255, 255, 255, 0.08);
    line-height: 1;
  }

  .vx-kbd.sm {
    min-width: 22px;
    height: 22px;
    padding: 0 6px;
    font-size: 10.5px;
  }

  .vx-kbd.lg {
    min-width: 52px;
    height: 50px;
    padding: 0 16px;
    border-radius: 11px;
    font-size: 15px;
    box-shadow: 0 4px 0 var(--vx-bg-0), inset 0 1px 0 rgba(255, 255, 255, 0.08);
  }

  .vx-kbd.hot {
    color: var(--vx-cyan-1);
    border-color: var(--vx-cyan-border);
    background: linear-gradient(180deg, rgba(34, 212, 239, 0.22), rgba(34, 212, 239, 0.08));
  }

  .vx-kbd-plus {
    font-family: var(--vx-mono);
    font-size: 12px;
    color: var(--vx-txt-3);
  }
</style>
