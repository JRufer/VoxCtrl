<script module lang="ts">
  export interface AgentCardState {
    phase: "sent" | "working" | "replying" | "approval" | "reply" | "done" | "typing" | "typed" | "copied" | "remote" | "error";
    agent: string;
    text: string;
    detail: string;
    reply_window_secs: number;
  }
</script>

<script lang="ts">
  /**
   * The AI agent's card: what was sent, what the agent is doing, its reply as
   * it streams, an approval it is waiting on, and the reply window.
   *
   * Overlay.svelte draws it under whichever overlay style is selected, built
   * in or custom, so every style gets it without changes of its own. A custom
   * overlay can still react to it: `.overlay-root` carries `data-agent` with
   * the phase while a card is up (see docs/overlays.md).
   */
  let { card, on = false }: { card: AgentCardState; on?: boolean } = $props();

  const title = $derived.by(() => {
    const name = card.agent.toUpperCase();
    switch (card.phase) {
      case "sent":
        return `SENT TO ${name}`;
      case "working":
        return `${name} IS WORKING`;
      case "approval":
        return `${name} ASKS TO RUN`;
      case "error":
        return `${name} · PROBLEM`;
      case "typing":
        return `${name} IS WRITING`;
      case "typed":
        return `TYPED FROM ${name}`;
      case "copied":
        return `COPIED FROM ${name}`;
      case "remote":
        return "FROM YOUR PHONE";
      default:
        return name;
    }
  });

  // Keep the newest words in view while a reply streams in.
  let body = $state<HTMLDivElement | undefined>(undefined);
  $effect(() => {
    card.text;
    if (body) body.scrollTop = body.scrollHeight;
  });
</script>

