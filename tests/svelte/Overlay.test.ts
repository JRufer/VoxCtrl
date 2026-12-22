import { describe, test, expect, vi, beforeEach, afterEach } from "vitest";
import { get } from "svelte/store";
import { render } from "@testing-library/svelte";

// Mock tauri IPC used by the overlay components and the status store
vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(async (cmd: string) => {
    // `get_config` has no backend here: failing it leaves the config store on
    // its defaults.
    if (cmd === "get_config") throw new Error("no backend in tests");
    // No command pill is pending unless a test emits one.
    if (cmd === "active_command_overlay") return null;
    // The status store falls back to polling `get_status` every second when
    // no status-tick events arrive, which in tests is always. Answer with
    // whatever status the test has set, so a poll landing mid-test changes
    // nothing — a fixed idle reply here reset `speaking`/`recording` under
    // the tests whenever a run was slow enough for the poll to fire.
    const { status } = await import("../../src/stores/status");
    const { get } = await import("svelte/store");
    return get(status);
  }),
}));

vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn(async () => {
    return () => {};
  }),
}));

// The components run requestAnimationFrame render loops on mount
vi.stubGlobal(
  "requestAnimationFrame",
  (cb: FrameRequestCallback) => setTimeout(() => cb(performance.now()), 16) as unknown as number
);
vi.stubGlobal("cancelAnimationFrame", (id: number) => clearTimeout(id));

import { status, type AppStatus } from "../../src/stores/status";
import { config } from "../../src/stores/config";
import Overlay from "../../src/lib/Overlay/Overlay.svelte";
import Waveform from "../../src/lib/Overlay/Waveform.svelte";
import Pulse from "../../src/lib/Overlay/Pulse.svelte";
import BlueWave from "../../src/lib/Overlay/BlueWave.svelte";
import VoiceCard from "../../src/lib/Overlay/VoiceCard.svelte";
import MonoBars from "../../src/lib/Overlay/MonoBars.svelte";
import Spectrum from "../../src/lib/Overlay/Spectrum.svelte";
import Terminal from "../../src/lib/Overlay/Terminal.svelte";
import Vinyl from "../../src/lib/Overlay/Vinyl.svelte";

function setStatus(partial: Partial<AppStatus> = {}) {
  status.set({
    recording: false,
    processing: false,
    speaking: false,
    mcp_recording: false,
    audio_ready: true,
    word_count: 0,
    active_target_id: "default",
    active_target_label: "Focused Window",
    ...partial,
  });
}

beforeEach(() => {
  setStatus();
});

describe("Waveform.svelte (oscilloscope)", () => {
  test("shows the scope title and the active target readout", () => {
    setStatus({ recording: true, active_target_label: "Kitty Terminal" });
    const { container } = render(Waveform, { recording: true, active: true });

    expect(container.textContent).toContain("WAVEFORM // OSC-01");
    expect(container.textContent).toContain("Kitty Terminal");
    expect(container.textContent).toContain("LIVE TRACE");
  });

  test("plays the CRT load/unload animation via the active prop", () => {
    const { container: onContainer } = render(Waveform, { recording: true, active: true });
    expect(onContainer.querySelector(".scope")?.classList.contains("on")).toBe(true);

    const { container: offContainer } = render(Waveform, { recording: true, active: false });
    expect(offContainer.querySelector(".scope")?.classList.contains("on")).toBe(false);
  });

  test("switches to the transcribing state while processing", () => {
    setStatus({ processing: true });
    const { container } = render(Waveform, { recording: false, active: true });
    expect(container.textContent).toContain("TRANSCRIBING");
  });

  test("shows the calibrating state while audio is initializing", () => {
    setStatus({ recording: true, audio_ready: false });
    const { container } = render(Waveform, { recording: true, active: true });
    expect(container.textContent).toContain("CALIBRATING");
  });
});

