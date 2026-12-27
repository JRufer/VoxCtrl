<script lang="ts">
  // The NeuTTS section of the TTS tab: licence, built-in and own voices,
  // language and model download. An own voice needs the words said in its
  // clip, which dictation can write down.
  import { invoke } from "@tauri-apps/api/core";
  import { onMount } from "svelte";
  import type { AppConfig } from "../../stores/config";
  import AddOwnVoice from "./AddOwnVoice.svelte";
  import CustomSelect from "./CustomSelect.svelte";
  import VxIcon from "../ui/VxIcon.svelte";
  import type { NeuTtsInfo } from "./neutts";

  type VoiceClip = { name: string; path: string; seconds: number | null; transcript: string };

  /** What the engine takes, and how much of a longer clip is worth using. */
  const MAX_CLIP_SECONDS = 20;
  const CUT_TO_SECONDS = 10;

  let {
    cfg = $bindable(),
    info,
    server = null,
    onchange,
    problem = $bindable(),
  } = $props<{
    cfg: AppConfig;
    info: NeuTtsInfo | null;
    server?: { endpoint: string; apiKey: string | null; tlsFingerprint: string | null } | null;
    onchange: () => void;
    /** Why it can't speak yet, or null when it can. */
    problem?: string | null;
  }>();

  // Held here as well as in the config so the page follows a choice at once.
  let mode = $state(cfg.tts.neutts.voice_mode);
  let selected = $state(cfg.tts.neutts.cloned_voice);

  let ready = $state(false);
  let checking = $state(true);
  let downloading = $state(false);
  let downloadError = $state<string | null>(null);

  let clips = $state<VoiceClip[]>([]);
  let words = $state("");
  let busy = $state<"listening" | "saving" | "shortening" | null>(null);
  let note = $state<{ ok: boolean; text: string } | null>(null);
  let folderError = $state<string | null>(null);

  const clip = $derived(clips.find((c) => c.name === selected) ?? null);
  const tooLong = $derived((clip?.seconds ?? 0) > MAX_CLIP_SECONDS);

  $effect(() => {
    problem = !info
      ? "Checking..."
      : !info.available
        ? "This install of VoxCtrl has no NeuTTS."
        : checking
          ? "Checking local model files..."
          : downloading
            ? "Downloading the model..."
            : !ready
              ? "Download the model first."
              : mode !== "clone"
                ? null
                : !clip
                  ? "Pick a voice clip to clone first."
                  : tooLong
                    ? "Make a short copy of the voice clip first."
                    : !clip.transcript
                      ? "Save what is said in the voice clip first."
                      : null;
  });

  const sourceOptions = [
    { value: "preset", label: "Built-in voice" },
    { value: "clone", label: "Your own voice" },
  ];
  const languageName = (code: string) => info?.languages.find((l: { code: string }) => l.code === code)?.name ?? code;
  const voiceOptions = $derived(
    (info?.voices ?? []).map((v: NeuTtsInfo["voices"][number]) => ({
      value: v.name,
      label: `${v.name} · ${languageName(v.language)}, ${v.gender}`,
    })),
  );
  const languageOptions = $derived([
    { value: "", label: "Automatic (the voice's own language)" },
    ...(info?.languages ?? []).map((l: { code: string; name: string }) => ({ value: l.code, label: l.name })),
  ]);
  // A clip doesn't say which language it is in: blank means English there.
  const clipLanguageOptions = $derived(
    (info?.languages ?? []).map((l: { code: string; name: string }) => ({
      value: l.code === "en" && cfg.tts.neutts.language !== "en" ? "" : l.code,
      label: l.name,
    })),
  );

  async function check() {
    checking = true;
    try {
      ready = await invoke<boolean>("check_neutts_ready", { modelDir: cfg.tts.neutts.model_dir });
    } catch (e) {
      console.error("check_neutts_ready:", e);
      ready = false;
    } finally {
      checking = false;
    }
  }

  async function download() {
    downloading = true;
    downloadError = null;
    try {
      await invoke("download_neutts", { modelDir: cfg.tts.neutts.model_dir, hfToken: cfg.tts.hf_token ?? null });
      ready = true;
    } catch (e) {
      downloadError = String(e);
    } finally {
      downloading = false;
    }
  }

  async function loadClips() {
    try {
      clips = await invoke<VoiceClip[]>("list_voice_clips", { voiceDir: cfg.tts.neutts.voice_dir });
    } catch (e) {
      console.error("list_voice_clips:", e);
      clips = [];
    }
  }

  function select(name: string) {
    selected = name;
    cfg.tts.neutts.cloned_voice = name;
    words = clips.find((c) => c.name === name)?.transcript ?? "";
    onchange();
  }

  /** Pick the first clip when none, or one that is gone, is picked. */
  function settle() {
    if (mode !== "clone") return;
    if (clip) words = clip.transcript;
    else if (clips.length) select(clips[0].name);
  }

  function pickedClip() {
    note = null;
    select(selected);
  }

  function changedMode() {
    cfg.tts.neutts.voice_mode = mode;
    note = null;
    settle();
    onchange();
  }

  async function changedFolder() {
    const path = cfg.tts.neutts.voice_dir;
    onchange();
    folderError =
      path && !(await invoke<boolean>("check_directory_exists", { path }))
        ? "This folder does not exist. Create it first, or leave this blank for the default folder."
        : null;
    if (folderError) return;
    await loadClips();
    settle();
  }

  /** Make the voice now, so that a clip that doesn't work says so here. */
  async function makeVoice(saved: string) {
    if (!ready) {
      note = { ok: true, text: `${saved} Download the model to use it.` };
      return;
    }
    busy = "saving";
    try {
      const warnings = await invoke<string[]>("make_neutts_voice", { neutts: $state.snapshot(cfg.tts.neutts) });
      note = { ok: warnings.length === 0, text: [saved, "The voice is ready.", ...warnings].join(" ") };
    } catch (e) {
      note = { ok: false, text: String(e) };
    } finally {
      busy = null;
    }
  }

  async function saveWords() {
    if (!clip) return;
    busy = "saving";
    note = null;
    try {
      await invoke("set_voice_transcript", { voiceDir: cfg.tts.neutts.voice_dir, name: clip.name, transcript: words });
    } catch (e) {
      note = { ok: false, text: String(e) };
      busy = null;
      return;
    }
    await loadClips();
    await makeVoice("Saved.");
    busy = null;
  }

  async function listen() {
    if (!clip) return;
    const { name, path } = clip;
    busy = "listening";
    note = null;
    try {
      const heard = await invoke<string>("transcribe_voice_clip", { path });
      if (selected === name) words = heard;
    } catch (e) {
      note = { ok: false, text: String(e) };
    } finally {
      busy = null;
    }
  }

  async function shorten() {
    if (!clip) return;
    busy = "shortening";
    note = null;
    try {
      const name = await invoke<string>("shorten_voice_clip", {
        voiceDir: cfg.tts.neutts.voice_dir,
        name: clip.name,
        maxSeconds: CUT_TO_SECONDS,
      });
      await loadClips();
      select(name);
    } catch (e) {
      note = { ok: false, text: String(e) };
      busy = null;
      return;
    }
    await listen();
  }

  async function added(name: string) {
    await loadClips();
    select(name);
    await makeVoice("");
  }

  onMount(async () => {
    check();
    await loadClips();
    settle();
  });
