import { describe, test, expect, vi, beforeEach } from "vitest";
import { render, screen, fireEvent } from "@testing-library/svelte";
import { invoke } from "@tauri-apps/api/core";
import TtsTab from "../../src/lib/Settings/TtsTab.svelte";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn(async () => () => {}) }));

// Settings as hosted mode leaves them: the account's Phonon voice speaks.
function hostedConfig(engine = "phonon") {
  return {
    engine: { backend: "remote-openai", remote_openai: { endpoint: "https://speech.example.net/v1", api_key: "vxu_1", model: "whisper-1" } },
    account: { server: "", username: "ada", hosted_mode: true, offline_fallback: false, own_tts_engine: engine !== "phonon" },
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
      idle_unload_minutes: 15,
      phonon: { model_dir: "", voice: "default", threads: 0, prewarm: false },
      pocket_tts: { voice: "alba", voice_dir: "", gpu: false, prewarm: false },
      inflect_micro: { model_dir: "", seed: 0, noise_scale: 0.667, noise_scale_w: 0.8, prewarm: false },
      breeze_tts_2: { model_dir: "", voice_dir: "", voice_mode: "clone", cloned_voice: "", prompt: "", gpu: false, prewarm: false },
      vox_cpm_2: { model_dir: "", voice_dir: "", voice_mode: "clone", cloned_voice: "", prompt: "", gpu: false, prewarm: false, ultimate_cloning: false },
      kitten_tts_2: { model_dir: "", voice_dir: "", voice_mode: "preset", voice: "Bella", cloned_voice: "", preset: "balanced", gpu: false, prewarm: false },
    },
  } as any;
}

beforeEach(() => {
  vi.mocked(invoke).mockReset();
  vi.mocked(invoke).mockImplementation(async (cmd: string) => {
    if (cmd === "list_phonon_voices") return { compiled: true, voices: [] };
    if (cmd === "account_voices") return { cloning: false, max: 0, voices: [], reply_voice: "" };
    if (cmd.startsWith("list_") || cmd.includes("voices") || cmd.includes("catalogue")) return [];
    if (cmd === "hf_token_env") return null;
    if (cmd === "accelerator_support") return {};
    return false;
  });
});

describe("TTS tab in hosted mode", () => {
  test("still offers the engines on this computer, and picking one keeps it as the user's own", async () => {
    const cfg = hostedConfig();
    const { container } = render(TtsTab, { cfg });
    expect(screen.getByTestId("hosted-engine-hint").textContent).toContain("voice kept with your account");

    await fireEvent.click(container.querySelector(".custom-select-trigger") as HTMLElement);
    await fireEvent.click(await screen.findByText("Piper (neural, high quality)"));
    expect(cfg.tts.engine).toBe("piper");
    expect(cfg.account.own_tts_engine).toBe(true);

    await fireEvent.click(container.querySelector(".custom-select-trigger") as HTMLElement);
    await fireEvent.click((await screen.findAllByText("Phonon (neural, fast, English, 65 MB)")).at(-1)!);
    expect(cfg.tts.engine).toBe("phonon");
    expect(cfg.account.own_tts_engine).toBe(false);
  });

  test("an engine of the user's own says the service still does dictation and the agent", () => {
    render(TtsTab, { cfg: hostedConfig("piper") });
    expect(screen.getByTestId("hosted-engine-hint").textContent).toContain(
      "Dictation and the agent still use the VoxCtrl service",
    );
    expect(screen.getByText("Model Memory")).toBeTruthy();
  });
});