describe("Pulse.svelte (radar)", () => {
  test("locks onto the active target", () => {
    setStatus({ recording: true, active_target_label: "Firefox Browser" });
    const { container } = render(Pulse, { recording: true, active: true });

    expect(container.textContent).toContain("PULSE // TARGET LOCK");
    expect(container.textContent).toContain("Firefox Browser");
  });

  test("renders the dial with sweep, rings, blips and core", () => {
    const { container } = render(Pulse, { recording: true, active: true });
    expect(container.querySelector(".dial .sweep")).not.toBeNull();
    expect(container.querySelectorAll(".dial .pulse-ring").length).toBe(2);
    expect(container.querySelectorAll(".dial .blip").length).toBe(2);
    expect(container.querySelector(".dial .core")).not.toBeNull();
  });

  test("plays the load/unload animation via the active prop", () => {
    const { container } = render(Pulse, { recording: true, active: false });
    expect(container.querySelector(".radar")?.classList.contains("on")).toBe(false);
  });

  test("shows acquiring and analyzing states", () => {
    setStatus({ recording: true, audio_ready: false });
    const { container: initContainer } = render(Pulse, { recording: true, active: true });
    expect(initContainer.textContent).toContain("PULSE // ACQUIRING");
    expect(initContainer.textContent).toContain("Connecting mic…");

    setStatus({ processing: true });
    const { container: procContainer } = render(Pulse, { recording: false, active: true });
    expect(procContainer.textContent).toContain("PULSE // ANALYZING");
    expect(procContainer.textContent).toContain("Decoding transmission…");
  });
});

describe("BlueWave.svelte (ocean)", () => {
  test("shows the title and floats the target on the buoy", () => {
    setStatus({ recording: true, active_target_label: "Code Editor" });
    const { container } = render(BlueWave, { recording: true, active: true });

    expect(container.textContent).toContain("OCEAN WAVE");
    expect(container.textContent).toContain("high tide — listening");
    expect(container.querySelector(".buoy")?.textContent).toContain("Code Editor");
  });

  test("water fills on load and drains on unload via the active prop", () => {
    const { container: onContainer } = render(BlueWave, { recording: true, active: true });
    expect(onContainer.querySelector(".ocean")?.classList.contains("on")).toBe(true);

    const { container: offContainer } = render(BlueWave, { recording: true, active: false });
    expect(offContainer.querySelector(".ocean")?.classList.contains("on")).toBe(false);
  });

  test("shows tide states for initializing and processing", () => {
    setStatus({ recording: true, audio_ready: false });
    const { container: initContainer } = render(BlueWave, { recording: true, active: true });
    expect(initContainer.textContent).toContain("low tide — preparing");
    expect(initContainer.querySelector(".buoy")?.textContent).toContain("Casting off…");

    setStatus({ processing: true });
    const { container: procContainer } = render(BlueWave, { recording: false, active: true });
    expect(procContainer.textContent).toContain("deep current — processing");
    expect(procContainer.querySelector(".buoy")?.textContent).toContain("Sounding the depths…");
  });
});

describe("VoiceCard.svelte (membership card)", () => {
  test("embosses the brand, REC stamp and target field", () => {
    setStatus({ recording: true, active_target_label: "Slack" });
    const { container } = render(VoiceCard, { recording: true, active: true });

    expect(container.textContent).toContain("VOXCTRL");
    expect(container.textContent).toContain("VOICE CARD");
    expect(container.textContent).toContain("REC");
    expect(container.textContent).toContain("TARGET");
    expect(container.querySelector(".field-value")?.textContent).toContain("Slack");
  });

  test("renders the full 20x6 VU LED dot matrix", () => {
    const { container } = render(VoiceCard, { recording: true, active: true });
    expect(container.querySelectorAll(".matrix .dot").length).toBe(120);
    // VU colouring: one red top row, two amber rows, three green rows per column
    expect(container.querySelectorAll(".matrix .dot.red").length).toBe(20);
    expect(container.querySelectorAll(".matrix .dot.amber").length).toBe(40);
    expect(container.querySelectorAll(".matrix .dot.green").length).toBe(60);
  });

  test("card-flip load/unload animation via the active prop", () => {
    const { container: onContainer } = render(VoiceCard, { recording: true, active: true });
    expect(onContainer.querySelector(".card-scene")?.classList.contains("on")).toBe(true);

    const { container: offContainer } = render(VoiceCard, { recording: true, active: false });
    expect(offContainer.querySelector(".card-scene")?.classList.contains("on")).toBe(false);
  });

  test("stamps INIT while initializing and PROC while processing", () => {
    setStatus({ recording: true, audio_ready: false });
    const { container: initContainer } = render(VoiceCard, { recording: true, active: true });
    expect(initContainer.querySelector(".stamp")?.textContent).toContain("INIT");

    setStatus({ processing: true });
    const { container: procContainer } = render(VoiceCard, { recording: false, active: true });
    expect(procContainer.querySelector(".stamp")?.textContent).toContain("PROC");
    expect(procContainer.querySelector(".field-value")?.textContent).toContain("Reading the card…");
  });
});

