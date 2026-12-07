// Every built-in overlay style the harness can render, by config id
// (`ui.overlay_style`). Add a new built-in here when you add it to
// Overlay.svelte.
import type { Component } from "svelte";
import VoiceCard from "../../src/lib/Overlay/VoiceCard.svelte";
import Waveform from "../../src/lib/Overlay/Waveform.svelte";
import Pulse from "../../src/lib/Overlay/Pulse.svelte";
import BlueWave from "../../src/lib/Overlay/BlueWave.svelte";
import MonoBars from "../../src/lib/Overlay/MonoBars.svelte";
import Spectrum from "../../src/lib/Overlay/Spectrum.svelte";
import Terminal from "../../src/lib/Overlay/Terminal.svelte";
import Vinyl from "../../src/lib/Overlay/Vinyl.svelte";
import DarkPill from "../../src/lib/Overlay/DarkPill.svelte";
import Future from "../../src/lib/Overlay/Future.svelte";

export const STYLES: Record<string, Component<any>> = {
  voice_card: VoiceCard,
  waveform: Waveform,
  pulse: Pulse,
  blue_wave: BlueWave,
  mono_bars: MonoBars,
  spectrum: Spectrum,
  terminal: Terminal,
  vinyl: Vinyl,
  dark_pill: DarkPill,
  future: Future,
};
