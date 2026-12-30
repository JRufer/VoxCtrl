<script lang="ts">
  import { onMount } from "svelte";
  import { getVersion } from "@tauri-apps/api/app";
  import { invoke } from "@tauri-apps/api/core";
  import appIcon from "../../assets/voxctrl.gif";
  import { system } from "../system.svelte";
  import VxIcon from "../ui/VxIcon.svelte";

  let version = $state("0.1.0");
  let customOverlaysDir = $state("");
  let clonedTtsVoicesDir = $state("");

  onMount(async () => {
    void system.load();
    try {
      version = await getVersion();
    } catch (e) {
      console.error("Failed to fetch app version:", e);
    }
    try {
      customOverlaysDir = await invoke<string>("get_custom_overlays_dir");
    } catch (e) {
      console.error("Failed to fetch custom overlays directory:", e);
    }
    try {
      clonedTtsVoicesDir = await invoke<string>("get_cloned_tts_voices_dir");
    } catch (e) {
      console.error("Failed to fetch cloned TTS voices directory:", e);
    }
  });
</script>

<section>
  <div class="vx-page-head">
    <div>
      <span class="vx-eyebrow">// system · about</span>
      <h2 class="vx-page-title">About VoxCtrl</h2>
    </div>
    <a class="vx-btn" href="https://github.com/jrufer/voxctrl" target="_blank" rel="noreferrer">
      <VxIcon name="external" size={14} /> GitHub Repository
    </a>
  </div>

  <div class="vx-card selected hero-card">
    <div class="hero-logo-wrap">
      <img src={appIcon} class="logo" alt="VoxCtrl Logo" />
    </div>
    <div class="hero-copy">
      <div class="hero-title-row">
        <span class="hero-wordmark">vox<span>ctrl</span></span>
        <span class="vx-pill cyan">v{version} · Rust + Tauri 2</span>
      </div>
      <p class="hero-desc">
        Native, on-device voice-to-text for Linux and Windows.
        Uses <a href="https://github.com/ggerganov/whisper.cpp" target="_blank" rel="noreferrer">whisper.cpp</a>,
        <a href="https://github.com/usefulsensors/moonshine" target="_blank" rel="noreferrer">Moonshine</a>,
        and <a href="https://github.com/NVIDIA/NeMo" target="_blank" rel="noreferrer">NVIDIA Parakeet</a>
        for offline transcription and routes speech to any destination.
      </p>
    </div>
  </div>

  <div class="vx-card">
    <div class="vx-card-head">
      <h3 class="vx-card-title"><VxIcon name="cpu" size={14} /> System &amp; Local Paths</h3>
    </div>
    <div class="vx-card-body">
      <div class="kv"><span>Frontend</span><span>Svelte 5 + Tauri 2</span></div>
      <div class="kv"><span>Backend</span><span>Rust (Tokio async)</span></div>
      <div class="kv"><span>Inference</span><span>whisper.cpp, Moonshine &amp; Parakeet TDT</span></div>
      <div class="kv"><span>Config</span><span><code class="vx-code">{system.folder(system.configDir)}</code></span></div>
      <div class="kv"><span>Models</span><span><code class="vx-code">{system.folder(system.dataDir, "models")}</code></span></div>
      {#if customOverlaysDir}
        <div class="kv"><span>Custom overlays</span><span><code class="vx-code">{customOverlaysDir}</code></span></div>
      {/if}
      {#if clonedTtsVoicesDir}
        <div class="kv"><span>Cloned TTS voices</span><span><code class="vx-code">{clonedTtsVoicesDir}</code></span></div>
      {/if}
      <div class="kv"><span>{system.windows ? "MCP pipe" : "MCP socket"}</span><span><code class="vx-code">{system.windows ? "\\\\.\\pipe\\voxctrl-mcp" : "$XDG_RUNTIME_DIR/voxctrl-mcp.sock"}</code></span></div>
    </div>
  </div>

  <div class="vx-card">
    <div class="vx-card-head">
      <h3 class="vx-card-title"><VxIcon name="info" size={14} /> Open Source Attributions</h3>
    </div>
    <div class="vx-card-body padded">
      <p class="hint" style="margin:0;">This application is built on these outstanding open-source projects:</p>

      <div class="credits-group">
        <span class="vx-label">Speech recognition</span>
        <div class="credits-list">
          <div class="credit-item"><a href="https://github.com/ggerganov/whisper.cpp" target="_blank" rel="noreferrer">whisper.cpp</a><span class="vx-pill cyan">MIT License</span></div>
          <div class="credit-item"><a href="https://github.com/usefulsensors/moonshine" target="_blank" rel="noreferrer">Useful Sensors Moonshine</a><span class="vx-pill cyan">Apache 2.0</span></div>
          <div class="credit-item"><a href="https://huggingface.co/nvidia/parakeet-tdt-0.6b-v3" target="_blank" rel="noreferrer">NVIDIA Parakeet TDT (model)</a><span class="vx-pill cyan">CC-BY-4.0</span></div>
          <div class="credit-item"><a href="https://huggingface.co/FermionResearch/Phonon-2" target="_blank" rel="noreferrer">Fermion Research Phonon-2 (model)</a><span class="vx-pill cyan">CC-BY-4.0</span></div>
          <div class="credit-item"><a href="https://github.com/microsoft/onnxruntime" target="_blank" rel="noreferrer">ONNX Runtime</a><span class="vx-pill cyan">MIT / Apache 2.0</span></div>
          <div class="credit-item"><a href="https://dawn.googlesource.com/dawn" target="_blank" rel="noreferrer">Dawn (WebGPU, in GPU builds)</a><span class="vx-pill cyan">BSD 3-Clause</span></div>
          <div class="credit-item"><a href="https://github.com/microsoft/DirectXShaderCompiler" target="_blank" rel="noreferrer">DirectX Shader Compiler (Windows)</a><span class="vx-pill cyan">NCSA / LLVM</span></div>
        </div>
      </div>

      <div class="credits-group">
        <span class="vx-label">Text-to-speech</span>
        <div class="credits-list">
          <div class="credit-item"><a href="https://github.com/rhasspy/piper" target="_blank" rel="noreferrer">Piper TTS</a><span class="vx-pill cyan">MIT License</span></div>
          <div class="credit-item"><a href="https://github.com/0xShug0/audio.cpp" target="_blank" rel="noreferrer">audio.cpp</a><span class="vx-pill cyan">Apache 2.0</span></div>
          <div class="credit-item"><a href="https://github.com/ggerganov/ggml" target="_blank" rel="noreferrer">ggml</a><span class="vx-pill cyan">MIT License</span></div>
          <div class="credit-item"><a href="https://huggingface.co/kyutai/pocket-tts" target="_blank" rel="noreferrer">Pocket-TTS (Kyutai Labs, model)</a><span class="vx-pill cyan">MIT / Apache 2.0</span></div>
          <div class="credit-item"><a href="https://huggingface.co/openbmb/VoxCPM2" target="_blank" rel="noreferrer">VoxCPM2 (openbmb)</a><span class="vx-pill cyan">Apache 2.0</span></div>
          <div class="credit-item"><a href="https://huggingface.co/owensong/Inflect-Micro-v2" target="_blank" rel="noreferrer">Inflect-Micro-v2</a><span class="vx-pill cyan">Apache 2.0</span></div>
          <div class="credit-item"><a href="https://github.com/espeak-ng/espeak-ng" target="_blank" rel="noreferrer">eSpeak NG (external, not bundled)</a><span class="vx-pill cyan">GPL-3.0</span></div>
          <div class="credit-item"><a href="https://huggingface.co/BreezeBlue/Breeze-TTS-2" target="_blank" rel="noreferrer">Breeze-TTS-2 (BreezeBlue)</a><span class="vx-pill warn">Non-Commercial License</span></div>
          <div class="credit-item"><a href="https://huggingface.co/KittenML/kitten-tts-2" target="_blank" rel="noreferrer">Kitten TTS 2 (KittenML) — Powered by Stellon Labs</a><span class="vx-pill warn">Stellon Labs Community License</span></div>
          <div class="credit-item"><a href="https://huggingface.co/software-mansion/Reverb-TTS" target="_blank" rel="noreferrer">Reverb-TTS (Software Mansion), with Higgs Audio v2 codec</a><span class="vx-pill warn">CC BY-NC 4.0</span></div>
          <div class="credit-item"><a href="https://huggingface.co/Qwen/Qwen3-TTS-12Hz-0.6B-Base" target="_blank" rel="noreferrer">Qwen3-TTS 0.6B Base (Alibaba Qwen)</a><span class="vx-pill cyan">Apache 2.0</span></div>
          <div class="credit-item"><a href="https://github.com/neuphonic/neutts" target="_blank" rel="noreferrer">NeuTTS Mini 1 (Neuphonic)</a><span class="vx-pill warn">NeuTTS Open License 1.1</span></div>
        </div>
      </div>

      <div class="credits-group">
        <span class="vx-label">Dictation cleanup &amp; core runtime</span>
        <div class="credits-list">
          <div class="credit-item"><a href="https://huggingface.co/superwhisper/s1-mini" target="_blank" rel="noreferrer">S1-mini (Superwhisper, Qwen3-0.6B base)</a><span class="vx-pill cyan">Apache 2.0</span></div>
          <div class="credit-item"><a href="https://github.com/ggerganov/llama.cpp" target="_blank" rel="noreferrer">llama.cpp</a><span class="vx-pill cyan">MIT License</span></div>
          <div class="credit-item"><a href="https://tauri.app" target="_blank" rel="noreferrer">Tauri Framework</a><span class="vx-pill cyan">MIT / Apache 2.0</span></div>
          <div class="credit-item"><a href="https://svelte.dev" target="_blank" rel="noreferrer">Svelte &amp; Vite</a><span class="vx-pill cyan">MIT License</span></div>
          <div class="credit-item"><a href="https://codeberg.org/tazz4843/whisper-rs" target="_blank" rel="noreferrer">whisper-rs</a><span class="vx-pill cyan">Unlicense</span></div>
          <div class="credit-item"><a href="https://rust-lang.org" target="_blank" rel="noreferrer">Rust, Tokio &amp; CPAL</a><span class="vx-pill cyan">MIT / Apache 2.0</span></div>
        </div>
      </div>
    </div>
  </div>
</section>

<style>
  a {
    color: var(--vx-cyan-1);
    text-decoration: none;
  }

  a:hover {
    text-decoration: underline;
  }

  .vx-btn {
    color: var(--vx-txt-0);
    text-decoration: none;
  }

  .vx-btn:hover {
    text-decoration: none;
  }

  .hero-card {
    display: flex;
    align-items: center;
    gap: 18px;
    padding: 18px 20px;
  }

  .hero-logo-wrap {
    width: 68px;
    height: 68px;
    border-radius: 14px;
    background: var(--vx-bg-0);
    border: 1px solid var(--vx-cyan-border);
    display: grid;
    place-items: center;
    box-shadow: 0 0 24px rgba(34, 212, 239, 0.22);
    flex: none;
  }

  .logo {
    width: 48px;
    height: 48px;
    object-fit: contain;
    border-radius: 10px;
  }

  .hero-copy {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .hero-title-row {
    display: flex;
    align-items: center;
    gap: 10px;
    flex-wrap: wrap;
  }

  .hero-wordmark {
    font-size: 20px;
    font-weight: 700;
    letter-spacing: -0.02em;
    color: var(--vx-txt-0);
  }

  .hero-wordmark span {
    color: var(--vx-cyan-0);
  }

  .hero-desc {
    font-size: 13px;
    line-height: 1.5;
    color: var(--vx-txt-1);
  }

  .kv {
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 14px;
    padding: 9px 0;
    font-size: 12.5px;
    border-bottom: 1px solid var(--vx-line-subtle);
  }

  .kv:last-child {
    border-bottom: none;
  }

  .kv span:first-child {
    color: var(--vx-txt-2);
  }

  .kv span:last-child {
    color: var(--vx-txt-0);
    font-weight: 500;
    text-align: right;
  }

  .credits-group {
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .credits-list {
    display: flex;
    flex-direction: column;
  }

  .credit-item {
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 12px;
    padding: 8px 0;
    border-bottom: 1px solid var(--vx-line-subtle);
  }

  .credit-item:last-child {
    border-bottom: none;
  }

  .credit-item a {
    font-size: 13px;
    color: var(--vx-txt-0);
  }

  .credit-item a:hover {
    color: var(--vx-cyan-1);
  }
</style>
