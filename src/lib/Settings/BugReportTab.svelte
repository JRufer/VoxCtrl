<script lang="ts">
  import { onMount } from "svelte";
  import { invoke } from "@tauri-apps/api/core";
  import { open as openExternal } from "@tauri-apps/plugin-shell";
  import { save as saveDialog } from "@tauri-apps/plugin-dialog";
  import VxIcon from "../ui/VxIcon.svelte";
  import CustomSelect from "./CustomSelect.svelte";

  type Limits = {
    cooldown_seconds: number;
    per_day: number;
    per_month: number;
    min_description_chars: number;
    max_description_chars: number;
  };

  type Context = {
    relay_configured: boolean;
    issues_new_url: string;
    log_path: string;
    install_id: string;
    limits: Limits;
    submissions_last_day: number;
    submissions_last_month: number;
  };

  type Preview = {
    markdown: string;
    title: string;
    fingerprint: string;
    blocked_reason: string | null;
    can_submit: boolean;
    github_url: string;
  };

  type Outcome = { ok: boolean; issue_url: string | null; message: string };

  type Statement = {
    summary: string;
    description: string;
    area: string;
    frequency: string;
  };

  const AREAS = [
    "Recording / hotkeys",
    "Transcription accuracy or speed",
    "Audio input or devices",
    "Text-to-speech",
    "Output targets / routing",
    "Settings window or overlay",
    "Installing or updating",
    "Crash or freeze",
    "Something else",
  ];

  const FREQUENCIES = [
    { value: "always", label: "Every time" },
    { value: "sometimes", label: "Sometimes" },
    { value: "once", label: "It happened once" },
  ];

  let statement = $state<Statement>({
    summary: "",
    description: "",
    area: AREAS[0],
    frequency: "always",
  });

  type ActionStatus = {
    type: "ok" | "error";
    message: string;
    url?: string;
    path?: string;
  };

  let context = $state<Context | null>(null);
  let preview = $state<Preview | null>(null);
  let previewing = $state(false);
  let previewError = $state<string | null>(null);
  let showPreview = $state(false);
  let sending = $state(false);
  let outcome = $state<Outcome | null>(null);
  let actionStatus = $state<ActionStatus | null>(null);
  let savedPath = $state<string | null>(null);
  let copied = $state(false);
  let identityReset = $state(false);

  const descriptionLength = $derived(statement.description.trim().length);
  const minChars = $derived(context?.limits.min_description_chars ?? 30);
  const maxChars = $derived(context?.limits.max_description_chars ?? 4000);
  const formComplete = $derived(
    statement.summary.trim().length > 0 &&
      descriptionLength >= minChars &&
      descriptionLength <= maxChars
  );

  async function refreshContext() {
    try {
      context = await invoke<Context>("bug_report_context");
    } catch (e) {
      console.error("Failed to read bug report context:", e);
    }
  }

  onMount(refreshContext);

  let debounce: ReturnType<typeof setTimeout> | undefined;
  $effect(() => {
    const snapshot: Statement = { ...statement };
    if (!formComplete) {
      preview = null;
      return;
    }
    if (debounce) clearTimeout(debounce);
    debounce = setTimeout(() => buildPreview(snapshot), 400);
    return () => {
      if (debounce) clearTimeout(debounce);
    };
  });

  async function buildPreview(snapshot: Statement) {
    previewing = true;
    previewError = null;
    try {
      preview = await invoke<Preview>("preview_bug_report", { statement: snapshot });
    } catch (e) {
      previewError = String(e);
      preview = null;
    } finally {
      previewing = false;
    }
  }

  async function ensurePreview(): Promise<Preview | null> {
    if (!preview) {
      await buildPreview({ ...statement });
    }
    return preview;
  }

  async function send() {
    if (!statement.summary.trim()) {
      actionStatus = {
        type: "error",
        message: "Please provide a one-line summary above before submitting.",
      };
      return;
    }
    if (descriptionLength < minChars) {
      actionStatus = {
        type: "error",
        message: `Please write at least ${minChars} characters in the description so we can understand what happened.`,
      };
      return;
    }
    const currentPreview = await ensurePreview();
    if (!currentPreview) {
      actionStatus = {
        type: "error",
        message: previewError ?? "Could not build bug report preview. Please check your inputs.",
      };
      return;
    }
    if (context?.relay_configured && currentPreview.blocked_reason) {
      actionStatus = {
        type: "error",
        message: currentPreview.blocked_reason,
      };
      return;
    }
    sending = true;
    outcome = null;
    actionStatus = null;
    try {
      if (context?.relay_configured) {
        outcome = await invoke<Outcome>("submit_bug_report", {
          statement: { ...statement },
        });
        if (outcome.ok) {
          actionStatus = {
            type: "ok",
            message: "Bug report submitted successfully! Thank you — your report has been filed.",
            url: outcome.issue_url ?? undefined,
          };
        }
      } else {
        try {
          await navigator.clipboard.writeText(currentPreview.markdown);
        } catch (_) {}

        let reportFile = savedPath;
        if (!reportFile) {
          try {
            reportFile = await invoke<string>("save_bug_report", {
              statement: { ...statement, summary: statement.summary.trim() || "Bug report" },
              path: null,
            });
            savedPath = reportFile;
          } catch (e) {
            console.warn("Could not auto-save report file for submit:", e);
          }
        }

        const targetUrl =
          currentPreview.github_url ?? context?.issues_new_url ?? "https://github.com/JRufer/VoxCtrl/issues/new";
        const ok = await openLink(targetUrl);
        if (ok) {
          actionStatus = {
            type: "ok",
            message: reportFile
              ? `Bug report submission initiated! Issue form opened on GitHub (and full report copied to clipboard). Report file saved to ${reportFile}.`
              : "Bug report submission initiated! Issue form opened on GitHub (and copied to clipboard). Review and click 'Submit new issue' on GitHub to finalize.",
            url: targetUrl,
            path: reportFile ?? undefined,
          };
        } else {
          actionStatus = {
            type: "error",
            message: previewError ?? "Could not open GitHub in your browser. The report has been copied to your clipboard.",
            url: targetUrl,
            path: reportFile ?? undefined,
          };
        }
      }
    } catch (e) {
      outcome = { ok: false, issue_url: null, message: String(e) };
      actionStatus = {
        type: "error",
        message: `Submission failed: ${e}`,
      };
    } finally {
      sending = false;
      await refreshContext();
      if (formComplete) await buildPreview({ ...statement });
    }
  }

  async function openGitHub() {
    if (!statement.summary.trim() || descriptionLength < minChars) {
      actionStatus = {
        type: "error",
        message: `Please provide a summary and at least ${minChars} characters of description before opening on GitHub.`,
      };
      return;
    }
    const currentPreview = await ensurePreview();
    if (!currentPreview) {
      actionStatus = {
        type: "error",
        message: previewError ?? "Could not build bug report preview.",
      };
      return;
    }

    let reportFile = savedPath;
    if (!reportFile) {
      try {
        reportFile = await invoke<string>("save_bug_report", {
          statement: { ...statement, summary: statement.summary.trim() || "Bug report" },
          path: null,
        });
        savedPath = reportFile;
      } catch (e) {
        console.warn("Could not auto-save report file for GitHub:", e);
      }
    }

    try {
      await navigator.clipboard.writeText(currentPreview.markdown);
    } catch (_) {}
    outcome = null;
    actionStatus = null;
    const ok = await openLink(currentPreview.github_url);
    if (ok) {
      actionStatus = {
        type: "ok",
        message: reportFile
          ? `Action complete: Opened issue form on GitHub in your browser. Full report saved to ${reportFile} and copied to clipboard.`
          : "Action complete: Opened issue form on GitHub in your browser.",
        url: currentPreview.github_url,
        path: reportFile ?? undefined,
      };
    } else {
      actionStatus = {
        type: "error",
        message: previewError ?? "Could not open GitHub in your browser. Full report has been copied to your clipboard.",
        url: currentPreview.github_url,
        path: reportFile ?? undefined,
      };
    }
  }

  async function saveToFile() {
    if (!statement.summary.trim() || descriptionLength < minChars) {
      actionStatus = {
        type: "error",
        message: `Please provide a summary and at least ${minChars} characters of description before saving.`,
      };
      return;
    }
    actionStatus = null;
    try {
      let path: string | null = null;
      try {
        const suggested = await invoke<string>("suggested_bug_report_filename");
        path = await saveDialog({
          defaultPath: suggested,
          filters: [{ name: "Markdown", extensions: ["md"] }],
        });
      } catch (dialogErr) {
        console.warn("Save dialog not available or canceled:", dialogErr);
      }
      savedPath = await invoke<string>("save_bug_report", {
        statement: {
          ...statement,
          summary: statement.summary.trim() || "Bug report",
        },
        path: path ?? null,
      });
      actionStatus = {
        type: "ok",
        message: `Action complete: Bug report saved to ${savedPath}`,
        path: savedPath,
      };
    } catch (e) {
      actionStatus = {
        type: "error",
        message: `Could not save the report: ${e}`,
      };
    }
  }

  async function copyReport() {
    if (!statement.summary.trim() || descriptionLength < minChars) {
      actionStatus = {
        type: "error",
        message: `Please provide a summary and at least ${minChars} characters of description before copying.`,
      };
      return;
    }
    const currentPreview = await ensurePreview();
    if (!currentPreview) {
      actionStatus = {
        type: "error",
        message: previewError ?? "Could not build bug report preview.",
      };
      return;
    }
    actionStatus = null;
    try {
      await navigator.clipboard.writeText(currentPreview.markdown);
      copied = true;
      actionStatus = {
        type: "ok",
        message: "Action complete: Full bug report copied to clipboard.",
      };
      setTimeout(() => (copied = false), 2500);
    } catch (e) {
      actionStatus = {
        type: "error",
        message: `Could not copy the report: ${e}`,
      };
    }
  }

  async function openFolder(path?: string) {
    try {
      await invoke("open_report_folder", { path: path ?? savedPath ?? null });
    } catch (e) {
      console.warn("Could not open folder:", e);
    }
  }

  async function openLink(url: string): Promise<boolean> {
    previewError = null;
    try {
      await invoke("open_external_url", { url });
      return true;
    } catch (e) {
      try {
        await openExternal(url);
        return true;
      } catch (err) {
        const msg = String(err || e);
        previewError = `Could not open that link: ${msg}`;
        if (actionStatus) {
          actionStatus = {
            type: "error",
            message: `Could not open link in browser: ${msg}`,
            url,
          };
        }
        return false;
      }
    }
  }

  async function resetIdentity() {
    try {
      const fresh = await invoke<string>("reset_bug_report_identity");
      identityReset = true;
      setTimeout(() => (identityReset = false), 3000);
      if (context) {
        context = { ...context, install_id: fresh, submissions_last_day: 0, submissions_last_month: 0 };
      }
    } catch (e) {
      previewError = `Could not reset the report ID: ${e}`;
    }
  }
