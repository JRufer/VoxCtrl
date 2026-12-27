<script lang="ts">
  import { onMount, onDestroy } from "svelte";
  import { invoke } from "@tauri-apps/api/core";
  import { listen, type UnlistenFn } from "@tauri-apps/api/event";
  import { open as openExternal } from "@tauri-apps/plugin-shell";
  import VxTopbar from "../ui/VxTopbar.svelte";
  import VxIcon from "../ui/VxIcon.svelte";
  import {
    formatBytes,
    progressPercent,
    type UpdateCheckPayload,
    type UpdateInfo,
    type UpdateProgress,
  } from "./update-types";

  type Phase = "checking" | "available" | "up-to-date" | "installing" | "installed" | "failed";

  let phase = $state<Phase>("checking");
  let info = $state<UpdateInfo | null>(null);
  let currentVersion = $state("");
  let progress = $state<UpdateProgress | null>(null);
  let errorMsg = $state<string | null>(null);

  let unlisten: UnlistenFn[] = [];

  const percent = $derived(progressPercent(progress));

  onMount(async () => {
    unlisten.push(
      await listen<UpdateProgress>("update-progress", (e) => {
        progress = e.payload;
      }),
    );
    unlisten.push(
      await listen<string>("update-installed", () => {
        phase = "installed";
      }),
    );
    unlisten.push(
      await listen<string>("update-failed", (e) => {
        phase = "failed";
        errorMsg = e.payload;
      }),
    );

    await load();
  });

  onDestroy(() => {
    unlisten.forEach((fn) => fn());
  });

  async function load() {
    try {
      let payload = await invoke<UpdateCheckPayload>("get_pending_update");
      if (!payload.update) {
        payload = await invoke<UpdateCheckPayload>("check_for_update");
      }
      currentVersion = payload.current_version;
      info = payload.update;
      phase = payload.update ? "available" : "up-to-date";
    } catch (e) {
      phase = "failed";
      errorMsg = `${e}`;
    }
  }

  async function install() {
    if (!info?.can_self_update) return;
    phase = "installing";
    errorMsg = null;
    progress = { downloaded: 0, total: info.download_size };
    try {
      await invoke("install_update");
    } catch (e) {
      phase = "failed";
      errorMsg = `${e}`;
    }
  }

  async function notNow() {
    await invoke("dismiss_update");
  }

  async function skip() {
    if (!info) return;
    try {
      await invoke("skip_update_version", { version: info.version });
    } catch (e) {
      console.error("Could not record the skipped version:", e);
    }
    await notNow();
  }

  async function openReleasePage() {
    try {
      await openExternal(info?.release_url ?? "https://github.com/JRufer/VoxCtrl/releases/latest");
    } catch (e) {
      console.error("Could not open the release page:", e);
    }
  }
</script>

