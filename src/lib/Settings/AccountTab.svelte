<script lang="ts">
  import type { AppConfig } from "../../stores/config";
  import { invoke } from "@tauri-apps/api/core";
  import { listen } from "@tauri-apps/api/event";
  import { onMount } from "svelte";
  import VxIcon from "../ui/VxIcon.svelte";

  let { cfg } = $props<{ cfg: AppConfig }>();

  interface AccountInfo {
    username: string | null;
    name: string;
    email: string;
    plan: string;
    status: string;
    subscriber: boolean;
    agent_name: string;
  }

  interface AccountStatus {
    server: string;
    signed_in: boolean;
    account: AccountInfo | null;
    hosted_mode: boolean;
    offline_fallback: boolean;
    problem: string | null;
    speech_problem: string | null;
  }

  let status = $state<AccountStatus | null>(null);
  let server = $state("");
  let username = $state("");
  let password = $state("");
  let busy = $state(false);
  let error = $state<string | null>(null);
  let showServer = $state(false);

  let changingPassword = $state(false);
  let currentPw = $state("");
  let newPw = $state("");
  let pwNote = $state<{ ok: boolean; text: string } | null>(null);

  /** Where someone asks to join the beta of the VoxCtrl service. */
  const BETA_SIGNUP_URL = "https://cloud.voxctrl.com/account";

  async function openBetaSignup(e: MouseEvent) {
    e.preventDefault();
    try {
      await invoke("open_external_url", { url: BETA_SIGNUP_URL });
    } catch (err) {
      error = String(err);
    }
  }

  const account = $derived(status?.account ?? null);
  const subscriber = $derived(!!account?.subscriber);

  async function load(refresh = false) {
    try {
      status = await invoke<AccountStatus>("account_status", { refresh });
      if (!server) server = status.server;
      if (!status.server) showServer = true;
    } catch (e) {
      error = String(e);
    }
  }

  onMount(() => {
    load(true);
    const unlisten = listen("account-changed", () => load(false));
    return () => {
      unlisten.then((f) => f()).catch(() => {});
    };
  });

  async function run(f: () => Promise<AccountStatus>) {
    busy = true;
    error = null;
    try {
      status = await f();
    } catch (e) {
      error = String(e);
    } finally {
      busy = false;
    }
  }

  function signIn(e: Event) {
    e.preventDefault();
    run(async () => {
      const s = await invoke<AccountStatus>("account_sign_in", { server, username, password });
      password = "";
      return s;
    });
  }

  function signOut() {
    run(() => invoke<AccountStatus>("account_sign_out"));
  }

  function setHosted(on: boolean) {
    run(() => invoke<AccountStatus>("account_set_hosted", { on }));
  }

  function setOffline(on: boolean) {
    run(() => invoke<AccountStatus>("account_set_offline_fallback", { on }));
  }

  // Settings → Account → Devices: Vox AI's end-to-end encrypted data key on
  // each device (recovery code, approving a new device). See docs/account.md.
  interface DeviceKeys {
    has_recovery: boolean;
    devices: number;
    waiting: number;
  }
  interface AgentDevices {
    keys: DeviceKeys | null;
    problem: string | null;
    this_code: string | null;
  }
  let devices = $state<AgentDevices | null>(null);
  let devicesBusy = $state(false);
  let devicesNote = $state<{ ok: boolean; text: string } | null>(null);
  let shownRecovery = $state<string | null>(null);
  let approveCode = $state("");
  let recoveryInput = $state("");

  const showDevices = $derived(!!status?.hosted_mode && subscriber && !cfg.agent.on_server);

  async function loadDevices() {
    try {
      devices = await invoke<AgentDevices>("agent_devices", { config: cfg });
    } catch (e) {
      devices = { keys: null, problem: String(e), this_code: null };
    }
  }

  $effect(() => {
    if (showDevices && devices === null) loadDevices();
  });

  async function deviceAction(f: () => Promise<string | null>) {
    devicesBusy = true;
    devicesNote = null;
    try {
      const note = await f();
      if (note) devicesNote = { ok: true, text: note };
    } catch (e) {
      devicesNote = { ok: false, text: String(e) };
    } finally {
      devicesBusy = false;
      await loadDevices();
    }
  }

  function makeRecoveryCode() {
    deviceAction(async () => {
      shownRecovery = await invoke<string>("agent_new_recovery_code", { config: cfg });
      return null;
    });
  }

  function approveDevice(e: Event) {
    e.preventDefault();
    deviceAction(async () => {
      await invoke("agent_approve_device", { config: cfg, code: approveCode });
      approveCode = "";
      return "Approved. The new device can open your Vox AI data now.";
    });
  }

  function useRecoveryCode(e: Event) {
    e.preventDefault();
    deviceAction(async () => {
      await invoke("agent_use_recovery_code", { config: cfg, code: recoveryInput });
      recoveryInput = "";
      return "This computer can open your Vox AI data now.";
    });
  }

  async function changePassword(e: Event) {
    e.preventDefault();
    pwNote = null;
    try {
      await invoke("account_change_password", { current: currentPw, new: newPw });
      pwNote = { ok: true, text: "Password changed. Your other devices need to sign in again." };
      currentPw = "";
      newPw = "";
      changingPassword = false;
    } catch (err) {
      pwNote = { ok: false, text: String(err) };
    }
  }