</script>

<section>
  <div class="vx-page-head">
    <div>
      <span class="vx-eyebrow">// system · diagnostics</span>
      <h2 class="vx-page-title">Report a Bug</h2>
      <p class="vx-page-sub">
        Zero background telemetry — this page is the only part of VoxCtrl that ever sends anything about your machine, and only after you review it.
      </p>
    </div>
  </div>

  <!-- Disclosure precedes the form so privacy guarantees are clear before typing -->
  <div class="vx-card">
    <div class="vx-card-head">
      <h3 class="vx-card-title"><VxIcon name="shield" size={14} /> What gets sent</h3>
      <span class="vx-pill good">Audited in CI</span>
    </div>
    <div class="vx-card-body padded">
      <div class="ledger">
        <div class="ledger-col included">
          <div class="ledger-head"><VxIcon name="check" size={13} /> Included</div>
          <ul>
            <li><strong>What you write below.</strong> This is the only text of yours that travels.</li>
            <li><strong>Version and build</strong> — which VoxCtrl, installed how, with which GPU features compiled in.</li>
            <li><strong>Operating system</strong>, kernel or Windows build, and CPU architecture.</li>
            <li><strong>Hardware</strong> — CPU model, core count, total memory, display adapter name.</li>
            <li><strong>Desktop and session</strong> (Linux), and your language, e.g. <code>en</code>.</li>
            <li><strong>Settings</strong>, with everything below stripped out first.</li>
            <li><strong>Output targets and hotkeys</strong> — how many, of which kinds, which keys. Not their names or contents.</li>
            <li><strong>The tail of VoxCtrl's log</strong>, up to 400 lines, with names, addresses and folders outside your home replaced.</li>
          </ul>
        </div>
        <div class="ledger-col excluded">
          <div class="ledger-head"><VxIcon name="x" size={13} /> Never included</div>
          <ul>
            <li><strong>Anything you have dictated.</strong> The log is written so transcribed text cannot reach it in the first place.</li>
            <li><strong>API keys and access tokens.</strong> Reported only as set or not set.</li>
            <li><strong>Your name, username, hostname, email or IP address.</strong></li>
            <li><strong>File paths.</strong> A folder setting is reported as "default" or "custom", never as a path. In the log your home folder becomes <code>~</code> and any other folder of yours <code>&lt;custom path&gt;</code>.</li>
            <li><strong>Custom vocabulary, snippets and prompts.</strong> Counted, never quoted.</li>
            <li><strong>Names you chose</strong> — the agent's, targets', voices you added — <strong>shell commands, URLs and webhook secrets.</strong></li>
            <li><strong>Audio.</strong> No recording, no sample, ever.</li>
          </ul>
        </div>
      </div>
      <p class="hint" style="margin: 0;">
        Nothing happens on its own. You can read the whole report before sending; the log this quotes is at
        <code>{context?.log_path ?? "…"}</code>.
      </p>
    </div>
  </div>

  <div class="vx-card">
    <div class="vx-card-head">
      <h3 class="vx-card-title"><VxIcon name="bug" size={14} /> What went wrong</h3>
    </div>
    <div class="vx-card-body padded">
      <div class="field col">
        <label class="field-caption" for="bug-summary">One-line summary</label>
        <input
          id="bug-summary"
          type="text"
          class="full"
          maxlength="140"
          placeholder="e.g. Recording stops after about a second on Windows"
          bind:value={statement.summary}
        />
      </div>

      <div class="vx-grid-2">
        <div class="field col">
          <span class="field-caption">Which part of VoxCtrl</span>
          <CustomSelect bind:value={statement.area} options={AREAS} />
        </div>
        <div class="field col">
          <span class="field-caption">How often</span>
          <CustomSelect bind:value={statement.frequency} options={FREQUENCIES} />
        </div>
      </div>

      <div class="field col">
        <div class="field-label-row">
          <label class="field-caption" for="bug-description">
            What you did, what happened, and what you expected
          </label>
          <span class="counter" class:short={descriptionLength > 0 && descriptionLength < minChars}>
            {descriptionLength} / {maxChars} characters
          </span>
        </div>
        <textarea
          id="bug-description"
          class="full description"
          maxlength={maxChars}
          placeholder={"1. I pressed my dictation hotkey and spoke for ten seconds.\n2. The overlay appeared but no text arrived.\n3. I expected the text to be typed into my editor."}
          bind:value={statement.description}
        ></textarea>
        {#if descriptionLength < minChars}
          <div class="counter" class:short={descriptionLength > 0}>
            At least {minChars} please; steps to reproduce are worth more than anything else here
          </div>
        {/if}
        <p class="hint" style="margin: 0;">
          Write it as if to someone who cannot see your screen. Please do not paste logs or settings here — they are attached already.
        </p>
      </div>
    </div>
  </div>

  {#if previewError}
    <div class="vx-banner warn" role="alert">
      <VxIcon name="alert" size={15} />
      <span>{previewError}</span>
    </div>
  {/if}

  {#if preview?.blocked_reason}
    <div class="vx-banner warn" role="alert">
      <VxIcon name="alert" size={15} />
      <span>{preview.blocked_reason}</span>
    </div>
  {/if}

  <div class="vx-card">
    <div class="vx-card-head">
      <h3 class="vx-card-title"><VxIcon name="send" size={14} /> The report</h3>
      {#if preview}
        <button class="btn-add-inline" type="button" onclick={() => (showPreview = !showPreview)}>
          {showPreview ? "Hide" : "Show me exactly what will be sent"}
        </button>
      {/if}
    </div>
    <div class="vx-card-body padded">
      {#if previewing && !preview}
        <p class="hint" style="margin:0;">Building the report…</p>
      {:else if preview}
        <p class="hint" style="margin:0;">
          Title: <strong>{preview.title}</strong> · Report ID
          <code>{preview.fingerprint.slice(0, 12)}</code>
        </p>
        {#if showPreview}
          <pre class="preview">{preview.markdown}</pre>
        {/if}
      {:else}
        <p class="hint" style="margin:0;">Fill in the summary and description above and the finished report appears here.</p>
      {/if}

      <div class="actions">
        {#if context?.relay_configured}
          <button
            class="vx-btn vx-primary"
            type="button"
            disabled={sending || (preview && !preview.can_submit)}
            onclick={send}
          >
            <VxIcon name="send" size={14} /> {sending ? "Sending…" : "Send report"}
          </button>
        {:else}
          <button class="vx-btn vx-primary" type="button" disabled={sending} onclick={send}>
            <VxIcon name="send" size={14} /> {sending ? "Submitting…" : "Submit bug report"}
          </button>
        {/if}
        <button class="vx-btn" type="button" onclick={openGitHub}>
          <VxIcon name="external" size={14} /> Open on GitHub
        </button>
        <button class="vx-btn" type="button" onclick={saveToFile}>
          <VxIcon name="download" size={14} /> Save report to a file
        </button>
        <button class="vx-btn" type="button" onclick={copyReport}>
          <VxIcon name={copied ? "check" : "copy"} size={14} /> {copied ? "Copied ✓" : "Copy report"}
        </button>
      </div>

      {#if actionStatus}
        <div class="vx-banner" class:good={actionStatus.type === "ok"} class:warn={actionStatus.type !== "ok"}>
          <VxIcon name={actionStatus.type === "ok" ? "check-circle" : "alert"} size={15} />
          <div class="alert-body">
            <div>{actionStatus.message}</div>
            {#if actionStatus.path || actionStatus.url}
              <div class="alert-actions">
                {#if actionStatus.path}
                  <button class="vx-btn vx-sm" type="button" onclick={() => openFolder(actionStatus!.path)}>
                    <VxIcon name="folder" size={13} /> Open report folder
                  </button>
                {/if}
                {#if actionStatus.url}
                  <button class="vx-btn vx-sm" type="button" onclick={() => openLink(actionStatus!.url!)}>
                    <VxIcon name="external" size={13} /> View link
                  </button>
                {/if}
              </div>
            {/if}
          </div>
        </div>
      {/if}

      <p class="hint" style="margin:0;">
        {#if context?.relay_configured}
          <strong>Send report</strong> files it for you — no GitHub account needed.
        {:else}
          This build has no automatic submission set up, so the routes above are the ones to use.
        {/if}
        <strong>Open on GitHub</strong> fills in the issue form in your browser.
        <strong>Save</strong> and <strong>Copy</strong> give you the full report to paste into a
        <a
          href={context?.issues_new_url ?? "https://github.com/JRufer/VoxCtrl/issues/new"}
          onclick={(e) => {
            e.preventDefault();
            openLink(context?.issues_new_url ?? "https://github.com/JRufer/VoxCtrl/issues/new");
          }}>GitHub issue</a
        >.
      </p>

      {#if savedPath && !actionStatus}
        <div class="vx-banner good">
          <VxIcon name="check-circle" size={15} />
          <span>Saved to <code class="vx-code">{savedPath}</code></span>
        </div>
      {/if}

      {#if outcome}
        <div class="vx-banner" class:good={outcome.ok} class:warn={!outcome.ok}>
          <VxIcon name={outcome.ok ? "check-circle" : "alert"} size={15} />
          <span>
            {outcome.message}
            {#if outcome.issue_url}
              <button class="link-button" type="button" onclick={() => openLink(outcome!.issue_url!)}>
                View the issue
              </button>
            {/if}
          </span>
        </div>
      {/if}
    </div>
  </div>

  <div class="vx-card">
    <div class="vx-card-head">
      <h3 class="vx-card-title"><VxIcon name="sliders" size={14} /> Limits and Report ID</h3>
      <span class="vx-pill">
        {context?.submissions_last_day ?? 0}/{context?.limits.per_day ?? 5} today · {context?.submissions_last_month ?? 0}/{context?.limits.per_month ?? 20} month
      </span>
    </div>
    <div class="vx-card-body padded">
      <p class="hint" style="margin:0;">
        Sending is limited to {context?.limits.per_day ?? 5} reports a day and {context?.limits.per_month ?? 20} a month, with
        {Math.round((context?.limits.cooldown_seconds ?? 120) / 60)} minutes between them. Saving to a file is never limited.
      </p>
      <div class="id-row">
        <span class="hint" style="margin:0;">
          Report ID <code>{context?.install_id?.slice(0, 12) ?? "…"}</code> — a random local value derived from nothing about you or your machine.
        </span>
        <button class="vx-btn vx-sm" type="button" onclick={resetIdentity}>
          {identityReset ? "Reset ✓" : "Reset ID"}
        </button>
      </div>
    </div>
  </div>
</section>

<style>
  .ledger {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(240px, 1fr));
    gap: 12px;
  }

  .ledger-col {
    background: var(--vx-bg-0);
    border: 1px solid var(--vx-line);
    border-radius: 8px;
    padding: 12px 14px;
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .ledger-head {
    display: flex;
    align-items: center;
    gap: 6px;
    font-family: var(--vx-mono);
    font-size: 11px;
    font-weight: 600;
    letter-spacing: 0.1em;
    text-transform: uppercase;
  }

  .included .ledger-head {
    color: var(--vx-good);
  }

  .excluded .ledger-head {
    color: var(--vx-bad);
  }

  .ledger-col ul {
    list-style: none;
    display: flex;
    flex-direction: column;
    gap: 6px;
    font-size: 11.5px;
    line-height: 1.48;
    color: var(--vx-txt-2);
  }

  .ledger-col li {
    padding-left: 10px;
    border-left: 2px solid var(--vx-line);
  }

  .included li {
    border-left-color: var(--vx-good-border);
  }

  .excluded li {
    border-left-color: var(--vx-bad-border);
  }

  .ledger-col strong {
    color: var(--vx-txt-0);
    font-weight: 600;
  }

  .field-caption {
    font-size: 13px;
    font-weight: 500;
    color: var(--vx-txt-0);
  }

  .full {
    width: 100%;
    min-width: 0;
  }

  .description {
    min-height: 130px;
    resize: vertical;
  }

  .counter {
    font-family: var(--vx-mono);
    font-size: 11px;
    color: var(--vx-txt-2);
  }

  .counter.short {
    color: var(--vx-warn);
  }

  .preview {
    width: 100%;
    max-height: 320px;
    overflow: auto;
    background: var(--vx-bg-0);
    border: 1px solid var(--vx-line);
    border-radius: 8px;
    padding: 12px;
    font-size: 11.5px;
    line-height: 1.5;
    white-space: pre-wrap;
    word-break: break-word;
    font-family: var(--vx-mono);
    color: var(--vx-txt-1);
  }

  .actions {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
  }

  .alert-body {
    display: flex;
    flex-direction: column;
    gap: 8px;
    width: 100%;
  }

  .alert-actions {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
  }

  .link-button {
    color: var(--vx-cyan-1);
    text-decoration: underline;
    font-weight: 600;
    margin-left: 6px;
  }

  .id-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 14px;
  }

  a {
    color: var(--vx-cyan-1);
    text-decoration: underline;
  }
</style>
