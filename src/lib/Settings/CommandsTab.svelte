<script lang="ts">
  import { onMount } from "svelte";
  import { invoke } from "@tauri-apps/api/core";
  import type { AppConfig } from "../../stores/config";
  import { config, configDirty } from "../../stores/config";
  import type { OutputTarget, HotkeyBinding } from "./routing-types";
  import { newOutputTarget } from "./routing-types";
  import { describeCommand } from "./describe-command";
  import CommandLibraryModal from "./CommandLibraryModal.svelte";
  import TargetEditorModal from "./TargetEditorModal.svelte";
  import CustomSelect from "./CustomSelect.svelte";
  import VxIcon from "../ui/VxIcon.svelte";
  import { agentUnlocked, wakeName } from "../../stores/agentAccess";

  let { cfg = $bindable() } = $props<{ cfg?: AppConfig }>();

  let activeCfg = $derived(cfg ?? $config);
  // Hands-free mode hears "send" on this computer only, so it needs an
  // on-device engine: the selected one, or the speech server's fallback.
  const handsFreeEngine = $derived(
    activeCfg.engine.backend !== "remote-openai" ||
      (activeCfg.engine.remote_openai.fallback ?? "none") !== "none",
  );
  /** The wake phrase: "Hey" and the agent's name while the agent is on and unlocked, else "Hey Vox". */
  const wake = $derived(
    "Hey " + wakeName(activeCfg?.agent, $agentUnlocked),
  );
  /** The agent's name, for the hands-free conversation rows. */
  const agentName = $derived(wakeName(activeCfg?.agent, $agentUnlocked));
  /** The pause that ends a conversation turn, shown in seconds. */
  const pauseSecs = $derived((activeCfg.features.hands_free_pause_ms ?? 1500) / 1000);
  function setPauseSecs(value: string) {
    const secs = Number(value);
    if (!Number.isFinite(secs)) return;
    activeCfg.features.hands_free_pause_ms = Math.round(Math.min(5, Math.max(0.5, secs)) * 1000);
    markDirty();
  }

  function markDirty() {
    if (cfg) config.set(cfg);
    else config.set($config);
    configDirty.set(true);
  }

  const PASTE_SHORTCUT_OPTIONS = [
    { value: "auto", label: "Automatic (recommended)" },
    { value: "ctrl+v", label: "Ctrl+V" },
    { value: "ctrl+shift+v", label: "Ctrl+Shift+V" },
    { value: "shift+insert", label: "Shift+Insert" },
  ];

  let pasteSupport = $state<{ supported: boolean; reason: string | null }>({
    supported: true,
    reason: null,
  });
  let echoSupport = $state<{ supported: boolean; reason: string | null }>({
    supported: true,
    reason: null,
  });

  let targets = $state<OutputTarget[]>([]);
  let bindings = $state<HotkeyBinding[]>([]);
  let actionError = $state<string | null>(null);

  let showLibrary = $state(false);
  let editingTarget = $state<OutputTarget | null>(null);
  let isEditingTargetNew = $state(false);
  let originalTargetId = $state<string | null>(null);
  let confirmDeleteTargetId = $state<string | null>(null);

  onMount(async () => {
    targets = (await invoke<OutputTarget[]>("get_targets")) ?? [];
    bindings = (await invoke<HotkeyBinding[]>("get_bindings")) ?? [];
    try {
      const support = await invoke<{ supported: boolean; reason: string | null }>("paste_support");
      if (support && typeof support.supported === "boolean") {
        pasteSupport = support;
      }
    } catch {
      // Optional in standalone unit tests
    }
    try {
      const support = await invoke<{ supported: boolean; reason: string | null }>("echo_cancel_support");
      if (support && typeof support.supported === "boolean") {
        echoSupport = support;
      }
    } catch {
      // Optional in standalone unit tests
    }
  });

  async function persistTargets() {
    try {
      await invoke("save_targets", { targets });
    } catch (e) {
      console.error("Failed to save targets:", e);
    }
  }

  async function persistBindings() {
    try {
      await invoke("save_bindings", { bindings });
    } catch (e) {
      console.error("Failed to save bindings:", e);
    }
  }

  async function addFromLibrary(added: OutputTarget[]) {
    const next = [...targets, ...added];
    await invoke("save_targets", { targets: next });
    targets = next;
  }

  function addNewTarget() {
    actionError = null;
    isEditingTargetNew = true;
    editingTarget = newOutputTarget();
  }

  function editTarget(tgt: OutputTarget) {
    actionError = null;
    isEditingTargetNew = false;
    originalTargetId = tgt.id;
    const clone = JSON.parse(JSON.stringify(tgt));
    if (!clone.processing) clone.processing = {};
    if (!clone.file_mode) clone.file_mode = "append";
    editingTarget = clone;
  }

  function cancelTargetModal() {
    editingTarget = null;
    originalTargetId = null;
  }

  async function saveTargetModal() {
    if (!editingTarget) return;

    if (isEditingTargetNew) {
      targets = [...targets, editingTarget];
    } else {
      if (originalTargetId && originalTargetId !== editingTarget.id) {
        let bindingsChanged = false;
        bindings = bindings.map((b) => {
          let updated = false;
          let newTargetIds = b.target_ids ? [...b.target_ids] : [b.target_id];
          for (let i = 0; i < newTargetIds.length; i++) {
            if (newTargetIds[i] === originalTargetId) {
              newTargetIds[i] = editingTarget!.id;
              updated = true;
            }
          }
          if (updated) {
            bindingsChanged = true;
            return { ...b, target_ids: newTargetIds, target_id: newTargetIds[0] };
          }
          return b;
        });

        if (bindingsChanged) {
          await persistBindings();
        }
      }

      const [from, to] = [originalTargetId, editingTarget.id];
      targets = targets.map((t) => {
        if (t.id === from) return editingTarget!;
        const steps = t.steps?.map((s) => (s.target === from ? { ...s, target: to } : s));
        return steps ? { ...t, steps } : t;
      });
    }
    editingTarget = null;
    originalTargetId = null;
    await persistTargets();
  }

  async function deleteTarget(id: string) {
    actionError = null;
    const usedBy = bindings
      .filter((b) => {
        const ids = b.target_ids && b.target_ids.length > 0 ? b.target_ids : [b.target_id];
        return ids.includes(id);
      })
      .map((b) => b.label || b.id);
    if (usedBy.length > 0) {
      actionError = `Cannot delete target — it is currently used by hotkeys: ${usedBy.join(", ")}`;
      return;
    }
    const routines = targets.filter((t) => t.id !== id && t.steps?.some((s) => s.target === id)).map((t) => t.label);
    if (routines.length > 0) {
      actionError = `Cannot delete this command: it is part of the routine ${routines.join(", ")}`;
      return;
    }
    targets = targets.filter((t) => t.id !== id);
    await persistTargets();
  }
