<script lang="ts">
  let {
    value = $bindable(),
    options = [],
    disabled = false,
    defaultToFirst = false,
    onchange
  }: {
    value: any;
    /** `group` puts an option under a heading; consecutive options with the same group share one. */
    options: (string | { value: any; label: string; disabled?: boolean; group?: string })[];
    disabled?: boolean;
    defaultToFirst?: boolean;
    onchange?: (val: any) => void;
  } = $props();

  let isOpen = $state(false);
  let containerEl = $state<HTMLDivElement | null>(null);
  /** Inline `position: fixed` box for the open menu — see `positionMenu`. */
  let menuStyle = $state("");

  /** Gap between the trigger and its menu, and the margin kept to the viewport edge. */
  const MENU_GAP = 4;
  const VIEWPORT_MARGIN = 8;

  /**
   * Find any ancestor that forms a containing block for `position: fixed`
   * (e.g. elements with transform, perspective, filter, or will-change).
   */
  function getContainingBlock(el: HTMLElement): HTMLElement | null {
    let parent = el.parentElement;
    while (parent && parent !== document.body && parent !== document.documentElement) {
      const style = window.getComputedStyle(parent);
      if (
        (style.transform && style.transform !== "none") ||
        (style.perspective && style.perspective !== "none") ||
        (style.filter && style.filter !== "none") ||
        (style as any).contain === "paint" ||
        (style as any).contain === "layout" ||
        (style as any).contain === "strict" ||
        (style as any).contain === "content" ||
        (style as any).willChange === "transform"
      ) {
        return parent;
      }
      parent = parent.parentElement;
    }
    return null;
  }

  /**
   * Place the open menu in viewport coordinates.
   *
   * The menu cannot be positioned inside the wrapper: every settings panel and
   * the target editor scroll their content, and an absolutely positioned menu
   * is clipped by that `overflow` the moment it reaches the panel's edge —
   * which is what hid the lower half of the delivery list. Fixed positioning
   * escapes the clip, so the menu is measured against the trigger instead, and
   * flipped above it when the space below is too small.
   *
   * In CSS, `position: fixed` uses an ancestor as its containing block if that
   * ancestor has a `transform`, `perspective`, `filter`, or `will-change`. We
   * account for any such containing block so the menu remains accurately anchored.
   */
  function positionMenu() {
    if (!containerEl) return;
    const rect = containerEl.getBoundingClientRect();

    const containingBlock = getContainingBlock(containerEl);
    const cbRect = containingBlock ? containingBlock.getBoundingClientRect() : null;
    const parentLeft = cbRect ? cbRect.left : 0;
    const parentTop = cbRect ? cbRect.top : 0;
    const parentBottom = cbRect ? cbRect.bottom : window.innerHeight;

    const below = window.innerHeight - rect.bottom - MENU_GAP - VIEWPORT_MARGIN;
    const above = rect.top - MENU_GAP - VIEWPORT_MARGIN;
    const openUpwards = below < 160 && above > below;
    const maxHeight = Math.max(120, Math.floor(openUpwards ? above : below));

    menuStyle = openUpwards
      ? `position: fixed; left: ${rect.left - parentLeft}px; width: ${rect.width}px; ` +
        `bottom: ${parentBottom - rect.top + MENU_GAP}px; max-height: ${maxHeight}px;`
      : `position: fixed; left: ${rect.left - parentLeft}px; width: ${rect.width}px; ` +
        `top: ${rect.bottom + MENU_GAP - parentTop}px; max-height: ${maxHeight}px;`;
  }

  function toggleOpen() {
    isOpen = !isOpen;
    if (isOpen) positionMenu();
  }

  let normalizedOptions = $derived(
    options.map(opt => {
      if (typeof opt === "string") {
        return { value: opt, label: opt, disabled: false, group: undefined as string | undefined };
      }
      return {
        value: opt.value,
        label: opt.label,
        disabled: !!opt.disabled,
        group: opt.group
      };
    })
  );

  $effect(() => {
    if (defaultToFirst && normalizedOptions.length > 0) {
      const match = normalizedOptions.find(opt => opt.value === value);
      if (!match) {
        const first = normalizedOptions.find(opt => !opt.disabled) || normalizedOptions[0];
        if (first && value !== first.value) {
          value = first.value;
          if (onchange) {
            onchange(first.value);
          }
        }
      }
    }
  });

  let selectedLabel = $derived.by(() => {
    const selected = normalizedOptions.find(opt => opt.value === value);
    if (selected) return selected.label;
    if (defaultToFirst && normalizedOptions.length > 0) {
      const first = normalizedOptions.find(opt => !opt.disabled) || normalizedOptions[0];
      if (first) return first.label;
    }
    return (value !== undefined && value !== null ? String(value) : "");
  });

  // Click outside listener using Svelte 5 effect
  $effect(() => {
    if (!isOpen) return;

    const handleClickOutside = (event: MouseEvent) => {
      if (containerEl && !containerEl.contains(event.target as Node)) {
        isOpen = false;
      }
    };

    // A fixed menu does not travel with its trigger, so follow any scroll or
    // resize that moves it. `capture` catches scrolling panels, not just the
    // window.
    const reposition = () => positionMenu();

    document.addEventListener("click", handleClickOutside);
    window.addEventListener("scroll", reposition, true);
    window.addEventListener("resize", reposition);
    return () => {
      document.removeEventListener("click", handleClickOutside);
      window.removeEventListener("scroll", reposition, true);
      window.removeEventListener("resize", reposition);
    };
  });

  function selectOption(val: any) {
    value = val;
    isOpen = false;
    if (onchange) {
      onchange(val);
    }
  }