describe("Overlay.svelte (root layout)", () => {
  // These tests reconfigure the shared config store; put it back afterwards
  // so later suites see the defaults.
  let savedConfig: ReturnType<typeof get<typeof config>>;
  beforeEach(() => {
    savedConfig = get(config);
    config.update((c) => ({
      ...c,
      ui: { ...c.ui, show_overlay: true, overlay_style: "waveform" },
      tts: { ...c.tts, enabled: true, response_overlay: true },
    }));
  });
  afterEach(() => {
    config.set(savedConfig);
  });

  // The overlay mounts its content after a 25ms repaint delay (see the
  // overlay_style effect), so wait past that rather than a single tick.
  const settle = (ms = 50) => new Promise((r) => setTimeout(r, ms));

  test("hides target visualizer and displays SYSTEM RESPONDING when speaking", async () => {
    setStatus({ speaking: true, recording: false, active_target_label: "Kitty Terminal" });

    const { container } = render(Overlay);
    await settle();

    expect(container.textContent).toContain("SYSTEM RESPONDING");
    expect(container.textContent).toContain("Kitty Terminal");
    // The target visualizer (Waveform) must not be rendered alongside it
    expect(container.querySelector(".scope")).toBeNull();
    expect(container.textContent).not.toContain("WAVEFORM // OSC-01");
  });

  test("shows target visualizer when recording", async () => {
    setStatus({ speaking: false, recording: true, active_target_label: "Code Editor" });

    const { container } = render(Overlay);
    await settle();

    expect(container.querySelector(".scope")).not.toBeNull();
    expect(container.textContent).toContain("WAVEFORM // OSC-01");
    expect(container.textContent).not.toContain("SYSTEM RESPONDING");
  });

  test("recording notes shows only a pill with the time", async () => {
    setStatus({ notes_secs: 65 });
    const { container, getByTestId } = render(Overlay);
    await settle();
    expect(getByTestId("notes-pill").textContent).toContain("1:05");
    expect(container.querySelector(".scope")).toBeNull();
  });

  test("recording over a spoken reply shows the visualizer, not SYSTEM RESPONDING", async () => {
    // begin_recording stops playback, but the speaking flag can lag behind it.
    setStatus({ speaking: true, recording: true });

    const { container } = render(Overlay);
    await settle();

    expect(container.querySelector(".scope")).not.toBeNull();
    expect(container.textContent).not.toContain("SYSTEM RESPONDING");
  });

  test("keeps the visualizer mounted while the overlay fades out after recording", async () => {
    setStatus({ recording: true });
    const { container } = render(Overlay);
    await settle();
    expect(container.querySelector(".scope")).not.toBeNull();

    setStatus({ recording: false });
    await settle();
    // Still inside the 450ms outro window: the visualizer animates out rather
    // than vanishing the instant recording stops...
    expect(container.querySelector(".scope")).not.toBeNull();

    // ...and is gone once the outro has finished.
    await settle(500);
    expect(container.querySelector(".scope")).toBeNull();
  });
});