</script>

<section class="targets-section">
  <div class="vx-page-head">
    <div>
      <span class="vx-eyebrow">// control &amp; ui · output commands</span>
      <h2 class="vx-page-title">Output Commands</h2>
      <p class="vx-page-sub">
        Control how transcribed text is delivered to apps, files, sockets, webhooks, or conversational LLMs.
      </p>
    </div>
    <div class="head-actions">
      <button type="button" class="vx-btn" onclick={() => invoke("open_commands")}>
        <VxIcon name="info" size={14} /> What Can I Say?
      </button>
      <button type="button" class="vx-btn" onclick={addNewTarget}>
        <VxIcon name="plus" size={14} /> Add New Output Command
      </button>
      <button type="button" class="vx-btn vx-primary" onclick={() => (showLibrary = true)}>
        <VxIcon name="search" size={14} /> Browse the Library
      </button>
    </div>
  </div>

  {#if activeCfg?.features}
    <div class="vx-card">
      <div class="vx-card-head">
        <h3 class="vx-card-title"><VxIcon name="send" size={14} /> Text Delivery &amp; Voice Routing</h3>
      </div>
      <div class="vx-card-body">
        <label class="vx-row">
          <div class="vx-row-copy">
            <span class="vx-row-label">Paste text instead of typing it</span>
            <span class="vx-row-hint">
              {#if !pasteSupport.supported && pasteSupport.reason}
                {pasteSupport.reason}
              {:else}
                Sends each transcription as one paste and restores your full clipboard afterwards, avoiding stray keystrokes when no field is focused.
              {/if}
            </span>
          </div>
          {#if pasteSupport.supported}
            <input type="checkbox" bind:checked={activeCfg.features.paste_instead_of_typing} onchange={markDirty} />
          {:else}
            <input type="checkbox" checked={false} disabled />
          {/if}
        </label>

        <div class="vx-row">
          <div class="vx-row-copy">
            <span class="vx-row-label">Paste shortcut</span>
            <span class="vx-row-hint">
              Automatic uses <code>Ctrl+V</code>, switching to <code>Ctrl+Shift+V</code> in terminals and <code>Shift+Insert</code> in Windows consoles.
            </span>
          </div>
          <div class="select-slot">
            <CustomSelect
              bind:value={activeCfg.features.paste_shortcut}
              options={PASTE_SHORTCUT_OPTIONS}
              disabled={!pasteSupport.supported || !activeCfg.features.paste_instead_of_typing}
              onchange={markDirty}
            />
          </div>
        </div>

        <label class="vx-row">
          <div class="vx-row-copy">
            <span class="vx-row-label">Recognise commands while you're still speaking</span>
            <span class="vx-row-hint">
              Transcribes the first few seconds early so a command like “{wake}, say …” shows its overlay and starts loading the voice before you release the hotkey.
            </span>
          </div>
          <input type="checkbox" bind:checked={activeCfg.features.early_command_detection} onchange={markDirty} />
        </label>

        <label class="vx-row">
          <div class="vx-row-copy">
            <span class="vx-row-label">Keep listening after “send” <span class="beta-tag">Beta</span></span>
            <span class="vx-row-hint">
              {#if handsFreeEngine}
                With a toggle or double-tap shortcut, say “send” on its own after a finished sentence, then pause: what you said so far is delivered and the microphone stays on. “Send” inside a sentence (“I'll send it”, “hit send”) is typed as usual. Hold shortcuts aren't affected. The check for “send” runs on this computer.
              {:else}
                Needs an on-device speech engine, because “send” is only listened for on this computer. Choose a fallback engine for your speech server under Engine.
              {/if}
            </span>
          </div>
          <input
            type="checkbox"
            bind:checked={activeCfg.features.hands_free}
            disabled={!handsFreeEngine}
            onchange={markDirty}
          />
        </label>

        {#if activeCfg.features.hands_free && handsFreeEngine && $agentUnlocked}
          <div class="vx-row sub-row">
            <div class="vx-row-copy">
              <span class="vx-row-label">Talking with {agentName}</span>
              <span class="vx-row-hint">
                Once something you say in a hands-free recording goes to {agentName}, the rest of the recording is a
                conversation: everything you say goes to {agentName} without “{wake}”, and you hear the reply with the
                microphone still on. Say “we're done” or “goodbye” to end it and stop the recording.
              </span>
            </div>
          </div>

          <div class="vx-row sub-row">
            <div class="vx-row-copy">
              <span class="vx-row-label">End my turn after a pause</span>
              <span class="vx-row-hint">
                When you're talking to {agentName} (“Hey {agentName}, …” or in a conversation), stopping talking for
                this long sends what you said, as “send” does. “Send” still works either way.
              </span>
            </div>
            <div class="pause-controls">
              <input
                type="number"
                class="num-sm"
                min="0.5"
                max="5"
                step="0.1"
                value={pauseSecs}
                disabled={!activeCfg.features.hands_free_pause_end}
                aria-label="Pause in seconds"
                onchange={(e) => setPauseSecs((e.currentTarget as HTMLInputElement).value)}
              />
              <span class="unit">s</span>
              <input
                type="checkbox"
                aria-label="End my turn after a pause"
                bind:checked={activeCfg.features.hands_free_pause_end}
                onchange={markDirty}
              />
            </div>
          </div>

          <label class="vx-row sub-row">
            <div class="vx-row-copy">
              <span class="vx-row-label">Let me talk over {agentName}</span>
              <span class="vx-row-hint">
                {#if echoSupport.supported}
                  PipeWire's echo cancellation takes {agentName}'s voice out of the microphone during a conversation,
                  so you can start talking while a reply plays to stop it. Off, the microphone is muted while
                  {agentName} speaks.
                {:else}
                  {echoSupport.reason} Without it the microphone is muted while {agentName} speaks.
                {/if}
              </span>
            </div>
            <input
              type="checkbox"
              bind:checked={activeCfg.features.hands_free_echo_cancel}
              disabled={!echoSupport.supported}
              onchange={markDirty}
            />
          </label>
        {/if}
      </div>
    </div>
  {/if}

  <div class="vx-banner cyan usage-note">
    <VxIcon name="info" size={15} />
    <p>
      <strong>Saying a command by name.</strong> Start dictation and say
      <em>“{wake},”</em> (or <em>“Vox Control”</em>), then the command's name, then what you want to send — for
      example <em>“{wake}, notes, remember to call the plumber”</em> or <em>“Vox Control notes, remember to call the plumber”</em> routes
      <em>remember to call the plumber</em> to the command named <strong>notes</strong>.
      Everything after the name is the text. Natural phrasing works too
      (<em>“{wake}, add this to my notes: …”</em>). Say nothing of the sort and
      dictation goes wherever your hotkey already points.
    </p>
  </div>

  {#if actionError}
    <div class="vx-banner bad" role="alert">
      <VxIcon name="alert" size={15} />
      <span>{actionError}</span>
    </div>
  {/if}

  <div class="bindings-list">
    {#each targets as t}
      <div class="vx-card target-card">
        <div class="target-top">
          <div class="target-title-row">
            <span class="binding-title">{t.label}</span>
            <span class="vx-pill" class:cyan={t.delivery === "command"} class:gold={t.delivery === "chat"}>
              {t.delivery.toUpperCase()}
            </span>
            {#if t.skip_history}
              <span class="vx-pill warn">No History</span>
            {/if}
          </div>
          <div class="target-actions">
            <button type="button" class="vx-btn vx-sm" onclick={() => editTarget(t)}>Edit</button>
            {#if confirmDeleteTargetId === t.id}
              <span class="confirm-label">Delete?</span>
              <button
                type="button"
                class="vx-btn vx-sm vx-danger"
                onclick={() => {
                  deleteTarget(t.id);
                  confirmDeleteTargetId = null;
                }}>Yes</button
              >
              <button type="button" class="vx-btn vx-sm" onclick={() => (confirmDeleteTargetId = null)}>No</button>
            {:else}
              <button type="button" class="vx-btn vx-sm vx-danger" onclick={() => (confirmDeleteTargetId = t.id)}>
                Delete
              </button>
            {/if}
          </div>
        </div>

        <div class="binding-targets">
          {#if t.delivery === "command"}
            Types into active window by default; reroutes spoken "{wake} &lt;target&gt;" commands.
          {:else if t.delivery === "inject"}
            Types or pastes text directly into the focused application window.
          {:else if t.delivery === "clipboard"}
            Copies transcribed text directly to your system clipboard.
          {:else if t.delivery === "open"}
            Opens: <code class="vx-code">{t.open}</code>
          {:else if t.delivery === "keys"}
            Presses: <code class="vx-code">{t.keys}</code>
          {:else if t.delivery === "system"}
            {describeCommand(t)}
          {:else if t.delivery === "answer" || t.delivery === "routine"}
            {describeCommand(t, targets)}
          {:else if t.delivery === "exec"}
            Cmd: <code class="vx-code">{t.command}</code>
          {:else if t.delivery === "file"}
            File: <code class="vx-code">{t.file_path}</code>
          {:else if t.delivery === "socket"}
            Socket: <code class="vx-code">{t.socket_host}:{t.socket_port}</code>
          {:else if t.delivery === "pipe"}
            Pipe: <code class="vx-code">{t.pipe_path}</code> {#if t.response_pipe}→ <code class="vx-code">{t.response_pipe}</code>{/if}
          {:else if t.delivery === "http" || t.delivery === "webhook"}
            API: <code class="vx-code">{t.http_url || t.webhook_url}</code>
          {:else if t.delivery === "mcp"}
            MCP Tool: <code class="vx-code">{t.mcp_tool || "speak_text"}</code>
          {:else if t.delivery === "speak"}
            Speech: Plays transcribed text via TTS
          {:else if t.delivery === "chat"}
            Chat: <code class="vx-code">{t.chat_model || "no model"}</code> @ <code class="vx-code">{t.chat_url || "no endpoint"}</code> → {t.chat_reply_mode || "speak"}
          {:else if t.delivery === "dbus"}
            DBus Signal: <code class="vx-code">{t.dbus_signal}</code>
          {/if}
        </div>
      </div>
    {:else}
      <div class="empty-state">
        <VxIcon name="route" size={28} />
        <p style="margin-top: 8px;">No output targets defined. Create one to route your transcription output!</p>
      </div>
    {/each}
  </div>
</section>

{#if showLibrary}
  <CommandLibraryModal existingTargets={targets} {wake} onAdd={addFromLibrary} onClose={() => (showLibrary = false)} />
{/if}

{#if editingTarget}
  <TargetEditorModal
    bind:editingTarget
    isNew={isEditingTargetNew}
    existingTargets={targets}
    isNested={false}
    onSave={saveTargetModal}
    onCancel={cancelTargetModal}
  />
{/if}

<style>
  .beta-tag {
    margin-left: 6px;
    padding: 1px 6px;
    border-radius: 999px;
    font-size: 0.72em;
    font-weight: 600;
    letter-spacing: 0.02em;
    vertical-align: middle;
    color: var(--vx-cyan-0);
    border: 1px solid currentColor;
  }

  .sub-row {
    padding-left: 18px;
  }

  .pause-controls {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .num-sm {
    min-width: 72px;
    width: 72px;
    text-align: right;
  }

  .unit {
    font-size: 12px;
    color: var(--vx-txt-2);
  }

  .head-actions {
    display: flex;
    flex-wrap: wrap;
    justify-content: flex-end;
    gap: 8px;
  }

  .targets-section {
    padding-bottom: 24px;
  }

  .vx-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 18px;
    padding: 12px 0;
    border-bottom: 1px solid var(--vx-line-subtle);
    cursor: pointer;
  }

  .vx-row:last-child {
    border-bottom: none;
    padding-bottom: 2px;
  }

  .vx-row-copy {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 3px;
  }

  .vx-row-label {
    font-size: 13px;
    font-weight: 500;
    color: var(--vx-txt-0);
  }

  .vx-row-hint {
    font-size: 12px;
    line-height: 1.48;
    color: var(--vx-txt-2);
  }

  .vx-row-hint code {
    background: var(--vx-bg-0);
    color: var(--vx-cyan-1);
    padding: 1px 5px;
    border-radius: 4px;
    font-family: var(--vx-mono);
    font-size: 11px;
    border: 1px solid var(--vx-line);
  }

  .select-slot {
    min-width: 220px;
  }

  .usage-note p {
    margin: 0;
    font-size: 12px;
    line-height: 1.55;
    color: var(--vx-txt-1);
  }

  .usage-note em {
    font-style: normal;
    font-family: var(--vx-mono);
    font-size: 11.5px;
    color: var(--vx-cyan-1);
  }

  .bindings-list {
    display: flex;
    flex-direction: column;
    gap: 10px;
  }

  .target-card {
    padding: 14px 16px;
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .target-card:hover {
    border-color: var(--vx-line-2);
  }

  .target-top {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    flex-wrap: wrap;
  }

  .target-title-row {
    display: flex;
    align-items: center;
    gap: 8px;
    flex-wrap: wrap;
  }

  .binding-title {
    font-size: 14px;
    font-weight: 600;
    color: var(--vx-txt-0);
  }

  .binding-targets {
    font-size: 12px;
    color: var(--vx-txt-2);
    line-height: 1.5;
  }

  .target-actions {
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .confirm-label {
    font-size: 11.5px;
    color: var(--vx-txt-2);
  }
</style>
