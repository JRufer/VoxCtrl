<script lang="ts">
  /**
   * Dark Pill: a translucent black card with a red audio bubble, a 9-bar
   * waveform and the routing target along the top, and the live transcript below.
   *
   * Ported from the "Dark Pill" custom overlay in JRufer/VoxCtrl-Scripts-and-Overlays
   * so it ships with the app. The markup and CSS are kept as close to the
   * original as possible: the original is CSS-only and reads the --voxctrl-*
   * custom properties, so this component writes those same properties onto
   * its own root instead of relying on the page root (which also lets the
   * preview capture harness render it outside the overlay window).
   */
  import { onMount } from "svelte";
  import { onLevelFrame } from "./audio-level";
  import { status, mcpRecording, micSilent } from "../../stores/status";
  import { liveTranscript, liveTextShown } from "../../stores/liveTranscript";
  import OfflineMark from "./OfflineMark.svelte";

  let { recording = false, speaking = false, active = true } = $props();

  let scene = $state<HTMLElement | undefined>(undefined);

  const targetLabel = $derived($status.active_target_label || "Focused Window");
  const committed = $derived($liveTranscript.committed.trim());
  const tentative = $derived($liveTranscript.tentative.trim());
  const hasLiveText = $derived(committed !== "" || tentative !== "");

  // The level changes every frame: written straight onto the element rather
  // than through reactive state, so it never re-renders the markup.
  onMount(() =>
    onLevelFrame((level) => {
      scene?.style.setProperty("--voxctrl-audio-level", level.toFixed(3));
    }),
  );
</script>

<div
  class="dp-scene"
  bind:this={scene}
  style:--vx-on={active ? 1 : 0}
  style:--voxctrl-recording={recording ? 1 : 0}
  style:--voxctrl-processing={$status.processing ? 1 : 0}
  style:--voxctrl-speaking={speaking ? 1 : 0}
  style:--voxctrl-mcp-recording={$mcpRecording ? 1 : 0}
  style:--voxctrl-audio-ready={$status.audio_ready !== false ? 1 : 0}
  style:--voxctrl-mic-silent={$micSilent ? 1 : 0}
  style:--voxctrl-live-enabled={$liveTextShown ? 1 : 0}
  style:--voxctrl-has-live-text={hasLiveText ? 1 : 0}
