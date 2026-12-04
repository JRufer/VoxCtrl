<script lang="ts">
  import type { AppConfig } from "../../stores/config";
  import { config, configDirty } from "../../stores/config";
  import { invoke } from "@tauri-apps/api/core";
  import VxIcon from "../ui/VxIcon.svelte";

  let { cfg = $bindable() } = $props<{ cfg: AppConfig }>();
  function markDirty() {
    config.set(cfg);
    configDirty.set(true);
  }

  interface AgentCheck {
    ok: boolean;
    name: string;
    message: string;
    warning: string | null;
  }

  let testing = $state(false);
  let check = $state<AgentCheck | null>(null);

  const name = $derived(cfg.agent.name?.trim() || "Hermes");
  const ttsOff = $derived(cfg.agent.speak_replies && !cfg.tts.enabled);
  const noServer = $derived(cfg.agent.on_server && !cfg.engine?.remote_openai?.endpoint?.trim());

  async function testConnection() {
    testing = true;
    check = null;
    try {
      check = await invoke<AgentCheck>("check_agent", { config: cfg });
    } catch (e: any) {
      check = { ok: false, name, message: e.toString(), warning: null };
    } finally {
      testing = false;
    }
  }

  function toggle(key: "enabled" | "on_server" | "speak_replies" | "keep_card_pinned") {
    return (e: Event) => {
      cfg.agent[key] = (e.currentTarget as HTMLInputElement).checked;
      check = null;
      markDirty();
    };
  }
</script>

