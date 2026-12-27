<script lang="ts">
  // "Add a voice" for the engines that clone from a clip (Pocket-TTS,
  // Qwen3-TTS, Kitten TTS 2, Reverb-TTS, VoxCPM2, Breeze-TTS-2, NeuTTS): copies a
  // .wav into the engine's voice folder, so nobody has to find the folder by
  // hand, and can send it on to the speech server so the VoxCtrl server
  // engine can speak with it too.
  import { invoke } from "@tauri-apps/api/core";
  import VxIcon from "../ui/VxIcon.svelte";

  type ServerLink = { endpoint: string; apiKey: string | null; tlsFingerprint: string | null };

  let {
    voiceDir = "",
    server = null,
    transcriptRequired = false,
    maxSeconds,
    onadded,
  } = $props<{
    /** The engine's voice folder setting; blank is the default folder. */
    voiceDir?: string;
    /** The speech server voices can be sent to, when one is set. */
    server?: ServerLink | null;
    /** The engine can't clone without what is said in the clip. */
    transcriptRequired?: boolean;
    /** Use at most this much of a longer clip. Its words are then written down by dictation once it is picked. */
    maxSeconds?: number;
    /** Called with the new voice's id once its clip is in the folder. */
    onadded: (name: string) => void | Promise<void>;
  }>();

  let path = $state("");
  let name = $state("");
  let text = $state("");
  let send = $state(true);
  let busy = $state(false);
  let syncing = $state(false);
  let listening = $state(false);
  let listenError = $state<string | null>(null);
  let note = $state<{ ok: boolean; text: string } | null>(null);

  async function pick() {
    const { open } = await import("@tauri-apps/plugin-dialog");
    const picked = await open({ multiple: false, filters: [{ name: "Voice clip", extensions: ["wav"] }] });
    if (typeof picked === "string") {
      path = picked;
      if (!name) {
        const base = picked.split(/[\\/]/).pop()?.replace(/\.wav$/i, "") ?? "";
        name = base.replace(/[^A-Za-z0-9 _-]/g, " ").trim().slice(0, 64);
      }
      text = "";
      listening = false;
      listenError = null;
      if (maxSeconds) await listen();
    }
  }

  /** Write down what is said in the clip by dictation. */
  async function listen() {
    const clip = path;
    const before = text;
    listening = true;
    listenError = null;
    try {
      const heard = await invoke<string>("transcribe_voice_clip", { path: clip, maxSeconds: maxSeconds ?? null });
      // Not over another clip's words, or ones typed meanwhile.
      if (path === clip && text === before) text = heard;
    } catch (e) {
      if (path === clip) listenError = String(e);
    } finally {
      if (path === clip) listening = false;
    }
  }

  async function sync(): Promise<{ uploaded: string[]; removed: string[] }> {
    return invoke<{ local: string[]; uploaded: string[]; removed: string[] }>("sync_server_voices", {
      endpoint: server!.endpoint,
      apiKey: server!.apiKey,
      tlsFingerprint: server!.tlsFingerprint,
      voiceDir: voiceDir || null,
    });
  }

  async function add() {
    busy = true;
    note = null;
    let added: string;
    try {
      added = await invoke<string>("add_custom_voice", {
        path,
        name,
        transcript: text || null,
        voiceDir: voiceDir || null,
        ...(maxSeconds ? { maxSeconds } : {}),
      });
    } catch (e) {
      note = { ok: false, text: String(e) };
      busy = false;
      return;
    }
    path = "";
    name = "";
    text = "";
    await onadded(added);
    if (server && send) {
      try {
        await sync();
        note = { ok: true, text: `${added} is added, selected and on your speech server.` };
      } catch (e) {
        note = { ok: false, text: `${added} is added and selected here, but could not be sent to the server: ${e}` };
      }
    } else {
      note = { ok: true, text: `${added} is added and selected.` };
    }
    busy = false;
  }

  async function sendAll() {
    syncing = true;
    note = null;
    try {
      const r = await sync();
      const parts: string[] = [];
      if (r.uploaded.length) parts.push(`sent ${r.uploaded.join(", ")}`);
      if (r.removed.length) parts.push(`removed ${r.removed.join(", ")}`);
      note = {
        ok: true,
        text: parts.length
          ? `Your voices on the server are up to date: ${parts.join("; ")}.`
          : "Your voices on the server are up to date.",
      };
    } catch (e) {
      note = { ok: false, text: `Your voices could not be sent to the server: ${e}` };
    } finally {
      syncing = false;
    }
  }
