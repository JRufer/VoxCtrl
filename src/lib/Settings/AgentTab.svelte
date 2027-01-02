<script lang="ts">
  import type { AppConfig } from "../../stores/config";
  import { config, configDirty } from "../../stores/config";
  import { invoke } from "@tauri-apps/api/core";
  import { listen } from "@tauri-apps/api/event";
  import { untrack } from "svelte";
  import VxIcon from "../ui/VxIcon.svelte";
  import CustomSelect from "./CustomSelect.svelte";
  import AgentSkills from "./AgentSkills.svelte";
  import AgentMemory from "./AgentMemory.svelte";
  import AgentBackup from "./AgentBackup.svelte";
  import type { OutputTarget } from "./routing-types";
  import { agentAllowed } from "../../stores/agentAccess";

  let { cfg = $bindable(), onOpenAccount } = $props<{ cfg: AppConfig; onOpenAccount?: () => void }>();
  function markDirty() {
    config.set(cfg);
    configDirty.set(true);
  }

  interface AgentCheck {
    ok: boolean;
    name: string;
    message: string;
    warning: string | null;
    /** The agent can ask to use this computer's targets (a hosted agent). */
    local_actions: boolean;
    /** Requests travel end-to-end encrypted in a sealed session. */
    sealed: boolean;
  }

  interface UsageCounter {
    used: number;
    limit: number | null;
    remaining: number | null;
  }

  interface Usage {
    plan: string | null;
    period_end: string | null;
    turns: UsageCounter | null;
    searches: UsageCounter | null;
    fetches: UsageCounter | null;
  }

  const kindOptions = [
    { value: "hermes", label: "Hermes (your own)" },
    { value: "voxagent", label: "VoxCtrl hosted agent" },
  ];

  let testing = $state(false);
  let check = $state<AgentCheck | null>(null);
  let usage = $state<Usage | null>(null);
  let usageError = $state<string | null>(null);
  let loadingUsage = $state(false);
  let targets = $state<OutputTarget[]>([]);

  /** Remote agent commands: whether the account's phone can reach this computer. */
  interface RemoteStatus {
    state: "off" | "connected" | "problem";
    targets: number;
    message: string | null;
  }
  let remote = $state<RemoteStatus | null>(null);
  const signedIn = $derived(!!cfg.account?.username);

  /** Your own agent (a Hermes you run, your own VoxCtrl server's agent) needs no
   * account. Only Vox AI does: with "Use the VoxCtrl service" (hosted mode) on
   * under Account the agent is the account's, so it is for a signed-in
   * subscriber, and otherwise everything on this page is off (the app refuses
   * agent turns too). See stores/agentAccess.ts `agentAllowed`. */
  interface AccountAccess {
    signed_in: boolean;
    account: { subscriber: boolean; status: string } | null;
    hosted_mode?: boolean;
  }
  let access = $state<AccountAccess | null>(null);
  const locked = $derived(!access || !agentAllowed(access));
  const paused = $derived(!!access?.signed_in && !access.account?.subscriber);
  $effect(() => {
    const load = () =>
      invoke<AccountAccess>("account_status", { refresh: false })
        .then((s) => (access = s ?? { signed_in: false, account: null }))
        .catch(() => (access = { signed_in: false, account: null }));
    load();
    let stop: (() => void) | undefined;
    listen("account-changed", load).then((u) => (stop = u));
    return () => stop?.();
  });
  $effect(() => {
    const load = () =>
      invoke<RemoteStatus>("remote_commands_status")
        .then((s) => (remote = s))
        .catch(() => (remote = null));
    load();
    let stop: (() => void) | undefined;
    listen("remote-commands-changed", load).then((u) => (stop = u));
    return () => stop?.();
  });

  /** Local actions and the usage meter belong to a hosted agent; through a
   * server, the server's agent decides, so both are offered there too. */
  const hosted = $derived(cfg.agent.on_server || cfg.agent.kind === "voxagent");

  $effect(() => {
    invoke<OutputTarget[]>("get_targets")
      .then((t) => (targets = t ?? []))
      .catch(() => (targets = []));
  });

  async function loadUsage() {
    loadingUsage = true;
    usageError = null;
    try {
      usage = await invoke<Usage>("agent_usage", { config: cfg });
    } catch (e: any) {
      usage = null;
      usageError = e.toString();
    } finally {
      loadingUsage = false;
    }
  }

  function counter(label: string, c: UsageCounter | null): string | null {
    if (!c) return null;
    if (c.limit === null) return `${c.used.toLocaleString()} ${label} used`;
    return `${(c.remaining ?? 0).toLocaleString()} of ${c.limit.toLocaleString()} ${label} left`;
  }

  function toggleTarget(id: string) {
    return (e: Event) => {
      const on = (e.currentTarget as HTMLInputElement).checked;
      const rest = (cfg.agent.local_targets ?? []).filter((t: string) => t !== id);
      cfg.agent.local_targets = on ? [...rest, id] : rest;
      markDirty();
    };
  }

  /** The agent's name: what you say after "Hey", and what it is told it is called. No name = "Vox".
   * While Vox AI is locked (Vox Services on, no subscription) only "Hey Vox" works, so the
   * page says that rather than a name that would not wake anything. */
  const name = $derived(
    (!locked && cfg.agent.on_server && !cfg.account?.hosted_mode && check?.ok && check.name ? check.name : !locked ? cfg.agent.name : "")?.trim() ||
      "Vox",
  );
  /** Short names are easy for speech recognition to mishear. */
  const shortName = $derived(name !== "Vox" && name.replace(/[^\p{L}\p{N}]/gu, "").length < 5);
  let alsoHeardDraft = $state("");
  $effect(() => {
    alsoHeardDraft = (cfg.agent.also_heard_as ?? []).join(", ");
  });
  function saveAlsoHeard() {
    cfg.agent.also_heard_as = alsoHeardDraft
      .split(",")
      .map((s: string) => s.trim())
      .filter((s: string) => s.length > 0);
    markDirty();
  }
  /** Hosted mode: the account sets the agent's address and key. */
  const managed = $derived(!!cfg.account?.hosted_mode);
  let nameDraft = $state("");
  let savingName = $state(false);
  let nameNote = $state<{ ok: boolean; text: string } | null>(null);
  $effect(() => {
    if (managed && !savingName) nameDraft = cfg.agent.name ?? "";
  });

  /** In hosted mode the name lives on the account, shared with your phone. */
  async function saveName() {
    savingName = true;
    nameNote = null;
    try {
      await invoke("account_set_agent_name", { name: nameDraft });
      nameNote = { ok: true, text: "Saved. Your other signed-in apps use this name too." };
    } catch (e: any) {
      nameNote = { ok: false, text: e.toString() };
    } finally {
      savingName = false;
    }
  }
  interface Soul {
    text: string;
    /** The user has written none: this is the agent's default. */
    is_default: boolean;
    updated_at: string | null;
    max_chars: number;
  }

  /** Bumped after an import, to fetch the skills again. */
  let skillsGeneration = $state(0);

  /** soul.md: kept by the hosted agent, one per account, read on every turn. */
  let soul = $state<Soul | null>(null);
  let soulDraft = $state("");
  let soulError = $state<string | null>(null);
  let loadingSoul = $state(false);
  let savingSoul = $state(false);
  let soulNote = $state<string | null>(null);
  const soulChanged = $derived(soul !== null && soulDraft !== soul.text);
  const soulLength = $derived([...(soulDraft ?? "").trim()].length);
  const soulTooLong = $derived(soul !== null && soulLength > soul.max_chars);
  /** The connection the soul.md comes from: load it again when this changes. */
  const soulSource = $derived(
    [cfg.agent.on_server, cfg.agent.kind, cfg.agent.url, cfg.agent.api_key, cfg.engine?.remote_openai?.endpoint].join("|"),
  );

  async function loadSoul(keepEdits: boolean) {
    if (keepEdits && soulChanged) return;
    loadingSoul = true;
    soulError = null;
    soulNote = null;
    try {
      const answer = await invoke<Soul>("agent_soul", { config: cfg });
      if (typeof answer?.text !== "string") throw new Error("The agent gave no soul.md.");
      soul = answer;
      soulDraft = answer.text;
    } catch (e: any) {
      soul = null;
      soulError = e.toString();
    } finally {
      loadingSoul = false;
    }
  }

  /** Reload: save the edited soul.md to the agent. It reads it on every turn, so the next question uses it. */
  async function reloadSoul() {
    if (!soul) return;
    savingSoul = true;
    soulError = null;
    soulNote = null;
    try {
      soul = await invoke<Soul>("save_agent_soul", { config: cfg, text: soulDraft, maxChars: soul.max_chars });
      soulDraft = soul.text;
      soulNote = soul.is_default
        ? `Back to the default. Your next question to ${name} uses it.`
        : `Reloaded. Your next question to ${name} uses it.`;
    } catch (e: any) {
      soulError = e.toString();
    } finally {
      savingSoul = false;
    }
  }

  /** Open a .md file from disk into the editor; Reload sends it. */
  async function openSoulFile(e: Event) {
    const input = e.currentTarget as HTMLInputElement;
    const file = input.files?.[0];
    input.value = "";
    if (!file) return;
    soulDraft = (await file.text()).replace(/\r\n/g, "\n");
    soulNote = null;
  }

  $effect(() => {
    soulSource;
    if (hosted && !noServer && !locked) untrack(() => loadSoul(true));
  });

  const ttsOff = $derived(cfg.agent.speak_replies && !cfg.tts.enabled);
  /** The address `engine.remote_openai` starts with. No VoxCtrl server listens there, so with no
   * key or pairing and no dictation going there, nobody has set a server up. Mirrors
   * crates/voxctrl-config/src/engine.rs `server_unset`. */
  const UNSET_SERVER = "http://localhost:8000/v1";
  const noServer = $derived.by(() => {
    if (!cfg.agent.on_server) return false;
    const server = cfg.engine?.remote_openai;
    const endpoint = server?.endpoint?.trim() ?? "";
    const paired = !!server?.api_key?.trim() || !!server?.tls_fingerprint?.trim();
    return !endpoint || (endpoint === UNSET_SERVER && cfg.engine?.backend !== "remote-openai" && !paired);
  });

  /** Vox AI needs the account: offer to sign in, or to switch it on once signed in. */
  const canTurnOn = $derived(!!access?.signed_in && !!access.account?.subscriber);
  const offerVoxAi = $derived(!!access && !access.hosted_mode && (!access.signed_in || canTurnOn));
  let turningOn = $state(false);
  let turnOnError = $state<string | null>(null);
  async function turnOnVoxAi() {
    turningOn = true;
    turnOnError = null;
    try {
      access = await invoke<AccountAccess>("account_set_hosted", { on: true, agentCommands: true });
      check = null;
    } catch (e: any) {
      turnOnError = e.toString();
    } finally {
      turningOn = false;
    }
  }

  async function testConnection() {
    testing = true;
    check = null;
    try {
      check = await invoke<AgentCheck>("check_agent", { config: cfg });
    } catch (e: any) {
      check = { ok: false, name, message: e.toString(), warning: null, local_actions: false, sealed: false };
    } finally {
      testing = false;
    }
  }

  function toggle(
    key:
      | "enabled"
      | "on_server"
      | "speak_replies"
      | "keep_card_pinned"
      | "allow_test_attestation"
      | "remote_commands",
  ) {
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
      <h2 class="vx-page-title">Vox AI Agent</h2>
      <p class="vx-page-sub">
        Talk to your agent by voice. Say <strong>“Hey {name}”</strong> and your message; the reply is spoken and shown
        on the overlay, never typed.
      </p>
    </div>
  </div>

  {#if locked && access}
    <div class="vx-banner warn" role="status" data-testid="agent-locked">
      <VxIcon name="lock" size={15} />
      <span>
        {#if paused}
          Your VoxCtrl account is paused, so Vox AI is off. It comes back when your subscription is active again. To use
          your own Hermes or VoxCtrl server meanwhile, switch off <strong>Use the VoxCtrl service</strong> under Account.
        {:else}
          Vox AI is part of Vox Services: sign in under the Account tab to use it. To use your own Hermes or VoxCtrl
          server instead, switch off <strong>Use the VoxCtrl service</strong> under Account; that needs no account.
        {/if}
      </span>
      {#if onOpenAccount}
        <button type="button" class="vx-btn" onclick={onOpenAccount} data-testid="agent-open-account">Account</button>
      {/if}
    </div>
  {/if}

  {#if offerVoxAi}
    <div class="vx-banner cyan" role="status" data-testid="agent-vox-ai-offer">
      <VxIcon name="lock" size={15} />
      <span>
        {#if canTurnOn}
          <strong>You're signed in, but Vox AI is off.</strong> Turning it on switches on agent commands with
          your account's agent, and its dictation if your account includes it. Your own settings come back if you turn
          it off under Account.
        {:else}
          <strong>Sign in to use Vox AI.</strong> Your account sets it up, so there is nothing to fill in below. The
          settings below are for your own agent, which needs no account.
        {/if}
        {#if turnOnError}<br />{turnOnError}{/if}
      </span>
      {#if canTurnOn}
        <button type="button" class="vx-btn vx-primary" onclick={turnOnVoxAi} disabled={turningOn} data-testid="agent-turn-on">
          {#if turningOn}<span class="vx-spinner"></span>{/if} Turn on Vox AI
        </button>
      {:else if onOpenAccount}
        <button type="button" class="vx-btn vx-primary" onclick={onOpenAccount} data-testid="agent-sign-in">Sign in</button>
      {/if}
    </div>
  {/if}

  <fieldset class="agent-body" disabled={locked} inert={locked} aria-disabled={locked} data-testid="agent-body">
  <div class="vx-card">
    <div class="vx-card-head">
      <h3 class="vx-card-title"><VxIcon name="send" size={14} /> Connection</h3>
      {#if check}
        <span class="vx-pill" class:good={check.ok} class:bad={!check.ok}>
          {#if check.ok && check.sealed}
            <VxIcon name="shield" size={12} /> Connected, end-to-end encrypted
          {:else if check.ok}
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
            Off, nothing you say is ever sent to an agent. On, only what follows “Hey {name}” (or “Vox Control” and
            the agent's name) is.
          </span>
        </div>
        <input type="checkbox" checked={cfg.agent.enabled} onchange={toggle("enabled")} data-testid="agent-enabled" />
      </label>

      {#if signedIn}
        <label class="vx-row">
          <div class="vx-row-copy">
            <span class="vx-row-label">Remote agent commands</span>
            <span class="vx-row-hint" data-testid="agent-remote-hint">
              Let {name} on your phone (VoxCtrl Keys, signed in to this account) use the targets ticked under
              <strong>Targets {name} may use on this computer</strong>, as if you had asked here. You approve each one on
              the phone, and a "From your phone" card shows here when it runs.
              {#if cfg.agent.remote_commands && remote?.state === "connected"}
                Your phone can reach this computer ({remote.targets === 1 ? "1 target" : `${remote.targets} targets`}).
              {:else if cfg.agent.remote_commands && remote?.state === "problem" && remote.message}
                {remote.message}
              {/if}
            </span>
          </div>
          <input
            type="checkbox"
            checked={cfg.agent.remote_commands}
            onchange={toggle("remote_commands")}
            data-testid="agent-remote-commands"
          />
        </label>
        {#if cfg.agent.remote_commands && (cfg.agent.local_targets ?? []).length === 0}
          <span class="hint">No targets are ticked yet, so your phone has nothing to use here. Tick some below.</span>
        {/if}
      {/if}

      {#if !managed}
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
          <span>
            No VoxCtrl server of your own is set up, so there is nothing to connect to yet. {#if offerVoxAi}For Vox AI, use
            the button at the top of this page.{/if} For your own server, set it under <strong>Engine</strong>. To connect to your own
            agent directly, turn this off.
          </span>
        </div>
      {/if}
      {/if}

      {#if managed}
        <span class="hint">The agent's address and key come from your account (<strong>Account</strong>).</span>
      {:else if !cfg.agent.on_server}
        <div class="vx-row">
          <div class="vx-row-copy">
            <span class="vx-row-label">Agent type</span>
            <span class="vx-row-hint">
              A Hermes you run yourself, or the hosted VoxCtrl agent with your account's key. Both use the same
              voice commands.
            </span>
          </div>
          <div class="select-wrap">
            <CustomSelect
              bind:value={cfg.agent.kind}
              options={kindOptions}
              onchange={() => {
                check = null;
                usage = null;
                markDirty();
              }}
            />
          </div>
        </div>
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
              placeholder={cfg.agent.kind === "voxagent" ? "Your hosted agent key" : "Hermes's API_SERVER_KEY"}
              autocomplete="off"
            />
          </label>
        </div>
        <div class="vx-grid-2">
          <label class="col-field">
            <span class="vx-row-label">Longest turn (seconds)</span>
            <input type="number" class="full" min="10" max="3600" bind:value={cfg.agent.timeout_secs} onchange={markDirty} />
          </label>
        </div>
        {#if cfg.agent.kind === "voxagent"}
          <span class="hint">
            Use the address and key from your hosted agent account. Always use an <code>https://</code> address.
            VoxCtrl talks to it end to end encrypted when it offers that, and keeps this computer's key in its own
            data folder; your data key never leaves memory.
          </span>
          <label class="vx-row">
            <div class="vx-row-copy">
              <span class="vx-row-label">Trust test attestation</span>
              <span class="vx-row-hint">
                For development servers only. A development server proves what it runs with a test quote that
                proves nothing, so anyone in between could read what you say. Leave this off for the real service:
                this version of VoxCtrl cannot check its hardware proof yet and will not connect.
              </span>
            </div>
            <input
              type="checkbox"
              checked={cfg.agent.allow_test_attestation}
              onchange={toggle("allow_test_attestation")}
              data-testid="agent-test-attestation"
            />
          </label>
        {:else}
          <span class="hint">
            In Hermes, set <code>API_SERVER_ENABLED=true</code> and an <code>API_SERVER_KEY</code> in
            <code>~/.hermes/.env</code>, then run <code>hermes gateway</code>. It listens on port 8642.
          </span>
        {/if}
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

  {#if hosted || (signedIn && cfg.agent.remote_commands)}
    <div class="vx-card">
      <div class="vx-card-head">
        <h3 class="vx-card-title"><VxIcon name="shield" size={14} /> Hosted agent</h3>
      </div>
      <div class="vx-card-body padded">
        {#if hosted}
        <div class="vx-row" style="padding-top: 0;">
          <div class="vx-row-copy">
            <span class="vx-row-label">Usage this month</span>
            <span class="vx-row-hint" data-testid="agent-usage">
              {#if usage}
                {[counter("turns", usage.turns), counter("searches", usage.searches), counter("page reads", usage.fetches)]
                  .filter(Boolean)
                  .join(" · ")}{usage.plan ? ` on the ${usage.plan} plan` : ""}.
              {:else if usageError}
                {usageError}
              {:else}
                A hosted agent's plan has a monthly allowance. A Hermes you run has none.
              {/if}
            </span>
          </div>
          <button type="button" class="vx-btn" onclick={loadUsage} disabled={loadingUsage || noServer}>
            {#if loadingUsage}<span class="vx-spinner"></span>{:else}<VxIcon name="refresh" size={14} />{/if} Check usage
          </button>
        </div>
        {/if}

        <div class="vx-row-copy targets-head">
          <span class="vx-row-label">Targets {name} may use on this computer</span>
          <span class="vx-row-hint">
            {name} may ask to send text to these, such as "add that to my journal". It is told their names, never what
            they run, and each one waits for your yes. Silence is a no. None are allowed until you tick them.
          </span>
        </div>
        {#if targets.length === 0}
          <span class="hint">No targets yet. Add them under <strong>Commands</strong>.</span>
        {:else}
          {#each targets as target (target.id)}
            <label class="vx-row target-row">
              <div class="vx-row-copy">
                <span class="vx-row-label">{target.label || target.id}</span>
                <span class="vx-row-hint mono">{target.id} · {target.delivery}</span>
              </div>
              <input
                type="checkbox"
                checked={(cfg.agent.local_targets ?? []).includes(target.id)}
                onchange={toggleTarget(target.id)}
                data-testid={`agent-target-${target.id}`}
              />
            </label>
          {/each}
        {/if}
        {#if check?.ok && !check.local_actions && (cfg.agent.local_targets ?? []).length > 0}
          <span class="hint">{name} does not use targets on your computer yet; they are offered once it does.</span>
        {/if}
      </div>
    </div>
  {/if}

  <div class="vx-card">
    <div class="vx-card-head">
      <h3 class="vx-card-title"><VxIcon name="mic" size={14} /> Name and wake phrase</h3>
    </div>
    <div class="vx-card-body padded">
      <div class="vx-row" style="padding-top: 0;">
        <div class="vx-row-copy">
          <span class="vx-row-label">Agent's name</span>
          <span class="vx-row-hint">
            Say <strong>“Hey {name}”</strong> to talk to it, and it answers to this name when you ask. “Vox Control”
            always works too. With no name it is Vox: “Hey Vox”.
            {#if managed}
              It is saved to your account, so VoxCtrl Keys on your phone uses it too.
            {:else if cfg.agent.on_server}
              Your VoxCtrl server names its agent (<code>VOXCTRL_SERVER_AGENT_NAME</code>), and that name wins once
              the server has been asked; this one is used until then.
            {/if}
          </span>
        </div>
      </div>
      {#if managed}
        <div class="name-row">
          <input
            type="text"
            class="full"
            maxlength="40"
            bind:value={nameDraft}
            placeholder="Vox"
            data-testid="agent-hosted-name"
          />
          <button
            type="button"
            class="vx-btn"
            onclick={saveName}
            disabled={savingName || !nameDraft.trim() || nameDraft.trim() === (cfg.agent.name ?? "")}
          >
            {#if savingName}<span class="vx-spinner"></span>{/if} Save name
          </button>
        </div>
        {#if nameNote}
          <span class="hint" class:bad-text={!nameNote.ok} role="status">{nameNote.text}</span>
        {/if}
      {:else}
        <input
          type="text"
          class="full"
          maxlength="40"
          bind:value={cfg.agent.name}
          onchange={markDirty}
          placeholder="Vox"
          data-testid="agent-name"
        />
      {/if}

      <label class="col-field also-heard">
        <span class="vx-row-label">Also heard as</span>
        <input
          type="text"
          class="full"
          bind:value={alsoHeardDraft}
          onchange={saveAlsoHeard}
          placeholder={name === "Vox" ? "" : "e.g. other spellings of " + name}
          data-testid="agent-also-heard"
        />
        <span class="vx-row-hint">
          Other ways your speech engine writes the name, separated by commas. If “Hey {name}” does not wake it, look
          in <strong>History</strong> for how the name came out and add that spelling here.
        </span>
      </label>
      {#if shortName}
        <div class="vx-banner warn" role="status">
          <VxIcon name="alert" size={15} />
          <span>
            Short names are easy to mishear, and only an exact match counts for names under five letters. Add the
            spellings you see in History above.
          </span>
        </div>
      {/if}
    </div>
  </div>

  {#if hosted}
    <div class="vx-card">
      <div class="vx-card-head">
        <h3 class="vx-card-title"><VxIcon name="sparkles" size={14} /> soul.md</h3>
        {#if soul && !soul.is_default}
          <span class="vx-pill">Your own</span>
        {:else if soul}
          <span class="vx-pill">Default</span>
        {/if}
      </div>
      <div class="vx-card-body padded">
        <div class="vx-row-copy" style="padding-bottom: 8px;">
          <span class="vx-row-label">How {name} sounds</span>
          <span class="vx-row-hint">
            Your soul.md tells {name} its personality, tone and style, in plain words or Markdown. It is kept with
            your agent account, so your phone uses the same one. It cannot change {name}'s name, tools or safety
            rules, and how replies fit a spoken answer or a text field still applies.
          </span>
        </div>
        <textarea
          class="full mono soul-text"
          rows="10"
          bind:value={soulDraft}
          oninput={() => (soulNote = null)}
          disabled={!soul || savingSoul}
          placeholder={loadingSoul ? "Loading…" : "Your soul.md"}
          spellcheck="true"
          data-testid="agent-soul"
        ></textarea>
        <div class="soul-actions">
          <span class="vx-row-hint" class:bad-text={soulTooLong}>
            {#if soul}{soulLength.toLocaleString()} of {soul.max_chars.toLocaleString()} characters{/if}
          </span>
          <span class="soul-buttons">
            <label class="vx-btn" class:disabled={!soul}>
              <VxIcon name="upload" size={14} /> Open file…
              <input type="file" accept=".md,.markdown,.txt,text/markdown,text/plain" onchange={openSoulFile} hidden disabled={!soul} />
            </label>
            {#if soul && !soul.is_default}
              <button
                type="button"
                class="vx-btn"
                onclick={() => {
                  soulDraft = "";
                  soulNote = null;
                }}
                disabled={savingSoul}
                title="Clear it; Reload then goes back to the default"
              >
                Use default
              </button>
            {/if}
            {#if soulChanged}
              <button type="button" class="vx-btn" onclick={() => soul && (soulDraft = soul.text)} disabled={savingSoul}>
                Discard
              </button>
              <button
                type="button"
                class="vx-btn vx-primary"
                onclick={reloadSoul}
                disabled={savingSoul || soulTooLong}
                data-testid="agent-soul-reload"
              >
                {#if savingSoul}<span class="vx-spinner"></span>{:else}<VxIcon name="refresh" size={14} />{/if} Reload soul.md
              </button>
            {:else}
              <button type="button" class="vx-btn" onclick={() => loadSoul(false)} disabled={loadingSoul || noServer}>
                {#if loadingSoul}<span class="vx-spinner"></span>{:else}<VxIcon name="download" size={14} />{/if} Fetch again
              </button>
            {/if}
          </span>
        </div>
        {#if soulError}
          <span class="hint bad-text" role="alert">{soulError}</span>
        {:else if soulNote}
          <span class="hint" role="status">{soulNote}</span>
        {:else if soulChanged}
          <span class="hint">Not in use yet. Press <strong>Reload soul.md</strong> to send it to {name}.</span>
        {/if}
      </div>
    </div>

    {#key skillsGeneration}
      <AgentSkills {cfg} {name} canLoad={!noServer && !locked} />
    {/key}

    {#key skillsGeneration}
      <AgentMemory {cfg} {name} canLoad={!noServer && !locked} />
    {/key}

    <AgentBackup
      {cfg}
      {name}
      canLoad={!noServer && !locked}
      onImported={() => {
        // An import can change the soul.md, the memory and the skills: show them as they are now.
        if (!soulChanged) loadSoul(false);
        skillsGeneration += 1;
      }}
    />
  {/if}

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
            overlay shows when it is open. 0 turns it off; “Hey {name}” always works.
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
        <dt>“Hey {name}, …”</dt>
        <dd>Sends the rest to {name}, unless it names a command (“Hey {name}, notes, …”).</dd>
        <dt>Just speak, while the reply window is open</dt>
        <dd>Replies in the same conversation. With <strong>Talk straight to the agent</strong> on, always.</dd>
        <dt>“Write …” (also “Hey {name}, write …”)</dt>
        <dd>Types the rest at your cursor exactly as you said it, like a dictation. {name} never sees it.</dd>
        <dt>“Vox Control, tell {name} …”</dt>
        <dd>The long form, which always works. Also “ask {name}” and “reply to {name}”.</dd>
        <dt>“Hey {name}, new conversation …”</dt>
        <dd>Starts fresh.</dd>
        <dt>“Yes” or “no”</dt>
        <dd>Answers when {name} asks to approve a command. Silence is a no.</dd>
        <dt>“Hey {name}, stop”</dt>
        <dd>Stops the speech; said again, stops {name}'s run.</dd>
        <dt>“Hey {name}, we're done”</dt>
        <dd>Ends the conversation.</dd>
      </dl>
      <span class="hint">
        {name} keeps its own record of what you send it. VoxCtrl logs only lengths and timings, never the words.
      </span>
    </div>
  </div>
  </fieldset>
</section>

<style>
  .agent-body {
    border: 0;
    margin: 0;
    padding: 0;
    min-width: 0;
    display: contents;
  }
  /* Locked: shown, so a subscriber can see what they would get, but dimmed
     and out of reach (the fieldset is disabled and inert). */
  .agent-body[disabled] > :global(*) {
    opacity: 0.5;
    pointer-events: none;
    user-select: none;
  }
  .soul-text {
    resize: vertical;
    min-height: 160px;
    line-height: 1.5;
  }
  .soul-actions {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    flex-wrap: wrap;
    padding-top: 8px;
  }
  .soul-buttons {
    display: flex;
    gap: 8px;
    flex-wrap: wrap;
  }
  .vx-btn.disabled {
    opacity: 0.5;
    pointer-events: none;
  }
  .also-heard {
    padding-top: 12px;
  }
  .name-row {
    display: flex;
    gap: 8px;
    align-items: center;
  }
  .bad-text {
    color: var(--vx-bad, #e5484d);
  }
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

  .select-wrap {
    min-width: 220px;
  }

  .targets-head {
    padding: 12px 0 4px;
  }

  .target-row:last-child {
    border-bottom: none;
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
