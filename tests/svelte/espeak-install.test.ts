import { describe, test, expect, vi, beforeEach } from "vitest";
import { render, screen, fireEvent, waitFor } from "@testing-library/svelte";
import { invoke } from "@tauri-apps/api/core";
import TtsTab from "../../src/lib/Settings/TtsTab.svelte";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn(async () => () => {}) }));

function config(engine: string, audiocppServer = "") {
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
      snippets: {},
      memory_mode: "always_loaded",
      idle_unload_secs: 900,
      pocket_tts: { voice: "alba", voice_dir: "", gpu: false, prewarm: false },
      inflect_micro: { model_dir: "", seed: 0, noise_scale: 0.667, noise_scale_w: 0.8, prewarm: false },
      breeze_tts_2: { model_dir: "", voice_dir: "", voice_mode: "clone", cloned_voice: "", prompt: "", gpu: false, prewarm: false },
      vox_cpm_2: { model_dir: "", voice_dir: "", voice_mode: "clone", cloned_voice: "", prompt: "", gpu: false, prewarm: false, ultimate_cloning: false },
      kitten_tts_2: { model_dir: "", voice_dir: "", voice_mode: "preset", voice: "Bruno", cloned_voice: "", preset: "stable", gpu: false, prewarm: false },
      reverb: { voice_mode: "preset", voice: "en_female_narrator", cloned_voice: "", voice_dir: "", language: "", model_dir: "", prewarm: false, gpu: false },
      audiocpp_server: audiocppServer,
    },
  } as any;
}

let installed = false;
let windows = false;

beforeEach(() => {
  installed = false;
  windows = false;
  vi.mocked(invoke).mockReset();
  vi.mocked(invoke).mockImplementation(async (cmd: string) => {
    if (cmd === "espeak_status") 
      return windows
        ? { installed, can_install: false, manual_command: "", download_url: "https://example.test/espeak-ng.msi" }
        : { installed, can_install: true, manual_command: "sudo pacman -S --needed espeak-ng", download_url: "" };
    if (cmd === "install_espeak") {
      installed = true;
      return null;
    }
    if (cmd === "inflect_micro_available" || cmd === "check_inflect_micro_downloaded") return true;
    if (cmd.startsWith("list_") || cmd.includes("voices") || cmd.includes("catalogue")) return [];
    if (cmd === "accelerator_support") return {};
    return false;
  });
});

describe("TTS tab: installing eSpeak-NG", () => {
  for (const engine of ["espeak", "inflect_micro"]) {
    test(`${engine}: Test TTS unlocks once the button has installed it`, async () => {
      render(TtsTab, { cfg: config(engine) });
      const button = await screen.findByRole("button", { name: /Install eSpeak-NG/ });
      const testTts = screen.getByRole("button", { name: /Test TTS/ }) as HTMLButtonElement;
      expect(testTts.disabled).toBe(true);

      await fireEvent.click(button);

      expect(await screen.findByText("eSpeak-NG is installed")).toBeTruthy();
      await waitFor(() => expect(testTts.disabled).toBe(false));
    });
  }

  test("on Windows it gives the download and the steps, and nothing about Linux", async () => {
    windows = true;
    const { container } = render(TtsTab, { cfg: config("espeak") });
    await fireEvent.click(await screen.findByRole("button", { name: /Download eSpeak-NG/ }));
    expect(invoke).toHaveBeenCalledWith("open_external_url", { url: "https://example.test/espeak-ng.msi" });
    expect(container.querySelectorAll("ol.steps li")).toHaveLength(3);
    expect(container.textContent).not.toMatch(/terminal|sudo|pacman/i);

    installed = true;
    await fireEvent.click(screen.getByRole("button", { name: /Check again/ }));
    expect(await screen.findByText("eSpeak-NG is installed")).toBeTruthy();
    expect(container.querySelector("ol.steps")).toBeNull();
  });

  test("engines that don't need it don't mention it", async () => {
    render(TtsTab, { cfg: config("kitten_tts_2") });
    expect(screen.queryByTestId("espeak-install")).toBeNull();
  });
});
