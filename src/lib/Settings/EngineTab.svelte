<script lang="ts">
  import type { AppConfig } from "../../stores/config";
  import { config, configDirty, saveConfigNow } from "../../stores/config";
  import { invoke } from "@tauri-apps/api/core";
  import { onMount } from "svelte";
  import DataDir from "./DataDir.svelte";
  import { listen } from "@tauri-apps/api/event";
  import { fallbackModel, fallbackOptions, statusSummary, type RemoteStatus } from "./remote-fallback";

  import CustomSelect from "./CustomSelect.svelte";
  import RemoteModelPicker from "./RemoteModelPicker.svelte";
  import GpuToggle from "./GpuToggle.svelte";
  import DeviceChip from "./DeviceChip.svelte";
  import BenchmarkPanel from "./BenchmarkPanel.svelte";
  import ModelCleanupDialog from "./ModelCleanupDialog.svelte";
  import VxIcon from "../ui/VxIcon.svelte";
  import {
    applyPairing,
    connectionSummary,
    normalizeServerAddress,
    setSpeechOnServer,
    shortFingerprint,
    speechOnServer,
    type PairingDetails,
  } from "./server-setup";
  import { gpuLabel } from "./gpu";

  let { cfg = $bindable() } = $props<{ cfg: AppConfig }>();
  function markDirty() {
    config.set(cfg);
    configDirty.set(true);
  }

  const MODEL_SIZES = [
    "tiny",
    "tiny.en",
    "base",
    "base.en",
    "small",
    "small.en",
    "medium",
    "medium.en",
    "large-v2",
    "large-v3",
    "large-v3-turbo",
  ];

  let whisperGpu = $state<string | null>(null);
  let moonshineGpu = $state<string | null>(null);
  let parakeetGpu = $state<string | null>(null);
  let cohereGpu = $state<string | null>(null);

  interface BackendOption {
    value: string;
    label: string;
    badge: string;
    desc: string;
    icon: "cpu" | "zap" | "sparkles" | "globe";
  }

  const backendOptions: BackendOption[] = [
    {
      value: "whisper-cpp",
      label: "Whisper.cpp",
      badge: "Local · GGUF",
      desc: "High-accuracy local models with GPU acceleration.",
      icon: "cpu",
    },
    {
      value: "moonshine",
      label: "Moonshine",
      badge: "Fast · ONNX",
      desc: "Low-latency local transcription for quick phrases.",
      icon: "zap",
    },
    {
      value: "parakeet",
      label: "Parakeet TDT",
      badge: "Local · INT8",
      desc: "FastConformer & Phonon-2 local ONNX models.",
      icon: "sparkles",
    },
    {
      value: "cohere",
      label: "Cohere Transcribe",
      badge: "Local · GGUF",
      desc: "Cohere Transcribe 2 & Nano: 14 languages, clean dictation.",
      icon: "sparkles",
    },
    {
      value: "remote-openai",
      label: "My own server",
      badge: "LAN · API",
      desc: "Your VoxCtrl server, or any OpenAI-compatible speech service.",
      icon: "globe",
    },
  ];

  // ── Hosted mode (signed in, Vox Services on) ──────────────────────────────
  // Dictation runs on the service unless the user picks an engine here: their
  // own server (the remote-openai backend) or a model on this computer. The
  // account's renewals then leave the engine alone (account.own_speech_engine).
  // An account may also run the agent only (account.speech_not_offered): then
  // Vox Services is not a choice, and the engine picked here does the work.
  const hosted = $derived(!!cfg.account?.hosted_mode);
  const serviceOffered = $derived(hosted && !cfg.account?.speech_not_offered);
  const onService = $derived(serviceOffered && !cfg.account?.own_speech_engine);
  let serviceSwitching = $state(false);
  let serviceError = $state<string | null>(null);

  async function useService() {
    if (onService || !cfg.account) return;
    serviceSwitching = true;
    serviceError = null;
    try {
      cfg.account.own_speech_engine = false;
      markDirty();
      await saveConfigNow();
      // Fetches the account's speech settings again and applies them.
      await invoke("account_set_hosted", { on: true });
    } catch (e) {
      serviceError = String(e);
    } finally {
      serviceSwitching = false;
    }
  }

  function selectBackend(value: string) {
    if (hosted && cfg.account && !cfg.account.own_speech_engine) {
      const fromService = onService;
      cfg.account.own_speech_engine = true;
      if (fromService && value === "remote-openai") {
        // Start from an empty server: the address and key shown so far were
        // the service's, handed out with the account.
        ensureRemoteConfig();
        cfg.engine.remote_openai.endpoint = "";
        serverText = "";
        cfg.engine.remote_openai.api_key = null;
        cfg.engine.remote_openai.tls_fingerprint = null;
        pairedFingerprint = null;
      }
    } else if (cfg.engine.backend === value) {
      return;
    }
    cfg.engine.backend = value;
    if (value === "remote-openai") serverText = cfg.engine.remote_openai?.endpoint ?? "";
    markDirty();
    if (value === "remote-openai" && cfg.engine.remote_openai?.cleanup_on_server) {
      checkServerCleanup();
    }
  }

  let whisperModelSizeOptions = $derived(
    MODEL_SIZES.map((s) => ({
      value: s,
      label: `${s}${downloadedMap[s] ? " ✔" : ""}`,
    })),
  );

  const moonshineModelSizeOptions = [
    { value: "base", label: "Base" },
    { value: "tiny", label: "Tiny" },
  ];

  const parakeetModelSizeOptions = [
    { value: "tdt-0.6b-v3", label: "TDT 0.6B v3 (INT8, ~665 MB)" },
    { value: "tdt-0.6b-v3-redux", label: "TDT 0.6B v3 Redux (1.58-bit, ~420 MB)" },
    { value: "phonon-2", label: "Phonon-2 (English only, ~735 MB)" },
  ];

  /** Parakeet sizes that only transcribe English; the language field does not apply. */
  const PARAKEET_ENGLISH_ONLY = new Set(["phonon-2"]);

  let downloadedMap = $state<Record<string, boolean>>({});
  let checking = $state(false);
  let downloading = $state(false);
  let downloadError = $state<string | null>(null);
  let modelDirError = $state<string | null>(null);

  // ── Moonshine ────────────────────────────────────────────────────────────
  let moonshineAvailable = $state(true);
  let moonshineDownloadedMap = $state<Record<string, boolean>>({});
  let moonshineChecking = $state(false);
  let moonshineDownloading = $state(false);

  // ── Parakeet ─────────────────────────────────────────────────────────────
  let parakeetAvailable = $state(true);
  let parakeetDownloadedMap = $state<Record<string, boolean>>({});
  let parakeetChecking = $state(false);
  let parakeetDownloading = $state(false);

  async function checkParakeetDownloaded() {
    parakeetChecking = true;
    const newMap: Record<string, boolean> = {};
    for (const m of parakeetModelSizeOptions) {
      try {
        newMap[m.value] = await invoke<boolean>("check_parakeet_downloaded", {
          modelSize: m.value,
        });
      } catch (e) {
        console.error("Failed to check Parakeet download status for " + m.value, e);
        newMap[m.value] = false;
      }
    }
    parakeetDownloadedMap = newMap;
    parakeetChecking = false;
  }

  async function triggerParakeetDownload(model: string) {
    if (parakeetDownloading) return;
    parakeetDownloading = true;
    downloadError = null;
    try {
      await invoke("download_parakeet_model", { modelSize: model });
      parakeetDownloadedMap[model] = true;
    } catch (e) {
      downloadError = `Failed to download Parakeet model: ${e}`;
    } finally {
      parakeetDownloading = false;
    }
  }

  async function onParakeetModelChanged() {
    markDirty();
    const selected = cfg.engine.parakeet?.model_size ?? "tdt-0.6b-v3";
    if (parakeetAvailable && !parakeetDownloadedMap[selected]) {
      await triggerParakeetDownload(selected);
    }
  }

  // ── Cohere Transcribe ─────────────────────────────────────────────────────
  const cohereModelSizeOptions = [
    { value: "nano", label: "Nano (450M, Q5_K_M, ~390 MB)" },
    { value: "nano-q8", label: "Nano (450M, Q8_0, ~530 MB)" },
    { value: "2b", label: "Transcribe 2 (2B, Q5_K_M, ~1.7 GB)" },
    { value: "2b-q8", label: "Transcribe 2 (2B, Q8_0, ~2.4 GB)" },
  ];

  const cohereStyleOptions = [
    { value: "clean", label: "Clean — drop fillers and repeated words" },
    { value: "verbatim", label: "Verbatim — keep everything that was said" },
  ];

  const cohereLanguageOptions = [
    { value: "auto", label: "Detect automatically" },
    { value: "en", label: "English" },
    { value: "de", label: "German" },
    { value: "fr", label: "French" },
    { value: "es", label: "Spanish" },
    { value: "it", label: "Italian" },
    { value: "pt", label: "Portuguese" },
    { value: "nl", label: "Dutch" },
    { value: "pl", label: "Polish" },
    { value: "el", label: "Greek" },
    { value: "ar", label: "Arabic" },
    { value: "zh", label: "Chinese (Mandarin)" },
    { value: "ja", label: "Japanese" },
    { value: "ko", label: "Korean" },
    { value: "vi", label: "Vietnamese" },
  ];

  let cohereAvailable = $state(true);
  let cohereDownloadedMap = $state<Record<string, boolean>>({});
  let cohereChecking = $state(false);
  let cohereDownloading = $state(false);

  function ensureCohereConfig() {
    if (!cfg.engine.cohere) {
      cfg.engine.cohere = { model_size: "nano", language: "auto", device: "auto", style: "clean" };
    }
  }

  async function checkCohereDownloaded() {
    cohereChecking = true;
    const newMap: Record<string, boolean> = {};
    for (const m of cohereModelSizeOptions) {
      try {
        newMap[m.value] = await invoke<boolean>("check_cohere_downloaded", { modelSize: m.value });
      } catch (e) {
        console.error("Failed to check Cohere Transcribe download status for " + m.value, e);
        newMap[m.value] = false;
      }
    }
    cohereDownloadedMap = newMap;
    cohereChecking = false;
  }

  async function triggerCohereDownload(model: string) {
    if (cohereDownloading) return;
    cohereDownloading = true;
    downloadError = null;
    try {
      await invoke("download_cohere_model", { modelSize: model });
      cohereDownloadedMap[model] = true;
    } catch (e) {
      downloadError = `Failed to download Cohere Transcribe model: ${e}`;
    } finally {
      cohereDownloading = false;
    }
  }

  async function onCohereModelChanged() {
    markDirty();
    const selected = cfg.engine.cohere?.model_size ?? "nano";
    if (cohereAvailable && !cohereDownloadedMap[selected]) {
      await triggerCohereDownload(selected);
    }
  }

  // ── My own server (backend "remote-openai") ────────────────────────────────────
  interface RemoteSttTestResult {
    success: boolean;
    message: string;
    models: string[];
  }

  let remoteTesting = $state(false);
  let remoteTestStatus = $state<{ success: boolean; message: string } | null>(null);
  let remoteDiscoveredModels = $state<string[]>([]);

  function ensureRemoteConfig() {
    if (!cfg.engine.remote_openai) {
      cfg.engine.remote_openai = {
        endpoint: "http://localhost:8000/v1",
        api_key: null,
        model: "whisper-1",
        language: "",
        timeout_secs: 30,
        fallback: "none",
      };
    }
  }

  let remoteStatus = $state<RemoteStatus | null>(null);
  let remoteSummary = $derived(statusSummary(remoteStatus));

  let remoteFallbackOptions = $derived(
    fallbackOptions(cfg.engine, { moonshine: moonshineAvailable, parakeet: parakeetAvailable, cohere: cohereAvailable }),
  );
  let cleanupOpen = $state(false);

  interface ServerCleanupStatus {
    available: boolean;
    model: string | null;
    message: string;
  }
  let serverCleanup = $state<ServerCleanupStatus | null>(null);
  let serverCleanupChecking = $state(false);

  async function checkServerCleanup() {
    const remote = cfg.engine.remote_openai;
    if (!remote?.endpoint) return;
    serverCleanupChecking = true;
    try {
      serverCleanup = await invoke<ServerCleanupStatus>("check_server_cleanup", {
        endpoint: remote.endpoint,
        apiKey: remote.api_key || null,
        tlsFingerprint: remote.tls_fingerprint || null,
      });
    } catch (e) {
      serverCleanup = { available: false, model: null, message: String(e) };
    } finally {
      serverCleanupChecking = false;
    }
  }

  let serverSpeech = $state<{ available: boolean; message: string } | null>(null);
  let speechViaServer = $state(speechOnServer(cfg));
  const ttsEngineBefore = !cfg.tts || cfg.tts.engine === "server" ? null : cfg.tts.engine;

  function onServerSpeechToggle(e: Event) {
    setSpeechOnServer(cfg, (e.currentTarget as HTMLInputElement).checked, ttsEngineBefore);
    speechViaServer = speechOnServer(cfg);
    markDirty();
  }

  let serverLlm = $state<{ available: boolean; message: string } | null>(null);
  let llmViaServer = $state(!!cfg.openai?.on_server);

  function onServerLlmToggle(e: Event) {
    cfg.openai.on_server = (e.currentTarget as HTMLInputElement).checked;
    llmViaServer = cfg.openai.on_server;
    markDirty();
  }

  // One box takes an address or a pairing code. What is typed stays here until
  // it is entered, so a code (it holds the key) never reaches the settings file.
  let serverText = $state(cfg.engine.remote_openai?.endpoint ?? "");
  let entering: Promise<void> | null = null;

  function enterServer() {
    const typed = serverText.trim();
    if (typed === (cfg.engine.remote_openai.endpoint ?? "")) return;
    if (typed.startsWith("vxpair_")) {
      if (entering) return;
      // A refused code is cleared too: the note says why.
      entering = applyPairingCode(typed).finally(() => {
        entering = null;
        serverText = cfg.engine.remote_openai.endpoint ?? "";
      });
      return;
    }
    pairingNote = null;
    cfg.engine.remote_openai.endpoint = normalizeServerAddress(typed, !!cfg.engine.remote_openai.tls_fingerprint);
    serverText = cfg.engine.remote_openai.endpoint;
    markDirty();
  }

  async function connect() {
    enterServer();
    // Applying a code tests the connection itself, and a refused one changes nothing to test.
    if (entering) return entering;
    await testRemoteConnection();
    if (remoteTestStatus && !remoteTestStatus.success) advancedOpen = true;
  }

  // The rest of the connection: open when something in it isn't the usual.
  let advancedOpen = $state(cfg.engine.remote_openai?.protocol === "realtime");

  let pairingNote = $state<{ ok: boolean; text: string } | null>(null);
  let pairedFingerprint = $state<string | null>(cfg.engine.remote_openai?.tls_fingerprint || null);

  async function applyPairingCode(code: string) {
    ensureRemoteConfig();
    try {
      const details = await invoke<PairingDetails>("read_pairing_code", {
        code,
        typedEndpoint: cfg.engine.remote_openai.endpoint ?? "",
      });
      applyPairing(cfg, details);
      // A pairing code comes from a VoxCtrl server, which takes uploads only.
      cfg.engine.remote_openai.protocol = "http";
      pairedFingerprint = details.tls_fingerprint;
      pairingNote = {
        ok: true,
        text: details.tls_fingerprint
          ? "Paired. The address, key and certificate were filled in."
          : "The address and key were filled in. This server does not encrypt connections.",
      };
      markDirty();
      testRemoteConnection();
    } catch (e) {
      pairingNote = { ok: false, text: String(e) };
    }
  }

  function removePairing() {
    cfg.engine.remote_openai.tls_fingerprint = null;
    pairedFingerprint = null;
    pairingNote = null;
    markDirty();
  }

  function onServerCleanupToggle(e: Event) {
    const on = (e.currentTarget as HTMLInputElement).checked;
    cfg.engine.remote_openai.cleanup_on_server = on;
    markDirty();
    if (on) checkServerCleanup();
    else serverCleanup = null;
  }

  let remoteFallbackModel = $derived(fallbackModel(cfg.engine, cfg.engine.remote_openai?.fallback));
  let remoteFallbackMissing = $derived.by(() => {
    const model = remoteFallbackModel;
    if (!model) return false;
    switch (cfg.engine.remote_openai?.fallback) {
      case "whisper-cpp":
        return !checking && downloadedMap[model] === false;
      case "moonshine":
        return !moonshineChecking && moonshineDownloadedMap[model] === false;
      case "parakeet":
        return !parakeetChecking && parakeetDownloadedMap[model] === false;
      case "cohere":
        return !cohereChecking && cohereDownloadedMap[model] === false;
      default:
        return false;
    }
  });
  let remoteFallbackDownloading = $derived(
    downloading || moonshineDownloading || parakeetDownloading || cohereDownloading,
  );

  async function downloadRemoteFallback() {
    const model = remoteFallbackModel;
    if (!model) return;
    switch (cfg.engine.remote_openai?.fallback) {
      case "whisper-cpp":
        return triggerDownload(model);
      case "moonshine":
        return triggerMoonshineDownload(model);
      case "parakeet":
        return triggerParakeetDownload(model);
      case "cohere":
        return triggerCohereDownload(model);
    }
  }

  async function testRemoteConnection() {
    ensureRemoteConfig();
    if (remoteTesting) return;
    remoteTesting = true;
    remoteTestStatus = null;
    try {
      const res = await invoke<RemoteSttTestResult>("test_remote_stt", {
        endpoint: cfg.engine.remote_openai.endpoint || "http://localhost:8000/v1",
        apiKey: cfg.engine.remote_openai.api_key || null,
        model: cfg.engine.remote_openai.model || "whisper-1",
        timeoutSecs: cfg.engine.remote_openai.timeout_secs || 30,
        tlsFingerprint: cfg.engine.remote_openai.tls_fingerprint || null,
        protocol: cfg.engine.remote_openai.protocol ?? "http",
      });
      remoteTestStatus = { success: res.success, message: res.message };
      if (res.success) {
        const args = {
          endpoint: cfg.engine.remote_openai.endpoint,
          apiKey: cfg.engine.remote_openai.api_key || null,
          tlsFingerprint: cfg.engine.remote_openai.tls_fingerprint || null,
        };
        const [cleanup, speech, llm] = await Promise.all([
          invoke<ServerCleanupStatus>("check_server_cleanup", args).catch(() => null),
          invoke<{ available: boolean; message: string }>("check_server_tts", args).catch(() => null),
          invoke<{ available: boolean; message: string }>("check_server_llm", args).catch(() => null),
        ]);
        serverLlm = llm;
        if (cleanup) serverCleanup = cfg.engine.remote_openai.cleanup_on_server || !cleanup.available ? cleanup : null;
        serverSpeech = speech;
        remoteTestStatus = {
          success: true,
          message: connectionSummary({
            recognition: { ok: true, message: res.message, models: res.models ?? [] },
            cleanup: cleanup ?? { available: false, message: "" },
            speech: speech ?? { available: false, message: "" },
            llm: llm ?? { available: false, message: "" },
          }).text,
        };
      }
      if (res.models && res.models.length > 0) {
        remoteDiscoveredModels = res.models;
        if (!cfg.engine.remote_openai.model) {
          cfg.engine.remote_openai.model = res.models[0];
          markDirty();
        }
      }
    } catch (e: any) {
      remoteTestStatus = { success: false, message: e.toString() };
    } finally {
      remoteTesting = false;
    }
  }

  async function checkMoonshineDownloaded() {
    moonshineChecking = true;
    const newMap: Record<string, boolean> = {};
    for (const m of moonshineModelSizeOptions) {
      try {
        newMap[m.value] = await invoke<boolean>("check_moonshine_downloaded", {
          modelSize: m.value,
        });
      } catch (e) {
        console.error("Failed to check Moonshine download status for " + m.value, e);
        newMap[m.value] = false;
      }
    }
    moonshineDownloadedMap = newMap;
    moonshineChecking = false;
  }

  async function triggerMoonshineDownload(model: string) {
    if (moonshineDownloading) return;
    moonshineDownloading = true;
    downloadError = null;
    try {
      await invoke("download_moonshine_model", { modelSize: model });
      moonshineDownloadedMap[model] = true;
    } catch (e) {
      downloadError = `Failed to download Moonshine model: ${e}`;
    } finally {
      moonshineDownloading = false;
    }
  }

  async function onMoonshineModelChanged() {
    markDirty();
    const selected = cfg.engine.moonshine.model_size;
    if (moonshineAvailable && !moonshineDownloadedMap[selected]) {
      await triggerMoonshineDownload(selected);
    }
  }

  async function checkAllModelsDownloaded() {
    checking = true;
    const newMap: Record<string, boolean> = {};
    for (const m of MODEL_SIZES) {
      try {
        newMap[m] = await invoke<boolean>("check_model_downloaded", {
          modelSize: m,
          modelDir: cfg.engine.whisper_cpp.model_dir,
        });
      } catch (e) {
        console.error("Failed to check download status for model " + m, e);
        newMap[m] = false;
      }
    }
    downloadedMap = newMap;
    checking = false;
  }

  async function triggerDownload(model: string) {
    if (downloading) return;
    downloading = true;
    downloadError = null;
    try {
      await invoke("download_model", {
        modelSize: model,
        modelDir: cfg.engine.whisper_cpp.model_dir,
      });
      downloadedMap[model] = true;
    } catch (e) {
      downloadError = `Failed to download model: ${e}`;
    } finally {
      downloading = false;
    }
  }

  async function onModelChanged() {
    markDirty();
    const selected = cfg.engine.whisper_cpp.model_size;
    if (!downloadedMap[selected]) {
      await triggerDownload(selected);
    }
  }

  async function validateModelDir() {
    const path = cfg.engine.whisper_cpp.model_dir;
    if (!path) {
      modelDirError = null;
      return;
    }
    const exists = await invoke<boolean>("check_directory_exists", { path });
    modelDirError = exists
      ? null
      : "This folder does not exist. Please create it first or leave blank for the default location.";
    if (!modelDirError) {
      await checkAllModelsDownloaded();
    }
  }

  function onModelDirChange() {
    markDirty();
  }

  function onModelDirKeydown(e: KeyboardEvent) {
    if (e.key === "Enter") {
      (e.currentTarget as HTMLInputElement).blur();
    }
  }

  onMount(() => {
    let unlisten: (() => void) | undefined;
    let gone = false;
    const accept = (status: unknown) => {
      if (status && typeof status === "object" && typeof (status as RemoteStatus).state === "string") {
        remoteStatus = status as RemoteStatus;
      }
    };
    if (cfg.engine.backend === "remote-openai" && cfg.engine.remote_openai?.cleanup_on_server) {
      checkServerCleanup();
    }
    invoke<RemoteStatus>("get_remote_status")
      .then(accept)
      .catch((e) => console.error("Failed to read the remote server status", e));
    listen<RemoteStatus>("remote-status", (e) => accept(e.payload))
      .then((stop) => {
        if (gone) stop();
        else unlisten = stop;
      })
      .catch((e) => console.error("Failed to listen for remote server status", e));
    return () => {
      gone = true;
      unlisten?.();
    };
  });

  onMount(async () => {
    checkAllModelsDownloaded();
    try {
      moonshineAvailable = await invoke<boolean>("moonshine_available");
    } catch (e) {
      console.error("Failed to query Moonshine availability", e);
    }
    checkMoonshineDownloaded();
    try {
      parakeetAvailable = await invoke<boolean>("parakeet_available");
    } catch (e) {
      console.error("Failed to query Parakeet availability", e);
    }
    checkParakeetDownloaded();
    try {
      cohereAvailable = await invoke<boolean>("cohere_available");
    } catch (e) {
      console.error("Failed to query Cohere Transcribe availability", e);
    }
    checkCohereDownloaded();
    try {
      const support = await invoke<{
        whisper_gpu: string | null;
        moonshine_gpu: string | null;
        parakeet_gpu: string | null;
        s1_mini_gpu: string | null;
        cohere_gpu?: string | null;
      }>("accelerator_support");
      whisperGpu = support.whisper_gpu ?? null;
      moonshineGpu = support.moonshine_gpu ?? null;
      parakeetGpu = support.parakeet_gpu ?? null;
      cohereGpu = support.cohere_gpu ?? null;
    } catch (e) {
      console.error("Failed to query GPU support", e);
    }
    const device = cfg.engine.whisper_cpp.device;
    if (device !== "auto" && device !== "cpu" && device !== whisperGpu) {
      cfg.engine.whisper_cpp.device = "auto";
      markDirty();
    }
  });
