<script lang="ts">
  import type { AppConfig } from "../../stores/config";
  import { config, configDirty, saveConfig } from "../../stores/config";
  import { invoke } from "@tauri-apps/api/core";
  import { listen } from "@tauri-apps/api/event";
  import { onMount, onDestroy } from "svelte";
  import CustomSelect from "./CustomSelect.svelte";
  import GpuToggle from "./GpuToggle.svelte";
  import DeviceChip from "./DeviceChip.svelte";
  import KeyValueListEditor from "./KeyValueListEditor.svelte";
  import StopKeyRecorder from "./StopKeyRecorder.svelte";
  import VxIcon from "../ui/VxIcon.svelte";
  import AddOwnVoice from "./AddOwnVoice.svelte";
  import NeuTtsVoice from "./NeuTtsVoice.svelte";
  import type { NeuTtsInfo } from "./neutts";

  let { cfg = $bindable() } = $props<{ cfg: AppConfig }>();
  function markDirty() {
    config.set(cfg);
    configDirty.set(true);
  }

  // Which engines can offload to a GPU, and through what. TTS support is not
  // fixed at compile time the way STT's is: audio.cpp opens a Vulkan device (or
  // Piper's ONNX Runtime a CUDA one) when it can and falls back to the CPU
  // when it cannot, so the switch is always offered.
  const ttsGpu = $derived(
    cfg.tts.engine === "piper"
      ? { backend: "cuda", on: cfg.tts.gpu }
      : cfg.tts.engine === "pocket_tts"
      ? { backend: "vulkan", on: cfg.tts.pocket_tts.gpu }
      : cfg.tts.engine === "breeze_tts_2"
      ? { backend: "vulkan", on: cfg.tts.breeze_tts_2.gpu }
      : cfg.tts.engine === "vox_cpm_2"
      ? { backend: "vulkan", on: cfg.tts.vox_cpm_2.gpu }
      : cfg.tts.engine === "kitten_tts_2"
      ? { backend: "vulkan", on: cfg.tts.kitten_tts_2.gpu }
      : cfg.tts.engine === "reverb"
      ? { backend: "vulkan", on: cfg.tts.reverb.gpu }
      : cfg.tts.engine === "qwen3_tts"
      ? { backend: "vulkan", on: cfg.tts.qwen3_tts.gpu }
      : null,
  );
  function setTtsGpu(v: boolean) {
    if (cfg.tts.engine === "piper") cfg.tts.gpu = v;
    else if (cfg.tts.engine === "pocket_tts") cfg.tts.pocket_tts.gpu = v;
    else if (cfg.tts.engine === "breeze_tts_2") cfg.tts.breeze_tts_2.gpu = v;
    else if (cfg.tts.engine === "vox_cpm_2") cfg.tts.vox_cpm_2.gpu = v;
    else if (cfg.tts.engine === "kitten_tts_2") cfg.tts.kitten_tts_2.gpu = v;
    else if (cfg.tts.engine === "reverb") cfg.tts.reverb.gpu = v;
    else if (cfg.tts.engine === "qwen3_tts") cfg.tts.qwen3_tts.gpu = v;
    markDirty();
  }

  // ── Run Speed Timer ────────────────────────────────────────────────────────
  let runSpeed = $state<number | null>(null);
  let elapsed = $state(0);
  let isCounting = $state(false);
  let timerId: any = null;
  let unlistenTtsStart: (() => void) | null = null;
  let unlistenTtsEnd: (() => void) | null = null;
  let unlistenTtsError: (() => void) | null = null;
  let voiceSpeaking = $state(false);
  let ttsError = $state<string | null>(null);
  let startTime = 0;

  function startTimer() {
    isCounting = true;
    elapsed = 0;
    runSpeed = null;
    startTime = performance.now();
    
    if (timerId) clearInterval(timerId);
    timerId = setInterval(() => {
      elapsed = Math.round(performance.now() - startTime);
      if (elapsed > 10000) {
        clearInterval(timerId);
        isCounting = false;
        runSpeed = null;
      }
    }, 10);
  }

  // ── Piper ──────────────────────────────────────────────────────────────────

  // The built-in catalogue, used until the backend answers with that plus any
  // voice the user dropped into the voices folder (#190). Kept as a fallback
  // so the picker is never empty if that call fails.
  const BUILT_IN_PIPER_VOICES = [
    "en-us-libritts-high",
    "en-us-amy-low",
    "en-us-kathleen-low",
    "en-gb-southern_english_female-low",
    "en-us-ryan-high",
    "en-us-ryan-medium",
    "en-us-ryan-low",
    "en-us-lessac-medium",
    "en-us-lessac-low",
    "en-us-danny-low",
    "en-gb-alan-low"
  ];

  let piperVoices = $state<{ id: string; label: string }[]>(
    BUILT_IN_PIPER_VOICES.map(v => ({ id: v, label: v }))
  );

  async function loadPiperVoices() {
    try {
      const found = await invoke<{ id: string; label: string }[]>("list_piper_voices", {
        voiceDir: cfg.tts.voice_dir ?? "",
      });
      if (found.length > 0) piperVoices = found;
    } catch (e) {
      console.error("list_piper_voices:", e);
    }
  }

  let downloadedMap = $state<Record<string, boolean>>({});
  let checking = $state(false);
  let downloading = $state(false);
  let testing = $state(false);
  let voiceDirError = $state<string | null>(null);

  async function checkAllVoicesDownloaded() {
    checking = true;
    const newMap: Record<string, boolean> = {};
    for (const { id: v } of piperVoices) {
      try {
        newMap[v] = await invoke<boolean>("check_voice_downloaded", {
          voiceName: v,
          voiceDir: cfg.tts.voice_dir,
        });
      } catch (e) {
        console.error("Failed to check download status for voice " + v, e);
        newMap[v] = false;
      }
    }
    downloadedMap = newMap;
    checking = false;
  }

  async function triggerDownload(voice: string) {
    if (downloading) return;
    downloading = true;
    try {
      await invoke("download_voice", {
        voiceName: voice,
        voiceDir: cfg.tts.voice_dir,
      });
      downloadedMap[voice] = true;
    } catch (e) {
      alert(`Failed to download voice: ${e}`);
    } finally {
      downloading = false;
    }
  }

  async function validateVoiceDir() {
    const path = cfg.tts.voice_dir;
    if (!path) {
      voiceDirError = null;
      return;
    }
    const exists = await invoke<boolean>("check_directory_exists", { path });
    voiceDirError = exists ? null : "This folder does not exist. Please create it first or leave blank for the default location.";
    if (!voiceDirError) {
      await loadPiperVoices();
      await checkAllVoicesDownloaded();
    }
  }

  function onVoiceDirChange() { markDirty(); }

  function onVoiceDirKeydown(e: KeyboardEvent) {
    if (e.key === "Enter") (e.currentTarget as HTMLInputElement).blur();
  }

  async function onVoiceChanged() {
    markDirty();
  }

  async function testTts() {
    if (testing) return;
    
    try {
      await saveConfig(cfg);
    } catch (err) {
      ttsError = `Failed to save configuration: ${err}`;
      return;
    }
    
    if (voiceSpeaking) {
      voiceSpeaking = false;
      try {
        await invoke("stop_tts");
      } catch (err) {
        console.error("Failed to stop TTS:", err);
      }
    }
    
    testing = true;
    ttsError = null;
    startTimer();

    let engineName = "TTS";
    let voice: string | null = null;
    
    if (cfg.tts.engine === "piper") {
      engineName = "Piper";
      voice = cfg.tts.voice;
    } else if (cfg.tts.engine === "pocket_tts") {
      engineName = "Pocket-TTS";
      voice = cfg.tts.pocket_tts.voice;
    } else if (cfg.tts.engine === "breeze_tts_2") {
      engineName = "Breeze-TTS-2";
      voice = null;
    } else if (cfg.tts.engine === "vox_cpm_2") {
      engineName = "VoxCPM2";
      voice = null;
    } else if (cfg.tts.engine === "kitten_tts_2") {
      engineName = "Kitten TTS 2";
      voice = null;
    } else if (cfg.tts.engine === "reverb") {
      engineName = "Reverb";
      voice = null;
    } else if (cfg.tts.engine === "qwen3_tts") {
      engineName = "Qwen3-TTS";
      voice = null;
    } else if (cfg.tts.engine === "phonon") {
      engineName = "Phonon";
      voice = null;
    } else if (cfg.tts.engine === "neutts") {
      engineName = "NeuTTS";
      voice = null;
    } else if (cfg.tts.engine === "inflect_micro") {
      engineName = "Inflect Micro";
      voice = null;
    } else if (cfg.tts.engine === "espeak") {
      engineName = "eSpeak-NG";
      voice = null;
    } else if (cfg.tts.engine === "server") {
      engineName = "your VoxCtrl server";
      voice = null;
    }
    
    const textToSpeak = `Hi this is ${engineName} speaking from VoxCtrl`;
    
    try {
      await invoke("speak_text", {
        text: textToSpeak,
        voice: voice,
      });
    } catch (e) {
      ttsError = `${e}`;
      clearInterval(timerId);
      isCounting = false;
      testing = false;
    }
  }

  let engineSwitching = $state(false);

  // Why the Test button is unavailable, or null when it is usable. Returning a
  // reason rather than a bare boolean means a greyed-out button can say what is
  // wrong instead of leaving the user to guess.
  function testTtsDisabledReason(): string | null {
    if (!cfg.tts.enabled) return "Enable text-to-speech above first.";
    if (engineSwitching) return "Switching engine...";
    if (voiceSpeaking) return null;
    if (testing) return "Already speaking.";

    if (cfg.tts.engine === "inflect_micro") {
      if (!inflectAvailable) {
        return "This build was compiled without the `inflect-micro` feature, so this engine cannot synthesize. Rebuild with: npm run tauri dev -- --features inflect-micro";
      }
      if (inflectChecking) return "Checking local model files...";
      if (inflectDownloading) return "Downloading the model...";
      if (!inflectReady) return "Download the model first.";
    }
    if (cfg.tts.engine === "phonon") {
      if (!phononCompiled) return "This build of VoxCtrl was made without the Phonon engine.";
      if (phononChecking) return "Checking local model files...";
      if (phononDownloading) return "Downloading the model...";
      if (!phononReady) return "Download the model first.";
    }
    if (cfg.tts.engine === "neutts") return neuttsProblem;
    if (cfg.tts.engine === "breeze_tts_2") {
      if (breezeChecking) return "Checking local model files...";
      if (breezeDownloading) return "Downloading the model...";
      if (!breezeReady) return "Download the model first.";
    }
    if (cfg.tts.engine === "vox_cpm_2") {
      if (voxCpmChecking) return "Checking local model files...";
      if (voxCpmDownloading) return "Downloading the model...";
      if (!voxCpmReady) return "Download the model first.";
    }
    if (cfg.tts.engine === "kitten_tts_2") {
      if (kittenChecking) return "Checking local model files...";
      if (kittenDownloading) return "Downloading the model...";
      if (!kittenReady) return "Download the model first.";
      if (kittenCloneNeedsClip()) return "Pick a voice clip to clone first.";
    }
    if (cfg.tts.engine === "reverb") {
      if (reverbChecking) return "Checking local model files...";
      if (reverbDownloading) return "Downloading the model...";
      if (!reverbReady) return "Download the model first.";
      if (!reverbRuntimeOk) return "Set an audio.cpp server that has Reverb-TTS first.";
      if (reverbCloneNeedsClip()) return "Pick a voice clip to clone first.";
    }
    if (cfg.tts.engine === "qwen3_tts") {
      if (qwenChecking) return "Checking local model files...";
      if (qwenDownloading) return "Downloading the model...";
      if (!qwenReady) return "Download the model first.";
    }
    return null;
  }

  function isTestTtsDisabled() {
    if (!cfg.tts.enabled || engineSwitching) return true;
    if (voiceSpeaking) return false;
    if (testing) return true;
    
    if (cfg.tts.engine === "piper") {
      return checking || downloading || !downloadedMap[cfg.tts.voice];
    }
    if (cfg.tts.engine === "pocket_tts") {
      return pocketTtsChecking || pocketTtsDownloading || !pocketTtsReady;
    }
    if (cfg.tts.engine === "breeze_tts_2") {
      return breezeChecking || breezeDownloading || !breezeReady;
    }
    if (cfg.tts.engine === "vox_cpm_2") {
      return voxCpmChecking || voxCpmDownloading || !voxCpmReady;
    }
    if (cfg.tts.engine === "kitten_tts_2") {
      return kittenChecking || kittenDownloading || !kittenReady || kittenCloneNeedsClip();
    }
    if (cfg.tts.engine === "reverb") {
      return !reverbRuntimeOk || reverbChecking || reverbDownloading || !reverbReady || reverbCloneNeedsClip();
    }
    if (cfg.tts.engine === "qwen3_tts") {
      return qwenChecking || qwenDownloading || !qwenReady;
    }
    if (cfg.tts.engine === "inflect_micro") {
      return inflectChecking || inflectDownloading || !inflectReady || !inflectAvailable;
    }
    if (cfg.tts.engine === "phonon") {
      return !phononCompiled || phononChecking || phononDownloading || !phononReady;
    }
    if (cfg.tts.engine === "neutts") return neuttsProblem !== null;
    return false;
  }

  // ── Pocket-TTS ─────────────────────────────────────────────────────────────

  let pocketTtsVoices = $state<{ id: string; label: string }[]>([]);
  let pocketTtsVoiceDirError = $state<string | null>(null);

  function activeClonedVoiceDir(): string {
    if (cfg.tts.engine === "vox_cpm_2") return cfg.tts.vox_cpm_2.voice_dir || "";
    if (cfg.tts.engine === "breeze_tts_2") return cfg.tts.breeze_tts_2.voice_dir || "";
    if (cfg.tts.engine === "kitten_tts_2") return cfg.tts.kitten_tts_2.voice_dir || "";
    if (cfg.tts.engine === "reverb") return cfg.tts.reverb.voice_dir || "";
    if (cfg.tts.engine === "qwen3_tts") return cfg.tts.qwen3_tts.voice_dir || "";
    return cfg.tts.pocket_tts.voice_dir || "";
  }

  function ensureDefaultClonedVoices() {
    if (!pocketTtsVoices || pocketTtsVoices.length === 0) return;
    const firstVoice = pocketTtsVoices[0].id;
    let changed = false;

    // VoxCPM2: default cloned voice to first voice if not selected or invalid
    if (!cfg.tts.vox_cpm_2.cloned_voice || !pocketTtsVoices.some(v => v.id === cfg.tts.vox_cpm_2.cloned_voice)) {
      cfg.tts.vox_cpm_2.cloned_voice = firstVoice;
      changed = true;
    }

    // Breeze-TTS-2: default cloned voice to first voice if not selected or invalid
    if (!cfg.tts.breeze_tts_2.cloned_voice || !pocketTtsVoices.some(v => v.id === cfg.tts.breeze_tts_2.cloned_voice)) {
      cfg.tts.breeze_tts_2.cloned_voice = firstVoice;
      changed = true;
    }

    // Kitten TTS 2: only when cloning — preset mode never reads cloned_voice,
    // so leave it empty there rather than inventing a selection.
    if (
      cfg.tts.kitten_tts_2.voice_mode === "clone" &&
      (!cfg.tts.kitten_tts_2.cloned_voice || !pocketTtsVoices.some(v => v.id === cfg.tts.kitten_tts_2.cloned_voice))
    ) {
      cfg.tts.kitten_tts_2.cloned_voice = firstVoice;
      changed = true;
    }

    // Reverb-TTS: the same, only when cloning.
    if (
      cfg.tts.reverb.voice_mode === "clone" &&
      (!cfg.tts.reverb.cloned_voice || !pocketTtsVoices.some(v => v.id === cfg.tts.reverb.cloned_voice))
    ) {
      cfg.tts.reverb.cloned_voice = firstVoice;
      changed = true;
    }

    // Qwen3-TTS: every voice is a clip from the shared picker.
    if (cfg.tts.qwen3_tts && (!cfg.tts.qwen3_tts.voice || !pocketTtsVoices.some(v => v.id === cfg.tts.qwen3_tts.voice))) {
      cfg.tts.qwen3_tts.voice = firstVoice;
      changed = true;
    }

    // Pocket-TTS: default voice to first voice if not selected or invalid
    if (!cfg.tts.pocket_tts.voice || !pocketTtsVoices.some(v => v.id === cfg.tts.pocket_tts.voice)) {
      cfg.tts.pocket_tts.voice = firstVoice;
      changed = true;
    }

    if (changed) {
      markDirty();
    }
  }

  $effect(() => {
    ensureDefaultClonedVoices();
    // Voice Design is not offered for VoxCPM2 or Breeze-TTS-2 (see
    // onEngineChanged) — force clone mode even for a config saved before
    // that change.
    if (cfg.tts.vox_cpm_2.voice_mode !== "clone") {
      cfg.tts.vox_cpm_2.voice_mode = "clone";
      markDirty();
    }
    if (cfg.tts.breeze_tts_2.voice_mode !== "clone") {
      cfg.tts.breeze_tts_2.voice_mode = "clone";
      markDirty();
    }
  });

  async function loadPocketTtsVoices() {
    try {
      pocketTtsVoices = await invoke<{ id: string; label: string }[]>("list_pocket_tts_voices", {
        voiceDir: activeClonedVoiceDir(),
      });
      ensureDefaultClonedVoices();
    } catch (e) {
      console.error("list_pocket_tts_voices:", e);
    }
  }

  async function validatePocketTtsVoiceDir(customPath?: string | Event) {
    const path = typeof customPath === "string" ? customPath : activeClonedVoiceDir();
    if (!path) {
      pocketTtsVoiceDirError = null;
      await loadPocketTtsVoices();
      return;
    }
    const exists = await invoke<boolean>("check_directory_exists", { path });
    pocketTtsVoiceDirError = exists ? null : "This folder does not exist. Please create it first or leave blank for the default location.";
    if (!pocketTtsVoiceDirError) {
      await loadPocketTtsVoices();
    }
  }

  function onPocketTtsVoiceDirChange() {
    markDirty();
  }

  function onPocketTtsVoiceDirKeydown(e: KeyboardEvent) {
    if (e.key === "Enter") (e.currentTarget as HTMLInputElement).blur();
  }

  let piperVoiceOptions = $derived(
    piperVoices.map(v => ({
      value: v.id,
      label: `${v.label}${downloadedMap[v.id] ? " ✔" : ""}`
    }))
  );

  let pocketTtsVoiceOptions = $derived(
    pocketTtsVoices.map(v => ({
      value: v.id,
      label: v.label
    }))
  );

  // ── Model memory ───────────────────────────────────────────────────────────
  //
  // Only the neural engines (Pocket-TTS, Breeze-TTS-2, VoxCPM2, Kitten TTS 2,
  // Reverb-TTS, Qwen3-TTS, Phonon, NeuTTS, Inflect-Micro-v2) keep weights resident; Piper and eSpeak shell out to a
  // process per utterance and hold nothing between them.

  const memoryModeOptions = [
    { value: "always_loaded", label: "Always loaded (fastest response)" },
    { value: "on_demand", label: "Load when needed, unload when idle (saves memory)" }
  ];

  // Derived rather than local state so a change made elsewhere — the tray
  // toggle, another settings window — shows up here immediately.
  let idleMinutes = $derived(Math.round((cfg.tts.idle_unload_secs ?? 900) / 60));

  function onMemoryModeChanged() {
    if (cfg.tts.memory_mode === "on_demand" && !cfg.tts.idle_unload_secs) {
      cfg.tts.idle_unload_secs = 900;
    }
    markDirty();
  }

  function onIdleMinutesChange(e: Event) {
    const raw = Number((e.currentTarget as HTMLInputElement).value);
    // 1 minute floor: anything shorter would drop the model between two
    // sentences of the same reply. 8 hours is effectively "never".
    const minutes = Math.min(480, Math.max(1, Math.round(raw) || 15));
    cfg.tts.idle_unload_secs = minutes * 60;
    markDirty();
  }

  // ── NeuTTS (its section is NeuTtsVoice.svelte) ─────────────────────────────

  let neutts = $state<NeuTtsInfo | null>(null);
  let neuttsProblem = $state<string | null>("Checking...");

  async function loadNeutts() {
    try {
      neutts = await invoke<NeuTtsInfo>("neutts_info");
    } catch (e) {
      console.error("neutts_info:", e);
    }
  }

  const allEngineOptions = [
    { value: "phonon", label: "Phonon (neural, fast, English, 65 MB)" },
    { value: "kitten_tts_2", label: "Kitten TTS 2 (neural, multilingual, voice cloning)" },
    { value: "reverb", label: "Reverb-TTS (neural, 7 languages, voice cloning, fast)" },
    { value: "qwen3_tts", label: "Qwen3-TTS (neural, 10 languages, voice cloning, 2 GB)" },
    { value: "neutts", label: "NeuTTS (experimental, neural, 7 languages, voice cloning, 128 MB)" },
    { value: "vox_cpm_2", label: "VoxCPM2 (neural, voice cloning & design)" },
    { value: "breeze_tts_2", label: "Breeze-TTS-2 (neural, voice design)" },
    { value: "pocket_tts", label: "Pocket-TTS (neural, voice cloning)" },
    { value: "piper", label: "Piper (neural, high quality)" },
    { value: "inflect_micro", label: "Inflect Micro (neural, 38 MB)" },
    { value: "espeak", label: "eSpeak-NG (lightweight)" },
    { value: "server", label: "VoxCtrl server (speaks on your speech server)" }
  ];
  // Offered only where this install can run it.
  const engineOptions = $derived(
    allEngineOptions.filter((o) => o.value !== "neutts" || neutts?.available || cfg.tts.engine === "neutts"),
  );

  // ── VoxCtrl server ─────────────────────────────────────────────────────────
  //
  // The server set as the Remote Speech Engine synthesizes with the engine and
  // voice chosen there, and this computer only plays the audio. There is
  // nothing to download or pick here; the panel reports what the server says.
  interface ServerEngine {
    id: string;
    name: string;
    voices: string[];
    default_voice: string | null;
    custom_voices: boolean;
  }
  interface ServerTtsStatus {
    available: boolean;
    engine: string | null;
    voice: string | null;
    message: string;
    /** Every engine on offer, default first. Empty from a server before 0.9.11. */
    engines?: ServerEngine[];
    custom_voices?: boolean;
  }
  let serverTts = $state<ServerTtsStatus | null>(null);
  let serverTtsChecking = $state(false);

  // The engine and voice chosen for this client. Held here as well as in the
  // config so the pickers follow a choice at once.
  let serverEngineChoice = $state(cfg.tts.server_engine ?? "");
  let serverVoiceChoice = $state(cfg.tts.server_voice ?? "");
  // This computer's own voice clips, which can be sent to the server.
  let ownVoices = $state<string[]>([]);
  let voiceSyncNote = $state<{ ok: boolean; text: string } | null>(null);
  let voiceSyncing = $state(false);

  const CUSTOM = "custom:";

  let serverEngines = $derived(serverTts?.engines ?? []);
  // "" means the server's default, which is the first one it lists.
  let serverEngine = $derived(
    serverEngines.find((e) => e.id === serverEngineChoice) ?? serverEngines[0] ?? null,
  );
  let serverEngineOptions = $derived(
    serverEngines.map((e, i) => ({ value: i === 0 ? "" : e.id, label: i === 0 ? `${e.name} (server default)` : e.name })),
  );
  let canUseOwnVoices = $derived(!!serverEngine?.custom_voices && !!serverTts?.custom_voices);
  let serverVoiceOptions = $derived.by(() => {
    if (!serverEngine) return [];
    const fallback = serverEngine.default_voice ? `Server default (${serverEngine.default_voice})` : "Server default";
    const options = [{ value: "", label: fallback }];
    for (const voice of serverEngine.voices) options.push({ value: voice, label: voice });
    if (canUseOwnVoices) {
      for (const voice of ownVoices) options.push({ value: CUSTOM + voice, label: `${voice} (your voice)` });
    }
    // A saved choice the server or this computer no longer has stays visible,
    // so it can be seen and changed, not silently replaced.
    if (serverVoiceChoice && !options.some((o) => o.value === serverVoiceChoice)) {
      options.push({ value: serverVoiceChoice, label: `${serverVoiceChoice.replace(CUSTOM, "")} (not available)` });
    }
    return options;
  });

  function onServerEngineChosen() {
    cfg.tts.server_engine = serverEngineChoice;
    // A voice belongs to an engine: start the new one on its default.
    serverVoiceChoice = "";
    cfg.tts.server_voice = "";
    voiceSyncNote = null;
    markDirty();
  }

  async function onServerVoiceChosen() {
    cfg.tts.server_voice = serverVoiceChoice;
    markDirty();
    if (serverVoiceChoice.startsWith(CUSTOM)) await syncOwnVoices();
    else voiceSyncNote = null;
  }

  // Send this computer's voice clips to the server (and remove from it any
  // that were deleted here). They are stored under this client's id; no
  // other client can use them.
  async function syncOwnVoices() {
    const remote = cfg.engine.remote_openai;
    voiceSyncing = true;
    try {
      const result = await invoke<{ local: string[]; uploaded: string[]; removed: string[] }>("sync_server_voices", {
        endpoint: remote?.endpoint ?? "",
        apiKey: remote?.api_key || null,
        tlsFingerprint: remote?.tls_fingerprint || null,
      });
      ownVoices = result.local;
      const parts = [];
      if (result.uploaded.length) parts.push(`sent ${result.uploaded.join(", ")}`);
      if (result.removed.length) parts.push(`removed ${result.removed.join(", ")}`);
      voiceSyncNote = {
        ok: true,
        text: parts.length ? `Your voices on the server are up to date: ${parts.join("; ")}.` : "Your voices on the server are up to date.",
      };
    } catch (e) {
      voiceSyncNote = { ok: false, text: `Your voices could not be sent to the server: ${e}` };
    } finally {
      voiceSyncing = false;
    }
  }

  // ── Adding a voice clip to a cloning engine ───────────────────────────────
  //
  // The speech server a new clip can be sent to (the Remote Speech Engine, or
  // the account's server in hosted mode), when one is set.
  const voiceServer = $derived.by(() => {
    const remote = cfg.engine.remote_openai;
    if (!remote?.endpoint?.trim()) return null;
    return { endpoint: remote.endpoint, apiKey: remote.api_key || null, tlsFingerprint: remote.tls_fingerprint || null };
  });

  // A clip was added to the active engine's voice folder: list it and pick it.
  async function ownVoiceAdded(name: string) {
    await loadPocketTtsVoices();
    switch (cfg.tts.engine) {
      case "pocket_tts": cfg.tts.pocket_tts.voice = name; break;
      case "qwen3_tts": cfg.tts.qwen3_tts.voice = name; break;
      case "kitten_tts_2": cfg.tts.kitten_tts_2.cloned_voice = name; break;
      case "reverb": cfg.tts.reverb.cloned_voice = name; break;
      case "vox_cpm_2": cfg.tts.vox_cpm_2.cloned_voice = name; break;
      case "breeze_tts_2": cfg.tts.breeze_tts_2.cloned_voice = name; break;
    }
    markDirty();
  }

  // ── Hosted mode: the account's server speaks; voices can still be added ──
  const managed = $derived(!!cfg.account?.hosted_mode);
  // In hosted mode the user may still pick an engine on this computer; then
  // its own settings (GPU, model memory) are theirs to change too.
  const ownEngine = $derived(managed && cfg.tts.engine !== "phonon");
  let addingVoice = $state(false);
  let newVoicePath = $state("");
  let newVoiceName = $state("");
  let newVoiceText = $state("");
  let addVoiceNote = $state<{ ok: boolean; text: string } | null>(null);

  async function pickVoiceClip() {
    const { open } = await import("@tauri-apps/plugin-dialog");
    const picked = await open({ multiple: false, filters: [{ name: "Voice clip", extensions: ["wav"] }] });
    if (typeof picked === "string") {
      newVoicePath = picked;
      if (!newVoiceName) {
        const base = picked.split(/[\\/]/).pop()?.replace(/\.wav$/i, "") ?? "";
        newVoiceName = base.replace(/[^A-Za-z0-9 _-]/g, " ").trim().slice(0, 64);
      }
    }
  }

  async function addVoice() {
    addingVoice = true;
    addVoiceNote = null;
    try {
      const name = await invoke<string>("add_custom_voice", {
        path: newVoicePath,
        name: newVoiceName,
        transcript: newVoiceText || null,
      });
      await syncOwnVoices();
      serverVoiceChoice = CUSTOM + name;
      cfg.tts.server_voice = serverVoiceChoice;
      markDirty();
      addVoiceNote = { ok: true, text: `${name} is added and selected.` };
      newVoicePath = "";
      newVoiceName = "";
      newVoiceText = "";
    } catch (e) {
      addVoiceNote = { ok: false, text: String(e) };
    } finally {
      addingVoice = false;
    }
  }

  async function checkServerTts() {
    const remote = cfg.engine.remote_openai;
    serverTtsChecking = true;
    try {
      serverTts = await invoke<ServerTtsStatus>("check_server_tts", {
        endpoint: remote?.endpoint ?? "",
        apiKey: remote?.api_key || null,
        tlsFingerprint: remote?.tls_fingerprint || null,
      });
    } catch (e) {
      serverTts = { available: false, engine: null, voice: null, message: String(e) };
    } finally {
      serverTtsChecking = false;
    }
    try {
      ownVoices = await invoke<string[]>("list_own_voices");
    } catch {
      ownVoices = [];
    }
  }

  // ── Phonon ─────────────────────────────────────────────────────────────────
  //
  // Runs inside VoxCtrl (no helper program), so there is no GPU switch. The
  // checkpoint is one download; each catalog voice is a small file fetched the
  // first time it speaks.

  type PhononVoice = { name: string; id: string; accent: string; gender: string };
  let phononVoices = $state<PhononVoice[]>([]);
  let phononCompiled = $state(true);
  let phononReady = $state(false);
  let phononChecking = $state(false);
  let phononDownloading = $state(false);
  let phononError = $state<string | null>(null);

  async function loadPhononVoices() {
    try {
      const found = await invoke<{ compiled: boolean; voices: PhononVoice[] }>("list_phonon_voices");
      phononCompiled = found.compiled;
      phononVoices = found.voices;
    } catch (e) {
      console.error("list_phonon_voices:", e);
    }
  }

  async function checkPhononReady() {
    phononChecking = true;
    try {
      phononReady = await invoke<boolean>("check_phonon_ready", { modelDir: cfg.tts.phonon.model_dir });
    } catch (e) {
      console.error("check_phonon_ready:", e);
      phononReady = false;
    } finally {
      phononChecking = false;
    }
  }

  async function downloadPhonon() {
    if (phononDownloading) return;
    phononDownloading = true;
    phononError = null;
    try {
      await invoke("download_phonon", {
        modelDir: cfg.tts.phonon.model_dir,
        voice: cfg.tts.phonon.voice,
        hfToken: cfg.tts.hf_token ?? null,
      });
      phononReady = true;
    } catch (e) {
      phononError = `${e}`;
    } finally {
      phononDownloading = false;
    }
  }

  // ── Phonon in hosted mode: the account's voices ───────────────────────────
  //
  // Replies are spoken on this computer; the pick is kept with the account
  // (it follows the user to VoxCtrl Keys). A voice of their own is made by
  // the account service from a recording.

  type OwnVoice = { id: string; name: string; setting: string };
  let accountVoices = $state<OwnVoice[]>([]);
  let accountCloning = $state(false);
  let accountVoiceMax = $state(0);
  let accountVoiceNote = $state<{ ok: boolean; text: string } | null>(null);
  let makingVoice = $state(false);
  let ownClipPath = $state("");
  let ownClipName = $state("");
  let ownClipConsent = $state(false);

  function takeAccountVoices(v: { cloning?: boolean; max?: number; voices?: OwnVoice[]; reply_voice?: string }) {
    accountCloning = !!v.cloning;
    accountVoiceMax = v.max ?? 0;
    accountVoices = v.voices ?? [];
  }

  async function loadAccountVoices() {
    try {
      takeAccountVoices(await invoke("account_voices"));
    } catch (e) {
      accountVoiceNote = { ok: false, text: `Couldn't get your voices from your account: ${e}` };
    }
  }

  async function chooseAccountVoice() {
    accountVoiceNote = null;
    try {
      await invoke("account_set_reply_voice", { voice: cfg.tts.phonon.voice === "default" ? "" : cfg.tts.phonon.voice });
    } catch (e) {
      accountVoiceNote = { ok: false, text: `Couldn't save the voice to your account: ${e}` };
    }
  }

  async function pickOwnClip() {
    const { open } = await import("@tauri-apps/plugin-dialog");
    const picked = await open({ multiple: false, filters: [{ name: "Voice recording", extensions: ["wav", "mp3", "flac", "ogg", "m4a"] }] });
    if (typeof picked === "string") {
      ownClipPath = picked;
      if (!ownClipName) {
        const base = picked.split(/[\\/]/).pop()?.replace(/\.[a-z0-9]+$/i, "") ?? "";
        ownClipName = base.replace(/[^A-Za-z0-9 _-]/g, " ").trim().slice(0, 40);
      }
    }
  }

  async function makeOwnVoice() {
    makingVoice = true;
    accountVoiceNote = null;
    try {
      takeAccountVoices(await invoke("account_make_voice", { path: ownClipPath, name: ownClipName, consent: ownClipConsent }));
      const made = accountVoices.find((v) => v.name.toLowerCase() === ownClipName.trim().toLowerCase());
      if (made) cfg.tts.phonon.voice = made.setting;
      accountVoiceNote = { ok: true, text: `${ownClipName.trim()} is ready and selected. It is downloading to this computer.` };
      ownClipPath = "";
      ownClipName = "";
      ownClipConsent = false;
    } catch (e) {
      accountVoiceNote = { ok: false, text: String(e) };
    } finally {
      makingVoice = false;
    }
  }

  async function removeOwnVoice(id: string) {
    accountVoiceNote = null;
    try {
      takeAccountVoices(await invoke("account_delete_voice", { id }));
      if (cfg.tts.phonon.voice === `custom:${id}`) cfg.tts.phonon.voice = "default";
    } catch (e) {
      accountVoiceNote = { ok: false, text: String(e) };
    }
  }

  const selectedOwnVoice = $derived(accountVoices.find((v) => v.setting === cfg.tts.phonon.voice) ?? null);

  // ── Inflect-Micro-v2 ───────────────────────────────────────────────────────
  //
  // A fixed-voice model, so there is no voice picker here — the knobs are the
  // sampling seed and the two VITS noise scales. `inflectAvailable` reports
  // whether the app was built with the `inflect-micro` feature; without it the
  // engine can be selected but never synthesizes, so the UI says so up front.

  let inflectAvailable = $state(true);
  let inflectReady = $state(false);
  let inflectChecking = $state(false);
  let inflectDownloading = $state(false);
  let inflectSignature = $state<string | null>(null);
  let inflectInspecting = $state(false);
  let inflectError = $state<string | null>(null);

  async function checkInflectAvailable() {
    try {
      inflectAvailable = await invoke<boolean>("inflect_micro_available");
    } catch (e) {
      console.error("inflect_micro_available:", e);
      inflectAvailable = false;
    }
  }

  async function checkInflectReady() {
    inflectChecking = true;
    try {
      inflectReady = await invoke<boolean>("check_inflect_micro_downloaded", {
        modelDir: cfg.tts.inflect_micro.model_dir,
      });
    } catch (e) {
      console.error("check_inflect_micro_downloaded:", e);
      inflectReady = false;
    } finally {
      inflectChecking = false;
    }
  }

  async function downloadInflect() {
    if (inflectDownloading) return;
    inflectDownloading = true;
    inflectError = null;
    try {
      await invoke("download_inflect_micro", {
        modelDir: cfg.tts.inflect_micro.model_dir,
      });
      inflectReady = true;
    } catch (e) {
      // Reported inline rather than through alert(): the backend lists every URL
      // it tried, which is far too long for a modal, and a blocking dialog here
      // leaves the user with no way to copy the detail out.
      inflectError = `${e}`;
    } finally {
      inflectDownloading = false;
    }
  }

  // Diagnostic: report the tensor names the downloaded export actually declares.
  // Useful when synthesis fails because the graph's naming doesn't match what
  // the Rust side binds against.
  async function inspectInflect() {
    if (inflectInspecting) return;
    inflectInspecting = true;
    inflectSignature = null;
    try {
      const sig = await invoke<unknown>("inflect_micro_inspect", {
        modelDir: cfg.tts.inflect_micro.model_dir,
      });
      inflectSignature = JSON.stringify(sig, null, 2);
    } catch (e) {
      inflectSignature = `${e}`;
    } finally {
      inflectInspecting = false;
    }
  }

  function onInflectSettingChanged() { markDirty(); }

  let pocketTtsReady = $state(false);
  let pocketTtsChecking = $state(false);
  let pocketTtsDownloading = $state(false);

  async function checkPocketTtsReady() {
    pocketTtsChecking = true;
    try {
      pocketTtsReady = await invoke<boolean>("check_pocket_tts_ready", {
        voice: cfg.tts.pocket_tts.voice,
        voiceDir: cfg.tts.pocket_tts.voice_dir,
      });
    } catch (e) {
      console.error("check_pocket_tts_ready:", e);
      pocketTtsReady = false;
    } finally {
      pocketTtsChecking = false;
    }
  }

  async function downloadPocketTts() {
    if (pocketTtsDownloading) return;
    pocketTtsDownloading = true;
    try {
      await invoke("download_pocket_tts", {
        voice: cfg.tts.pocket_tts.voice,
        voiceDir: cfg.tts.pocket_tts.voice_dir,
        hfToken: cfg.tts.hf_token,
      });
      pocketTtsReady = true;
    } catch (e) {
      alert(`Failed to download Pocket-TTS assets: ${e}`);
    } finally {
      pocketTtsDownloading = false;
    }
  }

  function onPocketTtsVoiceChanged() {
    markDirty();
    pocketTtsReady = false;
    checkPocketTtsReady();
  }

  // ── VoxCPM2 ───────────────────────────────────────────────────────────────

  let voxCpmReady = $state(false);
  let voxCpmChecking = $state(false);
  let voxCpmDownloading = $state(false);

  async function checkVoxCpmReady() {
    voxCpmChecking = true;
    try {
      voxCpmReady = await invoke<boolean>("check_vox_cpm_2_ready", {
        modelDir: cfg.tts.vox_cpm_2.model_dir,
      });
    } catch (e) {
      console.error("check_vox_cpm_2_ready:", e);
      voxCpmReady = false;
    } finally {
      voxCpmChecking = false;
    }
  }

  async function downloadVoxCpm2() {
    if (voxCpmDownloading) return;
    voxCpmDownloading = true;
    try {
      const token = cfg.tts.hf_token;
      await invoke("download_vox_cpm_2", {
        modelDir: cfg.tts.vox_cpm_2.model_dir,
        hfToken: token,
      });
      voxCpmReady = true;
    } catch (e) {
      alert(`Failed to download VoxCPM2 assets: ${e}`);
    } finally {
      voxCpmDownloading = false;
    }
  }

  // ── Qwen3-TTS ──────────────────────────────────────────────────────────────

  let qwenReady = $state(false);
  let qwenChecking = $state(false);
  let qwenDownloading = $state(false);

  const qwenLanguageOptions = [
    { value: "", label: "Automatic (from the text)" },
    ...Object.entries({
      en: "English", zh: "Chinese", ja: "Japanese", ko: "Korean", de: "German",
      fr: "French", ru: "Russian", pt: "Portuguese", es: "Spanish", it: "Italian",
    }).map(([value, label]) => ({ value, label })),
  ];

  async function checkQwenReady() {
    qwenChecking = true;
    try {
      qwenReady = await invoke<boolean>("check_qwen3_tts_ready", { modelDir: cfg.tts.qwen3_tts.model_dir });
    } catch (e) {
      console.error("check_qwen3_tts_ready:", e);
      qwenReady = false;
    } finally {
      qwenChecking = false;
    }
  }

  async function downloadQwen3Tts() {
    if (qwenDownloading) return;
    qwenDownloading = true;
    try {
      await invoke("download_qwen3_tts", { modelDir: cfg.tts.qwen3_tts.model_dir, hfToken: cfg.tts.hf_token });
      qwenReady = true;
    } catch (e) {
      alert(`Failed to download Qwen3-TTS assets: ${e}`);
    } finally {
      qwenDownloading = false;
    }
  }

  // ── Breeze-TTS-2 ───────────────────────────────────────────────────────────

  let breezeReady = $state(false);
  let breezeChecking = $state(false);
  let breezeDownloading = $state(false);

  async function checkBreezeReady() {
    breezeChecking = true;
    try {
      breezeReady = await invoke<boolean>("check_breeze_tts_2_ready", {
        modelDir: cfg.tts.breeze_tts_2.model_dir,
      });
    } catch (e) {
      console.error("check_breeze_tts_2_ready:", e);
      breezeReady = false;
    } finally {
      breezeChecking = false;
    }
  }

  async function downloadBreezeTts2() {
    if (breezeDownloading) return;
    breezeDownloading = true;
    try {
      const token = cfg.tts.hf_token;
      await invoke("download_breeze_tts_2", {
        modelDir: cfg.tts.breeze_tts_2.model_dir,
        hfToken: token,
      });
      breezeReady = true;
    } catch (e) {
      alert(`Failed to download Breeze-TTS-2 assets: ${e}`);
    } finally {
      breezeDownloading = false;
    }
  }

  // ── Kitten TTS 2 ───────────────────────────────────────────────────────────
  //
  // Two voice sources: a preset built into the model (the default) or a clip
  // from the shared voice folder. Like Breeze-TTS-2, cloning needs the clip's
  // exact transcript next to it.

  let kittenReady = $state(false);
  let kittenChecking = $state(false);
  let kittenDownloading = $state(false);
  let kittenVoices = $state<string[]>(["Bruno"]);

  const kittenVoiceModeOptions = [
    { value: "preset", label: "Built-in voice" },
    { value: "clone", label: "Clone a voice clip" },
  ];
  const kittenPresetOptions = [
    { value: "stable", label: "Stable (steady, consistent delivery)" },
    { value: "expressive", label: "Expressive (more varied, follows emotion tags)" },
  ];
  // A voice typed in by name (a newer model package has more) stays
  // selectable rather than snapping back to the first listed one.
  let kittenVoiceOptions = $derived(
    (kittenVoices.includes(cfg.tts.kitten_tts_2.voice) || !cfg.tts.kitten_tts_2.voice
      ? kittenVoices
      : [cfg.tts.kitten_tts_2.voice, ...kittenVoices]
    ).map(v => ({ value: v, label: v }))
  );

  function kittenCloneNeedsClip(): boolean {
    return cfg.tts.kitten_tts_2.voice_mode === "clone" && !cfg.tts.kitten_tts_2.cloned_voice;
  }

  async function loadKittenVoices() {
    try {
      const found = await invoke<string[]>("list_kitten_tts_2_voices");
      if (found.length > 0) kittenVoices = found;
    } catch (e) {
      console.error("list_kitten_tts_2_voices:", e);
    }
  }

  async function checkKittenReady() {
    kittenChecking = true;
    try {
      kittenReady = await invoke<boolean>("check_kitten_tts_2_ready", {
        modelDir: cfg.tts.kitten_tts_2.model_dir,
      });
    } catch (e) {
      console.error("check_kitten_tts_2_ready:", e);
      kittenReady = false;
    } finally {
      kittenChecking = false;
    }
  }

  async function downloadKittenTts2() {
    if (kittenDownloading) return;
    kittenDownloading = true;
    try {
      await invoke("download_kitten_tts_2", {
        modelDir: cfg.tts.kitten_tts_2.model_dir,
        hfToken: cfg.tts.hf_token,
      });
      kittenReady = true;
    } catch (e) {
      alert(`Failed to download Kitten TTS 2 assets: ${e}`);
    } finally {
      kittenDownloading = false;
    }
  }

  async function onKittenVoiceModeChanged() {
    markDirty();
    if (cfg.tts.kitten_tts_2.voice_mode === "clone") {
      await loadPocketTtsVoices();
    }
  }

  // ── Reverb-TTS ─────────────────────────────────────────────────────────────
  //
  // Presets built into the GGUF, or a clip from the shared voice folder with
  // its exact transcript next to it. No audio.cpp release has the `reverb`
  // family yet, so the engine also needs "audio.cpp server" pointed at a build
  // that does; `reverbRuntimeOk` says whether the current runtime has it.

  let reverbReady = $state(false);
  let reverbChecking = $state(false);
  let reverbDownloading = $state(false);
  let reverbRuntimeOk = $state(true);
  let reverbVoices = $state<string[]>(["en_female_narrator"]);

  const reverbVoiceModeOptions = [
    { value: "preset", label: "Built-in voice" },
    { value: "clone", label: "Clone a voice clip" },
  ];
  const REVERB_LANGUAGE_NAMES: Record<string, string> = {
    en: "English", de: "German", fr: "French", es: "Spanish", it: "Italian", pl: "Polish", pt: "Portuguese",
  };
  const reverbLanguageOptions = [
    { value: "", label: "Automatic (the voice's own language)" },
    ...Object.entries(REVERB_LANGUAGE_NAMES).map(([value, label]) => ({ value, label })),
  ];
  // "en_female_narrator" → "English · female narrator"
  function reverbVoiceLabel(id: string): string {
    const [lang, ...rest] = id.split("_");
    const name = REVERB_LANGUAGE_NAMES[lang];
    return name ? `${name} · ${rest.join(" ")}` : id;
  }
  let reverbVoiceOptions = $derived(
    (reverbVoices.includes(cfg.tts.reverb.voice) || !cfg.tts.reverb.voice
      ? reverbVoices
      : [cfg.tts.reverb.voice, ...reverbVoices]
    ).map(v => ({ value: v, label: reverbVoiceLabel(v) }))
  );

  function reverbCloneNeedsClip(): boolean {
    return cfg.tts.reverb.voice_mode === "clone" && !cfg.tts.reverb.cloned_voice;
  }

  async function loadReverbVoices() {
    try {
      const found = await invoke<string[]>("list_reverb_voices");
      if (found.length > 0) reverbVoices = found;
    } catch (e) {
      console.error("list_reverb_voices:", e);
    }
  }

  async function checkReverbReady() {
    reverbChecking = true;
    try {
      const audiocppServer = cfg.tts.audiocpp_server ?? "";
      reverbRuntimeOk = await invoke<boolean>("reverb_runtime_supported", { audiocppServer });
      reverbReady = await invoke<boolean>("check_reverb_ready", {
        modelDir: cfg.tts.reverb.model_dir,
        audiocppServer,
      });
    } catch (e) {
      console.error("check_reverb_ready:", e);
      reverbReady = false;
    } finally {
      reverbChecking = false;
    }
  }

  async function downloadReverb() {
    if (reverbDownloading || reverbReady) return;
    reverbDownloading = true;
    try {
      await invoke("download_reverb", {
        modelDir: cfg.tts.reverb.model_dir,
        hfToken: cfg.tts.hf_token,
      });
      await checkReverbReady();
    } catch (e) {
      alert(`Failed to download Reverb-TTS: ${e}`);
    } finally {
      reverbDownloading = false;
    }
  }

  async function onReverbVoiceModeChanged() {
    markDirty();
    if (cfg.tts.reverb.voice_mode === "clone") {
      await loadPocketTtsVoices();
    }
  }

  /**
   * The single HuggingFace access token used by every gated TTS model VoxCtrl can
   * download (Pocket-TTS, Breeze-TTS-2, VoxCPM2). Entering it here — or during
   * the setup wizard — writes the same `tts.hf_token` field, so the two stay
   * in sync automatically. A token exported as `HF_TOKEN` wins at download
   * time, so when the session has one it is shown here read-only and never
   * written to the config.
   */
  let envHfToken = $state<string | null>(null);
  const hfFromEnv = $derived(!!envHfToken);
  const hfTokenShown = $derived(envHfToken ?? cfg.tts.hf_token ?? "");

  function onHfTokenChanged(e: Event) {
    if (hfFromEnv) return;
    const val = (e.target as HTMLInputElement).value;
    cfg.tts.hf_token = val.trim() ? val.trim() : null;
    markDirty();
  }

  async function onEngineChanged() {
    // Hosted mode: any engine but Phonon is the user's own choice, which the
    // account's settings then leave alone; Phonon speaks in the account voice.
    if (managed && cfg.account) cfg.account.own_tts_engine = cfg.tts.engine !== "phonon";
    markDirty();
    engineSwitching = true;
    try {
      if (cfg.tts.engine === "server") {
        await checkServerTts();
        return;
      }
      if (cfg.tts.engine === "vox_cpm_2") {
        // Voice Design doesn't work for VoxCPM2 in the current audio.cpp
        // build (the prompt is silently ignored) — Voice Cloning is the
        // only mode exposed in the UI, so force it here too in case an
        // older config still has voice_mode "prompt" from before that.
        cfg.tts.vox_cpm_2.voice_mode = "clone";
        voxCpmReady = false;
        await checkVoxCpmReady();
        await loadPocketTtsVoices();
      } else if (cfg.tts.engine === "breeze_tts_2") {
        // Voice Design doesn't reliably apply the described voice for
        // Breeze-TTS-2 either — Voice Cloning is the only mode exposed in
        // the UI, so force it here too in case an older config still has
        // voice_mode "prompt" from before that.
        cfg.tts.breeze_tts_2.voice_mode = "clone";
        breezeReady = false;
        await checkBreezeReady();
        await loadPocketTtsVoices();
      } else if (cfg.tts.engine === "kitten_tts_2") {
        kittenReady = false;
        await loadKittenVoices();
        await checkKittenReady();
        await loadPocketTtsVoices();
      } else if (cfg.tts.engine === "reverb") {
        reverbReady = false;
        await loadReverbVoices();
        await checkReverbReady();
        await loadPocketTtsVoices();
      } else if (cfg.tts.engine === "qwen3_tts") {
        qwenReady = false;
        await checkQwenReady();
        await loadPocketTtsVoices();
      } else if (cfg.tts.engine === "pocket_tts") {
        pocketTtsReady = false;
        await loadPocketTtsVoices();
        await checkPocketTtsReady();
      } else if (cfg.tts.engine === "phonon") {
        phononReady = false;
        await loadPhononVoices();
        await checkPhononReady();
        if (managed) await loadAccountVoices();
      } else if (cfg.tts.engine === "inflect_micro") {
        inflectReady = false;
        await checkInflectAvailable();
        await checkInflectReady();
      } else if (cfg.tts.engine === "piper") {
        if (cfg.tts.voice_dir) {
          await validateVoiceDir();
        } else {
          await checkAllVoicesDownloaded();
        }
      }
    } finally {
      // Add a small 400ms delay to allow the backend save_config to run
      setTimeout(() => {
        engineSwitching = false;
      }, 400);
    }
  }

  onMount(async () => {
    if (cfg.tts.engine === "server") checkServerTts();
    loadNeutts();

    invoke<string | null>("hf_token_env")
      .then((t) => (envHfToken = t && t.trim() ? t.trim() : null))
      .catch(() => (envHfToken = null));

    // Voices the user added to the folder are discovered first, so the
    // picker lists them and the download check covers them too (#190).
    loadPiperVoices().then(() => {
      if (cfg.tts.voice_dir) {
        validateVoiceDir();
      } else {
        checkAllVoicesDownloaded();
      }
    });

    // Always load pocket TTS voices so they are ready for any cloning engine
    loadPocketTtsVoices();

    if (cfg.tts.engine === "vox_cpm_2") {
      checkVoxCpmReady();
    }

    if (cfg.tts.engine === "breeze_tts_2") {
      checkBreezeReady();
    }

    if (cfg.tts.engine === "kitten_tts_2") {
      loadKittenVoices();
      checkKittenReady();
    }

    if (cfg.tts.engine === "reverb") {
      loadReverbVoices();
      checkReverbReady();
    }

    if (cfg.tts.engine === "qwen3_tts") {
      checkQwenReady();
    }

    if (cfg.tts.engine === "pocket_tts") {
      checkPocketTtsReady();
    }

    if (cfg.tts.engine === "phonon") {
      loadPhononVoices();
      checkPhononReady();
      if (managed) loadAccountVoices();
    }

    if (cfg.tts.engine === "inflect_micro") {
      await checkInflectAvailable();
      checkInflectReady();
    }

    unlistenTtsStart = await listen<void>("tts-playback-start", () => {
      if (isCounting) {
        clearInterval(timerId);
        runSpeed = elapsed;
        isCounting = false;
      }
      testing = false;
      voiceSpeaking = true;
    });

    // Playback-end also clears `testing`. Otherwise an utterance that completes
    // without ever starting playback — a run that produces no audio but also no
    // error — leaves the button stuck on "Speaking..." indefinitely, since only
    // playback-start cleared it.
    unlistenTtsEnd = await listen<void>("tts-playback-end", () => {
      voiceSpeaking = false;
      if (testing) {
        clearInterval(timerId);
        isCounting = false;
        testing = false;
      }
    });

    // Speak errors happen asynchronously in the TTS worker thread (missing
    // engine binary, voice not downloaded, no audio device, ...). Without this
    // the Test button hangs on "Speaking..." with no feedback at all.
    unlistenTtsError = await listen<string>("tts-error", (event) => {
      ttsError = event.payload;
      clearInterval(timerId);
      isCounting = false;
      runSpeed = null;
      testing = false;
      voiceSpeaking = false;
    });
  });

  onDestroy(() => {
    if (timerId) clearInterval(timerId);
    if (unlistenTtsStart) unlistenTtsStart();
    if (unlistenTtsEnd) unlistenTtsEnd();
    if (unlistenTtsError) unlistenTtsError();
  });


