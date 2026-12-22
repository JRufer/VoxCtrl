import { describe, test, expect, vi, beforeEach } from "vitest";
import { render, screen, fireEvent, within, waitFor } from "@testing-library/svelte";
import { invoke } from "@tauri-apps/api/core";
import EngineTab from "../../src/lib/Settings/EngineTab.svelte";

// Mock tauri invoke & event
vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(async (cmd, args) => {
    if (cmd === "check_model_downloaded") {
      return args.modelSize === "base"; // mock base downloaded, others missing
    }
    return true;
  }),
}));

vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn(async () => {
    return () => {};
  }),
}));

const mockConfig = {
  engine: {
    backend: "whisper-cpp",
    whisper_cpp: {
      model_dir: "",
      model_size: "large-v3", // missing
      device: "auto",
      threads: 0,
    },
    moonshine: {
      model_size: "base",
      language: "en",
      device: "auto",
    },
    parakeet: {
      model_size: "tdt-0.6b-v3",
      language: "auto",
      device: "cpu",
    },
  },
} as any;

describe("EngineTab.svelte Warning Banner", () => {
  test("shows warning banner if Whisper voice model is not downloaded", async () => {
    render(EngineTab, { cfg: mockConfig });
    
    // Check if warning title is in document
    const title = await screen.findByText("Voice Model Not Downloaded");
    expect(title).not.toBeNull();
  });

  test("does not show warning banner if Moonshine backend is selected", async () => {
    const moonshineConfig = {
      ...mockConfig,
      engine: {
        ...mockConfig.engine,
        backend: "moonshine",
      },
    };
    render(EngineTab, { cfg: moonshineConfig });
    
    // Warning banner should NOT be in the document
    const title = screen.queryByText("Voice Model Not Downloaded");
    expect(title).toBeNull();
  });

  test("does not show warning banner if Parakeet backend is selected", async () => {
    const parakeetConfig = {
      ...mockConfig,
      engine: {
        ...mockConfig.engine,
        backend: "parakeet",
      },
    };
    render(EngineTab, { cfg: parakeetConfig });
    
    // Warning banner should NOT be in the document
    const title = screen.queryByText("Voice Model Not Downloaded");
    expect(title).toBeNull();
  });
});

describe("EngineTab.svelte Backend selector", () => {
  /** Read all engine tile labels from the radiogroup. */
  function backendOptionLabels(cfg: any) {
    render(EngineTab, { cfg });
    const group = screen.getByRole("radiogroup", { name: "Where dictation runs" });
    return within(group)
      .getAllByRole("radio")
      .map((b) => b.textContent?.trim())
      .filter(Boolean);
  }

  test("offers only the concrete backends, with no auto-detect entry", async () => {
    const labels = backendOptionLabels({ ...mockConfig });

    expect(labels.some((l) => l!.includes("Whisper.cpp"))).toBe(true);
    expect(labels.some((l) => /auto/i.test(l!))).toBe(false);
  });

  test("marks the selected backend as checked", async () => {
    render(EngineTab, { cfg: { ...mockConfig } });
    const tile = screen.getByTestId("backend-tile-whisper-cpp");
    expect(tile.getAttribute("aria-checked")).toBe("true");
    expect(tile.textContent).toContain("Whisper.cpp");
  });
});

/**
 * GPU support is a property of the build, not of the machine, and the two
 * engines have different answers in the build most people run. These cover the
 * Engine tab reporting that honestly, rather than offering settings nothing
 * downstream can honour.
 */