</script>

<div class="field-group" data-testid="neutts">
  <h3>NeuTTS Voice <span class="vx-pill warn">Experimental</span></h3>
  <p class="hint">
    Neuphonic's NeuTTS Mini 1 speaks 7 languages on the processor, with 17 built-in voices or one of your own made
    from a short recording. It is new here, so expect a rough edge now and then.
  </p>

  {#if info && !info.available}
    <div class="vx-banner bad" role="status">
      <VxIcon name="alert" size={16} />
      <span>This install of VoxCtrl has no NeuTTS. It comes with the Linux packages. Choose another engine.</span>
    </div>
  {/if}

  {#if info}
    <div class="vx-banner warn">
      <VxIcon name="alert" size={16} />
      <div class="banner-copy">
        <strong>License</strong>
        <p>{info.license_note}</p>
        <details>
          <summary>View license</summary>
          <pre>{info.license}</pre>
        </details>
      </div>
    </div>
  {/if}

  <div class="vx-model-bar">
    {#if checking}
      <span class="model-state muted"><span class="vx-spinner" aria-hidden="true"></span> Checking local model files…</span>
    {:else if downloading}
      <span class="model-state accent"><span class="vx-spinner" aria-hidden="true"></span> Downloading NeuTTS from HuggingFace (128 MB)…</span>
    {:else}
      <span class="model-state" class:good={ready} class:bad={!ready}>
        <VxIcon name={ready ? "check" : "alert"} size={15} />
        {ready ? "Model downloaded and ready" : "Model files missing"}
      </span>
      <button
        type="button"
        class={ready ? "vx-btn vx-sm" : "vx-btn vx-primary vx-sm"}
        onclick={download}
        disabled={ready || !info?.available}
      >
        {#if ready}Downloaded{:else}<VxIcon name="download" size={14} /> Download (128 MB){/if}
      </button>
    {/if}
  </div>
  {#if downloadError}
    <div class="vx-banner bad" role="status">
      <VxIcon name="alert" size={15} />
      <span>NeuTTS could not be downloaded: {downloadError}</span>
    </div>
  {/if}

  <label class="field col">
    <span class="field-title">Voice source</span>
    <CustomSelect bind:value={mode} options={sourceOptions} onchange={changedMode} />
  </label>

  {#if mode === "clone"}
    {#if clips.length}
      <label class="field col">
        <span class="field-title">Your voice</span>
        <CustomSelect
          bind:value={selected}
          options={clips.map((c) => ({
            value: c.name,
            label: c.seconds == null ? c.name : `${c.name} · ${Math.round(c.seconds)} s`,
          }))}
          onchange={pickedClip}
        />
      </label>
    {:else}
      <p class="hint" data-testid="neutts-no-clips">You have no voices of your own yet. Add one below.</p>
    {/if}

    {#if clip && tooLong}
      <div class="vx-banner warn" data-testid="neutts-too-long">
        <VxIcon name="alert" size={16} />
        <div class="banner-copy">
          <p>
            {clip.name} is {Math.round(clip.seconds ?? 0)} seconds long, and NeuTTS takes up to {MAX_CLIP_SECONDS}.
            Your recording stays as it is: a short copy is made for NeuTTS.
          </p>
          <button type="button" class="vx-btn vx-sm" onclick={shorten} disabled={!!busy}>
            {#if busy === "shortening"}<span class="vx-spinner" aria-hidden="true"></span>{/if} Make a short copy
          </button>
        </div>
      </div>
    {:else if clip}
      <label class="field col">
        <span class="field-title">What is said in the clip, word for word</span>
        <textarea rows="3" bind:value={words} data-testid="neutts-words"></textarea>
      </label>
      <div class="row">
        <button type="button" class="vx-btn vx-sm" onclick={listen} disabled={!!busy}>
          {#if busy === "listening"}
            <span class="vx-spinner" aria-hidden="true"></span> Listening…
          {:else}
            <VxIcon name="mic" size={13} /> Fill in by dictation
          {/if}
        </button>
        <button
          type="button"
          class="vx-btn vx-primary vx-sm"
          onclick={saveWords}
          disabled={!!busy || !words.trim() || words.trim() === clip.transcript}
        >
          {#if busy === "saving"}<span class="vx-spinner" aria-hidden="true"></span>{/if} Save words
        </button>
      </div>
      <p class="hint">Check the words before you save them. Wrong ones make the voice stumble.</p>
    {/if}

    {#if note}
      <div class="vx-banner" class:good={note.ok} class:bad={!note.ok} role="status" data-testid="neutts-note">
        <VxIcon name={note.ok ? "check" : "alert"} size={15} />
        <span>{note.text}</span>
      </div>
    {/if}

    <label class="field col">
      <span class="field-title">Language of the clip and of what it speaks</span>
      <CustomSelect bind:value={cfg.tts.neutts.language} options={clipLanguageOptions} {onchange} />
    </label>

    <div class="field">
      <span>Shared voice folder (leave blank for default)</span>
      <input type="text" bind:value={cfg.tts.neutts.voice_dir} onchange={changedFolder} />
    </div>
    <p class="hint">Default directory: <code>~/.local/share/voxctrl/cloned-tts-voices/</code></p>
    {#if folderError}<p class="hint bad-text">{folderError}</p>{/if}

    <AddOwnVoice
      voiceDir={cfg.tts.neutts.voice_dir}
      {server}
      transcriptRequired={true}
      maxSeconds={CUT_TO_SECONDS}
      onadded={added}
    />
  {:else}
    <label class="field col">
      <span class="field-title">Built-in voice</span>
      <CustomSelect bind:value={cfg.tts.neutts.voice} options={voiceOptions} {onchange} />
    </label>
    <label class="field col">
      <span class="field-title">Language</span>
      <CustomSelect bind:value={cfg.tts.neutts.language} options={languageOptions} {onchange} />
    </label>
    <p class="hint">
      Write the text in the language you pick. A voice sounds most natural in its own.
    </p>
  {/if}

  <div class="field">
    <span>Model directory (leave blank for default)</span>
    <input
      type="text"
      bind:value={cfg.tts.neutts.model_dir}
      onchange={() => {
        onchange();
        check();
      }}
    />
  </div>
  <p class="hint">Default directory: <code>~/.local/share/voxctrl/models/neutts-mini-1/</code></p>

  <label class="field">
    <span>Pre-warm on startup</span>
    <input type="checkbox" bind:checked={cfg.tts.neutts.prewarm} {onchange} />
  </label>
  <p class="hint">Loads the model at startup so the first reply doesn't pay the load cost.</p>
</div>

<style>
  .row {
    display: flex;
    gap: 8px;
    margin-top: 8px;
    flex-wrap: wrap;
  }
  .bad-text {
    color: var(--vx-bad);
  }
  textarea {
    width: 100%;
    resize: vertical;
  }
  summary {
    cursor: pointer;
  }
  pre {
    max-height: 260px;
    overflow: auto;
    white-space: pre-wrap;
    font-size: 11px;
  }
</style>
