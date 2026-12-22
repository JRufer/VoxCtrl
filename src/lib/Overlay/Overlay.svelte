<script lang="ts">
  import { onMount } from "svelte";
  import { invoke } from "@tauri-apps/api/core";
  import { listen } from "@tauri-apps/api/event";
  import { recording, speaking, mcpRecording, status, micSilent } from "../../stores/status";
  import { config } from "../../stores/config";
  import { get } from "svelte/store";
  import {
    liveTranscript,
    liveTextShown,
    liveFullText,
    EMPTY_LIVE_TRANSCRIPT,
    type LiveTranscript,
  } from "../../stores/liveTranscript";
  import { clock } from "../Notes/notes";
  import AgentCard, { type AgentCardState } from "./AgentCard.svelte";
  import VoiceCard from "./VoiceCard.svelte";
  import Waveform from "./Waveform.svelte";
  import Pulse from "./Pulse.svelte";
  import BlueWave from "./BlueWave.svelte";
  import MonoBars from "./MonoBars.svelte";
  import Spectrum from "./Spectrum.svelte";
  import Terminal from "./Terminal.svelte";
  import Vinyl from "./Vinyl.svelte";
  import DarkPill from "./DarkPill.svelte";
  import Future from "./Future.svelte";

  interface CustomOverlay {
    name: string;
    html: string;
    css: string;
  }

  // Names of the built-in styles Overlay.svelte itself renders (see the
  // {#if overlay-style === ...} chain in the markup below), plus "none" —
  // anything outside this set is looked up as a custom overlay folder.
  const BUILTIN_STYLES = new Set([
    "waveform", "pulse", "blue_wave", "mono_bars", "spectrum", "terminal", "vinyl", "dark_pill", "future", "voice_card", "none",
  ]);

  let visible = $state(true);
  let activeCustomOverlay = $state<CustomOverlay | undefined>(undefined);

  const triggerLabel = $derived($status.active_target_label || "Focused Window");
  const targetLabel = $derived($status.active_target_label || "Focused Window");

  let commandOverlayActive = $state(false);
  let commandOverlayName = $state("");
  let commandOverlayText = $state("");
  let commandTimerId: any = null;
  // The AI agent's card (docs/agents.md): the backend decides what is on it.
  let agentCard = $state<AgentCardState | null>(null);
  // Only a well-formed card is drawn: anything else from the backend clears it.
  function isAgentCard(value: unknown): value is AgentCardState {
    const card = value as AgentCardState | null;
    return !!card && typeof card.phase === "string" && typeof card.agent === "string";
  }
  let unlistenAgentCard: (() => void) | null = null;
  let unlistenCommandExecuted: (() => void) | null = null;
  let unlistenCommandWithdrawn: (() => void) | null = null;
  let unlistenOverlayStyleSelected: (() => void) | null = null;

  // Recording notes (tray → Notes): only the time is shown, as it may be an hour.
  let notesSecs = $derived($config.ui.show_overlay ? ($status.notes_secs ?? null) : null);

  // Delay unmounting the visualizer when recording/speaking/command stops to allow CSS outro animation to finish
  let isRecordingOrSpeaking = $derived(
    notesSecs !== null ||
    ($recording && $config.ui.show_overlay) ||
    ($speaking && $config.tts.enabled && $config.tts.response_overlay) ||
    ($mcpRecording && $config.mcp.visual_feedback) ||
    (commandOverlayActive && $config.ui.show_command_overlay) ||
    agentCard !== null
  );

  // Recording wins: starting to dictate interrupts playback (begin_recording
  // stops TTS), and until the speaking flag catches up the user must still
  // see that they are being recorded rather than a stale SYSTEM RESPONDING.
  let isSystemResponding = $derived(
    $speaking && $config.tts.enabled && $config.tts.response_overlay && !$recording
  );
  let renderOverlay = $state(false);

  // The target visualizer belongs to recording. It gives way to the SYSTEM
  // RESPONDING pill so the two never overlap, and is dropped once recording
  // ends if the overlay stays up only for a command/MCP pill. When the whole
  // overlay is fading out it stays mounted, so its outro transition can play.
  let primaryVisualizerOn = $state(false);
  $effect(() => {
    if (!renderOverlay || isSystemResponding) {
      primaryVisualizerOn = false;
    } else if ($recording || $status.processing) {
      primaryVisualizerOn = true;
    } else if (isRecordingOrSpeaking) {
      primaryVisualizerOn = false;
    }
  });
  let showPrimaryVisualizer = $derived(
    $config.ui.overlay_style !== "none" && $config.ui.show_overlay && primaryVisualizerOn
  );
  let animateActive = $state(false);
  let timeoutId: any;
  let animateTimeoutId: any;

  $effect(() => {
    if (isRecordingOrSpeaking) {
      if (timeoutId) clearTimeout(timeoutId);
      renderOverlay = true;
      // The overlay window itself is created/destroyed by the Rust backend
      // (tray::spawn_status_ticker), not requested from here: this
      // component's own code stops running the instant the window that
      // hosts it is destroyed, so it can't be the thing that asks for the
      // window to come back next time — nothing would be left to notice
      // the next activation. This effect only drives the *content* inside
      // an already-live window.
      if (animateTimeoutId) clearTimeout(animateTimeoutId);
      animateTimeoutId = setTimeout(() => {
        animateActive = true;
      }, 25);
      // See loadActiveCustomOverlay's doc comment below: this is the
      // trigger that actually matters for "I edited the file, does the
      // next activation show it" — re-read on every activation, not just
      // when the style value itself happens to change.
      loadActiveCustomOverlay($config.ui.overlay_style);
    } else {
      animateActive = false;
      timeoutId = setTimeout(() => {
        renderOverlay = false;
      }, 450);
    }
    return () => {
      if (timeoutId) clearTimeout(timeoutId);
      if (animateTimeoutId) clearTimeout(animateTimeoutId);
    };
  });

  let processedHtml = $derived.by(() => {
    if (!activeCustomOverlay) return "";
    return activeCustomOverlay.html
      .replace(/\{\{trigger\}\}/g, triggerLabel)
      .replace(/\{\{target\}\}/g, targetLabel);
  });

  // ── Live transcript ──────────────────────────────────────────────────────
  // The backend streams the words being transcribed while the user speaks:
  // `committed` words that consecutive passes agreed on (they no longer
  // change), `tentative` words that may still be corrected, and finally the
  // finished, cleaned-up transcript with `final: true`.
  //
  // Built-in overlays read it from the liveTranscript store (LiveText.svelte).
  // A custom overlay opts in through its HTML: it cannot run script (the CSP
  // blocks it), so the text is written into its marked elements from here —
  //   [data-voxctrl-live-text]       the whole transcript (the original hook)
  //   [data-voxctrl-live-committed]  committed words only
  //   [data-voxctrl-live-tentative]  tentative words only
  // plus root properties --voxctrl-has-live-text, --voxctrl-live-final and
  // --voxctrl-live-split (always 1 here, so an overlay can show its split
  // view on this version and fall back to the whole-text element elsewhere)
  // and --voxctrl-live-enabled (0 when the user has switched live text off,
  // so an overlay can collapse its text area).
  // The backend only runs the extra mid-recording transcription when the
  // active overlay wants it.
  let customContentEl = $state<HTMLElement | undefined>(undefined);
  let unlistenLiveTranscript: (() => void) | null = null;

  function onLiveTranscript(payload: Partial<LiveTranscript> & { session_id: number; text?: string }) {
    const current = get(liveTranscript);
    // A pass from an earlier recording can land after the next one starts.
    if (payload.session_id < current.session_id) return;
    liveTranscript.set({
      session_id: payload.session_id,
      // Older backends sent only `text`: treat it all as tentative.
      committed: payload.committed ?? "",
      tentative: payload.tentative ?? (payload.committed === undefined ? payload.text ?? "" : ""),
      final: payload.final ?? false,
    });
  }

  $effect(() => {
    // A new recording starts with a clean slate.
    if ($recording) liveTranscript.update((t) => ({ ...EMPTY_LIVE_TRANSCRIPT, session_id: t.session_id }));
  });

  $effect(() => {
    // Re-applied after every render of the overlay's HTML, which replaces
    // the elements and would otherwise drop the text.
    const t = $liveTranscript;
    const text = liveFullText(t);
    void processedHtml;
    const root = document.documentElement;
    root.style.setProperty("--voxctrl-has-live-text", text ? "1" : "0");
    root.style.setProperty("--voxctrl-live-final", t.final ? "1" : "0");
    root.style.setProperty("--voxctrl-live-split", "1");
    root.style.setProperty("--voxctrl-live-enabled", $liveTextShown ? "1" : "0");
    if (!customContentEl) return;
    const fill = (selector: string, value: string) =>
      customContentEl!.querySelectorAll(selector).forEach((el) => {
        el.textContent = value;
        el.toggleAttribute("data-empty", !value);
      });
    fill("[data-voxctrl-live-text]", text);
    fill("[data-voxctrl-live-committed]", t.committed.trim());
    fill("[data-voxctrl-live-tentative]", t.tentative.trim());
  });

  let targetVolume = 0;
  let currentVolume = $state(0);
  let unlistenAudioLevel: (() => void) | null = null;
  let animationFrameId: number | null = null;

  /**
   * Drive the level smoothing while there is something to smooth.
   *
   * The loop used to run for the lifetime of the window, so an idle VoxCtrl
   * kept a 60 Hz callback alive — writing a CSS variable and forcing a style
   * recalculation every frame — for a volume that had decayed to a rounding
   * error. It now stops once the level has settled at zero and nothing is on
   * screen, and any new level restarts it.
   */
  function startAnimation() {
    if (animationFrameId !== null) return;
    animationFrameId = requestAnimationFrame(updateAnimation);
  }

  function updateAnimation() {
    // Smooth interpolation for visual reaction
    currentVolume += (targetVolume - currentVolume) * 0.42;
    targetVolume *= 0.82;
    // Snap the tail of the decay to zero so "settled" is a state the loop can
    // actually reach instead of an asymptote.
    if (targetVolume < 0.0005) targetVolume = 0;
    if (currentVolume < 0.0005) currentVolume = 0;

    // Dispatch high-performance window-level custom events
    if (activeCustomOverlay) {
      window.dispatchEvent(new CustomEvent("voxctrl-status", {
        detail: {
          recording: $recording,
          processing: $status.processing,
          speaking: $speaking,
          audio_ready: $status.audio_ready !== false,
          mic_silent: $micSilent,
          active_target_label: $status.active_target_label || "Focused Window",
          audio_level: currentVolume,
        }
      }));
    }

    if (currentVolume === 0 && targetVolume === 0 && !renderOverlay) {
      animationFrameId = null;
      return;
    }
    animationFrameId = requestAnimationFrame(updateAnimation);
  }

  // Anything that puts the overlay on screen also needs the loop running, even
  // before the first level arrives (a custom overlay reads its status from the
  // events the loop dispatches).
  $effect(() => {
    if (renderOverlay) startAnimation();
  });

  // A custom overlay's files are read fresh from disk right here — both
  // index.html and style.css together, in one call — not once at app
  // startup, and not cached in between, so editing either file always
  // shows up on the very next read with no app restart needed. This
  // window is created once and stays alive for the app's whole session
  // (see window::open_overlay_window), so without re-reading on demand
  // like this, whatever was on disk at startup is all it would ever show.
  //
  // Reading it again is triggered three different ways:
  //   1. The "overlay-style-selected" listener below, fired directly by
  //      Settings on every selection in the Overlay style dropdown —
  //      including re-selecting the style that's already active. This is
  //      the reliable one for "I edited the file, does picking this style
  //      show it right now": it bypasses the config store entirely, so it
  //      isn't subject to point 3 below.
  //   2. The isRecordingOrSpeaking effect above, on every activation (a
  //      dictation starts) — the guarantee for "will the next dictation
  //      show my edit", independent of anything Settings did.
  //   3. The style-change effect further down, which reacts to
  //      config.ui.overlay_style itself changing. Kept as a fallback for
  //      config changes that don't originate from that dropdown (e.g. a
  //      config file edited by hand), but not relied on alone: this
  //      window's copy of that value only updates when it *receives* a
  //      config-changed event with a different value than it already had,
  //      and Settings auto-saves on a debounce — two quick changes can
  //      collapse into one save equal to the original value, which this
  //      window never sees as a change at all.
  function loadActiveCustomOverlay(style: string) {
    if (BUILTIN_STYLES.has(style)) {
      activeCustomOverlay = undefined;
      return;
    }
    invoke<CustomOverlay | null>("get_custom_overlay", { name: style })
      .then((res) => {
        activeCustomOverlay = res ?? undefined;
      })
      .catch((e) => {
        console.error(`Failed to load custom overlay "${style}":`, e);
        activeCustomOverlay = undefined;
      });
  }

  $effect(() => {
    // Whenever the overlay style changes, temporarily unmount the visualizer for 1 tick
    // to force the WebKitGTK transparent compositor to completely wipe and flush the old frame buffer
    const style = $config.ui.overlay_style;
    visible = false;
    const timer = setTimeout(() => {
      visible = true;
    }, 25); // 25ms ensures a full repaint frame ticks in WebKitGTK

    loadActiveCustomOverlay(style);

    return () => clearTimeout(timer);
  });

  $effect(() => {
    const root = document.documentElement;
    root.style.setProperty("--voxctrl-audio-level", String(currentVolume));
    root.style.setProperty("--voxctrl-recording", $recording ? "1" : "0");
    root.style.setProperty("--voxctrl-processing", $status.processing ? "1" : "0");
    root.style.setProperty("--voxctrl-speaking", $speaking ? "1" : "0");
    root.style.setProperty("--voxctrl-mcp-recording", $mcpRecording ? "1" : "0");
    root.style.setProperty("--voxctrl-audio-ready", $status.audio_ready !== false ? "1" : "0");
    // 1 once a recording has run a moment on a microphone that sends only
    // silence (muted, switched off, or the wrong input device).
    root.style.setProperty("--voxctrl-mic-silent", $micSilent ? "1" : "0");
    // 1 while a remote speech engine's server is unreachable, so an overlay
    // can say that this dictation is running on the fallback (or will fail).
    root.style.setProperty("--voxctrl-offline", $status.remote_offline ? "1" : "0");
  });

  onMount(() => {
    // Add transparent overlay class dynamically to html and body
    document.documentElement.classList.add("overlay-window");
    document.body.classList.add("overlay-window");

    // Tell the backend this window has something to show. It is created
    // fully transparent, because a fresh webview is on screen well before it
    // has painted anything — which showed up as a black box flashing over
    // the overlay's bounds on every keybind press. Two frames rather than
    // one: the first fires before the paint that follows this mount, the
    // second once that paint has actually gone out. The backend reveals the
    // window anyway after a timeout, so an overlay that never gets here
    // still appears.
    requestAnimationFrame(() => {
      requestAnimationFrame(() => {
        invoke("overlay_content_ready").catch(() => {});
      });
    });

    // Force absolute transparency on HTML, body, and App containers to allow Tauri's transparent window to clip correctly
    document.documentElement.style.setProperty("background", "transparent", "important");
    document.body.style.setProperty("background", "transparent", "important");
    
    const appEl = document.getElementById("app");
    if (appEl) {
      appEl.style.setProperty("background", "transparent", "important");
    }

    // Custom overlays are fetched in the $effect above, which also runs once
    // on mount (and again on every style switch, so on-disk edits show up
    // without an app restart).

    // Fired directly by Settings (VisualTab.svelte) on every Overlay style
    // dropdown selection — see loadActiveCustomOverlay's doc comment above
    // for why this exists alongside the config-driven effect.
    listen<string>("overlay-style-selected", (event) => {
      loadActiveCustomOverlay(event.payload);
    }).then((unlisten) => {
      unlistenOverlayStyleSelected = unlisten;
    });

    // Listen to real-time audio levels from Rust backend
    listen<number>("audio-level", (event) => {
      targetVolume = Math.min(1.0, event.payload * 100.0);
      startAnimation();
      window.dispatchEvent(new CustomEvent("voxctrl-audio-level", { detail: event.payload }));
    }).then((unlisten) => {
      unlistenAudioLevel = unlisten;
    });

    listen<Partial<LiveTranscript> & { session_id: number; text?: string }>("live-transcript", (event) => {
      onLiveTranscript(event.payload);
    }).then((unlisten) => {
      unlistenLiveTranscript = unlisten;
    });

    const showCommandPill = (payload: { command: string; summary: string; duration_secs: number }) => {
      if (!$config.ui.show_command_overlay) return;
      commandOverlayName = payload.command;
      commandOverlayText = payload.summary;
      commandOverlayActive = true;
      if (commandTimerId) clearTimeout(commandTimerId);
      const durationMs = (payload.duration_secs || $config.ui.command_overlay_duration_secs || 3) * 1000;
      commandTimerId = setTimeout(() => {
        commandOverlayActive = false;
      }, durationMs);
    };

    listen<{ command: string; summary: string; duration_secs: number }>("command-executed", (event) => {
      showCommandPill(event.payload);
    }).then((unlisten) => {
      unlistenCommandExecuted = unlisten;
      // Catch up on a pill that fired before this window could hear about
      // it. Without a compositing manager the overlay window is built on
      // demand and unmapped whenever it has nothing to show (#181), so the
      // one-shot `command-executed` event above can predate the window
      // entirely — which left it coming up blank (#187). Asked for here,
      // once the listener is actually registered, rather than pushed from
      // the backend into a window that may not be listening yet.
      invoke<{ command: string; summary: string; duration_secs: number } | null>(
        "active_command_overlay",
      )
        .then((pill) => {
          if (typeof pill?.command !== "string") return;
          // A live event got here first: it is at least as fresh as this.
          if (commandOverlayActive) return;
          showCommandPill(pill);
        })
        .catch(() => {});
    });

    listen<AgentCardState | null>("agent-card", (event) => {
      agentCard = isAgentCard(event.payload) ? event.payload : null;
    }).then((unlisten) => {
      unlistenAgentCard = unlisten;
      // As with the command pill above: a window built on demand may have
      // missed the event that put the card up, so ask for it once listening.
      invoke<AgentCardState | null>("agent_card")
        .then((card) => {
          if (isAgentCard(card) && agentCard === null) agentCard = card;
        })
        .catch(() => {});
    });

    // A command recognised mid-speech that the final transcript didn't confirm.
    listen("command-withdrawn", () => {
      if (commandTimerId) clearTimeout(commandTimerId);
      commandOverlayActive = false;
    }).then((unlisten) => {
      unlistenCommandWithdrawn = unlisten;
    });

    return () => {
      document.documentElement.classList.remove("overlay-window");
      document.body.classList.remove("overlay-window");
      if (unlistenAudioLevel) unlistenAudioLevel();
      if (unlistenLiveTranscript) unlistenLiveTranscript();
      if (unlistenCommandExecuted) unlistenCommandExecuted();
      if (unlistenAgentCard) unlistenAgentCard();
      if (unlistenCommandWithdrawn) unlistenCommandWithdrawn();
      if (unlistenOverlayStyleSelected) unlistenOverlayStyleSelected();
      if (commandTimerId) clearTimeout(commandTimerId);
      if (animationFrameId !== null) cancelAnimationFrame(animationFrameId);
    };
  });

  // Action to execute scripts dynamically in inserted html
  function executeScripts(node: HTMLElement) {
    const scripts = node.querySelectorAll("script");
    scripts.forEach((oldScript) => {
      const newScript = document.createElement("script");
      Array.from(oldScript.attributes).forEach((attr) => {
        newScript.setAttribute(attr.name, attr.value);
      });
      newScript.appendChild(document.createTextNode(oldScript.innerHTML));
      if (oldScript.parentNode) {
        oldScript.parentNode.replaceChild(newScript, oldScript);
      }
    });

    return {
      destroy() {
        window.dispatchEvent(new CustomEvent("voxctrl-cleanup"));
      }
    };
  }
