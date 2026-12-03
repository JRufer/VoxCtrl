<script lang="ts">
  import { onMount, type Snippet } from "svelte";
  import VxIcon from "./VxIcon.svelte";

  let {
    title,
    eyebrow = "",
    titleId = "vx-modal-title",
    maxWidth = "560px",
    nested = false,
    onClose,
    children,
    footer,
  }: {
    title: string;
    eyebrow?: string;
    titleId?: string;
    maxWidth?: string;
    nested?: boolean;
    onClose: () => void;
    children: Snippet;
    footer?: Snippet;
  } = $props();

  let dialogEl = $state<HTMLDialogElement | null>(null);

  onMount(() => {
    if (!dialogEl) return;
    if (typeof dialogEl.showModal === "function") {
      try {
        dialogEl.showModal();
      } catch {
        dialogEl.setAttribute("open", "");
      }
    } else {
      dialogEl.setAttribute("open", "");
    }
  });
</script>

<dialog
  class="vx-modal-dialog"
  class:nested
  style:max-width={maxWidth}
  bind:this={dialogEl}
  aria-labelledby={titleId}
  oncancel={(e) => {
    e.preventDefault();
    onClose();
  }}
>
  <div class="vx-modal-header">
    <div class="vx-modal-title-col">
      {#if eyebrow}
        <span class="vx-eyebrow">{eyebrow}</span>
      {/if}
      <h3 id={titleId} class="vx-modal-title">{title}</h3>
    </div>
    <button type="button" class="close-btn vx-modal-close" onclick={onClose} aria-label="Close">
      <VxIcon name="x" size={16} />
    </button>
  </div>

  <div class="vx-modal-body">
    {@render children()}
  </div>

  {#if footer}
    <div class="vx-modal-footer">
      {@render footer()}
    </div>
  {/if}
</dialog>

<style>
  .vx-modal-dialog {
    margin: auto;
    padding: 0;
    width: 92%;
    max-height: 88vh;
    background: var(--vx-bg-1);
    color: var(--vx-txt-0);
    border: 1px solid var(--vx-line-2);
    border-radius: var(--vx-r-lg);
    box-shadow: var(--vx-modal-shadow);
    overflow: hidden;
  }

  .vx-modal-dialog[open] {
    display: flex;
    flex-direction: column;
  }

  .vx-modal-dialog::backdrop {
    background: rgba(7, 9, 13, 0.74);
  }

  .vx-modal-dialog.nested::backdrop {
    background: rgba(7, 9, 13, 0.55);
  }

  .vx-modal-header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding: 15px 20px;
    border-bottom: 1px solid var(--vx-line);
    background: var(--vx-bg-2);
    flex: none;
  }

  .vx-modal-title-col {
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .vx-modal-title {
    margin: 0;
    font-family: var(--vx-sans);
    font-size: 15.5px;
    font-weight: 600;
    letter-spacing: -0.01em;
    text-transform: none;
    color: var(--vx-txt-0);
  }

  .vx-modal-close {
    width: 30px;
    height: 30px;
    border-radius: 7px;
    display: grid;
    place-items: center;
    color: var(--vx-txt-2);
    background: transparent;
    border: 1px solid transparent;
    cursor: pointer;
    transition: all 0.15s ease;
  }

  .vx-modal-close:hover {
    color: var(--vx-txt-0);
    background: rgba(255, 255, 255, 0.06);
    border-color: var(--vx-line-2);
  }

  .vx-modal-body {
    padding: 18px 20px;
    overflow-y: auto;
    display: flex;
    flex-direction: column;
    gap: 14px;
    flex: 1;
    min-height: 0;
  }

  .vx-modal-footer {
    display: flex;
    align-items: center;
    justify-content: flex-end;
    gap: 10px;
    padding: 13px 20px;
    border-top: 1px solid var(--vx-line);
    background: var(--vx-bg-2);
    flex: none;
  }
</style>