>
  <!-- Soft blue glow behind the pill; breathes on its own slow loop. -->
  <div class="dp-glow"></div>

  <div class="dp-pill">
    <!-- Top row: audio bubble, waveform, target readout. -->
    <div class="dp-top">
      <span class="dp-dot"></span>

      <div class="dp-wave">
        <span class="dp-bar"></span>
        <span class="dp-bar"></span>
        <span class="dp-bar"></span>
        <span class="dp-bar"></span>
        <span class="dp-bar"></span>
        <span class="dp-bar"></span>
        <span class="dp-bar"></span>
        <span class="dp-bar"></span>
        <span class="dp-bar"></span>
      </div>

      <div class="dp-target">
        <span class="dp-target-label">Target:<OfflineMark --om-gap="0.6em" /></span>
        <span class="dp-target-name">{targetLabel}</span>
      </div>
    </div>

    <!-- Text area: about three lines of 9px text. The live transcript sits at the bottom
         and grows upward, so the newest words are always visible. -->
    <div class="dp-text">
      <!-- Status line shown until the first words arrive. All the labels
           are pre-rendered and faded with the state formulas, since CSS
           can't swap text. -->
      <div class="dp-status">
        <span class="dp-status-label dp-s-init">Connecting…</span>
        <span class="dp-status-label dp-s-silent">No sound from your mic. Check Settings → Audio.</span>
        <span class="dp-status-label dp-s-rec">Listening…</span>
        <span class="dp-status-label dp-s-proc">Transcribing…</span>
        <span class="dp-status-label dp-s-speak">Speaking…</span>
        <span class="dp-status-label dp-s-mcp">Listening for MCP…</span>
      </div>
      <div class="dp-live dp-live-split">{#if committed}<span>{committed}</span>{/if}{#if committed && tentative}{" "}{/if}{#if tentative}<span class="dp-tentative">{tentative}</span>{/if}</div>
    </div>
  </div>
</div>

<style>
.dp-scene {
  position: relative;
  display: inline-block;
  width: 300px;
  /* Collapses to the top row alone when live text is switched off. */
  height: calc(56px + 56px * var(--voxctrl-live-enabled, 1));
  pointer-events: none;
  user-select: none;
}

.dp-scene,
.dp-glow,
.dp-pill {
  /* ---- Mutually-exclusive state flags (priority chain) ----
   *    Multiple --voxctrl-* booleans can technically be 1 at once, but we
   *    want exactly one "current" state driving color/text/animation.
   *    Each tier is multiplied by (1 - every higher-priority tier). */
  --mcp: var(--voxctrl-mcp-recording, 0);
  --proc: calc(var(--voxctrl-processing, 0) * (1 - var(--mcp)));
  --speak: calc(var(--voxctrl-speaking, 0) * (1 - var(--mcp)) * (1 - var(--proc)));
  --rec: calc(
    var(--voxctrl-recording, 0) * var(--voxctrl-audio-ready, 1) *
    (1 - var(--mcp)) * (1 - var(--proc)) * (1 - var(--speak))
  );
  --init: calc(
    var(--voxctrl-recording, 0) * (1 - var(--voxctrl-audio-ready, 1)) *
    (1 - var(--mcp)) * (1 - var(--proc)) * (1 - var(--speak))
  );
  --active: var(--vx-on, 0);

  /* ---- Living color: one blended state color, channel by channel ----
   *    init = slate (connecting), rec = red (listening, matches the
   *    reference mockup's bubble), proc = amber (transcribing),
   *    speak = teal (TTS talking back), mcp = violet (MCP-triggered). */
  --wr: calc(150 * var(--init) + 255 * var(--rec) + 245 * var(--proc) + 20 * var(--speak) + 139 * var(--mcp));
  --wg: calc(155 * var(--init) + 70  * var(--rec) + 158 * var(--proc) + 184 * var(--speak) + 92  * var(--mcp));
  --wb: calc(165 * var(--init) + 70  * var(--rec) + 11  * var(--proc) + 166 * var(--speak) + 246 * var(--mcp));
}

/* ============================= Blue ambient glow ============================= */

/* Sits behind the pill, blurred and larger than it. Fades in/out with
 *  --active, and breathes on its own slow independent loop the whole
 *  time it's visible — ambient texture that has nothing to do with
 *  mic volume. */
.dp-glow {
  position: absolute;
  inset: -18px;
  border-radius: 24px;
  background: radial-gradient(
    ellipse at center,
    rgba(64, 140, 255, 0.55) 0%,
    rgba(64, 140, 255, 0.22) 45%,
    rgba(64, 140, 255, 0) 75%
  );
  opacity: var(--active, 0);
  filter: blur(2px);
  transition: opacity 0.5s ease;
  animation: dp-glow-breathe 4.2s ease-in-out infinite;
}

@keyframes dp-glow-breathe {
  0%, 100% { transform: scale(0.94); filter: blur(2px) brightness(0.9); }
  50%      { transform: scale(1.05); filter: blur(3px) brightness(1.25); }
}

/* ============================= The pill itself ============================= */

.dp-pill {
  position: relative;
  display: flex;
  flex-direction: column;
  width: 100%;
  height: 100%;
  padding: 0 18px calc(12px * var(--voxctrl-live-enabled, 1));
  box-sizing: border-box;
  border-radius: 14px;
  background: rgba(12, 12, 16, 0.72);
  border: 1px solid rgba(255, 255, 255, 0.08);
  backdrop-filter: blur(14px);
  -webkit-backdrop-filter: blur(14px);
  box-shadow: inset 0 1px 0 rgba(255, 255, 255, 0.06);
  font-family: -apple-system, BlinkMacSystemFont, 'Segoe UI', 'Inter', system-ui, sans-serif;

  /* Entrance/exit: a center-out "iris" width wipe. clip-path crops the
   *  already-fully-laid-out content symmetrically from both sides
   *  rather than scaling it, so nothing inside gets squished as it
   *  reveals/hides. */
  clip-path: inset(
    0 calc(50% * (1 - var(--active, 0))) 0 calc(50% * (1 - var(--active, 0)))
    round 14px
  );
  transition: clip-path 0.5s cubic-bezier(0.22, 1, 0.36, 1);
}

/* The top row: the whole of the original Dark Minimal bar. */
.dp-top {
  flex: 0 0 56px;
  display: flex;
  align-items: center;
  gap: 12px;
  min-width: 0;
}

/* ============================= Red audio bubble ============================= */

/* Swells and brightens directly with --voxctrl-audio-level — no ambient
 *  animation of its own, so it stays calm and small at silence and only
 *  comes alive when the user actually speaks. */
.dp-dot {
  flex: 0 0 auto;
  width: 10px;
  height: 10px;
  border-radius: 50%;
  background: rgb(var(--wr), var(--wg), var(--wb));
  transform: scale(calc(1 + var(--voxctrl-audio-level, 0) * 0.55));
  box-shadow: 0 0 calc(4px + var(--voxctrl-audio-level, 0) * 10px)
    calc(1px + var(--voxctrl-audio-level, 0) * 3px)
    rgba(var(--wr), var(--wg), var(--wb), calc(0.55 + var(--voxctrl-audio-level, 0) * 0.45));
  transition: transform 0.1s linear, box-shadow 0.1s linear;
}

/* ============================= Waveform bar matrix ============================= */

.dp-wave {
  flex: 0 0 auto;
  display: flex;
  align-items: center;
  gap: 3px;
  height: 100%;
}

/* Each bar has a fixed positional weight (--w) so the resting shape
 *  already reads as a waveform silhouette (short at the edges, tall in
 *  the middle) rather than flat equalizer blocks. --voxctrl-audio-level
 *  scales the extra height on top of that per-bar weight, and a
 *  slightly different transition speed per bar keeps the bounce from
 *  looking perfectly synchronized/mechanical. */
.dp-bar {
  width: 3px;
  border-radius: 2px;
  background: rgba(230, 233, 240, 0.9);
  height: calc(4px + var(--w, 0.5) * var(--voxctrl-audio-level, 0) * 22px);
  transition: height 0.12s ease-out;
}

.dp-bar:nth-child(1) { --w: 0.28; transition-duration: 0.16s; }
.dp-bar:nth-child(2) { --w: 0.5;  transition-duration: 0.1s; }
.dp-bar:nth-child(3) { --w: 0.72; transition-duration: 0.14s; }
.dp-bar:nth-child(4) { --w: 0.92; transition-duration: 0.09s; }
.dp-bar:nth-child(5) { --w: 1;    transition-duration: 0.13s; }
.dp-bar:nth-child(6) { --w: 0.85; transition-duration: 0.1s; }
.dp-bar:nth-child(7) { --w: 0.62; transition-duration: 0.15s; }
.dp-bar:nth-child(8) { --w: 0.4;  transition-duration: 0.11s; }
.dp-bar:nth-child(9) { --w: 0.25; transition-duration: 0.17s; }

/* ============================= Target readout ============================= */

.dp-target {
  flex: 1 1 auto;
  min-width: 0;
  display: flex;
  flex-direction: column;
  justify-content: center;
  gap: 1px;
  overflow: hidden;
}

.dp-target-label {
  font-size: 9px;
  font-weight: 600;
  letter-spacing: 0.08em;
  color: rgba(220, 222, 230, 0.55);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.dp-target-name {
  font-size: 14px;
  font-weight: 700;
  color: #f2f3f7;
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

/* ============================= Live text area ============================= */

/* The text area under the top row, separated by a thin rule. The live text
 *  is set at 9px — the same size as the smallest text in this overlay (the
 *  "Target:" label) — so about three lines of it fit in the space. */
.dp-text {
  position: relative;
  flex: 1 1 auto;
  min-height: 0;
  display: flex;
  align-items: flex-end;
  overflow: hidden;
  border-top: 1px solid rgba(255, 255, 255, 0.07);
  padding-top: 6px;
  /* Lines scrolling out of the top fade rather than being cut mid-glyph. */
  -webkit-mask-image: linear-gradient(to bottom, transparent 0, #000 10px);
  mask-image: linear-gradient(to bottom, transparent 0, #000 10px);
  opacity: var(--voxctrl-live-enabled, 1);
}

/* VoxCtrl fills this with the transcript so far. Bottom-aligned inside the
 *  fixed-height container, taller-than-two-lines text overflows upward and
 *  is clipped there, so the newest words stay in view. */
.dp-live {
  width: 100%;
  font-size: 9px;
  line-height: 12px;
  font-weight: 500;
  letter-spacing: 0.02em;
  color: #f2f3f7;
  overflow-wrap: anywhere;
  opacity: var(--voxctrl-has-live-text, 0);
  transition: opacity 0.2s ease;
}

.dp-live-split {
  opacity: var(--voxctrl-has-live-text, 0);
}

/* Words the engine may still correct: dimmer until they settle. */
.dp-tentative {
  color: rgba(242, 243, 247, 0.45);
  transition: color 0.25s ease;
}

/* Status line, shown only until the first words arrive. */
.dp-status {
  position: absolute;
  left: 0;
  right: 0;
  bottom: 0;
  height: 14px;
  opacity: calc(1 - var(--voxctrl-has-live-text, 0));
  transition: opacity 0.2s ease;
}

.dp-status-label {
  position: absolute;
  left: 0;
  bottom: 0;
  font-size: 10px;
  line-height: 14px;
  font-style: italic;
  color: rgba(220, 222, 230, 0.55);
  white-space: nowrap;
  transition: opacity 0.2s ease;
}

.dp-s-init  { opacity: calc(var(--init) * (1 - var(--voxctrl-mic-silent, 0))); }
/* The mic has sent only silence since the recording began: say so instead
 * of "Connecting…", which never ends in that case. */
.dp-s-silent { opacity: calc(var(--init) * var(--voxctrl-mic-silent, 0)); color: rgba(252, 211, 77, 0.9); }
.dp-s-rec   { opacity: var(--rec); }
.dp-s-proc  { opacity: var(--proc); }
.dp-s-speak { opacity: var(--speak); }
.dp-s-mcp   { opacity: var(--mcp); }
</style>
