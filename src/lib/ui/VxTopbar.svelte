<script lang="ts">
  import type { Snippet } from "svelte";
  import appIcon from "../../assets/app_icon.png";

  let {
    scope,
    right,
  }: {
    scope: string;
    right?: Snippet;
  } = $props();
</script>

<header class="vx-topbar">
  <img src={appIcon} class="vx-topbar-logo" alt="" />
  <span class="vx-wordmark">vox<span>ctrl</span></span>
  <span class="vx-topbar-scope">// {scope}</span>
  <div class="vx-topbar-spacer"></div>
  {#if right}
    <div class="vx-topbar-right">
      {@render right()}
    </div>
  {/if}
</header>

<style>
  .vx-topbar {
    height: 46px;
    flex: none;
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 0 18px;
    border-bottom: 1px solid var(--vx-line);
    background: rgba(20, 24, 31, 0.88);
    z-index: 2;
  }

  .vx-topbar-logo {
    width: 20px;
    height: 20px;
    border-radius: 5px;
    object-fit: contain;
    flex: none;
  }

  .vx-wordmark {
    font-weight: 700;
    font-size: 14.5px;
    letter-spacing: -0.02em;
    color: var(--vx-txt-0);
  }

  .vx-wordmark span {
    color: var(--vx-cyan-0);
  }

  .vx-topbar-scope {
    font-family: var(--vx-mono);
    font-size: 11px;
    letter-spacing: 0.1em;
    color: var(--vx-txt-2);
  }

  .vx-topbar-spacer {
    flex: 1;
  }

  .vx-topbar-right {
    display: flex;
    align-items: center;
    gap: 8px;
  }
</style>
