import { describe, test, expect, vi, beforeEach } from "vitest";
import { render, screen, fireEvent, waitFor } from "@testing-library/svelte";
import { invoke } from "@tauri-apps/api/core";
import { get } from "svelte/store";
import { config as store } from "../../src/stores/config";
import TtsTab from "../../src/lib/Settings/TtsTab.svelte";

// The config store loads the saved settings on import; without any it keeps
// the defaults, which the tests start from.
vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn().mockRejectedValue("nothing saved") }));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn(async () => () => {}) }));
vi.mock("@tauri-apps/plugin-dialog", () => ({ open: vi.fn(async () => "/home/ada/clips/Ada reading.wav") }));

const INFO = {
  available: true,
  voices: [
    { name: "Amelia", gender: "female", language: "en", transcript: "x" },
    { name: "Lena", gender: "female", language: "de", transcript: "x" },
  ],
  languages: [{ code: "en", name: "English" }, { code: "de", name: "German" }],
  license_note: "NeuTTS Mini 1 by Neuphonic is under the NeuTTS Open License 1.1.",
  license: "the whole license",
};

const DEFAULTS = JSON.stringify(get(store));

type Clip = { name: string; path: string; seconds: number | null; transcript: string };
let info: any;
let ready: boolean;
let clips: Clip[];
let warnings: string[];
const calls: { cmd: string; args: any }[] = [];
const called = (cmd: string) => calls.find((c) => c.cmd === cmd)?.args;

beforeEach(() => {
  info = INFO;
  ready = true;
  clips = [];
  warnings = [];
  calls.length = 0;
  vi.mocked(invoke).mockReset();
  vi.mocked(invoke).mockImplementation(async (cmd: string, args?: any) => {
    calls.push({ cmd, args });
    if (cmd === "neutts_info") return info;
    if (cmd === "check_neutts_ready") return ready;
    if (cmd === "list_voice_clips") return clips.map((c) => ({ ...c }));
    if (cmd === "transcribe_voice_clip") return "Words from dictation.";
    if (cmd === "make_neutts_voice") return warnings;
    if (cmd === "set_voice_transcript") {
      clips.find((c) => c.name === args.name)!.transcript = args.transcript;
      return null;
    }
    if (cmd === "shorten_voice_clip") {
      clips.push({ name: `${args.name} short`, path: "/v/short.wav", seconds: 9, transcript: "" });
      return `${args.name} short`;
    }
    if (cmd === "add_custom_voice") {
      clips.push({ name: args.name, path: `/v/${args.name}.wav`, seconds: 9, transcript: args.transcript });
      return args.name;
    }
    if (cmd.startsWith("list_")) return [];
    if (cmd === "hf_token_env" || cmd === "download_neutts") return null;
    return false;
  });
});

function config(neutts: Record<string, unknown> = {}, engine = "neutts") {
  const cfg = JSON.parse(DEFAULTS) as any;
  cfg.tts.enabled = true;
  cfg.tts.engine = engine;
  Object.assign(cfg.tts.neutts, neutts);
  return cfg;
}
const own = (cloned_voice = "") => ({ voice_mode: "clone", cloned_voice });

describe("NeuTTS in the TTS tab", () => {
  test("is offered only where this install can run it", async () => {
    info = { ...INFO, available: false };
    const { unmount } = render(TtsTab, { cfg: config({}, "espeak") });
    await waitFor(() => expect(called("list_pocket_tts_voices")).toBeTruthy());
    await fireEvent.click(screen.getAllByText(/eSpeak-NG/)[0]);
    expect(screen.queryByText(/NeuTTS \(experimental/)).toBeNull();
    unmount();

    info = INFO;
    render(TtsTab, { cfg: config({}, "espeak") });
    await waitFor(() => expect(called("list_pocket_tts_voices")).toBeTruthy());
    await fireEvent.click(screen.getAllByText(/eSpeak-NG/)[0]);
    expect(await screen.findByText(/NeuTTS \(experimental/)).toBeTruthy();
  });

  test("shows that it is experimental, its license, and downloads the model", async () => {
    ready = false;
    render(TtsTab, { cfg: config() });
    expect(await screen.findByText(INFO.license_note)).toBeTruthy();
    expect(screen.getByText("Experimental")).toBeTruthy();
    expect(screen.getByText("the whole license")).toBeTruthy();
    expect(screen.getByText("Amelia · English, female")).toBeTruthy();
    await fireEvent.click(await screen.findByText(/Download \(128 MB\)/));
    await screen.findByText("Model downloaded and ready");
    expect(called("download_neutts")).toEqual({ modelDir: "", hfToken: null });
  });

  test("a new clip gets its words from dictation, is cut to size and made into a voice", async () => {
    warnings = ["The clip is short."];
    const cfg = config(own());
    render(TtsTab, { cfg });
    await screen.findByTestId("neutts-no-clips");
    await fireEvent.click(screen.getByText("Choose a clip"));
    const words = () => screen.getByTestId("add-own-voice").querySelectorAll("input[type=text]")[1] as HTMLInputElement;
    await waitFor(() => expect(words().value).toBe("Words from dictation."));
    expect(called("transcribe_voice_clip")).toEqual({ path: "/home/ada/clips/Ada reading.wav", maxSeconds: 10 });
    await fireEvent.click(screen.getByText("Add voice"));
    await waitFor(() => expect(screen.getByTestId("neutts-note").textContent).toContain("The clip is short."));
    expect(called("add_custom_voice")).toEqual({
      path: "/home/ada/clips/Ada reading.wav",
      name: "Ada reading",
      transcript: "Words from dictation.",
      voiceDir: null,
      maxSeconds: 10,
    });
    expect(cfg.tts.neutts.cloned_voice).toBe("Ada reading");
    expect(called("make_neutts_voice").neutts.cloned_voice).toBe("Ada reading");
  });

  test("a clip saved for another engine is found, and its words can be filled in", async () => {
    clips = [{ name: "Rick", path: "/v/Rick.wav", seconds: 7.6, transcript: "" }];
    const cfg = config(own());
    render(TtsTab, { cfg });
    const box = (await screen.findByTestId("neutts-words")) as HTMLTextAreaElement;
    expect(cfg.tts.neutts.cloned_voice).toBe("Rick");
    await fireEvent.click(screen.getByText("Fill in by dictation"));
    await waitFor(() => expect(box.value).toBe("Words from dictation."));
    expect(called("transcribe_voice_clip")).toEqual({ path: "/v/Rick.wav" });
    await fireEvent.click(screen.getByText("Save words"));
    await waitFor(() => expect(screen.getByTestId("neutts-note").textContent).toContain("The voice is ready."));
    expect(called("set_voice_transcript")).toEqual({ voiceDir: "", name: "Rick", transcript: "Words from dictation." });
  });

  test("a clip that is too long gets a short copy", async () => {
    clips = [{ name: "Long", path: "/v/Long.wav", seconds: 42, transcript: "All of it." }];
    const cfg = config(own("Long"));
    render(TtsTab, { cfg });
    await screen.findByTestId("neutts-too-long");
    expect(screen.queryByTestId("neutts-words")).toBeNull();
    await fireEvent.click(screen.getByText("Make a short copy"));
    const box = (await screen.findByTestId("neutts-words")) as HTMLTextAreaElement;
    await waitFor(() => expect(box.value).toBe("Words from dictation."));
    expect(cfg.tts.neutts.cloned_voice).toBe("Long short");
    expect(called("shorten_voice_clip")).toEqual({ voiceDir: "", name: "Long", maxSeconds: 10 });
  });
});
