import { describe, test, expect, vi, beforeEach } from "vitest";
import { render, screen, fireEvent, waitFor } from "@testing-library/svelte";
import { invoke } from "@tauri-apps/api/core";
import TtsTab from "../../src/lib/Settings/TtsTab.svelte";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn(async () => () => {}) }));

function config(engine: string, voice = "alba") {
  return {
    engine: { backend: "whisper-cpp" },
    tts: {
      enabled: true,
      engine,
      voice: "en-us-lessac-medium",
      voice_dir: "",
      stop_key: ["KEY_ESC"],
      response_overlay: true,
      speed: 1.0,
      gpu: false,
      hf_token: null,
      snippets: {},
      memory_mode: "always_loaded",
      idle_unload_secs: 900,
      pocket_tts: { voice: "alba", voice_dir: "", gpu: false, prewarm: false },
      inflect_micro: { model_dir: "", seed: 0, noise_scale: 0.667, noise_scale_w: 0.8, prewarm: false },
      breeze_tts_2: { model_dir: "", voice_dir: "", voice_mode: "clone", cloned_voice: "", prompt: "", gpu: false, prewarm: false },
      vox_cpm_2: { model_dir: "", voice_dir: "", voice_mode: "clone", cloned_voice: "", prompt: "", gpu: false, prewarm: false, ultimate_cloning: false },
      kitten_tts_2: { model_dir: "", voice_dir: "", voice_mode: "preset", voice: "Bruno", cloned_voice: "", preset: "stable", gpu: false, prewarm: false },
      reverb: { voice_mode: "preset", voice: "en_female_narrator", cloned_voice: "", voice_dir: "", language: "", model_dir: "", prewarm: false, gpu: false },
      qwen3_tts: { voice, voice_dir: "", language: "", model_dir: "", prewarm: false, gpu: false },
      audiocpp_server: "",
    },
  } as any;
}

const SHARED_VOICES = [
  { id: "alba", label: "Alba (Female)" },
  { id: "charles", label: "Charles (Male)" },
  { id: "me", label: "Me (Custom)" },
];

let calls: { cmd: string; args: any }[] = [];
let modelReady = false;

beforeEach(() => {
  calls = [];
  modelReady = false;
  vi.mocked(invoke).mockReset();
  vi.mocked(invoke).mockImplementation(async (cmd: string, args?: any) => {
    calls.push({ cmd, args });
    if (cmd === "check_qwen3_tts_ready") return modelReady;
    if (cmd === "download_qwen3_tts") return null;
    if (cmd === "list_pocket_tts_voices") return SHARED_VOICES;
    if (cmd.startsWith("list_") || cmd.includes("voices") || cmd.includes("catalogue")) return [];
    if (cmd === "hf_token_env") return null;
    if (cmd === "accelerator_support") return {};
    return false;
  });
});

describe("TTS tab: Qwen3-TTS", () => {
  test("is offered as an engine", async () => {
    const { container } = render(TtsTab, { cfg: config("espeak") });
    await fireEvent.click(container.querySelector(".custom-select-trigger") as HTMLElement);
    expect(await screen.findByText("Qwen3-TTS (neural, 10 languages, voice cloning, 2 GB)")).toBeTruthy();
  });

  test("offers a download until the model is there, then reads as ready", async () => {
    render(TtsTab, { cfg: config("qwen3_tts") });
    expect(await screen.findByText(/Model files missing/)).toBeTruthy();
    await fireEvent.click(screen.getByRole("button", { name: /Download/ }));
    await waitFor(() => expect(calls.some(c => c.cmd === "download_qwen3_tts")).toBe(true));
    expect(calls.find(c => c.cmd === "download_qwen3_tts")?.args).toEqual({ modelDir: "", hfToken: null });
    expect(await screen.findByText(/Model weights downloaded and ready/)).toBeTruthy();
  });

  test("picks voices from the shared voice folder, custom clips included", async () => {
    modelReady = true;
    render(TtsTab, { cfg: config("qwen3_tts", "me") });
    expect(await screen.findByText("Me (Custom)")).toBeTruthy();
    expect(calls.find(c => c.cmd === "check_qwen3_tts_ready")?.args).toEqual({ modelDir: "" });
  });

  test("falls back to the first shared voice when the saved one is gone", async () => {
    const cfg = config("qwen3_tts", "deleted-clip");
    render(TtsTab, { cfg });
    await waitFor(() => expect(cfg.tts.qwen3_tts.voice).toBe("alba"));
  });
});