<main class="vx-win">
  <VxTopbar scope="update">
    {#snippet right()}
      {#if info && phase !== "up-to-date"}
        <span class="vx-pill cyan">{info.current_version} → {info.version}</span>
      {:else if currentVersion}
        <span class="vx-pill good"><VxIcon name="check" size={11} /> v{currentVersion}</span>
      {/if}
    {/snippet}
  </VxTopbar>

  <div class="vx-win-body update-body">
    <div class="update-container">
      <div class="update-head">
        <span class="vx-eyebrow">// software update</span>
        <h1>
          {#if phase === "up-to-date"}
            VoxCtrl is up to date
          {:else if phase === "installed"}
            Restarting into {info?.version}
          {:else if phase === "installing"}
            Updating to {info?.version}
          {:else if info}
            VoxCtrl {info.version} is available
          {:else}
            Checking for updates…
          {/if}
        </h1>
        {#if info && phase !== "up-to-date"}
          <p class="sub">You have {info.current_version} — {info.version} is the latest release.</p>
        {:else if phase === "up-to-date"}
          <p class="sub">Version {currentVersion} is the latest release.</p>
        {/if}
      </div>

      {#if phase === "checking"}
        <div class="vx-card centered">
          <span class="vx-spinner lg" aria-hidden="true"></span>
          <p class="sub">Asking GitHub for the latest release…</p>
        </div>
      {:else if phase === "up-to-date"}
        <div class="vx-banner good">
          <VxIcon name="check-circle" size={16} />
          <span>Nothing to install. Check again any time from the tray or Settings → General.</span>
        </div>
      {:else if info}
        {#if info.notes}
          <section class="vx-card notes-card">
            <div class="vx-card-head">
              <h2 class="vx-card-title">What's new since {info.current_version}</h2>
            </div>
            <div class="notes">
              {#each info.notes.split("\n") as line}
                {#if line.startsWith("## ")}
                  <h3 class="note-version">{line.slice(3)}</h3>
                {:else}
                  <div>{line || "\u00a0"}</div>
                {/if}
              {/each}
            </div>
          </section>
        {/if}

        {#if !info.can_self_update && info.unsupported_reason}
          <div class="vx-banner warn">
            <VxIcon name="alert" size={16} />
            <span>{info.unsupported_reason}</span>
          </div>
        {/if}

        {#if phase === "installing"}
          <section class="vx-card progress-block">
            <div class="bar" class:indeterminate={percent === null}>
              <div class="fill" style={percent === null ? "" : `width: ${percent}%`}></div>
            </div>
            <p class="sub">
              {#if percent === null}
                Downloading {info.asset_name ?? "the update"}…
              {:else}
                Downloading — {percent}% of {formatBytes(progress?.total ?? info.download_size)}
              {/if}
            </p>
            <p class="hint">
              VoxCtrl keeps running until the download is verified. Nothing is replaced before then.
            </p>
          </section>
        {:else if phase === "installed"}
          <div class="vx-banner good">
            <VxIcon name="check-circle" size={16} />
            <span>The new version is installed. VoxCtrl is closing and will start again in a moment.</span>
          </div>
        {:else if info.can_self_update}
          <p class="body">
            VoxCtrl will download {formatBytes(info.download_size)}, verify it against the checksum
            GitHub published, replace itself and restart. Your settings, models and voices are not
            touched.
          </p>
        {/if}

        {#if phase === "failed" && errorMsg}
          <div class="vx-banner bad" role="alert">
            <VxIcon name="alert" size={16} />
            <div class="err-copy">
              <strong>Update failed</strong>
              <p>{errorMsg}</p>
              <p class="hint">Your current version is untouched and still working.</p>
            </div>
          </div>
        {/if}
      {:else if phase === "failed" && errorMsg}
        <div class="vx-banner bad" role="alert">
          <VxIcon name="alert" size={16} />
          <span>{errorMsg}</span>
        </div>
      {/if}
    </div>
  </div>

  <footer class="vx-win-footer">
    {#if phase === "installing" || phase === "installed"}
      <button type="button" class="vx-btn" onclick={notNow} disabled={phase === "installing"}>
        Close
      </button>
    {:else if phase === "up-to-date"}
      <button type="button" class="vx-btn vx-primary" onclick={notNow}>Close</button>
    {:else if info}
      <button type="button" class="vx-btn vx-ghost" onclick={skip}>Skip this version</button>
      <div class="right-actions">
        <button type="button" class="vx-btn" onclick={notNow}>Not now</button>
        {#if info.can_self_update}
          <button type="button" class="vx-btn vx-primary" onclick={install}>
            <VxIcon name="download" size={14} /> Update and restart
          </button>
        {:else}
          <button type="button" class="vx-btn vx-primary" onclick={openReleasePage}>
            <VxIcon name="external" size={14} /> Open download page
          </button>
        {/if}
      </div>
    {:else}
      <button type="button" class="vx-btn" onclick={notNow}>Close</button>
    {/if}
  </footer>
</main>

<style>
  .update-body {
    padding: 20px 22px;
  }

  .update-container {
    width: 100%;
    max-width: 560px;
    margin: 0 auto;
    min-height: 0;
    display: flex;
    flex-direction: column;
    gap: 14px;
  }

  /* The change log is the one part that gives way when the window is short:
     it scrolls inside its card, so everything around it stays in view. */
  .update-container > :global(*) {
    flex: none;
  }

  .update-container > .notes-card {
    flex: 0 1 auto;
    min-height: 140px;
    display: flex;
    flex-direction: column;
  }

  .update-head h1 {
    margin: 4px 0 0;
    font-size: 20px;
    font-weight: 600;
    letter-spacing: -0.02em;
    color: var(--vx-txt-0);
  }

  .sub {
    margin: 4px 0 0;
    font-size: 12.5px;
    color: var(--vx-txt-2);
  }

  .body {
    margin: 0;
    font-size: 13px;
    line-height: 1.55;
    color: var(--vx-txt-1);
  }

  .hint {
    margin: 2px 0 0;
    font-size: 11.5px;
    line-height: 1.45;
    color: var(--vx-txt-2);
  }

  .notes {
    padding: 14px 16px;
    font-size: 12.5px;
    line-height: 1.55;
    color: var(--vx-txt-1);
    white-space: pre-wrap;
    word-break: break-word;
    flex: 0 1 auto;
    min-height: 0;
    overflow-y: auto;
  }

  .note-version {
    font-family: var(--vx-mono);
    font-size: 12px;
    font-weight: 600;
    color: var(--vx-cyan-1);
    margin: 10px 0 4px;
  }

  .note-version:first-child {
    margin-top: 0;
  }

  .progress-block {
    padding: 16px;
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .bar {
    width: 100%;
    height: 7px;
    border-radius: 999px;
    background: var(--vx-bg-4);
    overflow: hidden;
  }

  .fill {
    height: 100%;
    border-radius: 999px;
    background: linear-gradient(90deg, var(--vx-cyan-d), var(--vx-cyan-0));
    transition: width 0.2s ease-out;
  }

  .bar.indeterminate .fill {
    width: 35%;
    animation: pulse 1.2s ease-in-out infinite;
  }

  .err-copy {
    display: flex;
    flex-direction: column;
    gap: 3px;
  }

  .err-copy p {
    margin: 0;
  }

  .centered {
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 10px;
    padding: 32px 20px;
  }

  .vx-spinner.lg {
    width: 24px;
    height: 24px;
    border-width: 2.5px;
  }

  .right-actions {
    display: flex;
    align-items: center;
    gap: 8px;
    margin-left: auto;
  }

  @keyframes pulse {
    0%, 100% { opacity: 1; }
    50% { opacity: 0.4; }
  }
</style>