</script>

{#snippet tile(opt: BackendOption)}
    {@const active = !onService && cfg.engine.backend === opt.value}
    <button
      type="button"
      role="radio"
      aria-checked={active}
      class="backend-tile"
      class:active
      data-testid="backend-tile-{opt.value}"
      onclick={() => selectBackend(opt.value)}
    >
      <div class="backend-tile-top">
        <span class="backend-icon"><VxIcon name={opt.icon} size={16} /></span>
        <span class="backend-badge">{opt.badge}</span>
      </div>
      <span class="backend-name">{opt.label}</span>
      <span class="backend-desc">{opt.desc}</span>
    </button>
{/snippet}

<section>
  <div class="vx-page-head">
    <div>
      <span class="vx-eyebrow">// speech · inference engine</span>
      <h2 class="vx-page-title">Where dictation runs</h2>
      <p class="vx-page-sub">
        Turn your speech into text on this computer or on a server, manage models, and test hardware speed.
      </p>
    </div>
  </div>

  {#if cfg.engine.backend === "whisper-cpp" && !checking && !downloadedMap[cfg.engine.whisper_cpp.model_size]}
    <div class="vx-banner warn" role="alert">
      <VxIcon name="alert" size={18} />
      <div class="banner-copy">
        <strong>Voice Model Not Downloaded</strong>
        <p>
          The configuration specifies a voice model (<strong>{cfg.engine.whisper_cpp.model_size}</strong>) that is not
          currently downloaded. Select a model size and download it below, or choose another model.
        </p>
      </div>
    </div>
  {/if}

  {#if downloadError}
    <div class="vx-banner bad" role="alert">
      <VxIcon name="alert" size={16} />
      <div class="banner-copy">
        <strong>Download failed</strong>
        <p>{downloadError}</p>
      </div>
    </div>
  {/if}

  <div class="field-group">
    <div class="backend-grid" role="radiogroup" aria-label="Where dictation runs">
      <h3 class="backend-group">On this computer (recommended)</h3>
      {#each backendOptions.filter((o) => o.value !== "remote-openai") as opt (opt.value)}
        {@render tile(opt)}
      {/each}
      <h3 class="backend-group">On a server</h3>
      {#if serviceOffered}
        <button
          type="button"
          role="radio"
          aria-checked={onService}
          class="backend-tile"
          class:active={onService}
          disabled={serviceSwitching}
          data-testid="backend-tile-service"
          onclick={useService}
        >
          <div class="backend-tile-top">
            <span class="backend-icon"><VxIcon name="lock" size={16} /></span>
            <span class="backend-badge">Account</span>
          </div>
          <span class="backend-name">Vox Services</span>
          <span class="backend-desc">Dictation on the VoxCtrl service with your account.</span>
        </button>
      {/if}
      {#each backendOptions.filter((o) => o.value === "remote-openai") as opt (opt.value)}
        {@render tile(opt)}
      {/each}
    </div>
  </div>

  {#if hosted}
    {#if serviceError}
      <div class="vx-banner bad" role="alert">
        <VxIcon name="alert" size={15} />
        <span>{serviceError}</span>
      </div>
    {:else if !serviceOffered}
      <p class="hint" data-testid="agent-only-hint">
        You're signed in, and your account runs your agent. It doesn't include dictation, so that runs with the
        engine you pick here.
      </p>
    {:else if !onService}
      <p class="hint" data-testid="own-engine-hint">
        You're signed in to Vox Services, but dictation uses the engine you picked here. The agent and your account
        voice still use the service. Pick Vox Services to dictate on the service again.
      </p>
    {/if}
  {/if}

  {#if onService}
    <div class="field-group" data-testid="service-engine">
      <h3>Vox Services</h3>
      <p class="hint">
        Dictation runs on the VoxCtrl service with your account, so there is nothing to set up here. To use your
        own VoxCtrl server instead (for example one running in Docker), pick <strong>My own server</strong>
        and paste its pairing code. The agent and your account voice keep using the service.
      </p>
    </div>
  {:else if cfg.engine.backend === "whisper-cpp"}
    <div class="field-group">
      <div class="field-label-row">
        <h3>Whisper.cpp Settings</h3>
        <DeviceChip
          state={checking ? "checking" : downloading ? "downloading" : downloadedMap[cfg.engine.whisper_cpp.model_size] ? "ready" : "missing"}
          backend={whisperGpu}
          on={cfg.engine.whisper_cpp.device !== "cpu"}
        />
      </div>

      <label class="field">
        <span>Model size</span>
        <CustomSelect bind:value={cfg.engine.whisper_cpp.model_size} options={whisperModelSizeOptions} onchange={onModelChanged} />
      </label>

      <div class="vx-model-bar">
        {#if checking}
          <span class="model-state muted"><span class="vx-spinner" aria-hidden="true"></span> Checking local model files…</span>
        {:else if downloading}
          <span class="model-state accent"><span class="vx-spinner" aria-hidden="true"></span> Downloading {cfg.engine.whisper_cpp.model_size} (GGUF format)…</span>
        {:else if downloadedMap[cfg.engine.whisper_cpp.model_size]}
          <span class="model-state good"><VxIcon name="check" size={15} /> Model downloaded and ready</span>
        {:else}
          <span class="model-state bad"><VxIcon name="alert" size={15} /> Model file missing</span>
            <button
              type="button"
              class="vx-btn vx-primary vx-sm"
              onclick={() => triggerDownload(cfg.engine.whisper_cpp.model_size)}
            >
              <VxIcon name="download" size={14} /> Download Model
            </button>
        {/if}
      </div>

      <GpuToggle
        backend={whisperGpu}
        on={cfg.engine.whisper_cpp.device !== "cpu"}
        onchange={(v) => {
          cfg.engine.whisper_cpp.device = v ? "auto" : "cpu";
          markDirty();
        }}
        hint="Off runs Whisper.cpp on the CPU. Takes effect the next time the model loads."
      />

      <div class="field">
        <span>Model directory (leave blank for default)</span>
        <input
          type="text"
          bind:value={cfg.engine.whisper_cpp.model_dir}
          onchange={onModelDirChange}
          onblur={validateModelDir}
          onkeydown={onModelDirKeydown}
          class:field-input-error={!!modelDirError}
        />
      </div>
      {#if modelDirError}
        <p class="field-error-msg">{modelDirError}</p>
      {/if}

      <div class="vx-grid-2">
        <label class="field">
          <span>Threads (0 = auto)</span>
          <input
            type="number"
            min="0"
            max="64"
            bind:value={cfg.engine.whisper_cpp.threads}
            onchange={markDirty}
          />
        </label>
        <label class="field">
          <span>Language</span>
          <input
            type="text"
            bind:value={cfg.engine.whisper_cpp.language}
            placeholder="auto"
            onchange={markDirty}
          />
        </label>
      </div>
      <p class="hint">
        Language code (e.g. <code>en</code>, <code>da</code>, <code>fr</code>) to force transcription in that
        language, or <code>auto</code> to let whisper.cpp detect it. Forcing a language helps short phrases
        that auto-detect sometimes misidentifies.
      </p>
      <p class="hint">
        Default model directory: <DataDir sub="models" />
      </p>
    </div>
  {:else if cfg.engine.backend === "moonshine"}
    <div class="field-group">
      <div class="field-label-row">
        <h3>Moonshine Settings</h3>
        <DeviceChip
          state={!moonshineAvailable ? "checking" : moonshineChecking ? "checking" : moonshineDownloading ? "downloading" : moonshineDownloadedMap[cfg.engine.moonshine.model_size] ? "ready" : "missing"}
          backend={moonshineGpu}
          on={cfg.engine.moonshine.device !== "cpu"}
        />
      </div>

      {#if !moonshineAvailable}
        <div class="vx-banner warn">
          <VxIcon name="alert" size={18} />
          <div class="banner-copy">
            <strong>Moonshine backend not included in this build</strong>
            <p>
              This build was compiled without Moonshine, so selecting it will fall back to Whisper.cpp (using the
              Whisper model configured above). Rebuild with <code>--features moonshine</code> to enable it.
            </p>
          </div>
        </div>
      {/if}

      {#if moonshineAvailable && !moonshineGpu}
        <div class="vx-banner cyan">
          <VxIcon name="cpu" size={18} />
          <div class="banner-copy">
            <strong>Moonshine runs on the CPU in this build</strong>
            <p>
              ONNX Runtime, which Moonshine uses, has no Vulkan backend, and this build has no other GPU provider
              compiled in. Moonshine holds its weights in RAM as fp32 — roughly <code>530&nbsp;MB</code> for
              <code>base</code>, <code>240&nbsp;MB</code> for <code>tiny</code> — where Whisper.cpp{whisperGpu
                ? ` puts a quantized model in VRAM via ${gpuLabel(whisperGpu)}`
                : " uses a smaller quantized model"}. Pick Whisper.cpp if memory matters more than Moonshine's latency.
            </p>
          </div>
        </div>
      {/if}

      <label class="field">
        <span>Model size</span>
        <CustomSelect bind:value={cfg.engine.moonshine.model_size} options={moonshineModelSizeOptions} onchange={onMoonshineModelChanged} />
      </label>

      {#if moonshineAvailable}
        <div class="vx-model-bar">
          {#if moonshineChecking}
            <span class="model-state muted"><span class="vx-spinner" aria-hidden="true"></span> Checking local model files…</span>
          {:else if moonshineDownloading}
            <span class="model-state accent"><span class="vx-spinner" aria-hidden="true"></span> Downloading Moonshine {cfg.engine.moonshine.model_size} (ONNX)…</span>
          {:else if moonshineDownloadedMap[cfg.engine.moonshine.model_size]}
            <span class="model-state good"><VxIcon name="check" size={15} /> Model downloaded</span>
          {:else}
            <span class="model-state bad"><VxIcon name="alert" size={15} /> Model not downloaded</span>
            <button
              type="button"
              class="vx-btn vx-primary vx-sm"
              onclick={() => triggerMoonshineDownload(cfg.engine.moonshine.model_size)}
            >
              <VxIcon name="download" size={14} /> Download {cfg.engine.moonshine.model_size}
            </button>
          {/if}
        </div>
      {/if}

      <GpuToggle
        backend={moonshineGpu}
        on={cfg.engine.moonshine.device !== "cpu"}
        onchange={(v) => {
          cfg.engine.moonshine.device = v ? "auto" : "cpu";
          markDirty();
        }}
        hint="Off by default: Moonshine runs part of its work on the CPU even with the GPU provider, so the GPU is often slower. Use Speed test below to check your machine. Takes effect the next time the model loads."
      />

      <label class="field">
        <span>Language</span>
        <input
          type="text"
          bind:value={cfg.engine.moonshine.language}
          onchange={markDirty}
        />
      </label>
    </div>
  {:else if cfg.engine.backend === "parakeet"}
    <div class="field-group">
      <div class="field-label-row">
        <h3>Parakeet Settings</h3>
        <DeviceChip
          state={!parakeetAvailable ? "checking" : parakeetChecking ? "checking" : parakeetDownloading ? "downloading" : parakeetDownloadedMap[cfg.engine.parakeet.model_size] ? "ready" : "missing"}
          backend={parakeetGpu}
          on={cfg.engine.parakeet.device === "auto"}
        />
      </div>

      {#if !parakeetAvailable}
        <div class="vx-banner warn">
          <VxIcon name="alert" size={18} />
          <div class="banner-copy">
            <strong>Parakeet backend not included in this build</strong>
            <p>
              This build was compiled without Parakeet, so selecting it will fall back to Whisper.cpp. Rebuild with
              <code>--features parakeet</code> to enable it.
            </p>
          </div>
        </div>
      {/if}

      <label class="field">
        <span>Model size</span>
        <CustomSelect bind:value={cfg.engine.parakeet.model_size} options={parakeetModelSizeOptions} onchange={onParakeetModelChanged} />
      </label>

      {#if parakeetAvailable}
        <div class="vx-model-bar">
          {#if parakeetChecking}
            <span class="model-state muted"><span class="vx-spinner" aria-hidden="true"></span> Checking local model files…</span>
          {:else if parakeetDownloading}
            <span class="model-state accent"><span class="vx-spinner" aria-hidden="true"></span> Downloading Parakeet {cfg.engine.parakeet.model_size} (ONNX)…</span>
          {:else if parakeetDownloadedMap[cfg.engine.parakeet.model_size]}
            <span class="model-state good"><VxIcon name="check" size={15} /> Model downloaded and ready</span>
          {:else}
            <span class="model-state bad"><VxIcon name="alert" size={15} /> Model not downloaded</span>
            <button
              type="button"
              class="vx-btn vx-primary vx-sm"
              onclick={() => triggerParakeetDownload(cfg.engine.parakeet.model_size)}
            >
              <VxIcon name="download" size={14} /> Download {cfg.engine.parakeet.model_size}
            </button>
          {/if}
        </div>
      {/if}

      <GpuToggle
        backend={parakeetGpu}
        on={cfg.engine.parakeet.device === "auto"}
        onchange={(v) => {
          cfg.engine.parakeet.device = v ? "auto" : "cpu";
          markDirty();
        }}
        hint="Off by default: the INT8 models run mostly on the CPU even with the GPU provider, so it is measurably slower on the standard model and only marginally faster on Redux. Takes effect the next time the model loads."
      />

      {#if PARAKEET_ENGLISH_ONLY.has(cfg.engine.parakeet.model_size)}
        <p class="hint">
          Phonon-2 transcribes English only, so the language setting does not apply to it.
          Fermion Research's retrain of Parakeet TDT 0.6B v3 with ~2-bit encoder weights:
          the most accurate English option here (5.2% average WER on the Open ASR Leaderboard).
        </p>
      {:else}
        <label class="field">
          <span>Language</span>
          <input
            type="text"
            bind:value={cfg.engine.parakeet.language}
            placeholder="auto"
            onchange={markDirty}
          />
        </label>
        <p class="hint">
          NVIDIA FastConformer TDT 0.6B with 128-mel ONNX preprocessor and INT8 quantization (~665 MB total).
        </p>
      {/if}
    </div>
  {:else if cfg.engine.backend === "cohere"}
    {@const _c = ensureCohereConfig()}
    <div class="field-group">
      <div class="field-label-row">
        <h3>Cohere Transcribe Settings</h3>
        <DeviceChip
          state={cohereChecking ? "checking" : cohereDownloading ? "downloading" : cohereDownloadedMap[cfg.engine.cohere!.model_size] ? "ready" : "missing"}
          backend={cohereGpu}
          on={cfg.engine.cohere!.device === "auto"}
        />
      </div>

      {#if !cohereAvailable}
        <div class="vx-banner warn">
          <VxIcon name="alert" size={18} />
          <div class="banner-copy">
            <strong>Cohere Transcribe is not installed with this copy of VoxCtrl</strong>
            <p>
              It runs in a helper program, <code>voxctrl-cohere-sidecar</code>, which was not found next to VoxCtrl, so
              selecting it will fall back to Whisper.cpp. Build it with
              <code>cargo build --release -p voxctrl-cohere-sidecar</code>.
            </p>
          </div>
        </div>
      {/if}

      <label class="field">
        <span>Model</span>
        <CustomSelect bind:value={cfg.engine.cohere!.model_size} options={cohereModelSizeOptions} onchange={onCohereModelChanged} />
      </label>

      <div class="vx-model-bar">
        {#if cohereChecking}
          <span class="model-state muted"><span class="vx-spinner" aria-hidden="true"></span> Checking local model files…</span>
        {:else if cohereDownloading}
          <span class="model-state accent"><span class="vx-spinner" aria-hidden="true"></span> Downloading Cohere Transcribe {cfg.engine.cohere!.model_size} (GGUF)…</span>
        {:else if cohereDownloadedMap[cfg.engine.cohere!.model_size]}
          <span class="model-state good"><VxIcon name="check" size={15} /> Model downloaded and ready</span>
        {:else}
          <span class="model-state bad"><VxIcon name="alert" size={15} /> Model not downloaded</span>
          <button
            type="button"
            class="vx-btn vx-primary vx-sm"
            onclick={() => triggerCohereDownload(cfg.engine.cohere!.model_size)}
          >
            <VxIcon name="download" size={14} /> Download {cfg.engine.cohere!.model_size}
          </button>
        {/if}
      </div>

      <GpuToggle
        backend={cohereGpu}
        on={cfg.engine.cohere!.device === "auto"}
        onchange={(v) => {
          cfg.engine.cohere!.device = v ? "auto" : "cpu";
          markDirty();
        }}
        hint="On by default: the whole model runs on the GPU through ggml, so it is faster there. Nano is also quick on a modern CPU. Takes effect the next time the model loads."
      />

      <label class="field">
        <span>Transcript style</span>
        <CustomSelect bind:value={cfg.engine.cohere!.style} options={cohereStyleOptions} onchange={markDirty} />
      </label>

      <label class="field">
        <span>Language</span>
        <CustomSelect bind:value={cfg.engine.cohere!.language} options={cohereLanguageOptions} onchange={markDirty} />
      </label>
      <p class="hint">
        Cohere's open ASR models (Apache 2.0), run on-device through transcribe.cpp. Nano is the everyday pick;
        the 2B model is the most accurate open model on the Open ASR Leaderboard but wants a GPU or a fast CPU.
        Set the language if you know it: detection is less reliable on clips shorter than about four seconds.
      </p>
    </div>
  {:else if cfg.engine.backend === "remote-openai"}
    {@const _ = ensureRemoteConfig()}
    <div class="field-group">
      <h3>My own server</h3>
      <label class="field">
        <span>Pairing code or address</span>
        <div class="pairing-row">
          <input
            type="text"
            bind:value={serverText}
            placeholder="vxpair_… or 192.168.1.50"
            autocomplete="off"
            spellcheck="false"
            onchange={enterServer}
            onkeydown={(e) => e.key === "Enter" && connect()}
            data-testid="remote-endpoint"
          />
          <button
            type="button"
            class="vx-btn vx-primary vx-sm"
            onclick={connect}
            disabled={remoteTesting}
            data-testid="remote-connect"
          >
            {#if remoteTesting}
              <span class="vx-spinner" aria-hidden="true"></span> Connecting…
            {:else}
              Connect
            {/if}
          </button>
        </div>
      </label>
      <p class="hint">
        For a VoxCtrl server, paste the code it prints (<code>voxctrl-server --pairing-code</code>): it fills in
        the address, key and encryption. Or type the machine's name or IP address. For another
        OpenAI-compatible service, enter its full address, such as <code>https://api.openai.com/v1</code>.
      </p>

      {#if remoteTestStatus}
        <span
          data-testid="remote-test-status"
          class="vx-pill"
          class:good={remoteTestStatus.success}
          class:bad={!remoteTestStatus.success}
        >
          <VxIcon name={remoteTestStatus.success ? "check" : "alert"} size={13} />
          {remoteTestStatus.message}
        </span>
      {/if}

      {#if pairingNote}
        <div
          class="vx-banner"
          class:good={pairingNote.ok}
          class:bad={!pairingNote.ok}
          data-testid="pairing-note"
        >
          <VxIcon name={pairingNote.ok ? "check" : "alert"} size={15} />
          <span>{pairingNote.text}</span>
        </div>
      {/if}

      {#if pairedFingerprint}
        <div class="vx-banner good" data-testid="pairing-status">
          <VxIcon name="lock" size={15} />
          <span class="banner-inline">
            Encrypted. Only the server with certificate
            <code title={pairedFingerprint}>{shortFingerprint(pairedFingerprint)}</code> is accepted.
          </span>
          <button type="button" class="vx-btn vx-sm" onclick={removePairing} data-testid="pairing-remove">
            Remove pairing
          </button>
        </div>
      {/if}

      <details class="advanced" bind:open={advancedOpen} data-testid="remote-advanced">
        <summary>Advanced: API key, model, protocol, language, timeout</summary>
        <label class="field">
          <span>Protocol</span>
          <CustomSelect
            bind:value={
              () => cfg.engine.remote_openai.protocol ?? "http",
              (choice) => (cfg.engine.remote_openai.protocol = choice)
            }
            options={[
              { value: "http", label: "Upload (HTTP)" },
              {
                value: "realtime",
                label: pairedFingerprint ? "Realtime (WebSocket): not on a VoxCtrl server" : "Realtime (WebSocket)",
                disabled: !!pairedFingerprint,
              },
            ]}
            onchange={markDirty}
          />
        </label>
        <p class="hint" data-testid="remote-protocol-hint">
          {#if (cfg.engine.remote_openai.protocol ?? "http") === "realtime"}
            Streams your voice to <code>/v1/realtime</code> and gets the words back as you speak, from
            llama.cpp's <code>llama-server</code> with a streaming speech model (Voxtral Realtime, LFM3-Audio).
            Live text comes from the server; early command detection is off. A model that can't stream gets
            the recording over HTTP instead.
          {:else}
            Uploads each dictation to <code>/v1/audio/transcriptions</code>. Works with any OpenAI-compatible
            service, VoxCtrl's server included.
          {/if}
        </p>

        <label class="field">
          <span>API Key (optional)</span>
          <input
            type="password"
            bind:value={cfg.engine.remote_openai.api_key}
            placeholder="Bearer token or leave blank"
            onchange={markDirty}
          />
        </label>
        <p class="hint">
          Leave blank if your local network server does not require authentication.
        </p>

        <label class="field">
          <span>Model</span>
          <RemoteModelPicker
            bind:value={cfg.engine.remote_openai.model}
            discovered={remoteDiscoveredModels}
            onchange={markDirty}
          />
        </label>
        <p class="hint" data-testid="remote-model-hint">
          Pick the engine your service runs and the detail level you want: lighter levels answer faster,
          larger ones are more accurate. Testing the connection adds the models your server lists at the
          top. A VoxCtrl server runs the model set up on the server whatever is picked here.
        </p>

        <div class="vx-grid-2">
          <label class="field">
            <span>Language (optional)</span>
            <input
              type="text"
              bind:value={cfg.engine.remote_openai.language}
              placeholder="auto"
              onchange={markDirty}
            />
          </label>
          <label class="field">
            <span>Timeout (seconds)</span>
            <input
              type="number"
              min="5"
              max="300"
              bind:value={cfg.engine.remote_openai.timeout_secs}
              onchange={markDirty}
            />
          </label>
        </div>
        <p class="hint">
          Language code (e.g. <code>en</code>, <code>es</code>, <code>fr</code>) or leave blank/auto for automatic detection.
        </p>
      </details>

      <label class="field">
        <span>Fallback engine</span>
        <CustomSelect
          bind:value={
            () => cfg.engine.remote_openai.fallback ?? "none",
            (choice) => (cfg.engine.remote_openai.fallback = choice)
          }
          options={remoteFallbackOptions}
          onchange={markDirty}
        />
      </label>
      <p class="hint">
        What transcribes your dictation when the server can't be reached. The fallback is loaded only
        while the server is unreachable, so it uses no memory the rest of the time. It runs the model
        chosen in that engine's own settings: to change it, pick that
        engine, pick the model, then switch back.
      </p>

      {#if remoteFallbackMissing}
        <div class="vx-banner bad" data-testid="remote-fallback-missing">
          <VxIcon name="alert" size={15} />
          <span class="banner-inline">
            The fallback model ({remoteFallbackModel}) is not downloaded, so the fallback can't run yet.
          </span>
          <button
            type="button"
            class="vx-btn vx-primary vx-sm"
            onclick={downloadRemoteFallback}
            disabled={remoteFallbackDownloading}
          >
            {#if remoteFallbackDownloading}
              <span class="vx-spinner" aria-hidden="true"></span> Downloading…
            {:else}
              <VxIcon name="download" size={14} /> Download
            {/if}
          </button>
        </div>
      {/if}

      <label class="field">
        <div class="field-title-col">
          <span>Run dictation cleanup on the server</span>
          <p class="hint">
            Sends each transcript to the server for S1-mini cleanup, so this computer loads no cleanup
            model. Needs a VoxCtrl server with cleanup enabled. Whether a dictation is cleaned, and in
            which style, is still set under <strong>Post-Processing</strong> and per hotkey. If the server
            can't clean a dictation, it is typed as it was said.
          </p>
        </div>
        <input
          type="checkbox"
          checked={cfg.engine.remote_openai.cleanup_on_server ?? false}
          onchange={onServerCleanupToggle}
          data-testid="cleanup-on-server"
        />
      </label>

      {#if serverCleanupChecking}
        <div class="vx-banner cyan" data-testid="server-cleanup-status">
          <span class="vx-spinner" aria-hidden="true"></span>
          <span>Checking the server…</span>
        </div>
      {:else if serverCleanup}
        <div
          class="vx-banner"
          class:good={serverCleanup.available}
          class:bad={!serverCleanup.available}
          data-testid="server-cleanup-status"
        >
          <VxIcon name={serverCleanup.available ? "check" : "alert"} size={15} />
          <span class="banner-inline">{serverCleanup.message}</span>
          {#if !serverCleanup.available}
            <button type="button" class="vx-btn vx-sm" onclick={checkServerCleanup}>Check again</button>
          {/if}
        </div>
      {/if}

      <label class="field">
        <div class="field-title-col">
          <span>Use the server for text-to-speech</span>
          <p class="hint">
            {#if serverSpeech && !serverSpeech.available}
              {serverSpeech.message}
            {:else}
              The server speaks and this computer plays the audio. This sets the TTS engine to
              <strong>VoxCtrl server</strong>; choose its engine and voice, including your own voices, under
              <strong>Text-to-Speech</strong>. Turning it off goes back to the TTS engine you used before.
            {/if}
          </p>
        </div>
        <input
          type="checkbox"
          checked={speechViaServer}
          onchange={onServerSpeechToggle}
          data-testid="speech-on-server"
        />
      </label>

      <label class="field">
        <div class="field-title-col">
          <span>Use the server for AI processing</span>
          <p class="hint">
            {#if serverLlm && !serverLlm.available}
              {serverLlm.message}
            {:else}
              Hotkeys with AI processing switched on send their text to the server's language model instead of
              the service set under <strong>OpenAI API</strong>. Your prompts are still used; the model is the
              server's.
            {/if}
          </p>
        </div>
        <input type="checkbox" checked={llmViaServer} onchange={onServerLlmToggle} data-testid="llm-on-server" />
      </label>

      {#if remoteSummary}
        <div
          class="vx-banner"
          class:good={remoteSummary.tone === "ok"}
          class:warn={remoteSummary.tone === "warn"}
          data-testid="remote-status"
        >
          <VxIcon name={remoteSummary.tone === "ok" ? "check" : "alert"} size={15} />
          <span>{remoteSummary.text}</span>
        </div>
      {/if}
    </div>
  {/if}

  <BenchmarkPanel
    onApply={(rec) => {
      if (rec.whisper) cfg.engine.whisper_cpp.device = rec.whisper === "gpu" ? "auto" : "cpu";
      if (rec.moonshine) cfg.engine.moonshine.device = rec.moonshine === "gpu" ? "auto" : "cpu";
      if (rec.parakeet) cfg.engine.parakeet.device = rec.parakeet === "gpu" ? "auto" : "cpu";
      if (rec.cohere && cfg.engine.cohere) cfg.engine.cohere.device = rec.cohere === "gpu" ? "auto" : "cpu";
      if (rec.s1_mini) cfg.engine.s1_mini.gpu = rec.s1_mini === "gpu";
      markDirty();
    }}
  />

  <div class="field-group">
    <div class="cleanup-row">
      <div class="cleanup-copy">
        <h3>Downloaded Models</h3>
        <p class="hint">
          Speech, cleanup and voice models you downloaded but no longer use still take up disk space, for
          example after moving transcription to a server. Custom voices and anything in use are kept.
        </p>
      </div>
      <button
        type="button"
        class="vx-btn"
        onclick={() => (cleanupOpen = true)}
        data-testid="open-model-cleanup"
      >
        <VxIcon name="trash" size={14} /> Clean up models…
      </button>
    </div>
  </div>
</section>

{#if cleanupOpen}
  <ModelCleanupDialog bind:cfg fallbackChoices={remoteFallbackOptions} onClose={() => (cleanupOpen = false)} />
{/if}

<style>
  .backend-grid {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 10px;
  }

  .backend-group {
    grid-column: 1 / -1;
    margin: 4px 0 0;
  }

  .advanced {
    margin: 10px 0;
  }

  .advanced summary {
    cursor: pointer;
    font-size: 13px;
    font-weight: 500;
    color: var(--vx-txt-1);
  }

  .backend-tile {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 5px;
    padding: 12px 14px;
    background: var(--vx-bg-0);
    border: 1px solid var(--vx-line);
    border-radius: var(--vx-r-md);
    text-align: left;
    cursor: pointer;
    color: var(--vx-txt-0);
    transition: border-color 0.14s ease, background 0.14s ease, box-shadow 0.14s ease;
  }

  .backend-tile:hover {
    border-color: var(--vx-line-2);
    background: var(--vx-bg-2);
  }

  .backend-tile.active {
    border-color: var(--vx-cyan-border);
    background: var(--vx-sel-bg);
    box-shadow: var(--vx-sel-shadow);
  }

  .backend-tile-top {
    display: flex;
    align-items: center;
    justify-content: space-between;
    width: 100%;
    gap: 8px;
  }

  .backend-icon {
    color: var(--vx-txt-2);
    display: inline-flex;
    align-items: center;
  }

  .backend-tile.active .backend-icon {
    color: var(--vx-cyan-0);
  }

  .backend-badge {
    font-family: var(--vx-mono);
    font-size: 10px;
    letter-spacing: 0.04em;
    color: var(--vx-txt-2);
    background: var(--vx-bg-2);
    border: 1px solid var(--vx-line);
    border-radius: var(--vx-r-pill);
    padding: 1px 7px;
  }

  .backend-tile.active .backend-badge {
    color: var(--vx-cyan-1);
    border-color: var(--vx-cyan-border);
    background: var(--vx-cyan-bg);
  }

  .backend-name {
    font-size: 13.5px;
    font-weight: 600;
    color: var(--vx-txt-0);
  }

  .backend-desc {
    font-size: 11.5px;
    line-height: 1.4;
    color: var(--vx-txt-2);
  }

  .model-state {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    font-size: 12.5px;
    font-weight: 500;
  }

  .model-state.good { color: var(--vx-good); }
  .model-state.bad { color: var(--vx-bad); }
  .model-state.accent { color: var(--vx-cyan-1); }
  .model-state.muted { color: var(--vx-txt-2); }

  .banner-copy {
    display: flex;
    flex-direction: column;
    gap: 3px;
    flex: 1;
    min-width: 0;
  }

  .banner-copy strong {
    font-size: 13px;
    font-weight: 600;
  }

  .banner-copy p {
    margin: 0;
    font-size: 12px;
    line-height: 1.5;
    color: var(--vx-txt-1);
  }

  .banner-inline {
    flex: 1;
    min-width: 0;
  }

  .field-input-error {
    border-color: var(--vx-bad) !important;
  }

  .field-error-msg {
    margin: -4px 0 8px;
    font-size: 12px;
    color: var(--vx-bad);
  }

  .pairing-row {
    display: flex;
    gap: 8px;
    align-items: center;
    width: 100%;
    max-width: 340px;
  }

  .pairing-row input {
    flex: 1;
    min-width: 0;
  }

  .field-title-col {
    display: flex;
    flex-direction: column;
    flex: 1;
    margin-right: 16px;
  }

  .field-title-col span {
    font-size: 13px;
    font-weight: 500;
    color: var(--vx-txt-0);
  }

  .field-title-col .hint {
    margin: 3px 0 0;
  }

  .cleanup-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 16px;
    flex-wrap: wrap;
  }

  .cleanup-copy {
    flex: 1;
    min-width: 240px;
  }

  .cleanup-copy h3 {
    margin-bottom: 4px;
  }

  .cleanup-copy .hint {
    margin: 0;
  }
</style>
