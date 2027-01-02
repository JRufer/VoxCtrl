<script lang="ts">
  import { onMount } from "svelte";
  import { invoke } from "@tauri-apps/api/core";
  import type { AppConfig } from "../../stores/config";
  import { config } from "../../stores/config";
  import type { OutputTarget, HotkeyBinding } from "./routing-types";
  import { newOutputTarget } from "./routing-types";
  import { describeCommand } from "./describe-command";
  import CommandLibraryModal from "./CommandLibraryModal.svelte";
  import TargetEditorModal from "./TargetEditorModal.svelte";
  import VxIcon from "../ui/VxIcon.svelte";
  import { agentUnlocked, wakeName } from "../../stores/agentAccess";

  let { cfg = $bindable() } = $props<{ cfg?: AppConfig }>();

  let activeCfg = $derived(cfg ?? $config);
  /** The wake phrase: "Hey" and the agent's name while the agent is on and unlocked, else "Hey Vox". */
  const wake = $derived(
    "Hey " + wakeName(activeCfg?.agent, $agentUnlocked),
  );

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
  .head-actions {
    display: flex;
    flex-wrap: wrap;
    justify-content: flex-end;
    gap: 8px;
  }

  .targets-section {
    padding-bottom: 24px;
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