describe("Overlay.svelte (command pill catch-up)", () => {
  const settle = (ms = 50) => new Promise((r) => setTimeout(r, ms));

  // These tests replace the file-wide `invoke` mock, so put it back
  // afterwards rather than leaving it for whatever runs next.
  afterEach(async () => {
    const { invoke } = await import("@tauri-apps/api/core");
    (invoke as unknown as import("vitest").Mock).mockReset();
    (invoke as unknown as import("vitest").Mock).mockImplementation(async (cmd: string) => {
      if (cmd === "get_config") throw new Error("no backend in tests");
      if (cmd === "active_command_overlay") return null;
      const { status } = await import("../../src/stores/status");
      const { get } = await import("svelte/store");
      return get(status);
    });
  });

  /// Without a compositing manager the overlay window is built on demand and
  /// unmapped whenever it has nothing to show (#181), so the one-shot
  /// `command-executed` event can be emitted before this window exists to
  /// hear it — which left the pill missing entirely (#187). A freshly
  /// mounted overlay asks for whatever it missed.
  test("asks for a pill that fired before it mounted, and shows it", async () => {
    const { invoke } = await import("@tauri-apps/api/core");
    (invoke as unknown as import("vitest").Mock).mockImplementation(async (cmd: string) => {
      if (cmd === "get_config") throw new Error("no backend in tests");
      if (cmd === "active_command_overlay") {
        return { command: "Notes", summary: "buy milk", duration_secs: 3 };
      }
      const { status } = await import("../../src/stores/status");
      const { get } = await import("svelte/store");
      return get(status);
    });

    const { container } = render(Overlay);
    await settle();

    expect(container.textContent).toContain("NOTES");
    expect(container.textContent).toContain("buy milk");
  });

  /// ...and an expired or absent one leaves the overlay blank, rather than
  /// putting a stale pill back on screen every time the window appears.
  test("shows nothing when no pill is pending", async () => {
    const { invoke } = await import("@tauri-apps/api/core");
    (invoke as unknown as import("vitest").Mock).mockImplementation(async (cmd: string) => {
      if (cmd === "get_config") throw new Error("no backend in tests");
      if (cmd === "active_command_overlay") return null;
      const { status } = await import("../../src/stores/status");
      const { get } = await import("svelte/store");
      return get(status);
    });

    const { container } = render(Overlay);
    await settle();

    expect(container.querySelector(".system-response-box.command")).toBeNull();
  });
});

describe("offline mark", () => {
  const styles: [string, any][] = [
    ["Voice Card", VoiceCard],
    ["Waveform", Waveform],
    ["Pulse", Pulse],
    ["Ocean Wave", BlueWave],
    ["Mono Bars", MonoBars],
    ["Spectrum", Spectrum],
    ["Terminal", Terminal],
    ["Vinyl", Vinyl],
  ];

  test.each(styles)("%s shows it only while the remote server is unreachable", (_name, Style) => {
    setStatus({ recording: true });
    const online = render(Style, { recording: true, active: true });
    expect(online.container.querySelector(".om")).toBeNull();
    expect(online.container.textContent?.toLowerCase()).not.toContain("offline");
    online.unmount();

    setStatus({ recording: true, remote_offline: true });
    const offline = render(Style, { recording: true, active: true });
    const mark = offline.container.querySelector(".om");
    expect(mark).not.toBeNull();
    expect(mark?.textContent?.toLowerCase()).toContain("offline");
  });
});

describe("silent microphone", () => {
  afterEach(() => {
    vi.useRealTimers();
    setStatus();
  });

  test("micSilent turns on only after the mic has been silent for a moment, and off when sound arrives", async () => {
    const { micSilent, MIC_SILENT_AFTER_MS } = await import("../../src/stores/status");
    vi.useFakeTimers();
    setStatus({ recording: true, audio_ready: false });
    expect(get(micSilent)).toBe(false);
    vi.advanceTimersByTime(MIC_SILENT_AFTER_MS - 100);
    expect(get(micSilent)).toBe(false);
    vi.advanceTimersByTime(200);
    expect(get(micSilent)).toBe(true);

    setStatus({ recording: true, audio_ready: true });
    expect(get(micSilent)).toBe(false);

    // A recording that ends before the timer fires never flags it.
    setStatus({ recording: true, audio_ready: false });
    setStatus({ recording: false, audio_ready: false });
    vi.advanceTimersByTime(MIC_SILENT_AFTER_MS * 2);
    expect(get(micSilent)).toBe(false);
  });

  const styles: [string, any][] = [
    ["Voice Card", VoiceCard],
    ["Waveform", Waveform],
    ["Pulse", Pulse],
    ["Ocean Wave", BlueWave],
    ["Mono Bars", MonoBars],
    ["Spectrum", Spectrum],
    ["Terminal", Terminal],
    ["Vinyl", Vinyl],
  ];

  test.each(styles)("%s says the mic is silent instead of connecting", async (_name, Style) => {
    const { micSilent } = await import("../../src/stores/status");
    setStatus({ recording: true, audio_ready: false });
    micSilent.set(true);
    const { container } = render(Style, { recording: true, active: true });
    expect(container.textContent?.toLowerCase()).toMatch(/no (sound from (your )?mic|mic)/);
  });
});
