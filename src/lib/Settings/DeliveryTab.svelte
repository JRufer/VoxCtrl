<script lang="ts">
  import { onMount } from "svelte";
  import { invoke } from "@tauri-apps/api/core";
  import type { AppConfig } from "../../stores/config";
  import { config, configDirty } from "../../stores/config";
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
  const wake = $derived("Hey " + wakeName(activeCfg?.agent, $agentUnlocked));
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

  onMount(async () => {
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
</script>

<section class="delivery-section">
  <div class="vx-page-head">
    <div>
      <span class="vx-eyebrow">// control &amp; ui · text delivery</span>
      <h2 class="vx-page-title">Text Delivery &amp; Voice Routing</h2>
      <p class="vx-page-sub">
        How your words are typed or pasted, and how VoxCtrl listens for commands while you speak.
      </p>
    </div>
  </div>

  {#if activeCfg?.features}
    <div class="vx-card">
      <div class="vx-card-head">
        <h3 class="vx-card-title"><VxIcon name="keyboard" size={14} /> Typing and pasting</h3>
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
      </div>
    </div>

    <div class="vx-card">
      <div class="vx-card-head">
        <h3 class="vx-card-title"><VxIcon name="mic" size={14} /> Listening for commands</h3>
      </div>
      <div class="vx-card-body">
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
</section>

<style>
  .delivery-section {
    padding-bottom: 24px;
  }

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
</style>