<section>
  <div class="vx-page-head">
    <div>
      <span class="vx-eyebrow">// voice &amp; ai · agent</span>
      <h2 class="vx-page-title">AI Agent</h2>
      <p class="vx-page-sub">
        Talk to your {name} agent by voice. Say <strong>“Hey Vox, send this to {name}”</strong> and your message; the
        reply is spoken and shown on the overlay, never typed.
      </p>
    </div>
  </div>

  <div class="vx-card">
    <div class="vx-card-head">
      <h3 class="vx-card-title"><VxIcon name="send" size={14} /> Connection</h3>
      {#if check}
        <span class="vx-pill" class:good={check.ok} class:bad={!check.ok}>
          {#if check.ok}
            <VxIcon name="check" size={12} /> Connected
          {:else}
            <VxIcon name="alert" size={12} /> Not connected
          {/if}
        </span>
      {/if}
    </div>
    <div class="vx-card-body padded">
      <label class="vx-row" style="padding-top: 0;">
        <div class="vx-row-copy">
          <span class="vx-row-label">Agent commands</span>
          <span class="vx-row-hint">
            Off, nothing you say is ever sent to an agent. On, only what follows the wake word and the agent's name is.
          </span>
        </div>
        <input type="checkbox" checked={cfg.agent.enabled} onchange={toggle("enabled")} data-testid="agent-enabled" />
      </label>

      <label class="vx-row">
        <div class="vx-row-copy">
          <span class="vx-row-label">Use the VoxCtrl server</span>
          <span class="vx-row-hint">
            {#if cfg.agent.on_server}
              Turns go through the VoxCtrl server set under <strong>Engine</strong>. It holds the agent's address and
              key, and your phone and this computer share one conversation.
            {:else}
              This computer talks to the agent itself, with the address and key below. The conversation is this
              computer's own.
            {/if}
          </span>
        </div>
        <input type="checkbox" checked={cfg.agent.on_server} onchange={toggle("on_server")} data-testid="agent-on-server" />
      </label>

      {#if noServer}
        <div class="vx-banner warn" role="alert">
          <VxIcon name="alert" size={15} />
          <span>No VoxCtrl server is set under <strong>Engine</strong>. Set one there, or turn this off to connect directly.</span>
        </div>
      {/if}

      {#if !cfg.agent.on_server}
        <div class="vx-grid-2">
          <label class="col-field">
            <span class="vx-row-label">Agent address</span>
            <input
              type="text"
              class="full mono"
              bind:value={cfg.agent.url}
              onchange={markDirty}
              placeholder="http://127.0.0.1:8642"
            />
          </label>
          <label class="col-field">
            <span class="vx-row-label">Agent key</span>
            <input
              type="password"
              class="full"
              bind:value={cfg.agent.api_key}
              onchange={markDirty}
              placeholder="Hermes's API_SERVER_KEY"
              autocomplete="off"
            />
          </label>
        </div>
        <div class="vx-grid-2">
          <label class="col-field">
            <span class="vx-row-label">Name you say</span>
            <input type="text" class="full" bind:value={cfg.agent.name} onchange={markDirty} placeholder="Hermes" />
          </label>
          <label class="col-field">
            <span class="vx-row-label">Longest turn (seconds)</span>
            <input type="number" class="full" min="10" max="3600" bind:value={cfg.agent.timeout_secs} onchange={markDirty} />
          </label>
        </div>
        <span class="hint">
          In Hermes, set <code>API_SERVER_ENABLED=true</code> and an <code>API_SERVER_KEY</code> in
          <code>~/.hermes/.env</code>, then run <code>hermes gateway</code>. It listens on port 8642.
        </span>
      {/if}

      <div class="action-row">
        <button type="button" class="vx-btn vx-primary" onclick={testConnection} disabled={testing || noServer}>
          {#if testing}
            <span class="vx-spinner"></span> Testing…
          {:else}
            <VxIcon name="zap" size={14} /> Test connection
          {/if}
        </button>
        {#if check}
          <span class="vx-pill" class:good={check.ok} class:bad={!check.ok} data-testid="agent-test-status">
            {check.message}
          </span>
        {/if}
      </div>
      {#if check?.warning}
        <div class="vx-banner warn" role="alert">
          <VxIcon name="shield" size={15} />
          <span>{check.warning}</span>
        </div>
      {/if}
    </div>
  </div>

  <div class="vx-card">
    <div class="vx-card-head">
      <h3 class="vx-card-title"><VxIcon name="volume" size={14} /> Replies</h3>
    </div>
    <div class="vx-card-body padded">
      <label class="vx-row" style="padding-top: 0;">
        <div class="vx-row-copy">
          <span class="vx-row-label">Speak replies</span>
          <span class="vx-row-hint">
            Read {name}'s reply aloud with your text-to-speech voice, a sentence at a time as it arrives. The full text
            is always on the overlay.
          </span>
        </div>
        <input type="checkbox" checked={cfg.agent.speak_replies} onchange={toggle("speak_replies")} />
      </label>
      {#if ttsOff}
        <div class="vx-banner warn" role="alert">
          <VxIcon name="alert" size={15} />
          <span>Text-to-Speech is off, so replies are shown but not spoken. Turn it on under <strong>Text-to-Speech</strong>.</span>
        </div>
      {/if}

      <label class="vx-row">
        <div class="vx-row-copy">
          <span class="vx-row-label">Reply window (seconds)</span>
          <span class="vx-row-hint">
            After a reply, your next dictation goes straight back to {name} for this long, with no wake word. The
            overlay shows when it is open. 0 turns it off; “Hey Vox, reply to {name}” always works.
          </span>
        </div>
        <input type="number" class="num-sm" min="0" max="120" bind:value={cfg.agent.reply_window_secs} onchange={markDirty} />
      </label>

      <label class="vx-row" style="border-bottom: none;">
        <div class="vx-row-copy">
          <span class="vx-row-label">Keep the reply on screen</span>
          <span class="vx-row-hint">Leave the reply on the overlay until your next dictation, for long answers.</span>
        </div>
        <input type="checkbox" checked={cfg.agent.keep_card_pinned} onchange={toggle("keep_card_pinned")} />
      </label>
    </div>
  </div>

  <div class="vx-card">
    <div class="vx-card-head">
      <h3 class="vx-card-title"><VxIcon name="terminal" size={14} /> What to say</h3>
    </div>
    <div class="vx-card-body padded">
      <dl class="phrases">
        <dt>“Hey Vox, send this to {name} …”</dt>
        <dd>Sends the rest. Also “tell {name}” and “ask {name}”.</dd>
        <dt>Just speak, while the reply window is open</dt>
        <dd>Replies in the same conversation.</dd>
        <dt>“Hey Vox, reply to {name} …”</dt>
        <dd>Replies to the last conversation at any time.</dd>
        <dt>“Hey Vox, new {name} conversation …”</dt>
        <dd>Starts fresh.</dd>
        <dt>“Yes” or “no”</dt>
        <dd>Answers when {name} asks to approve a command. Silence is a no.</dd>
        <dt>“Hey Vox, stop”</dt>
        <dd>Stops the speech; said again, stops {name}'s run.</dd>
        <dt>“Hey Vox, done with {name}”</dt>
        <dd>Ends the conversation.</dd>
      </dl>
      <span class="hint">
        {name} keeps its own record of what you send it. VoxCtrl logs only lengths and timings, never the words.
      </span>
    </div>
  </div>
</section>

<style>
  .vx-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 18px;
    padding: 10px 0;
    border-bottom: 1px solid var(--vx-line-subtle);
    cursor: pointer;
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

  .col-field {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .full {
    width: 100%;
    min-width: 0;
  }

  .mono {
    font-family: var(--vx-mono);
    font-size: 12.5px;
  }

  .num-sm {
    min-width: 96px;
    width: 96px;
    text-align: right;
  }

  .action-row {
    display: flex;
    align-items: center;
    gap: 10px;
    flex-wrap: wrap;
    padding-top: 8px;
    border-top: 1px solid var(--vx-line-subtle);
  }

  .phrases {
    display: grid;
    grid-template-columns: minmax(0, 1fr) minmax(0, 1fr);
    gap: 8px 18px;
    margin: 0;
  }

  .phrases dt {
    font-size: 13px;
    font-weight: 500;
    color: var(--vx-txt-0);
  }

  .phrases dd {
    margin: 0;
    font-size: 12px;
    line-height: 1.48;
    color: var(--vx-txt-2);
  }
</style>