</script>

<section>
  <div class="vx-page-head">
    <div>
      <span class="vx-eyebrow">// system · account</span>
      <h2 class="vx-page-title">Account <span class="vx-pill warn beta-pill" data-testid="account-beta">Beta</span></h2>
      <p class="vx-page-sub">
        Sign in to your VoxCtrl account to use Vox AI. Once signed in, subscribers switch on
        <strong>Use the VoxCtrl service</strong>: the agent, and dictation if your account includes it, then run on it.
      </p>
    </div>
  </div>

  <div class="vx-banner warn beta-note" role="note" data-testid="account-beta-note">
    <VxIcon name="alert" size={15} />
    <span>
      <strong>Beta.</strong> Accounts, Vox Services and the Vox AI Agent are a pre-release feature: they may change,
      and the service may sometimes be down. Everything else in VoxCtrl works on this computer without an account.
      Want to be a beta tester? Ask for access at
      <a href={BETA_SIGNUP_URL} onclick={openBetaSignup} data-testid="account-beta-link">{BETA_SIGNUP_URL}</a>.
    </span>
  </div>

  {#if !status}
    <div class="vx-card"><div class="vx-card-body padded"><span class="vx-spinner"></span></div></div>
  {:else if !status.signed_in}
    <div class="vx-card">
      <div class="vx-card-head">
        <h3 class="vx-card-title"><VxIcon name="lock" size={14} /> Sign in</h3>
        <span class="vx-pill">Invite only</span>
      </div>
      <form class="vx-card-body padded form" onsubmit={signIn} data-testid="account-sign-in">
        {#if status.problem}
          <div class="vx-banner warn" role="status">
            <VxIcon name="alert" size={15} />
            <span>{status.problem}</span>
          </div>
        {/if}
        <label class="col-field">
          <span class="label">Username</span>
          <input type="text" class="full" bind:value={username} autocomplete="username" autocapitalize="none" spellcheck="false" required />
        </label>
        <label class="col-field">
          <span class="label">Password</span>
          <input type="password" class="full" bind:value={password} autocomplete="current-password" required />
        </label>
        {#if showServer}
          <label class="col-field">
            <span class="label">Account server</span>
            <input type="url" class="full mono" bind:value={server} placeholder="https://vox.example.com" required />
            <span class="hint">The address you were given with your invite (the same one your hosted agent uses).</span>
          </label>
        {:else}
          <span class="hint">
            Account server: <code>{server}</code>
            <button type="button" class="link" onclick={() => (showServer = true)}>Change</button>
          </span>
        {/if}
        {#if error}
          <div class="vx-banner bad" role="alert">
            <VxIcon name="alert" size={15} />
            <span>{error}</span>
          </div>
        {/if}
        <div class="actions">
          <button type="submit" class="vx-btn vx-primary" disabled={busy || !username || !password || !server}>
            {#if busy}<span class="vx-spinner"></span>{/if} Sign in
          </button>
        </div>
        <p class="hint">
          The VoxCtrl service is invite only during the beta. Once you're accepted, you'll get a link to choose your
          username and password.
        </p>
      </form>
    </div>
  {:else}
    <div class="vx-card">
      <div class="vx-card-head">
        <h3 class="vx-card-title"><VxIcon name="check-circle" size={14} /> Signed in</h3>
        {#if subscriber}
          <span class="vx-pill good" data-testid="account-subscriber">Subscriber{account?.plan ? ` · ${account.plan}` : ""}</span>
        {:else if account?.status === "paused"}
          <span class="vx-pill warn" data-testid="account-subscriber">Access paused</span>
        {:else}
          <span class="vx-pill" data-testid="account-subscriber">Not a subscriber</span>
        {/if}
      </div>
      <div class="vx-card-body padded">
        <div class="vx-row">
          <div class="vx-row-copy">
            <span class="vx-row-label">{account?.name || account?.username}</span>
            <span class="vx-row-hint">
              {account?.username}{account?.email ? ` · ${account.email}` : ""} · <span class="mono">{status.server}</span>
            </span>
          </div>
          <button type="button" class="vx-btn" onclick={signOut} disabled={busy}>Sign out</button>
        </div>
        {#if !subscriber}
          <p class="hint">
            {#if account?.status === "paused"}
              Your access to the VoxCtrl service is paused. VoxCtrl keeps working on this computer with your own
              settings.
            {:else}
              Your account has no subscription, so hosted mode isn't available. VoxCtrl keeps working on this computer
              with your own settings.
            {/if}
          </p>
        {/if}
        {#if status.problem}
          <div class="vx-banner warn" role="status">
            <VxIcon name="alert" size={15} />
            <span>{status.problem}</span>
          </div>
        {/if}
        <div class="actions">
          {#if !changingPassword}
            <button type="button" class="vx-btn vx-sm" onclick={() => (changingPassword = true)}>Change password</button>
          {/if}
          <button type="button" class="vx-btn vx-sm" onclick={() => run(() => invoke<AccountStatus>("account_status", { refresh: true }))} disabled={busy}>
            <VxIcon name="refresh" size={13} /> Refresh
          </button>
        </div>
        {#if changingPassword}
          <form class="form pw" onsubmit={changePassword}>
            <label class="col-field">
              <span class="label">Current password</span>
              <input type="password" class="full" bind:value={currentPw} autocomplete="current-password" required />
            </label>
            <label class="col-field">
              <span class="label">New password (at least 10 characters)</span>
              <input type="password" class="full" bind:value={newPw} autocomplete="new-password" minlength="10" required />
            </label>
            <div class="actions">
              <button type="submit" class="vx-btn vx-primary vx-sm" disabled={!currentPw || newPw.length < 10}>Save password</button>
              <button type="button" class="vx-btn vx-sm" onclick={() => (changingPassword = false)}>Cancel</button>
            </div>
          </form>
        {/if}
        {#if pwNote}
          <span class="hint" class:bad-text={!pwNote.ok} role="status">{pwNote.text}</span>
        {/if}
      </div>
    </div>

    {#if subscriber || status.hosted_mode}
      <div class="vx-card">
        <div class="vx-card-head">
          <h3 class="vx-card-title"><VxIcon name="globe" size={14} /> Hosted mode</h3>
          {#if status.hosted_mode}
            <span class="vx-pill cyan" data-testid="hosted-on">On</span>
          {/if}
        </div>
        <div class="vx-card-body padded">
          <label class="vx-row">
            <div class="vx-row-copy">
              <span class="vx-row-label">Use the VoxCtrl service</span>
              <span class="vx-row-hint">
                {#if status.hosted_mode && cfg.account.speech_not_offered}
                  Your agent runs on the service with your account. It doesn't include dictation, so that uses the
                  engine you pick under Engine.
                {:else}
                  Your agent runs on the service with your account, and so does dictation if your account includes it.
                {/if}
                Settings then shows
                only what you choose on this computer: microphone, hotkeys, output, overlay, text cleanup, your voice
                and your agent's name. Turning it off puts your own settings back exactly as they were.
              </span>
            </div>
            <input
              type="checkbox"
              checked={status.hosted_mode}
              disabled={busy}
              onchange={(e) => setHosted((e.currentTarget as HTMLInputElement).checked)}
              data-testid="hosted-toggle"
            />
          </label>
          {#if status.hosted_mode}
            {#if !cfg.account.speech_not_offered}
            <label class="vx-row">
              <div class="vx-row-copy">
                <span class="vx-row-label">Dictate on this computer when offline</span>
                <span class="vx-row-hint">
                  While the service can't be reached, transcribe here with Parakeet instead of showing an error.
                  Downloads the Parakeet model the first time it's needed.
                </span>
              </div>
              <input
                type="checkbox"
                checked={status.offline_fallback}
                disabled={busy}
                onchange={(e) => setOffline((e.currentTarget as HTMLInputElement).checked)}
              />
            </label>
            {/if}
            {#if status.speech_problem}
              <div class="vx-banner warn" role="status">
                <VxIcon name="alert" size={15} />
                <span>{status.speech_problem}</span>
              </div>
            {/if}
            {#if cfg.agent.allow_test_attestation}
              <p class="hint">
                The service is in its developer preview: what you say to the agent is not end-to-end encrypted yet.
              </p>
            {/if}
          {/if}
          {#if error}
            <div class="vx-banner bad" role="alert">
              <VxIcon name="alert" size={15} />
              <span>{error}</span>
            </div>
          {/if}
        </div>
      </div>
    {/if}

    {#if showDevices}
      <div class="vx-card" data-testid="account-devices">
        <div class="vx-card-head">
          <h3 class="vx-card-title"><VxIcon name="lock" size={14} /> Devices</h3>
          {#if devices?.keys}
            <span class="vx-pill">{devices.keys.devices} {devices.keys.devices === 1 ? "device" : "devices"}</span>
          {/if}
        </div>
        <div class="vx-card-body padded">
          <p class="hint">
            What you keep with Vox AI is encrypted with a key that only your devices hold. The service keeps that key
            only as locked copies.
          </p>
          {#if devices === null}
            <p class="hint">Checking…</p>
          {:else if devices.keys}
            {#if shownRecovery}
              <div class="vx-banner warn recovery" role="status" data-testid="recovery-code">
                <div>
                  <div class="label">Your recovery code</div>
                  <div class="code mono">{shownRecovery}</div>
                  <p class="hint">
                    Write it down and keep it somewhere safe. It is shown only this once. If you lose every device and
                    this code, your Vox AI data can't be opened again, by you or by us.
                  </p>
                  <button type="button" class="vx-btn vx-sm" onclick={() => (shownRecovery = null)}>I've saved it</button>
                </div>
              </div>
            {/if}
            <div class="vx-row">
              <div class="vx-row-copy">
                <span class="vx-row-label">Recovery code</span>
                <span class="vx-row-hint">
                  {#if devices.keys.has_recovery}
                    Set. It opens your data on a new device when no other device is at hand. Making a new one replaces
                    the old one.
                  {:else}
                    Not set yet. Make one so you can still open your data if you lose this computer.
                  {/if}
                </span>
              </div>
              <button type="button" class="vx-btn vx-sm" onclick={makeRecoveryCode} disabled={devicesBusy}>
                {devices.keys.has_recovery ? "Make a new code" : "Make a recovery code"}
              </button>
            </div>
            <form class="form approve" onsubmit={approveDevice}>
              <label class="col-field">
                <span class="label">
                  Approve a new device{devices.keys.waiting ? ` (${devices.keys.waiting} waiting)` : ""}
                </span>
                <span class="vx-row-hint">
                  Enter the 12-character code the new computer or phone shows. Only the device showing that code gets
                  your key.
                </span>
                <input
                  type="text"
                  class="full mono"
                  bind:value={approveCode}
                  placeholder="XXXX-XXXX-XXXX"
                  autocapitalize="characters"
                  spellcheck="false"
                  autocomplete="off"
                />
              </label>
              <div class="actions">
                <button type="submit" class="vx-btn vx-primary vx-sm" disabled={devicesBusy || approveCode.trim().length < 12}>
                  Approve
                </button>
              </div>
            </form>
          {:else}
            {#if devices.problem}
              <div class="vx-banner warn" role="status">
                <VxIcon name="alert" size={15} />
                <span>{devices.problem}</span>
              </div>
            {/if}
            {#if devices.this_code && devices.problem?.includes(devices.this_code)}
              <div class="vx-row">
                <div class="vx-row-copy">
                  <span class="vx-row-label">This computer's code</span>
                  <span class="vx-row-hint">Enter it on a device that already uses Vox AI: Settings → Account → Devices on a computer, Vox AI Agent → Devices on a phone.</span>
                </div>
                <span class="code mono" data-testid="this-device-code">{devices.this_code}</span>
              </div>
              <form class="form approve" onsubmit={useRecoveryCode}>
                <label class="col-field">
                  <span class="label">Or use your recovery code</span>
                  <input
                    type="text"
                    class="full mono"
                    bind:value={recoveryInput}
                    placeholder="XXXX-XXXX-XXXX-XXXX-XXXX-XXXX-XX"
                    autocapitalize="characters"
                    spellcheck="false"
                    autocomplete="off"
                  />
                </label>
                <div class="actions">
                  <button type="submit" class="vx-btn vx-primary vx-sm" disabled={devicesBusy || recoveryInput.trim().length < 26}>
                    Use recovery code
                  </button>
                </div>
              </form>
            {/if}
          {/if}
          <div class="actions">
            <button type="button" class="vx-btn vx-sm" onclick={() => deviceAction(async () => null)} disabled={devicesBusy}>
              <VxIcon name="refresh" size={13} /> Check again
            </button>
          </div>
          {#if devicesNote}
            <span class="hint" class:bad-text={!devicesNote.ok} role="status">{devicesNote.text}</span>
          {/if}
        </div>
      </div>
    {/if}
  {/if}
</section>

<style>
  .beta-pill {
    vertical-align: middle;
    margin-left: 8px;
    font-size: 11px;
  }
  .beta-note {
    margin-bottom: 14px;
  }
  .beta-note a {
    color: inherit;
    text-decoration: underline;
    word-break: break-all;
  }
  .form {
    display: flex;
    flex-direction: column;
    gap: 12px;
  }
  .pw {
    margin-top: 12px;
  }
  .col-field {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  .label {
    font-size: 13px;
    font-weight: 500;
    color: var(--vx-txt-0);
  }
  .full {
    width: 100%;
    min-width: 0;
  }
  .mono {
    font-family: var(--vx-mono);
    font-size: 12.5px;
  }
  .actions {
    display: flex;
    gap: 8px;
    align-items: center;
    flex-wrap: wrap;
    padding-top: 4px;
  }
  .link {
    background: none;
    border: none;
    padding: 0 0 0 6px;
    color: var(--vx-cyan, #4cc9f0);
    cursor: pointer;
    font: inherit;
  }
  .approve {
    margin-top: 10px;
  }
  .recovery {
    margin-bottom: 10px;
  }
  .code {
    font-size: 15px;
    letter-spacing: 0.06em;
    color: var(--vx-txt-0);
    user-select: all;
  }
  .bad-text {
    color: var(--vx-bad);
  }
  .vx-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 18px;
    padding: 10px 0;
    border-bottom: 1px solid var(--vx-line-subtle);
  }
  .vx-row:last-of-type {
    border-bottom: none;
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
</style>