</script>

<div class="add-voice" data-testid="add-own-voice">
  <span class="field-title">Add a voice</span>
  <p class="hint">
    A clean 5-20 second <code>.wav</code> of one person speaking, without music or long pauses. It is copied into
    the voice folder above. {#if transcriptRequired}This engine needs what is said in it, word for word.{:else}Typing
      what is said in it helps the voice sound right.{/if}
    {#if maxSeconds}Of a longer clip, up to {maxSeconds} seconds are used.{/if} Only add voices you have the right to use.
  </p>
  <div class="row">
    <button type="button" class="vx-btn vx-sm" onclick={pick}>
      <VxIcon name="upload" size={13} /> {path ? "Choose another clip" : "Choose a clip"}
    </button>
    {#if path}<code class="clip-path">{path.split(/[\\/]/).pop()}</code>{/if}
  </div>
  {#if path}
    <label class="field col">
      <span class="field-title">Name</span>
      <input type="text" maxlength="64" bind:value={name} placeholder="My voice" />
    </label>
    <label class="field col">
      <span class="field-title">What is said in the clip{transcriptRequired ? "" : " (optional)"}</span>
      <input type="text" bind:value={text} />
    </label>
    <div class="row">
      <button type="button" class="vx-btn vx-sm" onclick={listen} disabled={listening || busy}>
        {#if listening}
          <span class="vx-spinner" aria-hidden="true"></span> Listening…
        {:else}
          <VxIcon name="mic" size={13} /> Fill in by dictation
        {/if}
      </button>
    </div>
    {#if listenError}<p class="hint bad-text" data-testid="add-own-voice-listen-error">{listenError}</p>{/if}
    {#if server}
      <label class="field">
        <span>Also send it to my speech server</span>
        <input type="checkbox" bind:checked={send} data-testid="add-own-voice-send" />
      </label>
    {/if}
    <div class="row">
      <button
        type="button"
        class="vx-btn vx-primary vx-sm"
        onclick={add}
        disabled={busy || listening || !name.trim() || (transcriptRequired && !text.trim())}
      >
        {#if busy}<span class="vx-spinner" aria-hidden="true"></span>{/if} Add voice
      </button>
    </div>
  {/if}
  {#if server}
    <p class="hint">
      Voices sent to the server are kept there for this computer only, so the VoxCtrl server engine can speak with
      them. Deleting a clip here removes it from the server at the next send.
    </p>
    <div class="row">
      <button type="button" class="vx-btn vx-sm" onclick={sendAll} disabled={syncing} data-testid="send-own-voices">
        {#if syncing}<span class="vx-spinner" aria-hidden="true"></span>{:else}<VxIcon name="upload" size={13} />{/if}
        Send my voices to the server
      </button>
    </div>
  {/if}
  {#if note}
    <div class="vx-banner" class:good={note.ok} class:bad={!note.ok} role="status" data-testid="add-own-voice-note">
      <VxIcon name={note.ok ? "check" : "alert"} size={15} />
      <span>{note.text}</span>
    </div>
  {/if}
</div>

<style>
  .add-voice {
    display: flex;
    flex-direction: column;
    gap: 8px;
    margin-top: 12px;
    padding-top: 12px;
    border-top: 1px solid var(--vx-line, rgba(255, 255, 255, 0.08));
  }
  .bad-text {
    color: var(--vx-bad);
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
</style>
