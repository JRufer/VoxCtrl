<script module lang="ts">
  export interface ImportReport {
    soul: boolean;
    settings: boolean;
    memory: boolean;
    memories: number;
    tasks: number;
    skills_added: number;
    skills_updated: number;
    skipped: string[];
  }

  function count(n: number, one: string, many: string): string {
    return `${n} ${n === 1 ? one : many}`;
  }

  /** One sentence on what an import brought back. */
  export function importSummary(r: ImportReport): string {
    const parts: string[] = [];
    if (r.soul) parts.push("soul.md");
    if (r.memory) parts.push("memory");
    if (r.memories > 0) parts.push(count(r.memories, "memory", "memories"));
    if (r.skills_added > 0) parts.push(count(r.skills_added, "new skill", "new skills"));
    if (r.skills_updated > 0) parts.push(count(r.skills_updated, "updated skill", "updated skills"));
    if (r.tasks > 0) parts.push(count(r.tasks, "to-do", "to-dos"));
    if (r.settings) parts.push("settings");
    if (parts.length === 0) return "Nothing new to import: your agent already has everything in that file.";
    const list = parts.length === 1 ? parts[0] : `${parts.slice(0, -1).join(", ")} and ${parts[parts.length - 1]}`;
    return `Imported ${list}.`;
  }

  /** The file name Export all suggests, with today's date. */
  export function exportFileName(agentName: string, now = new Date()): string {
    const slug = agentName.trim().toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-+|-+$/g, "") || "agent";
    const day = `${now.getFullYear()}-${String(now.getMonth() + 1).padStart(2, "0")}-${String(now.getDate()).padStart(2, "0")}`;
    return `${slug}-export-${day}.json`;
  }
</script>

<script lang="ts">
  import type { AppConfig } from "../../stores/config";
  import { invoke } from "@tauri-apps/api/core";
  import VxIcon from "../ui/VxIcon.svelte";

  /** Settings → AI Agent → Back up your agent: save everything the hosted
   * agent keeps to one file, and bring it back from that file. The same
   * card as VoxCtrl Keys. */
  let { cfg, name, canLoad, onImported } = $props<{
    cfg: AppConfig;
    name: string;
    canLoad: boolean;
    onImported?: () => void;
  }>();

  let exporting = $state(false);
  let importing = $state(false);
  let error = $state<string | null>(null);
  let note = $state<string | null>(null);
  let skipped = $state<string[]>([]);

  const busy = $derived(exporting || importing);

  async function exportAll() {
    error = null;
    note = null;
    skipped = [];
    let path: string | null = null;
    try {
      const { save } = await import("@tauri-apps/plugin-dialog");
      path = await save({
        defaultPath: exportFileName(name),
        filters: [{ name: "Agent export", extensions: ["json"] }],
      });
    } catch (e) {
      console.warn("Save dialog not available:", e);
    }
    if (!path) return;
    exporting = true;
    try {
      const saved = await invoke<string>("export_agent", { config: cfg, path });
      note = `Saved everything ${name} knows to ${saved}. Keep it somewhere safe: it holds your memories and to-dos.`;
    } catch (e: any) {
      error = e.toString();
    } finally {
      exporting = false;
    }
  }

  async function importFile() {
    error = null;
    note = null;
    skipped = [];
    let path: string | null = null;
    try {
      const { open } = await import("@tauri-apps/plugin-dialog");
      const picked = await open({ multiple: false, filters: [{ name: "Agent export", extensions: ["json"] }] });
      path = typeof picked === "string" ? picked : null;
    } catch (e) {
      console.warn("Open dialog not available:", e);
    }
    if (!path) return;
    importing = true;
    try {
      const report = await invoke<ImportReport>("import_agent", { config: cfg, path });
      note = importSummary(report);
      skipped = report.skipped ?? [];
      onImported?.();
    } catch (e: any) {
      error = e.toString();
    } finally {
      importing = false;
    }
  }
</script>

<div class="vx-card" data-testid="agent-backup">
  <div class="vx-card-head">
    <h3 class="vx-card-title"><VxIcon name="folder" size={14} /> Back up your agent</h3>
  </div>
  <div class="vx-card-body padded">
    <div class="copy">
      <span class="label">Export all, import</span>
      <span class="hint">
        <strong>Export all</strong> saves everything {name} keeps for you to one file: soul.md, memory, skills, to-dos,
        settings and past conversations. <strong>Import</strong> puts a file like that back, here or on a new account,
        so {name} can be rebuilt if anything is lost. Import only adds: anything {name} already has stays, and a skill
        with the same name gets the file's text as a new version.
      </span>
    </div>
    <div class="buttons">
      <button
        type="button"
        class="vx-btn"
        onclick={exportAll}
        disabled={busy || !canLoad}
        data-testid="agent-export"
      >
        {#if exporting}<span class="vx-spinner"></span>{:else}<VxIcon name="download" size={14} />{/if} Export all…
      </button>
      <button
        type="button"
        class="vx-btn"
        onclick={importFile}
        disabled={busy || !canLoad}
        data-testid="agent-import"
      >
        {#if importing}<span class="vx-spinner"></span>{:else}<VxIcon name="upload" size={14} />{/if} Import…
      </button>
    </div>
    {#if error}
      <span class="hint bad-text" role="alert">{error}</span>
    {:else if note}
      <span class="hint" role="status" data-testid="agent-backup-note">{note}</span>
      {#if skipped.length > 0}
        <ul class="hint skipped" data-testid="agent-backup-skipped">
          {#each skipped as reason}
            <li>Left out: {reason}</li>
          {/each}
        </ul>
      {/if}
    {/if}
  </div>
</div>

<style>
  .copy {
    display: flex;
    flex-direction: column;
    gap: 3px;
    min-width: 0;
    padding-bottom: 8px;
  }
  .label {
    font-size: 13px;
    font-weight: 500;
    color: var(--vx-txt-0);
  }
  .hint {
    font-size: 12px;
    line-height: 1.48;
    color: var(--vx-txt-2);
  }
  .buttons {
    display: flex;
    gap: 8px;
    flex-wrap: wrap;
    padding-bottom: 6px;
  }
  .skipped {
    margin: 4px 0 0;
    padding-left: 18px;
  }
  .bad-text {
    color: var(--vx-bad, #e5484d);
  }
</style>