<div class="agent-card {card.phase}" class:on role="status" aria-live="polite">
  <div class="head">
    {#if card.phase === "sent" || card.phase === "working" || card.phase === "typing"}
      <span class="dots" aria-hidden="true"><i></i><i></i><i></i></span>
    {:else if card.phase === "approval"}
      <span class="mark" aria-hidden="true">?</span>
    {:else if card.phase === "error"}
      <span class="mark" aria-hidden="true">!</span>
    {:else}
      <span class="dot" aria-hidden="true"></span>
    {/if}
    <span class="title">{title}</span>
  </div>

  {#if card.phase === "working" && card.detail}
    <div class="detail">{card.detail}</div>
  {/if}

  {#if card.phase === "approval"}
    {#if card.detail && card.detail !== card.text}
      <div class="text">{card.detail}</div>
    {/if}
    {#if card.text}
      <div class="command">{card.text}</div>
    {/if}
    <div class="foot">Say <strong>yes</strong> to approve or <strong>no</strong> to deny. Silence is a no.</div>
  {:else if card.text}
    <div class="text" bind:this={body}>{card.text}</div>
  {/if}

  {#if card.phase === "typed"}
    <div class="foot">
      {#if card.detail}{card.detail}{:else}Typed at the cursor. Say <strong>"Hey {card.agent}, …"</strong> to ask again.{/if}
    </div>
  {:else if card.phase === "copied"}
    <div class="foot">On the clipboard, ready to paste.</div>
  {:else if card.phase === "remote" && card.detail}
    <div class="foot">{card.detail}</div>
  {/if}

  {#if card.phase === "reply"}
    <div class="foot">
      <span class="reply-dot" aria-hidden="true"></span>
      Your next words go to {card.agent}
    </div>
    <div class="countdown" aria-hidden="true">
      {#key card.text}
        <span style="animation-duration: {Math.max(1, card.reply_window_secs)}s"></span>
      {/key}
    </div>
  {/if}
</div>

<style>
  .agent-card {
    --ac-accent: #38bdf8;
    --ac-soft: rgba(56, 189, 248, 0.5);
    position: relative;
    z-index: 10;
    box-sizing: border-box;
    width: 380px;
    max-width: 100%;
    padding: 12px 16px 13px;
    border-radius: 18px;
    display: flex;
    flex-direction: column;
    gap: 7px;
    font-family: 'Outfit', 'Inter', system-ui, sans-serif;
    color: #e0f2fe;
    background: rgba(8, 24, 38, 0.95);
    border: 1.2px solid var(--ac-soft);
    box-shadow: 0 10px 28px rgba(0, 0, 0, 0.5), 0 0 18px color-mix(in srgb, var(--ac-accent) 25%, transparent);
    opacity: 0;
    transform: translateY(10px);
    transition:
      transform 0.34s cubic-bezier(0.175, 0.885, 0.32, 1.25),
      opacity 0.28s ease,
      border-color 0.3s ease;
    pointer-events: none;
    flex-shrink: 0;
    overflow: hidden;
  }

  .agent-card.on {
    opacity: 1;
    transform: translateY(0);
  }

  .agent-card.approval {
    --ac-accent: #fbbf24;
    --ac-soft: rgba(251, 191, 36, 0.6);
    color: #fef3c7;
    background: rgba(38, 26, 6, 0.96);
  }

  .agent-card.error {
    --ac-accent: #f87171;
    --ac-soft: rgba(248, 113, 113, 0.6);
    color: #fee2e2;
    background: rgba(40, 10, 12, 0.96);
  }

  .agent-card.reply {
    --ac-accent: #34d399;
    --ac-soft: rgba(52, 211, 153, 0.6);
  }

  .head {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .title {
    font-size: 10px;
    font-weight: 850;
    letter-spacing: 0.15em;
    color: var(--ac-accent);
  }

  .dot {
    width: 8px;
    height: 8px;
    border-radius: 50%;
    background: var(--ac-accent);
  }

  .mark {
    width: 15px;
    height: 15px;
    border-radius: 50%;
    display: grid;
    place-items: center;
    font-size: 10px;
    font-weight: 800;
    color: #0b0f14;
    background: var(--ac-accent);
  }

  .dots {
    display: flex;
    gap: 3px;
  }

  .dots i {
    width: 5px;
    height: 5px;
    border-radius: 50%;
    background: var(--ac-accent);
    animation: ac-bounce 1s infinite ease-in-out;
  }

  .dots i:nth-child(2) { animation-delay: 0.15s; }
  .dots i:nth-child(3) { animation-delay: 0.3s; }

  @keyframes ac-bounce {
    0%, 80%, 100% { opacity: 0.3; transform: translateY(0); }
    40% { opacity: 1; transform: translateY(-3px); }
  }

  .detail {
    font-family: 'JetBrains Mono', ui-monospace, monospace;
    font-size: 10.5px;
    opacity: 0.7;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .text {
    font-size: 13px;
    font-weight: 500;
    line-height: 1.42;
    max-height: 132px;
    overflow: hidden;
    overflow-wrap: anywhere;
    white-space: pre-wrap;
    /* Lines leaving the top fade out instead of being cut mid-glyph. */
    -webkit-mask-image: linear-gradient(to bottom, transparent 0, #000 10px);
    mask-image: linear-gradient(to bottom, transparent 0, #000 10px);
    padding-top: 2px;
  }

  .command {
    font-family: 'JetBrains Mono', ui-monospace, monospace;
    font-size: 11.5px;
    line-height: 1.4;
    padding: 6px 8px;
    border-radius: 8px;
    background: rgba(0, 0, 0, 0.35);
    border: 1px solid color-mix(in srgb, var(--ac-accent) 30%, transparent);
    max-height: 62px;
    overflow: hidden;
    overflow-wrap: anywhere;
    white-space: pre-wrap;
  }

  .foot {
    display: flex;
    align-items: center;
    gap: 6px;
    font-size: 10.5px;
    font-weight: 600;
    color: var(--ac-accent);
  }

  .foot strong {
    font-weight: 800;
  }

  .reply-dot {
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: var(--ac-accent);
    animation: ac-pulse 1.2s infinite ease-in-out;
  }

  @keyframes ac-pulse {
    0%, 100% { opacity: 0.35; transform: scale(0.9); }
    50% { opacity: 1; transform: scale(1.15); }
  }

  .countdown {
    position: absolute;
    left: 0;
    right: 0;
    bottom: 0;
    height: 3px;
    background: rgba(255, 255, 255, 0.08);
  }

  .countdown span {
    display: block;
    height: 100%;
    width: 100%;
    transform-origin: left center;
    background: var(--ac-accent);
    animation: ac-drain linear forwards;
  }

  @keyframes ac-drain {
    from { transform: scaleX(1); }
    to { transform: scaleX(0); }
  }

  @media (prefers-reduced-motion: reduce) {
    .dots i, .reply-dot { animation: none; opacity: 1; }
  }
</style>