</script>

<div class="custom-select-wrapper" bind:this={containerEl}>
  <button
    type="button"
    class="custom-select-trigger"
    {disabled}
    onclick={toggleOpen}
  >
    {selectedLabel}
  </button>
  {#if isOpen && !disabled}
    <div class="custom-dropdown-menu" style={menuStyle}>
      {#each normalizedOptions as opt, i}
        {#if opt.group && opt.group !== normalizedOptions[i - 1]?.group}
          <div class="custom-dropdown-group" role="presentation">{opt.group}</div>
        {/if}
        <button
          type="button"
          class="custom-dropdown-item"
          disabled={opt.disabled}
          class:selected={opt.value === value}
          onclick={(e) => {
            e.preventDefault();
            e.stopPropagation();
            selectOption(opt.value);
          }}
        >
          {opt.label}
        </button>
      {/each}
    </div>
  {/if}
</div>

<style>
  .custom-select-wrapper {
    position: relative;
    flex: 2;
    min-width: 190px;
    width: 100%;
  }

  .custom-select-trigger {
    width: 100%;
    height: 36px;
    text-align: left;
    background: var(--vx-bg-2) url("data:image/svg+xml;utf8,<svg xmlns='http://www.w3.org/2000/svg' width='12' height='12' fill='none' stroke='%238a95a5' stroke-width='2' stroke-linecap='round' stroke-linejoin='round'><path d='m3 5 3 3 3-3'/></svg>") no-repeat right 12px center;
    background-size: 11px;
    color: var(--vx-txt-0);
    border: 1px solid var(--vx-line-2);
    border-radius: var(--vx-r-sm);
    padding: 0 34px 0 11px;
    cursor: pointer;
    user-select: none;
    font-size: 13px;
    font-weight: 500;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    transition: border-color 0.15s ease, background-color 0.15s ease, box-shadow 0.15s ease;
  }

  .custom-select-trigger:hover:not(:disabled) {
    border-color: var(--vx-txt-3);
    background-color: var(--vx-bg-3);
  }

  .custom-select-trigger:focus {
    border-color: var(--vx-cyan-0);
    box-shadow: var(--vx-focus-ring);
  }

  .custom-select-trigger:disabled {
    opacity: 0.45;
    cursor: not-allowed;
  }

  /* Position, width and max-height come from `menuStyle` (see positionMenu). */
  .custom-dropdown-menu {
    overflow-y: auto;
    background: var(--vx-bg-2);
    border: 1px solid var(--vx-line-2);
    border-radius: 8px;
    box-shadow: 0 14px 36px rgba(0, 0, 0, 0.6);
    z-index: 2000;
    display: flex;
    flex-direction: column;
    padding: 4px;
    gap: 2px;
  }

  .custom-dropdown-item {
    width: 100%;
    text-align: left;
    background: transparent;
    border: none;
    border-radius: var(--vx-r-sm);
    padding: 7px 10px;
    font-size: 13px;
    color: var(--vx-txt-1);
    cursor: pointer;
    transition: background 0.12s ease, color 0.12s ease;
  }

  .custom-dropdown-item:hover:not(:disabled) {
    background: rgba(255, 255, 255, 0.06);
    color: var(--vx-txt-0);
  }

  .custom-dropdown-item.selected {
    background: var(--vx-cyan-bg);
    color: var(--vx-cyan-1);
    font-weight: 600;
  }

  .custom-dropdown-group {
    padding: 8px 10px 3px;
    font-size: 10.5px;
    font-weight: 600;
    letter-spacing: 0.06em;
    text-transform: uppercase;
    color: var(--vx-txt-3);
    user-select: none;
  }

  .custom-dropdown-group:not(:first-child) {
    margin-top: 4px;
    border-top: 1px solid var(--vx-line);
  }

  .custom-dropdown-item:disabled {
    opacity: 0.4;
    cursor: not-allowed;
  }
</style>
