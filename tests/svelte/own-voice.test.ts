import { describe, test, expect, vi, beforeEach } from "vitest";
import { render, screen, fireEvent, waitFor } from "@testing-library/svelte";
import { invoke } from "@tauri-apps/api/core";
import TtsTab from "../../src/lib/Settings/TtsTab.svelte";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn(async () => () => {}) }));
vi.mock("@tauri-apps/plugin-dialog", () => ({ open: vi.fn(async () => "/home/ada/clips/Ada reading.wav") }));

function config(engine: string, endpoint = "https://speech.example.net/v1") {
  return {
    engine: { backend: "remote-openai", remote_openai: { endpoint, api_key: "vxu_1", model: "whisper-1" } },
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
      kitten_tts_2: { model_dir: "", voice_dir: "~/my-voices", voice_mode: "clone", voice: "Bella", cloned_voice: "", preset: "balanced", gpu: false, prewarm: false },
      reverb: { voice_mode: "preset", voice: "en_female_narrator", cloned_voice: "", voice_dir: "", language: "", model_dir: "", prewarm: false, gpu: false },
      qwen3_tts: { voice: "alba", voice_dir: "", language: "", model_dir: "", prewarm: false, gpu: false },
    },
  } as any;
}

let added: string[] = [];
const calls: { cmd: string; args: any }[] = [];

beforeEach(() => {
  added = [];
  calls.length = 0;
  vi.mocked(invoke).mockReset();
  vi.mocked(invoke).mockImplementation(async (cmd: string, args?: any) => {
    calls.push({ cmd, args });
    if (cmd === "list_phonon_voices") return { compiled: true, voices: [] };
    if (cmd === "account_voices") return { cloning: false, max: 0, voices: [], reply_voice: "" };
    if (cmd === "list_pocket_tts_voices") {
      return [{ id: "alba", label: "Alba" }, ...added.map((id) => ({ id, label: `${id} (Custom)` }))];
    }
    if (cmd === "add_custom_voice") {
      added.push(args.name);
      return args.name;
    }
    if (cmd === "sync_server_voices") return { local: added, uploaded: added, removed: [] };
    if (cmd.startsWith("list_") || cmd.includes("voices") || cmd.includes("catalogue")) return [];
    if (cmd === "hf_token_env") return null;
    if (cmd === "accelerator_support") return {};
    return false;
  });
});

async function addClip(name: string, transcript?: string) {
  await fireEvent.click(screen.getByText("Choose a clip"));
  const nameInput = (await screen.findByPlaceholderText("My voice")) as HTMLInputElement;
  await fireEvent.input(nameInput, { target: { value: name } });
  if (transcript) {
    const inputs = screen.getByTestId("add-own-voice").querySelectorAll("input[type=text]");
    await fireEvent.input(inputs[1], { target: { value: transcript } });
  }
  await fireEvent.click(screen.getByText("Add voice"));
}

describe("Add a voice on a cloning engine", () => {
  test("Pocket-TTS: the clip is added, picked and sent to the server", async () => {
    const cfg = config("pocket_tts");
    render(TtsTab, { cfg });
    await addClip("Ada");
    await waitFor(() => expect(screen.getByTestId("add-own-voice-note").textContent).toContain("on your speech server"));
    expect(calls.find((c) => c.cmd === "add_custom_voice")!.args).toEqual({
      path: "/home/ada/clips/Ada reading.wav",
      name: "Ada",
      transcript: null,
      voiceDir: null,
    });
    expect(calls.find((c) => c.cmd === "sync_server_voices")!.args).toEqual({
      endpoint: "https://speech.example.net/v1",
      apiKey: "vxu_1",
      tlsFingerprint: null,
      voiceDir: null,
    });
    expect(cfg.tts.pocket_tts.voice).toBe("Ada");
  });

  test("Kitten TTS 2: needs what is said, uses its own folder, and can stay on this computer", async () => {
    const cfg = config("kitten_tts_2");
    render(TtsTab, { cfg });
    await fireEvent.click(screen.getByText("Choose a clip"));
    await screen.findByPlaceholderText("My voice");
    expect((screen.getByText("Add voice") as HTMLButtonElement).disabled).toBe(true);
    await fireEvent.click(screen.getByTestId("add-own-voice-send"));
    const inputs = screen.getByTestId("add-own-voice").querySelectorAll("input[type=text]");
    await fireEvent.input(inputs[0], { target: { value: "Ada" } });
    await fireEvent.input(inputs[1], { target: { value: "Hello there." } });
    await fireEvent.click(screen.getByText("Add voice"));
    await waitFor(() => expect(cfg.tts.kitten_tts_2.cloned_voice).toBe("Ada"));
    expect(calls.find((c) => c.cmd === "add_custom_voice")!.args.voiceDir).toBe("~/my-voices");
    expect(calls.find((c) => c.cmd === "add_custom_voice")!.args.transcript).toBe("Hello there.");
    expect(calls.some((c) => c.cmd === "sync_server_voices")).toBe(false);
  });

  test("Send my voices to the server syncs the folder on demand", async () => {
    render(TtsTab, { cfg: config("qwen3_tts") });
    await fireEvent.click(screen.getByTestId("send-own-voices"));
    await waitFor(() => expect(screen.getByTestId("add-own-voice-note").textContent).toContain("up to date"));
  });

  test("without a speech server there is nothing to send to", () => {
    const cfg = config("pocket_tts", "");
    cfg.account.hosted_mode = false;
    render(TtsTab, { cfg });
    expect(screen.getByTestId("add-own-voice")).toBeTruthy();
    expect(screen.queryByTestId("send-own-voices")).toBeNull();
  });

  test("hosted Phonon says where to add a clip when voice making is off", async () => {
    render(TtsTab, { cfg: config("phonon") });
    expect((await screen.findByTestId("phonon-no-voice-making")).textContent).toContain("Pocket-TTS");
  });
});
