<script module lang="ts">
  /** What a new skill starts as: the frontmatter the agent needs, then the instructions. */
  export const NEW_SKILL = `---
name: my-new-skill
description: When I say "…", do this. One sentence on when to use it.
---
Write what the agent should do, step by step, in plain words.
`;
</script>

<script lang="ts">
  import type { AppConfig } from "../../stores/config";
  import { invoke } from "@tauri-apps/api/core";
  import { untrack } from "svelte";
  import VxIcon from "../ui/VxIcon.svelte";

  /** Settings → AI Agent → Skills: the skills the user taught the hosted agent,
   * kept with their account. Edit one, or teach a new one, and save it back. */
  let { cfg, name, canLoad } = $props<{ cfg: AppConfig; name: string; canLoad: boolean }>();

  interface SkillInfo {
    id: string;
    name: string;
    description: string;
    enabled: boolean;
    version: number;
    gallery_slug?: string | null;
    updated_at?: string | null;
  }
  interface SkillList {
    skills: SkillInfo[];
    limit: number | null;
  }
  interface SkillText {
    skill: SkillInfo;
    skill_md: string;
  }

  /** Longest SKILL.md the agent takes, in bytes. */
  const MAX_BYTES = 16 * 1024;

  let list = $state<SkillList | null>(null);
  let loading = $state(false);
  let error = $state<string | null>(null);
  let note = $state<string | null>(null);

  /** The skill open in the editor: `id` null is a new one. */
  let editing = $state<{ id: string | null; version: number | null; original: string } | null>(null);
  let draft = $state("");
  let opening = $state<string | null>(null);
  let saving = $state(false);

  const changed = $derived(editing !== null && draft !== editing.original);
  const bytes = $derived(new TextEncoder().encode(draft).length);
  const tooLong = $derived(bytes > MAX_BYTES);
  const atLimit = $derived(list?.limit != null && list.skills.length >= list.limit);
  const source = $derived(
    [cfg.agent.on_server, cfg.agent.kind, cfg.agent.url, cfg.agent.api_key, cfg.engine?.remote_openai?.endpoint].join("|"),
  );

  async function load() {
    loading = true;
    error = null;
    try {
      const answer = await invoke<SkillList>("agent_skills", { config: cfg });
      if (!Array.isArray(answer?.skills)) throw new Error("The agent gave no skill list.");
      list = answer;
    } catch (e: any) {
      list = null;
      error = e.toString();
    } finally {
      loading = false;
    }
  }

  async function edit(skill: SkillInfo) {
    if (changed && !confirmDiscard()) return;
    opening = skill.id;
    error = null;
    note = null;
    try {
      const answer = await invoke<SkillText>("agent_skill", { config: cfg, id: skill.id });
      editing = { id: answer.skill.id, version: answer.skill.version, original: answer.skill_md };
      draft = answer.skill_md;
    } catch (e: any) {
      error = e.toString();
    } finally {
      opening = null;
    }
  }

  function startNew() {
    if (changed && !confirmDiscard()) return;
    editing = { id: null, version: null, original: NEW_SKILL };
    draft = NEW_SKILL;
    error = null;
    note = null;
  }

  function confirmDiscard(): boolean {
    return window.confirm("Throw away the changes to the skill you are editing?");
  }

  function close() {
    editing = null;
    draft = "";
  }

  async function save() {
    if (!editing) return;
    saving = true;
    error = null;
    note = null;
    try {
      const saved = await invoke<SkillInfo>("save_agent_skill", {
        config: cfg,
        id: editing.id,
        skillMd: draft,
        expectedVersion: editing.version,
      });
      note = editing.id
        ? `Saved ${saved.name}. ${name} can use it from your next question.`
        : `Taught ${name} ${saved.name}. It can use it from your next question.`;
      editing = null;
      draft = "";
      await load();
    } catch (e: any) {
      error = e.toString();
    } finally {
      saving = false;
    }
  }

  $effect(() => {
    source;
    if (canLoad) untrack(() => load());
  });
</script>