</script>

<section>
  <div class="vx-page-head">
    <div>
      <span class="vx-eyebrow">// voice &amp; ai · text-to-speech</span>
      <h2 class="vx-page-title">Text-to-Speech</h2>
      <p class="vx-page-sub">Choose a local or remote voice engine, manage voice models, and customize playback.</p>
    </div>
  </div>

  <div class="field-group">
    <div class="field-label-row">
      <h3>TTS Engine</h3>
      {#if ttsGpu}
        <DeviceChip state="device" backend={ttsGpu.backend} on={ttsGpu.on} />
      {/if}
    </div>
    <label class="field">
      <span>Enable TTS</span>
      <input type="checkbox" bind:checked={cfg.tts.enabled} onchange={markDirty} />
    </label>
    <label class="field">
      <span>Engine</span>
      <CustomSelect bind:value={cfg.tts.engine} options={engineOptions} onchange={onEngineChanged} />
    </label>
    {#if managed}
      <p class="hint" data-testid="hosted-engine-hint">
        {#if cfg.tts.engine === "phonon"}
          Phonon speaks replies on this computer in the voice kept with your account.
        {:else if cfg.tts.engine === "server"}
          The VoxCtrl service makes the speech and it is played here.
        {:else}
          This engine runs on this computer. Dictation and the agent still use the VoxCtrl service. Pick
          Phonon again to speak in your account's voice.
        {/if}
      </p>
    {/if}
    {#if ttsGpu && (!managed || ownEngine)}
      <GpuToggle
        backend={ttsGpu.backend}
        on={ttsGpu.on}
        onchange={setTtsGpu}
        hint="Falls back to the CPU whenever no usable device can be opened. Takes effect on the next synthesis."
      />
    {/if}
    <label class="field">
      <span>Speed ({cfg.tts.speed.toFixed(2)}×)</span>
      <input
        type="range" min="0.5" max="2.0" step="0.05"
        bind:value={cfg.tts.speed}
        onchange={markDirty}
        class="range-input"
      />
    </label>
    <label class="field">
      <span>Volume ({Math.round((cfg.tts.volume ?? 1) * 100)}%)</span>
      <input
        type="range" min="0" max="1.5" step="0.05"
        bind:value={cfg.tts.volume}
        onchange={markDirty}
        class="range-input"
        aria-label="Spoken output volume"
      />
    </label>
    <div class="tts-test-row">
      <button
        type="button"
        class="vx-btn vx-primary"
        onclick={testTts}
        disabled={isTestTtsDisabled()}
        title={testTtsDisabledReason() ?? "Speak a test phrase"}
      >
        {#if testing}
          <span class="vx-spinner" aria-hidden="true"></span> Speaking…
        {:else if voiceSpeaking}
          <VxIcon name="stop" size={14} /> Stop &amp; Test
        {:else}
          <VxIcon name="play" size={14} /> Test TTS
        {/if}
      </button>
      {#if isCounting || runSpeed !== null}
        <div class="run-speed-container">
          <span class="run-speed-label">Run speed</span>
          <span class="run-speed-value" class:counting={isCounting}>
            {isCounting ? `${elapsed} ms` : `${runSpeed} ms`}
          </span>
        </div>
      {/if}
    </div>
    {#if ttsError}
      <div class="vx-banner bad tts-error-msg" role="alert">
        <VxIcon name="alert" size={15} />
        <span>{ttsError}</span>
      </div>
    {/if}
    {#if !ttsError && isTestTtsDisabled() && testTtsDisabledReason()}
      <p class="hint">Test TTS unavailable: {testTtsDisabledReason()}</p>
    {/if}
  </div>

  <!-- ── VoxCtrl server section ─────────────────────────────────────────── -->
  {#if cfg.tts.engine === "server"}
  <div class="field-group" data-testid="server-tts-panel">
    <h3>{managed ? "Voice" : "VoxCtrl Server"}</h3>
    {#if managed}
    <p class="hint">
      Speech is made by the VoxCtrl service and played here. Pick one of its voices, or add a voice of your own
      from a short clip.
    </p>
    {:else}
    <p class="hint">
      Speech is made on the server set under <strong>Engine → My own server</strong> and
      played here. Choose among the engines and voices that server has set up; nothing is downloaded or
      loaded on this computer. Speed and the stop key above still apply. If the server can't be reached,
      nothing is spoken and an error is shown.
    </p>
    {/if}
    {#if serverTtsChecking}
      <div class="vx-banner cyan" data-testid="server-tts-status">
        <span class="vx-spinner" aria-hidden="true"></span>
        <span>Checking the server…</span>
      </div>
    {:else if serverTts}
      <div
        class="vx-banner"
        class:good={serverTts.available}
        class:bad={!serverTts.available}
        data-testid="server-tts-status"
      >
        <VxIcon name={serverTts.available ? "check" : "alert"} size={15} />
        <span>{serverTts.message}</span>
      </div>
    {/if}
    {#if serverTts?.available && serverEngine}
      <label class="field">
        <span>Engine</span>
        <CustomSelect
          bind:value={serverEngineChoice}
          options={serverEngineOptions}
          onchange={onServerEngineChosen}
          disabled={serverEngineOptions.length < 2}
        />
      </label>
      <label class="field">
        <span>Voice</span>
        <CustomSelect bind:value={serverVoiceChoice} options={serverVoiceOptions} onchange={onServerVoiceChosen} />
      </label>
      <p class="hint" data-testid="server-voice-hint">
        {#if canUseOwnVoices}
          Your own voices are the clips in this computer's cloned voices folder. Picking one sends it to the
          server, where only this computer can use it; deleting the clip here removes it from the server.
        {:else if serverEngine.custom_voices}
          This server does not store uploaded voices, so only its own voices can be used.
        {:else}
          {serverEngine.name} cannot speak with an uploaded voice. Choose another engine to use one of yours.
        {/if}
      </p>
      {#if voiceSyncing}
        <div class="vx-banner cyan" data-testid="voice-sync-note">
          <span class="vx-spinner" aria-hidden="true"></span>
          <span>Sending your voices to the server…</span>
        </div>
      {:else if voiceSyncNote}
        <div
          class="vx-banner"
          class:good={voiceSyncNote.ok}
          class:bad={!voiceSyncNote.ok}
          data-testid="voice-sync-note"
        >
          <VxIcon name={voiceSyncNote.ok ? "check" : "alert"} size={15} />
          <span>{voiceSyncNote.text}</span>
        </div>
      {/if}
    {/if}
    <div class="row">
      <button type="button" class="vx-btn vx-sm" onclick={checkServerTts} disabled={serverTtsChecking}>
        <VxIcon name="refresh" size={13} /> Check the server
      </button>
      {#if canUseOwnVoices}
        <button type="button" class="vx-btn vx-sm" onclick={syncOwnVoices} disabled={voiceSyncing}>
          <VxIcon name="upload" size={13} /> Send my voices now
        </button>
      {/if}
    </div>
    {#if canUseOwnVoices}
      <div class="add-voice" data-testid="add-voice">
        <span class="field-title">Add a voice</span>
        <p class="hint">
          A clean 5-20 second <code>.wav</code> of one person speaking, without music or long pauses. Typing what is
          said in it helps the voice sound right. Only add voices you have the right to use.
        </p>
        <div class="row">
          <button type="button" class="vx-btn vx-sm" onclick={pickVoiceClip}>
            <VxIcon name="upload" size={13} /> {newVoicePath ? "Choose another clip" : "Choose a clip"}
          </button>
          {#if newVoicePath}<code class="clip-path">{newVoicePath.split(/[\\/]/).pop()}</code>{/if}
        </div>
        {#if newVoicePath}
          <label class="field col">
            <span class="field-title">Name</span>
            <input type="text" maxlength="64" bind:value={newVoiceName} placeholder="My voice" />
          </label>
          <label class="field col">
            <span class="field-title">What is said in the clip (optional)</span>
            <input type="text" bind:value={newVoiceText} />
          </label>
          <div class="row">
            <button
              type="button"
              class="vx-btn vx-primary vx-sm"
              onclick={addVoice}
              disabled={addingVoice || !newVoiceName.trim()}
            >
              {#if addingVoice}<span class="vx-spinner" aria-hidden="true"></span>{/if} Add voice
            </button>
          </div>
        {/if}
        {#if addVoiceNote}
          <div class="vx-banner" class:good={addVoiceNote.ok} class:bad={!addVoiceNote.ok} role="status">
            <VxIcon name={addVoiceNote.ok ? "check" : "alert"} size={15} />
            <span>{addVoiceNote.text}</span>
          </div>
        {/if}
      </div>
    {/if}
  </div>
  {/if}

  <!-- ── Piper section ──────────────────────────────────────────────────── -->
  {#if cfg.tts.engine === "piper"}
  <div class="field-group">
    <h3>Piper Voice</h3>
    <label class="field col">
      <span class="field-title">Voice</span>
      <CustomSelect bind:value={cfg.tts.voice} options={piperVoiceOptions} onchange={onVoiceChanged} />
    </label>

    <div class="vx-model-bar">
      {#if checking}
        <span class="model-state muted"><span class="vx-spinner" aria-hidden="true"></span> Checking local voice files…</span>
      {:else if downloading}
        <span class="model-state accent"><span class="vx-spinner" aria-hidden="true"></span> Downloading {cfg.tts.voice} (model + config)…</span>
      {:else}
        <span class="model-state" class:good={downloadedMap[cfg.tts.voice]} class:bad={!downloadedMap[cfg.tts.voice]}>
          <VxIcon name={downloadedMap[cfg.tts.voice] ? "check" : "alert"} size={15} />
          {downloadedMap[cfg.tts.voice] ? "Voice downloaded and ready" : "Voice files missing"}
        </span>
        <button
          type="button"
          class={downloadedMap[cfg.tts.voice] ? "vx-btn vx-sm" : "vx-btn vx-primary vx-sm"}
          onclick={() => triggerDownload(cfg.tts.voice)}
          disabled={downloadedMap[cfg.tts.voice] || downloading}
        >
          {#if downloadedMap[cfg.tts.voice]}
            Downloaded
          {:else}
            <VxIcon name="download" size={14} /> Download
          {/if}
        </button>
      {/if}
    </div>

    <div class="field">
      <span>Voice directory (leave blank for default)</span>
      <input
        type="text"
        bind:value={cfg.tts.voice_dir}
        onchange={onVoiceDirChange}
        onblur={validateVoiceDir}
        onkeydown={onVoiceDirKeydown}
        class:field-input-error={!!voiceDirError}
      />
    </div>
    {#if voiceDirError}
      <p class="field-error-msg">{voiceDirError}</p>
    {/if}
    <p class="hint">Default voice directory: <code>~/.local/share/voxctrl/piper-voices/</code></p>
  </div>
  {/if}

  <!-- ── VoxCPM2 section ─────────────────────────────────────────────── -->
  {#if cfg.tts.engine === "vox_cpm_2"}
  <div class="field-group">
    <h3>VoxCPM2 Voice</h3>

    <div class="vx-banner cyan">
      <VxIcon name="bolt" size={16} />
      <div class="banner-copy">
        <strong>OpenBMB VoxCPM2 — 2B Autoregressive Diffusion TTS</strong>
        <p>
          Runs through audio.cpp with optional Vulkan acceleration. Supports reference <strong>Voice Cloning</strong> and
          <strong>Ultimate Cloning</strong> (reference audio + transcript matching). Licensed under <strong>Apache 2.0</strong>.
        </p>
      </div>
    </div>

    <p class="hint">
      Voice Design (prompt-based) isn't offered here: audio.cpp's current VoxCPM2 build doesn't
      act on the prompt yet, an upstream limitation. Voice Cloning below works correctly.
    </p>

    <label class="field col">
      <span class="field-title">Cloned Voice Reference Clip</span>
      <CustomSelect
        bind:value={cfg.tts.vox_cpm_2.cloned_voice}
        options={pocketTtsVoiceOptions}
        defaultToFirst={true}
        onchange={markDirty}
      />
    </label>

    <div class="field">
      <span>Shared Voice Folder (leave blank for default)</span>
      <input
        type="text"
        bind:value={cfg.tts.vox_cpm_2.voice_dir}
        onchange={() => { markDirty(); validatePocketTtsVoiceDir(cfg.tts.vox_cpm_2.voice_dir); }}
      />
    </div>
    <p class="hint">Default directory: <code>~/.local/share/voxctrl/cloned-tts-voices/</code></p>
    <AddOwnVoice voiceDir={cfg.tts.vox_cpm_2.voice_dir ?? ""} server={voiceServer} onadded={ownVoiceAdded} />

    <label class="field">
      <span>Enable Ultimate Cloning</span>
      <input
        type="checkbox"
        bind:checked={cfg.tts.vox_cpm_2.ultimate_cloning}
        onchange={markDirty}
      />
    </label>
    <p class="hint">
      When enabled, VoxCPM2 reads a companion <code>.txt</code> transcript file next to the <code>.wav</code> reference audio (e.g. <code>voice_name.txt</code> alongside <code>voice_name.wav</code>) for maximum phoneme alignment, nuanced breathing, and exact prosodic preservation.
    </p>

    <div class="vx-model-bar">
      {#if voxCpmChecking}
        <span class="model-state muted"><span class="vx-spinner" aria-hidden="true"></span> Checking local model files…</span>
      {:else if voxCpmDownloading}
        <span class="model-state accent"><span class="vx-spinner" aria-hidden="true"></span> Downloading VoxCPM2 model weights from HuggingFace (4.5 GB)…</span>
      {:else}
        <span class="model-state" class:good={voxCpmReady} class:bad={!voxCpmReady}>
          <VxIcon name={voxCpmReady ? "check" : "alert"} size={15} />
          {voxCpmReady ? "Model weights downloaded and ready" : "Model files missing"}
        </span>
        <button
          type="button"
          class={voxCpmReady ? "vx-btn vx-sm" : "vx-btn vx-primary vx-sm"}
          onclick={downloadVoxCpm2}
          disabled={voxCpmReady || voxCpmDownloading}
        >
          {#if voxCpmReady}
            Downloaded
          {:else}
            <VxIcon name="download" size={14} /> Download
          {/if}
        </button>
      {/if}
    </div>

    <p class="hint">
      VoxCPM2 model files are hosted on HuggingFace at <code>huggingface.co/openbmb/VoxCPM2</code>.
      An optional token can avoid anonymous download rate limits — configure it under
      <strong>Hugging Face Downloads</strong> below.
      {#if hfFromEnv}Currently using the <code>HF_TOKEN</code> environment variable.{/if}
    </p>

    <div class="field">
      <span>Model directory (leave blank for default)</span>
      <input
        type="text"
        bind:value={cfg.tts.vox_cpm_2.model_dir}
        onchange={markDirty}
      />
    </div>
    <p class="hint">Default directory: <code>~/.local/share/voxctrl/models/voxcpm2/</code></p>

    <label class="field">
      <span>Pre-warm on startup</span>
      <input type="checkbox" bind:checked={cfg.tts.vox_cpm_2.prewarm} onchange={markDirty} />
    </label>
    <p class="hint">Loads the model at startup so the first reply doesn't pay the load cost.</p>
  </div>
  {/if}

  <!-- ── Qwen3-TTS section ──────────────────────────────────────────────── -->
  {#if cfg.tts.engine === "qwen3_tts"}
  <div class="field-group">
    <h3>Qwen3-TTS Voice</h3>

    <div class="vx-banner cyan">
      <VxIcon name="bolt" size={16} />
      <div class="banner-copy">
        <strong>Qwen3-TTS 0.6B — 10 languages, voice cloning</strong>
        <p>
          Alibaba Qwen's speech model, run through audio.cpp with optional Vulkan acceleration. Every voice is
          cloned from a short clip. Licensed under <strong>Apache 2.0</strong>. Clone only voices you have the
          right to use.
        </p>
      </div>
    </div>

    <label class="field col">
      <span class="field-title">Voice</span>
      <CustomSelect
        bind:value={cfg.tts.qwen3_tts.voice}
        options={pocketTtsVoiceOptions}
        defaultToFirst={true}
        onchange={markDirty}
      />
    </label>
    <p class="hint">
      Add your own: a 3–10 second <code>.wav</code> of one speaker in the voice folder. A
      <code>.txt</code> file of the same name holding exactly what is said in it (e.g.
      <code>me.txt</code> next to <code>me.wav</code>) gives a much closer copy; without one, only the
      speaker's timbre is used.
    </p>

    <div class="field">
      <span>Shared Voice Folder (leave blank for default)</span>
      <input
        type="text"
        bind:value={cfg.tts.qwen3_tts.voice_dir}
        onchange={() => { markDirty(); validatePocketTtsVoiceDir(cfg.tts.qwen3_tts.voice_dir); }}
      />
    </div>
    <p class="hint">Default directory: <code>~/.local/share/voxctrl/cloned-tts-voices/</code></p>
    <AddOwnVoice voiceDir={cfg.tts.qwen3_tts.voice_dir ?? ""} server={voiceServer} onadded={ownVoiceAdded} />

    <label class="field col">
      <span class="field-title">Language</span>
      <CustomSelect bind:value={cfg.tts.qwen3_tts.language} options={qwenLanguageOptions} onchange={markDirty} />
    </label>
    <p class="hint">Any voice can speak any of the ten languages. Write the text in the language you pick.</p>

    <div class="vx-model-bar">
      {#if qwenChecking}
        <span class="model-state muted"><span class="vx-spinner" aria-hidden="true"></span> Checking local model files…</span>
      {:else if qwenDownloading}
        <span class="model-state accent"><span class="vx-spinner" aria-hidden="true"></span> Downloading the Qwen3-TTS model from HuggingFace (2.0 GB)…</span>
      {:else}
        <span class="model-state" class:good={qwenReady} class:bad={!qwenReady}>
          <VxIcon name={qwenReady ? "check" : "alert"} size={15} />
          {qwenReady ? "Model weights downloaded and ready" : "Model files missing"}
        </span>
        <button
          type="button"
          class={qwenReady ? "vx-btn vx-sm" : "vx-btn vx-primary vx-sm"}
          onclick={downloadQwen3Tts}
          disabled={qwenReady || qwenDownloading}
        >
          {#if qwenReady}
            Downloaded
          {:else}
            <VxIcon name="download" size={14} /> Download
          {/if}
        </button>
      {/if}
    </div>
    <p class="hint">
      Slow on the CPU: on a four-core machine a 5 second reply takes about 13 seconds to make, and the whole
      reply is made before it starts playing. Turn on the GPU (Vulkan) if you have one. Uses about 3.5 GB of
      memory. Needs glibc 2.43 or newer, like every audio.cpp engine.
    </p>

    <div class="field">
      <span>Model directory (leave blank for default)</span>
      <input type="text" bind:value={cfg.tts.qwen3_tts.model_dir} onchange={markDirty} />
    </div>
    <p class="hint">Default directory: <code>~/.local/share/voxctrl/models/qwen3-tts/</code></p>

    <label class="field">
      <span>Pre-warm on startup</span>
      <input type="checkbox" bind:checked={cfg.tts.qwen3_tts.prewarm} onchange={markDirty} />
    </label>
    <p class="hint">Loads the model at startup so the first reply doesn't pay the load cost.</p>
  </div>
  {/if}

  <!-- ── Reverb-TTS section ─────────────────────────────────────────────── -->
  {#if cfg.tts.engine === "reverb"}
  <div class="field-group">
    <h3>Reverb-TTS Voice</h3>

    <div class="vx-banner warn">
      <VxIcon name="alert" size={16} />
      <div class="banner-copy">
        <strong>Non-Commercial License Warning</strong>
        <p>
          Reverb-TTS model weights by Software Mansion are released under <strong>CC BY-NC 4.0</strong>:
          non-commercial use only, with attribution. The bundled Higgs Audio v2 codec is under the Boson
          Higgs Audio 2 Community License. Clone only voices you have the right to use.
        </p>
      </div>
    </div>

    {#if !reverbRuntimeOk}
      <div class="vx-banner warn">
        <VxIcon name="alert" size={16} />
        <div class="banner-copy">
          <strong>Needs an audio.cpp server with Reverb-TTS</strong>
          <p>
            No audio.cpp release includes Reverb-TTS yet. Build <code>audiocpp_server</code> from the
            <code>reverb-tts</code> branch and enter its path under <strong>audio.cpp server</strong> below.
            See docs/tts.md for the build steps.
          </p>
        </div>
      </div>
    {/if}

    <label class="field col">
      <span class="field-title">Voice source</span>
      <CustomSelect
        bind:value={cfg.tts.reverb.voice_mode}
        options={reverbVoiceModeOptions}
        onchange={onReverbVoiceModeChanged}
      />
    </label>

    {#if cfg.tts.reverb.voice_mode === "clone"}
      <label class="field col">
        <span class="field-title">Cloned Voice Reference Clip</span>
        <CustomSelect
          bind:value={cfg.tts.reverb.cloned_voice}
          options={pocketTtsVoiceOptions}
          defaultToFirst={true}
          onchange={markDirty}
        />
      </label>

      <div class="field">
        <span>Shared Voice Folder (leave blank for default)</span>
        <input
          type="text"
          bind:value={cfg.tts.reverb.voice_dir}
          onchange={() => { markDirty(); validatePocketTtsVoiceDir(cfg.tts.reverb.voice_dir); }}
        />
      </div>
      <p class="hint">Default directory: <code>~/.local/share/voxctrl/cloned-tts-voices/</code></p>
      <AddOwnVoice voiceDir={cfg.tts.reverb.voice_dir ?? ""} server={voiceServer} transcriptRequired={true} onadded={ownVoiceAdded} />

      <div class="vx-banner warn">
        <VxIcon name="alert" size={16} />
        <div class="banner-copy">
          <strong>Voice Cloning Transcript Required</strong>
          <p>
            Reverb-TTS clones from a short clip of one speaker (3–10 seconds works best) and needs a
            matching text file (e.g. <code>voice_name.txt</code> next to <code>voice_name.wav</code>)
            containing exactly what is spoken in it. Only clone voices you have permission to use.
          </p>
        </div>
      </div>
    {:else}
      <label class="field col">
        <span class="field-title">Built-in voice</span>
        <CustomSelect
          bind:value={cfg.tts.reverb.voice}
          options={reverbVoiceOptions}
          onchange={markDirty}
        />
      </label>
    {/if}

    <label class="field col">
      <span class="field-title">Language</span>
      <CustomSelect
        bind:value={cfg.tts.reverb.language}
        options={reverbLanguageOptions}
        onchange={markDirty}
      />
    </label>
    <p class="hint">
      Any voice can speak any of the seven languages; it sounds most natural in its own. Write the
      text in the language you pick.
    </p>

    <div class="vx-model-bar">
      {#if reverbChecking}
        <span class="model-state muted"><span class="vx-spinner" aria-hidden="true"></span> Checking local model files…</span>
      {:else if reverbDownloading}
        <span class="model-state accent"><span class="vx-spinner" aria-hidden="true"></span> Downloading Reverb-TTS from HuggingFace (875 MB)…</span>
      {:else}
        <span class="model-state" class:good={reverbReady} class:bad={!reverbReady}>
          <VxIcon name={reverbReady ? "check" : "alert"} size={15} />
          {reverbReady && reverbRuntimeOk
            ? "Model downloaded and ready"
            : reverbReady
            ? "Model downloaded (set the audio.cpp server below to use it)"
            : "Model file missing"}
        </span>
        <button
          type="button"
          class={reverbReady ? "vx-btn vx-sm" : "vx-btn vx-primary vx-sm"}
          onclick={downloadReverb}
          disabled={reverbReady || reverbDownloading}
        >
          {#if reverbReady}
            Downloaded
          {:else}
            <VxIcon name="download" size={14} /> Download
          {/if}
        </button>
      {/if}
    </div>

    <p class="hint">
      Reverb-TTS is a 297M-parameter model run through audio.cpp — no HuggingFace token required.
      It uses about 2 GB of RAM (or VRAM with the GPU on) and is fast on CPU, CUDA and Vulkan.
    </p>

    <div class="field">
      <span>audio.cpp server (leave blank for the one VoxCtrl manages)</span>
      <input
        type="text"
        bind:value={cfg.tts.audiocpp_server}
        placeholder="~/src/audio.cpp/build/bin/audiocpp_server"
        onchange={() => { markDirty(); checkReverbReady(); }}
      />
    </div>
    <p class="hint">
      Used by every audio.cpp engine (Pocket-TTS, Breeze-TTS-2, VoxCPM2, Kitten TTS 2, Reverb-TTS, Qwen3-TTS)
      while it is set.
    </p>

    <div class="field">
      <span>Model directory (leave blank for default)</span>
      <input
        type="text"
        bind:value={cfg.tts.reverb.model_dir}
        onchange={() => { markDirty(); checkReverbReady(); }}
      />
    </div>
    <p class="hint">Default directory: <code>~/.local/share/voxctrl/models/reverb-tts/</code></p>

    <label class="field">
      <span>Pre-warm on startup</span>
      <input type="checkbox" bind:checked={cfg.tts.reverb.prewarm} onchange={markDirty} />
    </label>
    <p class="hint">Loads the model at startup so the first reply doesn't pay the load cost.</p>
  </div>
  {/if}

  {#if cfg.tts.engine === "neutts"}
    <NeuTtsVoice bind:cfg info={neutts} server={voiceServer} onchange={markDirty} bind:problem={neuttsProblem} />
  {/if}

  <!-- ── Kitten TTS 2 section ───────────────────────────────────────────── -->
  {#if cfg.tts.engine === "kitten_tts_2"}
  <div class="field-group">
    <h3>Kitten TTS 2 Voice</h3>

    <div class="vx-banner warn">
      <VxIcon name="alert" size={16} />
      <div class="banner-copy">
        <strong>Model License: Stellon Labs Community License</strong>
        <p>
          Kitten TTS 2 model weights are not covered by VoxCtrl's MIT license. Personal, research and
          non-commercial use are free. Commercial use requires registering with Stellon Labs, and the
          free grant ends above USD $1M in annual revenue or total funding. Audio it produces may not
          be used to train or improve other models. <strong>Powered by Stellon Labs.</strong>
        </p>
      </div>
    </div>

    <label class="field col">
      <span class="field-title">Voice source</span>
      <CustomSelect
        bind:value={cfg.tts.kitten_tts_2.voice_mode}
        options={kittenVoiceModeOptions}
        onchange={onKittenVoiceModeChanged}
      />
    </label>

    {#if cfg.tts.kitten_tts_2.voice_mode === "clone"}
      <label class="field col">
        <span class="field-title">Cloned Voice Reference Clip</span>
        <CustomSelect
          bind:value={cfg.tts.kitten_tts_2.cloned_voice}
          options={pocketTtsVoiceOptions}
          defaultToFirst={true}
          onchange={markDirty}
        />
      </label>

      <div class="field">
        <span>Shared Voice Folder (leave blank for default)</span>
        <input
          type="text"
          bind:value={cfg.tts.kitten_tts_2.voice_dir}
          onchange={() => { markDirty(); validatePocketTtsVoiceDir(cfg.tts.kitten_tts_2.voice_dir); }}
        />
      </div>
      <p class="hint">Default directory: <code>~/.local/share/voxctrl/cloned-tts-voices/</code></p>
      <AddOwnVoice voiceDir={cfg.tts.kitten_tts_2.voice_dir ?? ""} server={voiceServer} transcriptRequired={true} onadded={ownVoiceAdded} />

      <div class="vx-banner warn">
        <VxIcon name="alert" size={16} />
        <div class="banner-copy">
          <strong>Voice Cloning Transcript Required</strong>
          <p>
            Kitten TTS 2 clones from a 1–30 second clip of one speaker and needs a matching text file
            (e.g. <code>voice_name.txt</code> next to <code>voice_name.wav</code>) containing exactly
            what is spoken in it. Use a clean clip without long pauses. Only clone voices you have
            permission to use.
          </p>
        </div>
      </div>
    {:else}
      <label class="field col">
        <span class="field-title">Built-in voice</span>
        <CustomSelect
          bind:value={cfg.tts.kitten_tts_2.voice}
          options={kittenVoiceOptions}
          onchange={markDirty}
        />
      </label>
      <div class="field">
        <span>Or type a voice name</span>
        <input type="text" bind:value={cfg.tts.kitten_tts_2.voice} onchange={markDirty} placeholder="Bruno" />
      </div>
      <p class="hint">
        The language-named voices (German, Spanish, Hindi, …) are how you speak other languages —
        write the text in that language. Names are case-sensitive.
      </p>
    {/if}

    <label class="field col">
      <span class="field-title">Delivery</span>
      <CustomSelect
        bind:value={cfg.tts.kitten_tts_2.preset}
        options={kittenPresetOptions}
        onchange={markDirty}
      />
    </label>
    <p class="hint">
      Text may start with an emotion tag such as <code>[excited]</code>, <code>[sad]</code> or
      <code>[tender]</code>, and include <code>&lt;sigh&gt;</code> or <code>&lt;laugh&gt;</code>.
      Kitten treats them as hints, not guarantees.
    </p>

    <div class="vx-model-bar">
      {#if kittenChecking}
        <span class="model-state muted"><span class="vx-spinner" aria-hidden="true"></span> Checking local model files…</span>
      {:else if kittenDownloading}
        <span class="model-state accent"><span class="vx-spinner" aria-hidden="true"></span> Downloading Kitten TTS 2 model weights from HuggingFace (3.3 GB)…</span>
      {:else}
        <span class="model-state" class:good={kittenReady} class:bad={!kittenReady}>
          <VxIcon name={kittenReady ? "check" : "alert"} size={15} />
          {kittenReady ? "Model weights downloaded and ready" : "Model files missing (or the audio.cpp runtime needs installing or updating)"}
        </span>
        <button
          type="button"
          class={kittenReady ? "vx-btn vx-sm" : "vx-btn vx-primary vx-sm"}
          onclick={downloadKittenTts2}
          disabled={kittenReady || kittenDownloading}
        >
          {#if kittenReady}
            Downloaded
          {:else}
            <VxIcon name="download" size={14} /> Download
          {/if}
        </button>
      {/if}
    </div>

    <p class="hint">
      Kitten TTS 2 runs through the audio.cpp engine — no HuggingFace token required. It is a
      1.7B-parameter model: expect several GB of RAM (or VRAM with the GPU on). audio.cpp has
      validated it on CPU and NVIDIA CUDA; the Vulkan GPU path is still experimental.
    </p>

    <div class="field">
      <span>Model directory (leave blank for default)</span>
      <input
        type="text"
        bind:value={cfg.tts.kitten_tts_2.model_dir}
        onchange={() => { markDirty(); checkKittenReady(); }}
      />
    </div>
    <p class="hint">Default directory: <code>~/.local/share/voxctrl/models/kitten-tts-2/</code></p>

    <label class="field">
      <span>Pre-warm on startup</span>
      <input type="checkbox" bind:checked={cfg.tts.kitten_tts_2.prewarm} onchange={markDirty} />
    </label>
    <p class="hint">Loads the model at startup so the first reply doesn't pay the load cost.</p>
  </div>
  {/if}

  <!-- ── Breeze-TTS-2 section ───────────────────────────────────────────── -->
  {#if cfg.tts.engine === "breeze_tts_2"}
  <div class="field-group">
    <h3>Breeze-TTS-2 Voice</h3>

    <div class="vx-banner warn">
      <VxIcon name="alert" size={16} />
      <div class="banner-copy">
        <strong>Non-Commercial License Warning</strong>
        <p>
          Breeze-TTS-2 model weights are released under the <strong>BreezeBlue Research and Non-Commercial License</strong>.
          Commercial use requires a personal or commercial license directly from the creator (RESONIA, INC.).
        </p>
      </div>
    </div>

    <p class="hint">
      Voice Design (prompt-based) isn't offered here: it doesn't reliably apply the described
      voice and quality suffers compared to Voice Cloning below, which works correctly.
    </p>

    <label class="field col">
      <span class="field-title">Cloned Voice Reference Clip</span>
      <CustomSelect
        bind:value={cfg.tts.breeze_tts_2.cloned_voice}
        options={pocketTtsVoiceOptions}
        defaultToFirst={true}
        onchange={markDirty}
      />
    </label>

    <div class="field">
      <span>Shared Voice Folder (leave blank for default)</span>
      <input
        type="text"
        bind:value={cfg.tts.breeze_tts_2.voice_dir}
        onchange={() => { markDirty(); validatePocketTtsVoiceDir(cfg.tts.breeze_tts_2.voice_dir); }}
      />
    </div>
    <p class="hint">Default directory: <code>~/.local/share/voxctrl/cloned-tts-voices/</code></p>
    <AddOwnVoice voiceDir={cfg.tts.breeze_tts_2.voice_dir ?? ""} server={voiceServer} transcriptRequired={true} onadded={ownVoiceAdded} />

    <div class="vx-banner warn">
      <VxIcon name="alert" size={16} />
      <div class="banner-copy">
        <strong>Voice Cloning Transcript Required</strong>
        <p>
          Unlike Pocket-TTS and VoxCPM2, Breeze-TTS-2 cannot clone a voice without a transcript.
          Drop reference <code>.wav</code> audio files into your shared voice folder along with a
          matching text file (e.g. <code>voice_name.txt</code>) containing exactly what is spoken
          in the audio — cloning fails without one.
        </p>
      </div>
    </div>

    <div class="vx-model-bar">
      {#if breezeChecking}
        <span class="model-state muted"><span class="vx-spinner" aria-hidden="true"></span> Checking local model files…</span>
      {:else if breezeDownloading}
        <span class="model-state accent"><span class="vx-spinner" aria-hidden="true"></span> Downloading Breeze-TTS-2 model weights from HuggingFace…</span>
      {:else}
        <span class="model-state" class:good={breezeReady} class:bad={!breezeReady}>
          <VxIcon name={breezeReady ? "check" : "alert"} size={15} />
          {breezeReady ? "Model weights downloaded and ready" : "Model files missing"}
        </span>
        <button
          type="button"
          class={breezeReady ? "vx-btn vx-sm" : "vx-btn vx-primary vx-sm"}
          onclick={downloadBreezeTts2}
          disabled={breezeReady || breezeDownloading}
        >
          {#if breezeReady}
            Downloaded
          {:else}
            <VxIcon name="download" size={14} /> Download
          {/if}
        </button>
      {/if}
    </div>

    <p class="hint">
      Breeze-TTS-2 runs through the audio.cpp engine, which downloads the model on its first use
      here — no HuggingFace token required.
    </p>

    <div class="field">
      <span>Model directory (leave blank for default)</span>
      <input
        type="text"
        bind:value={cfg.tts.breeze_tts_2.model_dir}
        onchange={markDirty}
      />
    </div>
    <p class="hint">Default directory: <code>~/.local/share/voxctrl/models/breeze-tts-2/</code></p>

    <label class="field">
      <span>Pre-warm on startup</span>
      <input type="checkbox" bind:checked={cfg.tts.breeze_tts_2.prewarm} onchange={markDirty} />
    </label>
    <p class="hint">Loads the model at startup so the first reply doesn't pay the load cost.</p>
  </div>
  {/if}

  <!-- ── Pocket-TTS section ─────────────────────────────────────────────── -->
  {#if cfg.tts.engine === "pocket_tts"}
  <div class="field-group">
    <h3>Pocket-TTS Voice</h3>
    <label class="field col">
      <span class="field-title">Voice</span>
      <CustomSelect
        bind:value={cfg.tts.pocket_tts.voice}
        options={pocketTtsVoiceOptions}
        defaultToFirst={true}
        onchange={onPocketTtsVoiceChanged}
      />
    </label>

    <div class="vx-model-bar">
      {#if pocketTtsChecking}
        <span class="model-state muted"><span class="vx-spinner" aria-hidden="true"></span> Checking local model files…</span>
      {:else if pocketTtsDownloading}
        <span class="model-state accent"><span class="vx-spinner" aria-hidden="true"></span> Downloading Pocket-TTS model &amp; voice clip (may take a few minutes)…</span>
      {:else}
        <span class="model-state" class:good={pocketTtsReady} class:bad={!pocketTtsReady}>
          <VxIcon name={pocketTtsReady ? "check" : "alert"} size={15} />
          {pocketTtsReady ? "Model and voice clip downloaded and ready" : "Model files missing"}
        </span>
        <button
          type="button"
          class={pocketTtsReady ? "vx-btn vx-sm" : "vx-btn vx-primary vx-sm"}
          onclick={downloadPocketTts}
          disabled={pocketTtsReady || pocketTtsDownloading}
        >
          {#if pocketTtsReady}
            Downloaded
          {:else}
            <VxIcon name="download" size={14} /> Download
          {/if}
        </button>
      {/if}
    </div>

    <p class="hint">
      Pocket-TTS runs through the audio.cpp engine, which downloads the model and voice clip on
      their first use here — no HuggingFace token required.
    </p>

    <div class="field">
      <span>Custom voice directory (leave blank for default)</span>
      <input
        type="text"
        bind:value={cfg.tts.pocket_tts.voice_dir}
        onchange={onPocketTtsVoiceDirChange}
        onblur={validatePocketTtsVoiceDir}
        onkeydown={onPocketTtsVoiceDirKeydown}
        class:field-input-error={!!pocketTtsVoiceDirError}
      />
    </div>
    {#if pocketTtsVoiceDirError}
      <p class="field-error-msg">{pocketTtsVoiceDirError}</p>
    {/if}
    <p class="hint">
      Drop a <code>.wav</code> reference clip into this folder to add it to the voice list —
      the filename (without extension) becomes the voice's id, e.g. <code>narrator.wav</code> adds
      "Narrator (Custom)". Naming a clip after a built-in voice (e.g. <code>alba.wav</code>) replaces
      that voice's reference clip. Default: <code>~/.local/share/voxctrl/cloned-tts-voices/</code>
    </p>
    <AddOwnVoice voiceDir={cfg.tts.pocket_tts.voice_dir ?? ""} server={voiceServer} onadded={ownVoiceAdded} />

    <label class="field">
      <span>Pre-warm on startup</span>
      <input type="checkbox" bind:checked={cfg.tts.pocket_tts.prewarm} onchange={markDirty} />
    </label>
    <p class="hint">Loads the model at startup so the first reply doesn't pay the load cost.</p>
  </div>
  {/if}

  {#if cfg.tts.engine === "phonon"}
  <div class="field-group">
    <h3>{managed ? "Voice" : "Phonon"}</h3>
    {#if managed}
    <p class="hint">
      Replies are spoken on this computer with Gradium's Phonon model, so no reply audio is sent over the
      network. Hosted mode downloads it (about 65 MB) by itself; until it is here, the service speaks.
    </p>
    {/if}
    <p class="hint">
      Gradium's 31M-parameter English model, run inside VoxCtrl on the CPU. It starts speaking
      in about a tenth of a second and needs no GPU and no helper program. The model and its
      voices are Apache 2.0.
    </p>

    {#if !phononCompiled}
      <div class="vx-banner bad">
        <VxIcon name="alert" size={16} />
        <div class="banner-copy">
          <strong>This build cannot run this engine.</strong>
          <p>It was made without the <code>phonon</code> feature of <code>voxctrl-tts</code>.</p>
        </div>
      </div>
    {/if}

    <div class="vx-model-bar">
      {#if phononChecking}
        <span class="model-state muted"><span class="vx-spinner" aria-hidden="true"></span> Checking local model files…</span>
      {:else if phononDownloading}
        <span class="model-state accent"><span class="vx-spinner" aria-hidden="true"></span> Downloading Phonon (~65 MB)…</span>
      {:else}
        <span class="model-state" class:good={phononReady} class:bad={!phononReady}>
          <VxIcon name={phononReady ? "check" : "alert"} size={15} />
          {phononReady ? "Model downloaded and ready" : "Model files missing"}
        </span>
        <button
          type="button"
          class={phononReady ? "vx-btn vx-sm" : "vx-btn vx-primary vx-sm"}
          onclick={downloadPhonon}
          disabled={phononReady || phononDownloading}
        >
          {#if phononReady}
            Downloaded
          {:else}
            <VxIcon name="download" size={14} /> Download
          {/if}
        </button>
      {/if}
    </div>

    {#if phononError}
      <div class="vx-banner bad" role="alert">
        <VxIcon name="alert" size={15} />
        <pre class="inline-pre">{phononError}</pre>
      </div>
    {/if}

    <label class="field">
      <span>Voice</span>
      <select bind:value={cfg.tts.phonon.voice} onchange={managed ? chooseAccountVoice : markDirty} data-testid="phonon-voice">
        <option value="default">Model default</option>
        {#if managed && accountVoices.length}
          <optgroup label="Your voices">
            {#each accountVoices as v (v.id)}
              <option value={v.setting}>{v.name}</option>
            {/each}
          </optgroup>
        {/if}
        {#each phononVoices as v (v.name)}
          <option value={v.name}>{v.name} ({v.accent} {v.gender})</option>
        {/each}
      </select>
    </label>
    {#if managed}
      <p class="hint">Your pick is kept with your account, so VoxCtrl Keys speaks in it too.</p>
      {#if selectedOwnVoice}
        <div class="row">
          <button type="button" class="vx-btn vx-sm" onclick={() => removeOwnVoice(selectedOwnVoice.id)}>
            Remove {selectedOwnVoice.name}
          </button>
        </div>
      {/if}
      {#if accountCloning}
        <div class="add-voice" data-testid="make-own-voice">
          <span class="field-title">Make a voice from a recording</span>
          <p class="hint">
            A clean 10-20 second recording of one person speaking English, without music. It is sent to your
            account once, made into a voice by Gradium, and not kept; the voice then speaks on this computer.
            {#if accountVoiceMax}You can keep up to {accountVoiceMax}.{/if}
          </p>
          <div class="row">
            <button type="button" class="vx-btn vx-sm" onclick={pickOwnClip}>
              <VxIcon name="upload" size={13} /> {ownClipPath ? "Choose another recording" : "Choose a recording"}
            </button>
            {#if ownClipPath}<code class="clip-path">{ownClipPath.split(/[\\/]/).pop()}</code>{/if}
          </div>
          {#if ownClipPath}
            <label class="field col">
              <span class="field-title">Name</span>
              <input type="text" maxlength="40" bind:value={ownClipName} placeholder="My voice" />
            </label>
            <label class="field">
              <span>This is my voice, or the speaker agreed to it being copied</span>
              <input type="checkbox" bind:checked={ownClipConsent} />
            </label>
            <div class="row">
              <button
                type="button"
                class="vx-btn vx-primary vx-sm"
                onclick={makeOwnVoice}
                disabled={makingVoice || !ownClipName.trim() || !ownClipConsent}
              >
                {#if makingVoice}<span class="vx-spinner" aria-hidden="true"></span> Making the voice…{:else}Make voice{/if}
              </button>
            </div>
          {/if}
        </div>
      {:else}
        <p class="hint" data-testid="phonon-no-voice-making">
          Making a Phonon voice from a recording is not switched on for your account yet. To speak in a voice of
          your own now, pick a voice-cloning engine above, such as Pocket-TTS, and add your clip there.
        </p>
      {/if}
      {#if accountVoiceNote}
        <div class="vx-banner" class:good={accountVoiceNote.ok} class:bad={!accountVoiceNote.ok} role="status">
          <VxIcon name={accountVoiceNote.ok ? "check" : "alert"} size={15} />
          <span>{accountVoiceNote.text}</span>
        </div>
      {/if}
    {:else}
      <p class="hint">A voice is downloaded (about 250 KB) the first time it speaks.</p>
    {/if}

    <label class="field">
      <span>CPU threads (0 = automatic)</span>
      <input type="number" min="0" max="16" step="1" bind:value={cfg.tts.phonon.threads} onchange={markDirty} />
    </label>
    <p class="hint">Automatic uses two, which measured faster than four. Takes effect when the model next loads.</p>

    <label class="field">
      <span>Pre-warm on startup</span>
      <input type="checkbox" bind:checked={cfg.tts.phonon.prewarm} onchange={markDirty} />
    </label>
    <p class="hint">Loads the model at startup so the first reply doesn't pay the load cost.</p>

    {#if !managed}
    <div class="field">
      <span>Model directory (leave blank for default)</span>
      <input
        type="text"
        bind:value={cfg.tts.phonon.model_dir}
        onchange={() => { markDirty(); checkPhononReady(); }}
      />
    </div>
    <p class="hint">Default: <code>~/.local/share/voxctrl/models/phonon-31m-en/</code></p>
    {/if}
  </div>
  {/if}

  {#if cfg.tts.engine === "inflect_micro"}
  <div class="field-group">
    <h3>Inflect Micro</h3>
    <p class="hint">
      A 9.4M-parameter VITS model (38 MB) with a single fixed English voice at 24 kHz, so
      there is no voice to choose. Needs <code>espeak-ng</code> installed for phonemization.
    </p>

    {#if !inflectAvailable}
      <div class="vx-banner bad">
        <VxIcon name="alert" size={16} />
        <div class="banner-copy">
          <strong>This build cannot run this engine.</strong>
          <p>
            The ONNX half is behind an opt-in cargo feature, so Test TTS stays disabled until the app is rebuilt with it:
            <br /><code>npm run tauri dev -- --features inflect-micro</code>
            <br /><code>npm run tauri build -- --features inflect-micro</code>
            <br />The <code>--</code> is required, or npm consumes the flag itself. Downloading the model works either way — only synthesis needs the feature.
          </p>
        </div>
      </div>
    {/if}

    <div class="vx-model-bar">
      {#if inflectChecking}
        <span class="model-state muted"><span class="vx-spinner" aria-hidden="true"></span> Checking local model files…</span>
      {:else if inflectDownloading}
        <span class="model-state accent"><span class="vx-spinner" aria-hidden="true"></span> Downloading Inflect-Micro-v2 model (~38 MB)…</span>
      {:else}
        <span class="model-state" class:good={inflectReady} class:bad={!inflectReady}>
          <VxIcon name={inflectReady ? "check" : "alert"} size={15} />
          {inflectReady ? "Model downloaded and ready" : "Model files missing"}
        </span>
        <button
          type="button"
          class={inflectReady ? "vx-btn vx-sm" : "vx-btn vx-primary vx-sm"}
          onclick={downloadInflect}
          disabled={inflectReady || inflectDownloading}
        >
          {#if inflectReady}
            Downloaded
          {:else}
            <VxIcon name="download" size={14} /> Download
          {/if}
        </button>
      {/if}
    </div>

    {#if inflectError}
      <div class="vx-banner bad" role="alert">
        <VxIcon name="alert" size={15} />
        <pre class="inline-pre">{inflectError}</pre>
      </div>
    {/if}

    <div class="vx-grid-2">
      <label class="field">
        <span>Sampling seed</span>
        <input
          type="number"
          min="0"
          step="1"
          bind:value={cfg.tts.inflect_micro.seed}
          onchange={onInflectSettingChanged}
        />
      </label>
      <label class="field">
        <span>Variation (0.0 – 1.0)</span>
        <input
          type="number"
          min="0"
          max="1"
          step="0.01"
          bind:value={cfg.tts.inflect_micro.noise_scale}
          onchange={onInflectSettingChanged}
        />
      </label>
    </div>
    <p class="hint">
      The model is deterministic for a fixed seed. Higher variation gives more expressive but less predictable delivery (default 0.667).
    </p>

    <label class="field">
      <span>Pre-warm on startup</span>
      <input
        type="checkbox"
        bind:checked={cfg.tts.inflect_micro.prewarm}
        onchange={onInflectSettingChanged}
      />
    </label>
    <p class="hint">
      Loads the ONNX graphs at launch so the first spoken response has no load delay.
    </p>

    <div class="field">
      <span>Model directory (leave blank for default)</span>
      <input
        type="text"
        bind:value={cfg.tts.inflect_micro.model_dir}
        onchange={onInflectSettingChanged}
      />
    </div>
    <p class="hint">
      Point this at an existing copy of the model to skip downloading. Default:
      <code>~/.local/share/voxctrl/models/inflect-micro/</code>
    </p>

    <div class="field">
      <span>Model diagnostics</span>
      <button type="button" class="vx-btn vx-sm" onclick={inspectInflect} disabled={!inflectReady || inflectInspecting}>
        <VxIcon name="search" size={13} /> {inflectInspecting ? "Inspecting…" : "Inspect graphs"}
      </button>
    </div>
    <p class="hint">
      Reports the tensor names the downloaded export declares. Useful if synthesis fails with a
      message about an input that could not be mapped.
    </p>
    {#if inflectSignature}
      <pre class="vx-code">{inflectSignature}</pre>
    {/if}
  </div>
  {/if}

  <!-- ── Model memory section ───────────────────────────────────────────── -->
  {#if !managed || ownEngine}
  <div class="field-group">
    <h3>Model Memory</h3>
    <label class="field col">
      <span class="field-title">When TTS is enabled</span>
      <CustomSelect bind:value={cfg.tts.memory_mode} options={memoryModeOptions} onchange={onMemoryModeChanged} />
    </label>

    {#if cfg.tts.memory_mode === "on_demand"}
      <label class="field">
        <span>Unload after (minutes idle)</span>
        <input
          type="number"
          min="1"
          max="480"
          step="1"
          value={idleMinutes}
          onchange={onIdleMinutesChange}
          class="idle-minutes-input"
        />
      </label>
      <p class="hint">
        The model is loaded the moment VoxCtrl knows it will be needed — as soon as you start
        dictating to a target that speaks — and stays primed while you keep using it. The
        countdown restarts on every use, so it only unloads after {idleMinutes}
        {idleMinutes === 1 ? "minute" : "minutes"} of no speech. The first reply after an
        unload takes a few seconds longer while the model loads again.
      </p>
    {:else}
      <p class="hint">
        The model stays in memory for the whole session — the fastest possible response, at
        the cost of holding its memory even while TTS sits unused.
      </p>
    {/if}
  </div>

  <!-- ── Relocated Hugging Face Access Token ────────────────────────────── -->
  <div class="field-group">
    <div class="field-label-row">
      <h3>Hugging Face Downloads</h3>
      {#if hfFromEnv}
        <span class="vx-pill good"><VxIcon name="check" size={12} /> HF_TOKEN set</span>
      {/if}
    </div>
    <label class="field">
      <span>Hugging Face Access Token (optional)</span>
      <input
        type="password"
        value={hfTokenShown}
        placeholder={hfFromEnv ? "Using HF_TOKEN environment variable" : "hf_…"}
        readonly={hfFromEnv}
        oninput={onHfTokenChanged}
      />
    </label>
    <p class="hint">
      Optional read token used when downloading large TTS models from Hugging Face (e.g. VoxCPM2)
      to avoid anonymous rate limits.
      {#if hfFromEnv}
        Currently overridden by the <code>HF_TOKEN</code> environment variable in your shell.
      {:else}
        Synced with the Setup Wizard and stored locally in your config file.
      {/if}
    </p>
  </div>
  {/if}

  <div class="field-group">
    <h3>Playback</h3>
    <label class="field">
      <span>Show response overlay</span>
      <input type="checkbox" bind:checked={cfg.tts.response_overlay} onchange={markDirty} />
    </label>

    <div class="stop-key-block">
      <span class="vx-label">Stop Key Bind</span>
      <p class="hint">Press a key combo to immediately stop TTS playback — works even when this window is hidden.</p>
      <StopKeyRecorder bind:keys={cfg.tts.stop_key} onchange={markDirty} />
    </div>
  </div>

  <KeyValueListEditor
    class="mt-4"
    bind:value={cfg.tts.snippets}
    onchange={markDirty}
    title="TTS Snippets (Pronunciation Guide)"
    hint={'Type a word (e.g. "voxctrl") → its spoken expansion/pronunciation (e.g. "vox control"). Only affects speech playback.'}
    addLabel="Add Pronunciation"
    keyPlaceholder="Word / Abbreviation"
    valuePlaceholder="Spoken pronunciation"
    emptyText="No pronunciation snippets defined."
  />
</section>

<style>
  .add-voice {
    display: flex;
    flex-direction: column;
    gap: 8px;
    margin-top: 12px;
    padding-top: 12px;
    border-top: 1px solid var(--vx-line, rgba(255, 255, 255, 0.08));
  }
  .clip-path {
    font-size: 12px;
    opacity: 0.8;
  }
  .row {
    display: flex;
    gap: 8px;
    margin-top: 8px;
    flex-wrap: wrap;
  }

  .tts-test-row {
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 12px;
    flex-wrap: wrap;
    margin-top: 8px;
  }

  .tts-error-msg {
    margin-top: 10px;
    word-break: break-word;
  }

  .idle-minutes-input {
    max-width: 96px;
    text-align: right;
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

  .inline-pre {
    margin: 0;
    white-space: pre-wrap;
    overflow-x: auto;
    font-family: var(--vx-mono);
    font-size: 12px;
  }

  .field-input-error {
    border-color: var(--vx-bad) !important;
  }

  .field-error-msg {
    margin: -4px 0 8px;
    font-size: 12px;
    color: var(--vx-bad);
  }

  .range-input {
    width: 100%;
    max-width: 240px;
  }

  .run-speed-container {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    background: var(--vx-bg-0);
    border: 1px solid var(--vx-line);
    border-radius: var(--vx-r-sm);
    padding: 5px 10px;
    font-size: 12px;
  }

  .run-speed-label {
    color: var(--vx-txt-2);
    font-family: var(--vx-mono);
    font-size: 10px;
    text-transform: uppercase;
    letter-spacing: 0.06em;
  }

  .run-speed-value {
    color: var(--vx-cyan-0);
    font-family: var(--vx-mono);
    font-weight: 600;
  }

  .run-speed-value.counting {
    color: var(--vx-gold-1);
  }

  .stop-key-block {
    border-top: 1px solid var(--vx-line-subtle);
    padding-top: 14px;
    margin-top: 8px;
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .stop-key-block .hint {
    margin: 0 0 4px;
  }
</style>