describe("EngineTab.svelte GPU support", () => {
  /** Answer `accelerator_support` with a given build, keeping the model checks. */
  function buildWith(support: { whisper_gpu: string | null; moonshine_gpu: string | null; parakeet_gpu?: string | null }) {
    vi.mocked(invoke).mockImplementation(async (cmd: string, args?: any) => {
      if (cmd === "accelerator_support") return { parakeet_gpu: null, s1_mini_gpu: null, ...support };
      if (cmd === "check_model_downloaded") return args?.modelSize === "base";
      return true;
    });
  }

  /** The GPU acceleration checkbox, found by its label. */
  async function gpuCheckbox(cfg: any) {
    render(EngineTab, { cfg });
    const label = (await screen.findByText(/^GPU acceleration/)).closest("label") as HTMLElement;
    return { label, box: label.querySelector("input[type=checkbox]") as HTMLInputElement };
  }

  const baseCfg = () => ({
    ...mockConfig,
    engine: {
      ...mockConfig.engine,
      whisper_cpp: { ...mockConfig.engine.whisper_cpp, model_size: "base" },
    },
  });

  beforeEach(() => {
    vi.mocked(invoke).mockReset();
  });

  test("offers the one GPU backend this build has, on, and names it", async () => {
    buildWith({ whisper_gpu: "vulkan", moonshine_gpu: null });

    const { label, box } = await gpuCheckbox(baseCfg());

    await waitFor(() => expect(label.textContent).toMatch(/vulkan/i));
    expect(label.textContent).not.toMatch(/cuda/i);
    expect(box.disabled).toBe(false);
    expect(box.checked).toBe(true);
  });

  test("shows the device in the corner chip while the GPU is in use", async () => {
    buildWith({ whisper_gpu: "vulkan", moonshine_gpu: null });
    render(EngineTab, { cfg: baseCfg() });

    expect(await screen.findByText(/✔ Ready \(Vulkan/)).toBeTruthy();
  });

  test("the chip says CPU once the toggle is switched off", async () => {
    buildWith({ whisper_gpu: "vulkan", moonshine_gpu: null });
    const cfg = baseCfg();
    cfg.engine.whisper_cpp.device = "cpu";
    render(EngineTab, { cfg });

    expect(await screen.findByText("✔ Ready (CPU)")).toBeTruthy();
  });

  test("offers no GPU at all on a CPU-only build", async () => {
    buildWith({ whisper_gpu: null, moonshine_gpu: null });

    const { box } = await gpuCheckbox(baseCfg());

    expect(box.disabled).toBe(true);
    expect(box.checked).toBe(false);
    expect(await screen.findByText("✔ Ready (CPU)")).toBeTruthy();
  });

  test("switching the toggle off sets the device to cpu", async () => {
    buildWith({ whisper_gpu: "vulkan", moonshine_gpu: null });
    const cfg = baseCfg();
    const { box } = await gpuCheckbox(cfg);
    await waitFor(() => expect(box.disabled).toBe(false));

    await fireEvent.click(box);
    expect(cfg.engine.whisper_cpp.device).toBe("cpu");
  });

  /**
   * A config carried over from the CUDA build, opened on the Vulkan one. The
   * value has no entry in the dropdown, so it reads as a working GPU setting
   * while meaning nothing — reset it to the one that does work.
   */
  test("resets a device this build cannot provide", async () => {
    buildWith({ whisper_gpu: "vulkan", moonshine_gpu: null });
    const cfg = {
      ...mockConfig,
      engine: {
        ...mockConfig.engine,
        whisper_cpp: { ...mockConfig.engine.whisper_cpp, device: "cuda" },
      },
    };

    render(EngineTab, { cfg });

    await waitFor(() => expect(cfg.engine.whisper_cpp.device).toBe("auto"));
  });

  test("leaves an explicit CPU choice alone", async () => {
    buildWith({ whisper_gpu: "vulkan", moonshine_gpu: null });
    const cfg = {
      ...mockConfig,
      engine: {
        ...mockConfig.engine,
        whisper_cpp: { ...mockConfig.engine.whisper_cpp, device: "cpu" },
      },
    };

    render(EngineTab, { cfg });

    await new Promise((r) => setTimeout(r, 0));
    expect(cfg.engine.whisper_cpp.device).toBe("cpu");
  });

  /**
   * The gap that let a backend switch quietly cost ~430 MB of RAM: Moonshine
   * has no GPU path in any shipped build, and the tab said nothing about it
   * beside a Device setting that only ever applied to whisper.cpp.
   */
  test("says Moonshine is on the CPU when the build has no provider for it", async () => {
    buildWith({ whisper_gpu: "vulkan", moonshine_gpu: null });

    render(EngineTab, {
      cfg: { ...mockConfig, engine: { ...mockConfig.engine, backend: "moonshine" } },
    });

    expect(await screen.findByText("Moonshine runs on the CPU in this build")).toBeTruthy();
  });

  test("says nothing of the sort when Moonshine does have a provider", async () => {
    buildWith({ whisper_gpu: "cuda", moonshine_gpu: "cuda" });

    render(EngineTab, {
      cfg: { ...mockConfig, engine: { ...mockConfig.engine, backend: "moonshine" } },
    });

    // The notice is the pre-answer state too, so this has to wait for the
    // build report to land rather than sample before it does.
    await waitFor(() =>
      expect(screen.queryByText("Moonshine runs on the CPU in this build")).toBeNull(),
    );
  });
});

describe("EngineTab.svelte Parakeet language field", () => {
  function parakeetWith(model_size: string) {
    return {
      ...mockConfig,
      engine: {
        ...mockConfig.engine,
        backend: "parakeet",
        parakeet: { ...mockConfig.engine.parakeet, model_size },
      },
    };
  }

  test("shows the language field for multilingual Parakeet models", async () => {
    render(EngineTab, { cfg: parakeetWith("tdt-0.6b-v3") });
    expect(await screen.findByPlaceholderText("auto")).not.toBeNull();
    expect(screen.queryByText(/transcribes English only/)).toBeNull();
  });

  test("hides the language field for Phonon-2 and says it is English only", async () => {
    render(EngineTab, { cfg: parakeetWith("phonon-2") });
    expect(await screen.findByText(/transcribes English only/)).not.toBeNull();
    expect(screen.queryByPlaceholderText("auto")).toBeNull();
  });
});

describe("EngineTab.svelte in hosted mode", () => {
  const hostedConfig = () =>
    ({
      ...mockConfig,
      engine: {
        ...mockConfig.engine,
        backend: "remote-openai",
        remote_openai: {
          endpoint: "https://speech.example.net/v1",
          api_key: "vxu_service",
          tls_fingerprint: null,
          protocol: "http",
          model: "whisper-1",
          cleanup_on_server: false,
        },
      },
      account: { server: "", username: "josh", hosted_mode: true, offline_fallback: false, own_tts_engine: false },
    }) as any;

  test("on the service: Vox Services is picked and no server fields show", async () => {
    render(EngineTab, { cfg: hostedConfig() });
    const service = await screen.findByTestId("backend-tile-service");
    expect(service.getAttribute("aria-checked")).toBe("true");
    expect(screen.getByTestId("backend-tile-remote-openai").getAttribute("aria-checked")).toBe("false");
    expect(screen.getByTestId("service-engine")).not.toBeNull();
    expect(screen.queryByTestId("remote-endpoint")).toBeNull();
  });

  test("picking My own server connects to your own server instead", async () => {
    const cfg = hostedConfig();
    render(EngineTab, { cfg });
    await fireEvent.click(await screen.findByTestId("backend-tile-remote-openai"));
    expect(cfg.account.own_speech_engine).toBe(true);
    expect(cfg.engine.remote_openai.endpoint).toBe("");
    expect(cfg.engine.remote_openai.api_key).toBeNull();
    expect(cfg.engine.backend).toBe("remote-openai");
  });

  test("with your own server picked, its pairing and address fields show", async () => {
    const cfg = hostedConfig();
    cfg.account.own_speech_engine = true;
    cfg.engine.remote_openai.endpoint = "";
    render(EngineTab, { cfg });
    expect(await screen.findByTestId("remote-endpoint")).not.toBeNull();
    expect(screen.getByTestId("own-engine-hint")).not.toBeNull();
    expect(screen.queryByTestId("service-engine")).toBeNull();
  });

  test("picking Vox Services hands dictation back to the account", async () => {
    const cfg = hostedConfig();
    cfg.account.own_speech_engine = true;
    cfg.engine.remote_openai.endpoint = "https://home.lan:8765/v1";
    render(EngineTab, { cfg });
    expect(screen.getByTestId("backend-tile-remote-openai").getAttribute("aria-checked")).toBe("true");
    await fireEvent.click(screen.getByTestId("backend-tile-service"));
    await waitFor(() => expect(invoke).toHaveBeenCalledWith("account_set_hosted", { on: true }));
    expect(cfg.account.own_speech_engine).toBe(false);
  });

  test("an account without dictation: no Vox Services tile, and the engine in use shows its settings", async () => {
    const cfg = { ...mockConfig, account: { ...hostedConfig().account, speech_not_offered: true } } as any;
    render(EngineTab, { cfg });
    expect((await screen.findByTestId("backend-tile-whisper-cpp")).getAttribute("aria-checked")).toBe("true");
    expect(screen.queryByTestId("backend-tile-service")).toBeNull();
    expect(screen.queryByTestId("service-engine")).toBeNull();
    expect(screen.getByTestId("agent-only-hint")).not.toBeNull();
    expect(screen.getByText("Whisper.cpp Settings")).not.toBeNull();
  });

  test("an account without dictation: picking your own server keeps the address it had", async () => {
    const cfg = hostedConfig();
    cfg.account.speech_not_offered = true;
    cfg.engine.backend = "whisper-cpp";
    cfg.engine.remote_openai.endpoint = "http://home:8787/v1";
    render(EngineTab, { cfg });
    await fireEvent.click(await screen.findByTestId("backend-tile-remote-openai"));
    expect(cfg.engine.remote_openai.endpoint).toBe("http://home:8787/v1");
    expect(cfg.account.own_speech_engine).toBe(true);
  });

  test("signed out: no Vox Services tile", async () => {
    render(EngineTab, { cfg: mockConfig });
    await screen.findByText("Where dictation runs");
    expect(screen.queryByTestId("backend-tile-service")).toBeNull();
  });
});
