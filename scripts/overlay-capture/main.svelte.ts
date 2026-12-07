// Overlay capture harness: renders one built-in overlay mid-dictation on the
// shared backdrop, so every style's preview is shot under the same conditions.
//
//   http://localhost:5199/?style=dark_pill
//
// Everything that moves is a pure function of time since `start`, with a
// period of LOOP_MS, so a clip cut to exactly one period loops cleanly.
// window.__overlayReady is set once the entrance animation has settled.
import { mount } from "svelte";
import { emit } from "./fake-tauri-event";
import { answers } from "./fake-tauri-core";
import { status } from "../../src/stores/status";
import { config } from "../../src/stores/config";
import { liveTranscript } from "../../src/stores/liveTranscript";
import { STYLES } from "./styles";
import Harness from "./Harness.svelte";
// The app's global CSS, as in the overlay window (box-sizing, fonts, tokens);
// the backdrop goes on top of it.
import "../../src/app.css";
import "./backdrop.css";

const LOOP_MS = 4000;
const SETTLE_MS = 1200;
const COMMITTED = "Remind me to send the quarterly report to the";
// The tentative tail cycles through the engine "changing its mind", so the
// dimmer last words visibly update during the clip.
const TENTATIVE = ["design team", "design team by", "design team by Friday"];

const params = new URLSearchParams(location.search);
const styleId = params.get("style") ?? "voice_card";
const overlay = STYLES[styleId];
if (!overlay) throw new Error(`Unknown style "${styleId}". Known: ${Object.keys(STYLES).join(", ")}`);

config.update((c) => ({ ...c, ui: { ...c.ui, overlay_style: styleId, show_live_text: true } }));
const harnessStatus = {
  recording: true,
  processing: false,
  speaking: false,
  mcp_recording: false,
  audio_ready: true,
  word_count: 0,
  active_target_id: "default",
  active_target_label: "Focused Window",
  live_text_capable: true,
  remote_offline: false,
};
// The status store also polls get_status; it gets the same answer.
answers.get_status = harnessStatus;
status.set(harnessStatus);

const props = $state({ overlay, recording: true, active: false });
mount(Harness, { target: document.getElementById("stage")!, props });
// One frame after mount, like Overlay.svelte's animateActive, so the
// entrance animation actually plays.
setTimeout(() => (props.active = true), 25);

/** Speech-like level in 0..1: syllable bursts under a phrase envelope. */
function level(ms: number): number {
  const t = (ms % LOOP_MS) / LOOP_MS; // 0..1 over one loop
  const phrase = Math.sin(Math.PI * t) ** 0.6; // swell and fall across the loop
  const syllables = 0.55 + 0.45 * Math.sin(2 * Math.PI * 9 * t) * Math.sin(2 * Math.PI * 4 * t + 1);
  return Math.max(0, Math.min(1, 0.2 + 0.75 * phrase * syllables));
}

const start = performance.now();
function tick(now: number) {
  // A frame timestamp can predate `start` by a fraction of a millisecond.
  const ms = Math.max(0, now - start);
  // The backend sends the RMS level; audio-level.ts multiplies it by 100.
  emit("audio-level", level(ms) / 100);
  const step = Math.floor(((ms % LOOP_MS) / LOOP_MS) * TENTATIVE.length);
  liveTranscript.set({ session_id: 1, committed: COMMITTED, tentative: TENTATIVE[step], final: false });
  requestAnimationFrame(tick);
}
requestAnimationFrame(tick);
setTimeout(() => ((window as any).__overlayReady = true), SETTLE_MS);
(window as any).__loopMs = LOOP_MS;