<div class="vx-card" data-testid="agent-skills">
  <div class="vx-card-head">
    <h3 class="vx-card-title"><VxIcon name="wand" size={14} /> Skills</h3>
    {#if list}
      <span class="vx-pill">
        {list.skills.length}{#if list.limit != null}&nbsp;of {list.limit}{/if}
      </span>
    {/if}
  </div>
  <div class="vx-card-body padded">
    <div class="copy">
      <span class="label">What you have taught {name}</span>
      <span class="hint">
        A skill tells {name} how to do something your way, such as a morning summary or a shopping list. Skills are
        kept with your agent account, so your phone uses the same ones. You can also ask {name} to learn one by voice.
      </span>
    </div>

    {#if list && list.skills.length === 0}
      <p class="hint empty">No skills yet. Press <strong>New skill</strong> to write your first.</p>
    {:else if list}
      <ul class="skills" data-testid="agent-skill-list">
        {#each list.skills as skill (skill.id)}
          <li class="skill" class:open={editing?.id === skill.id}>
            <div class="copy">
              <span class="label mono">
                {skill.name}
                {#if !skill.enabled}<span class="vx-pill small">Off</span>{/if}
                {#if skill.gallery_slug}<span class="vx-pill small">From the gallery</span>{/if}
              </span>
              {#if skill.description}<span class="hint">{skill.description}</span>{/if}
            </div>
            <button
              type="button"
              class="vx-btn"
              onclick={() => edit(skill)}
              disabled={opening !== null || saving || editing?.id === skill.id}
              data-testid="agent-skill-edit"
            >
              {#if opening === skill.id}<span class="vx-spinner"></span>{/if} Edit
            </button>
          </li>
        {/each}
      </ul>
    {/if}

    {#if editing}
      <div class="editor">
        <span class="label">{editing.id ? "Edit skill" : "New skill"}</span>
        <span class="hint">
          The part between the <code>---</code> lines names the skill and says when to use it; the rest is what
          {name} should do.
        </span>
        <textarea
          class="full mono skill-text"
          rows="14"
          bind:value={draft}
          oninput={() => (note = null)}
          disabled={saving}
          spellcheck="true"
          data-testid="agent-skill-text"
        ></textarea>
        <div class="actions">
          <span class="hint" class:bad-text={tooLong}>
            {bytes.toLocaleString()} of {MAX_BYTES.toLocaleString()} bytes
          </span>
          <span class="buttons">
            <button type="button" class="vx-btn" onclick={close} disabled={saving}>Cancel</button>
            <button
              type="button"
              class="vx-btn vx-primary"
              onclick={save}
              disabled={saving || tooLong || !draft.trim() || (editing.id !== null && !changed)}
              data-testid="agent-skill-save"
            >
              {#if saving}<span class="vx-spinner"></span>{:else}<VxIcon name="upload" size={14} />{/if} Save skill
            </button>
          </span>
        </div>
      </div>
    {/if}

    <div class="actions">
      <span class="hint">
        {#if atLimit && !editing}You have reached your plan's limit of skills. Edit one of them instead.{/if}
      </span>
      <span class="buttons">
        <button type="button" class="vx-btn" onclick={load} disabled={loading || !canLoad}>
          {#if loading}<span class="vx-spinner"></span>{:else}<VxIcon name="refresh" size={14} />{/if} Fetch again
        </button>
        <button
          type="button"
          class="vx-btn"
          onclick={startNew}
          disabled={!list || saving || atLimit || editing?.id === null}
          data-testid="agent-skill-new"
        >
          <VxIcon name="plus" size={14} /> New skill
        </button>
      </span>
    </div>

    {#if error}
      <span class="hint bad-text" role="alert">{error}</span>
    {:else if note}
      <span class="hint" role="status">{note}</span>
    {:else if changed}
      <span class="hint">Not saved yet. Press <strong>Save skill</strong> to send it to {name}.</span>
    {/if}
  </div>
</div>

<style>
  .copy {
    display: flex;
    flex-direction: column;
    gap: 3px;
    min-width: 0;
    flex: 1;
  }
  .label {
    font-size: 13px;
    font-weight: 500;
    color: var(--vx-txt-0);
    display: flex;
    align-items: center;
    gap: 6px;
    flex-wrap: wrap;
  }
  .hint {
    font-size: 12px;
    line-height: 1.48;
    color: var(--vx-txt-2);
  }
  .empty {
    margin: 10px 0 0;
  }
  .skills {
    list-style: none;
    margin: 10px 0 0;
    padding: 0;
  }
  .skill {
    display: flex;
    align-items: center;
    gap: 14px;
    padding: 9px 0;
    border-bottom: 1px solid var(--vx-line-subtle);
  }
  .skill.open .label {
    color: var(--vx-cyan-2);
  }
  .vx-pill.small {
    font-size: 10px;
    padding: 1px 6px;
  }
  .editor {
    display: flex;
    flex-direction: column;
    gap: 6px;
    padding-top: 14px;
  }
  .skill-text {
    resize: vertical;
    min-height: 220px;
    line-height: 1.5;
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
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    flex-wrap: wrap;
    padding-top: 8px;
  }
  .buttons {
    display: flex;
    gap: 8px;
    flex-wrap: wrap;
  }
  .bad-text {
    color: var(--vx-bad, #e5484d);
  }
</style>