</script>

<div
  class="overlay-root"
  data-recording={$recording}
  data-speaking={$speaking}
  data-processing={$status.processing}
  data-agent={agentCard?.phase}
>
  {#if renderOverlay && visible}
    <div class="overlay-stack">
      {#if showPrimaryVisualizer}
        <div class="visualizer-container">
          {#if $config.ui.overlay_style === "waveform"}
            <Waveform recording={$recording} active={animateActive} />
          {:else if $config.ui.overlay_style === "pulse"}
            <Pulse recording={$recording} active={animateActive} />
          {:else if $config.ui.overlay_style === "blue_wave"}
            <BlueWave recording={$recording} speaking={$speaking} active={animateActive} />
          {:else if $config.ui.overlay_style === "mono_bars"}
            <MonoBars recording={$recording} active={animateActive} />
          {:else if $config.ui.overlay_style === "spectrum"}
            <Spectrum recording={$recording} active={animateActive} />
          {:else if $config.ui.overlay_style === "terminal"}
            <Terminal recording={$recording} active={animateActive} />
          {:else if $config.ui.overlay_style === "vinyl"}
            <Vinyl recording={$recording} active={animateActive} />
          {:else if $config.ui.overlay_style === "dark_pill"}
            <DarkPill recording={$recording} speaking={$speaking} active={animateActive} />
          {:else if $config.ui.overlay_style === "future"}
            <Future recording={$recording} speaking={$speaking} active={animateActive} />
          {:else if activeCustomOverlay}
            {@html `<style>${activeCustomOverlay.css}</style>`}
            <div class="custom-overlay-content" class:active={animateActive} bind:this={customContentEl} use:executeScripts>
              {@html processedHtml}
            </div>
          {:else if $config.ui.overlay_style !== "none"}
            <VoiceCard recording={$recording} speaking={$speaking} active={animateActive} />
          {/if}
        </div>
      {/if}

      {#if commandOverlayActive && $config.ui.show_command_overlay && !isSystemResponding}
        <div class="system-response-box command" class:on={animateActive}>
          <span class="cmd-icon">⚡</span>
          <span class="pill-text">
            <span class="pill-title">{commandOverlayName.toUpperCase()}</span>
            <span class="pill-target">▸ {commandOverlayText}</span>
          </span>
        </div>
      {/if}

      {#if agentCard}
        <AgentCard card={agentCard} on={animateActive} />
      {/if}

      {#if isSystemResponding && !agentCard}
        <div class="system-response-box speaking" class:on={animateActive}>
          <span class="mini-eq">
            {#each [0, 1, 2, 3, 4] as i}
              <span class="eq-bar" style="animation-delay: {i * 0.13}s"></span>
            {/each}
          </span>
          <span class="pill-text">
            <span class="pill-title">SYSTEM RESPONDING</span>
            <span class="pill-target">▸ {targetLabel}</span>
          </span>
        </div>
      {/if}

      {#if notesSecs !== null}
        <div class="system-response-box mcp" class:on={animateActive} data-testid="notes-pill">
          <span class="pulse-dot"></span>
          <span class="pill-text">
            <span class="pill-title">RECORDING NOTES</span>
            <span class="pill-target">▸ {clock(notesSecs)} · stop from the tray</span>
          </span>
        </div>
      {/if}

      {#if $mcpRecording && $config.mcp.visual_feedback}
        <div class="system-response-box mcp" class:on={animateActive}>
          <span class="pulse-dot"></span>
          <span class="pill-text">
            <span class="pill-title">RECORDING</span>
            <span class="pill-target">▸ {targetLabel}</span>
          </span>
        </div>
      {/if}
    </div>
  {/if}
</div>

<style>
  :global(html), :global(body), :global(#app) {
    background: transparent !important;
    background-color: transparent !important;
    box-shadow: none !important;
    border: none !important;
    outline: none !important;
    overflow: hidden !important;
    will-change: transform, opacity;
    backface-visibility: hidden;
  }

  :global(*:focus) {
    outline: none !important;
    box-shadow: none !important;
  }

  .overlay-root {
    width: 100%;
    height: 100%;
    background: transparent !important;
    display: flex;
    align-items: center;
    justify-content: center;
    pointer-events: none;
    user-select: none;
    overflow: hidden !important;
  }

  .overlay-stack {
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 12px;
    max-width: 100%;
    max-height: 100%;
    pointer-events: none;
  }

  .visualizer-container {
    display: flex;
    align-items: center;
    justify-content: center;
    pointer-events: none;
    /* Built-in visualizers are at most ~152px, leaving room in the 444px
       window for two pills below. A custom overlay may be taller: let this
       box give way (trimmed, not scaled) so the pills are never pushed out
       of the window. */
    min-height: 0;
    flex-shrink: 1;
    overflow: hidden;
  }

  .system-response-box {
    position: relative;
    z-index: 10;
    display: flex;
    align-items: center;
    gap: 10px;
    height: 46px;
    padding: 0 20px;
    border-radius: 23px;
    font-family: 'Outfit', 'Inter', system-ui, sans-serif;
    opacity: 0;
    transform: translateY(10px);
    transition:
      transform 0.34s cubic-bezier(0.175, 0.885, 0.32, 1.25),
      opacity 0.28s ease;
    pointer-events: none;
    flex-shrink: 0;
  }

  .system-response-box.on {
    opacity: 1;
    transform: translateY(0);
  }

  .system-response-box.speaking {
    background: rgba(4, 47, 36, 0.94);
    border: 1.2px solid rgba(16, 185, 129, 0.55);
    box-shadow: 0 10px 28px rgba(0, 0, 0, 0.5), 0 0 18px rgba(16, 185, 129, 0.25);
    color: #a7f3d0;
  }

  .system-response-box.command {
    background: rgba(30, 16, 60, 0.94);
    border: 1.2px solid rgba(168, 85, 247, 0.65);
    box-shadow: 0 10px 28px rgba(0, 0, 0, 0.5), 0 0 18px rgba(168, 85, 247, 0.3);
    color: #e9d5ff;
  }

  .system-response-box.mcp {
    background: rgba(76, 5, 25, 0.94);
    border: 1.2px solid rgba(244, 63, 94, 0.55);
    box-shadow: 0 10px 28px rgba(0, 0, 0, 0.5), 0 0 18px rgba(244, 63, 94, 0.25);
    color: #fecdd3;
  }

  .cmd-icon {
    font-size: 16px;
    line-height: 1;
    color: #c084fc;
    animation: flash 1.5s infinite ease-in-out;
  }

  .mini-eq {
    display: flex;
    align-items: center;
    gap: 2.5px;
    height: 22px;
  }

  .eq-bar {
    width: 3px;
    height: 8px;
    border-radius: 1.5px;
    background: #34d399;
    animation: eq-bounce 0.8s ease-in-out infinite alternate;
  }

  @keyframes eq-bounce {
    from { height: 7px; }
    to { height: 21px; }
  }

  .pill-text {
    display: flex;
    flex-direction: column;
    gap: 1px;
    min-width: 0;
  }

  .pill-title {
    font-size: 10px;
    font-weight: 850;
    letter-spacing: 0.15em;
  }

  .pill-target {
    font-size: 8.5px;
    font-weight: 600;
    opacity: 0.55;
    max-width: 180px;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .pulse-dot {
    width: 10px;
    height: 10px;
    background-color: #f43f5e;
    border-radius: 50%;
    animation: flash 1.2s infinite ease-in-out;
  }

  @keyframes flash {
    0%, 100% { opacity: 0.3; transform: scale(0.9); }
    50% { opacity: 1; transform: scale(1.15); }
  }
</style>
