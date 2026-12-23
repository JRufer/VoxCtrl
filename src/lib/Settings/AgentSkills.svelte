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
  import { configDirty } from "../../stores/config";
  import {
    DAY_NAMES,
    DEFAULT_SCHEDULE,
    fromCron,
    scheduleText,
    toCron,
    type Offers,
    type Schedule,
  } from "../Notes/daily";
  import VxIcon from "../ui/VxIcon.svelte";
  import CustomSelect from "./CustomSelect.svelte";

  /** Settings → Vox AI Agent → Skills: the skills the user taught the hosted agent,
   * kept with their account. Pick one from the list to edit it, or start a new
   * one, and save it back. The same layout as VoxCtrl Keys. */
  let { cfg, name, canLoad } = $props<{ cfg: AppConfig; name: string; canLoad: boolean }>();

  interface SkillInfo {
    id: string;
    name: string;
    description: string;
    enabled: boolean;
    version: number;
    gallery_slug?: string | null;
    /** When it runs by itself, as a cron line. */
    schedule?: string | null;
    updated_at?: string | null;
  }
  interface SkillList {
    skills: SkillInfo[];
    limit: number | null;
    /** How many may run by themselves. */
    scheduled_limit?: number | null;
  }
  /** A ready-made skill to add (`GET /v1/gallery`). */
  interface GallerySkill {
    slug: string;
    name: string;
    description: string;
  }
  interface SkillText {
    skill: SkillInfo;
    skill_md: string;
  }

  /** Longest SKILL.md the agent takes, in bytes. */
  const MAX_BYTES = 16 * 1024;
  /** The dropdown's value while a new skill is being written. */
  const NEW = "__new__";

  let list = $state<SkillList | null>(null);
  let loading = $state(false);
  let error = $state<string | null>(null);
  let note = $state<string | null>(null);

  /** The dropdown's value: a skill id, or NEW. */
  let selected = $state<string>("");
  /** The skill whose text is in the box: `id` null is a new one. */
  let open = $state<{ id: string | null; version: number | null; original: string } | null>(null);
  /** The skill shown before New skill, to go back to on Discard. */
  let before = "";
  let draft = $state("");
  let opening = $state(false);
  let saving = $state(false);
  /** Delete skill was pressed: ask before it is gone for good. */
  let confirmingDelete = $state(false);
  let deleting = $state(false);
  /** The ready-made skills; empty when the agent has none to offer. */
  let gallery = $state<GallerySkill[]>([]);
  let browsing = $state(false);
  /** The slug being added. */
  let adding = $state<string | null>(null);

  /** The agent keeps schedules for skills. */
  let canSchedule = $state(false);
  /** The days and time being picked; null while they are not being changed. */
  let picking = $state<Schedule | null>(null);
  let scheduling = $state(false);

  const isNew = $derived(open !== null && open.id === null);
  const changed = $derived(open !== null && (isNew || draft !== open.original));
  const bytes = $derived(new TextEncoder().encode(draft).length);
  const tooLong = $derived(bytes > MAX_BYTES);
  const atLimit = $derived(list?.limit != null && list.skills.length >= list.limit);
  const current = $derived(list?.skills.find((s) => s.id === selected) ?? null);
  const options = $derived([
    ...(list?.skills ?? []).map((s) => ({ value: s.id, label: s.enabled ? s.name : `${s.name} (off)` })),
    ...(isNew ? [{ value: NEW, label: "New skill (not saved)" }] : []),
  ]);
  const stateText = $derived(
    current && !isNew
      ? [current.description, !current.enabled && "Turned off", current.gallery_slug && "From the gallery"]
          .filter(Boolean)
          .join(" · ")
      : "",
  );
  const source = $derived(
    [cfg.agent.on_server, cfg.agent.kind, cfg.agent.url, cfg.agent.api_key, cfg.engine?.remote_openai?.endpoint].join("|"),
  );

  async function saveSchedule(schedule: string | null) {
    if (!open?.id) return;
    const id = open.id;
    scheduling = true;
    error = null;
    note = null;
    try {
      const saved = await invoke<SkillInfo>("schedule_agent_skill", { config: cfg, id, schedule });
      await load(id);
      note = saved.schedule
        ? `${saved.name} runs by itself: ${scheduleText(saved.schedule)}.`
        : `${saved.name} runs only when you ask for it.`;
    } catch (e: any) {
      error = e.toString();
    } finally {
      scheduling = false;
    }
  }

  function toggleDay(day: number) {
    if (!picking) return;
    const days = picking.days;
    picking.days = days.includes(day) ? days.filter((d) => d !== day) : [...days, day];
  }

  function runHere(e: Event) {
    cfg.agent.run_schedules = (e.currentTarget as HTMLInputElement).checked;
    configDirty.set(true);
  }

  /** Without a gallery (an older service, or your own server) the button stays away. */
  async function loadGallery() {
    try {
      const answer = await invoke<GallerySkill[]>("agent_gallery", { config: cfg });
      gallery = Array.isArray(answer) ? answer : [];
    } catch {
      gallery = [];
    }
    if (gallery.length === 0) browsing = false;
  }

  async function addFromGallery(skill: GallerySkill) {
    adding = skill.slug;
    error = null;
    note = null;
    try {
      const added = await invoke<SkillInfo>("add_gallery_skill", { config: cfg, slug: skill.slug });
      await load(added.id);
      note = `Added ${added.name}. ${name} can use it from your next question, and you can edit it below.`;
    } catch (e: any) {
      error = e.toString();
    } finally {
      adding = null;
    }
  }

  /** Fetch the list, then show the skill that was picked (or the first). */
  async function load(keep: string | null = null) {
    loading = true;
    error = null;
    try {
      const answer = await invoke<SkillList>("agent_skills", { config: cfg });
      if (!Array.isArray(answer?.skills)) throw new Error("The agent gave no skill list.");
      list = answer;
      const pick = answer.skills.find((s) => s.id === (keep ?? selected)) ?? answer.skills[0];
      if (pick) {
        await pickSkill(pick.id);
      } else {
        selected = "";
        open = null;
        draft = "";
      }
    } catch (e: any) {
      list = null;
      open = null;
      error = e.toString();
    } finally {
      loading = false;
    }
  }

  /** Fill the box with one skill's SKILL.md. */
  async function pickSkill(id: string) {
    confirmingDelete = false;
    picking = null;
    selected = id;
    opening = true;
    error = null;
    try {
      const answer = await invoke<SkillText>("agent_skill", { config: cfg, id });
      open = { id: answer.skill.id, version: answer.skill.version, original: answer.skill_md };
      draft = answer.skill_md;
    } catch (e: any) {
      open = null;
      draft = "";
      error = e.toString();
    } finally {
      opening = false;
    }
  }

  function startNew() {
    confirmingDelete = false;
    before = selected;
    selected = NEW;
    open = { id: null, version: null, original: NEW_SKILL };
    draft = NEW_SKILL;
    error = null;
    note = null;
  }

  function discard() {
    error = null;
    note = null;
    if (isNew) {
      if (before) {
        pickSkill(before);
      } else {
        selected = "";
        open = null;
        draft = "";
      }
    } else if (open) {
      draft = open.original;
    }
  }

  async function save() {
    if (!open) return;
    saving = true;
    error = null;
    note = null;
    try {
      const saved = await invoke<SkillInfo>("save_agent_skill", {
        config: cfg,
        id: open.id,
        skillMd: draft,
        expectedVersion: open.version,
      });
      const done = open.id
        ? `Saved ${saved.name}. ${name} can use it from your next question.`
        : `Taught ${name} ${saved.name}. It can use it from your next question.`;
      await load(saved.id);
      note = done;
    } catch (e: any) {
      error = e.toString();
    } finally {
      saving = false;
    }
  }

  /** Delete the picked skill and its history, once confirmed. */
  async function deleteSkill() {
    if (!open?.id || changed || !current) return;
    const gone = current.name;
    deleting = true;
    error = null;
    note = null;
    try {
      await invoke("delete_agent_skill", { config: cfg, id: open.id });
      confirmingDelete = false;
      open = null;
      draft = "";
      selected = "";
      await load();
      note = `Deleted ${gone}. ${name} won't use it any more.`;
    } catch (e: any) {
      error = e.toString();
    } finally {
      deleting = false;
    }
  }

  $effect(() => {
    source;
    if (canLoad) {
      untrack(() => {
        load();
        loadGallery();
        invoke<Offers>("daily_offers")
          .then((o) => (canSchedule = !!o?.skill_schedules))
          .catch(() => (canSchedule = false));
      });
    }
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
        A skill tells {name} how to do something your way, such as a morning summary or a shopping list. Pick one to
        edit it, or press <strong>New skill</strong>. Skills are kept with your agent account, so your phone uses the
        same ones. You can also ask {name} to learn one by voice.
      </span>
    </div>

    <div class="picker">
      {#if list && (list.skills.length > 0 || isNew)}
        <div class="select" data-testid="agent-skill-select">
          <CustomSelect
            value={selected}
            {options}
            disabled={changed || saving || opening}
            onchange={(id: string) => {
              note = null;
              pickSkill(id);
            }}
          />
        </div>
      {:else if list}
        <span class="hint grow">No skills yet. Press <strong>New skill</strong> to write your first.</span>
      {:else}
        <span class="hint grow">{loading ? "Asking the agent for your skills…" : ""}</span>
      {/if}
      <button
        type="button"
        class="vx-btn"
        onclick={startNew}
        disabled={!list || saving || changed || atLimit}
        title={atLimit ? "You have reached your plan's limit of skills" : "Write a new skill"}
        data-testid="agent-skill-new"
      >
        <VxIcon name="plus" size={14} /> New skill
      </button>
      {#if gallery.length > 0}
        <button
          type="button"
          class="vx-btn"
          aria-expanded={browsing}
          onclick={() => (browsing = !browsing)}
          disabled={!list}
          data-testid="agent-skill-browse"
        >
          <VxIcon name="search" size={14} /> {browsing ? "Done" : "Browse skills"}
        </button>
      {/if}
    </div>

    {#if browsing}
      <ul class="gallery" data-testid="agent-skill-gallery">
        {#each gallery as skill (skill.slug)}
          {@const have = list?.skills.some((s) => s.gallery_slug === skill.slug)}
          <li>
            <span class="copy">
              <span class="label">{skill.name}</span>
              <span class="hint">{skill.description}</span>
            </span>
            <button
              type="button"
              class="vx-btn vx-sm"
              onclick={() => addFromGallery(skill)}
              disabled={have || adding !== null || atLimit || changed || saving}
              aria-label={have ? `${skill.name} is added` : `Add ${skill.name}`}
            >
              {#if adding === skill.slug}<span class="vx-spinner"></span>{/if}
              {have ? "Added" : "Add"}
            </button>
          </li>
        {/each}
      </ul>
    {/if}

    {#if stateText}
      <span class="hint state" data-testid="agent-skill-state">{stateText}</span>
    {/if}

    {#if canSchedule && current && open?.id && !changed}
      <div class="schedule" data-testid="agent-skill-schedule">
        <div class="schedule-row">
          <span class="copy">
            <span class="label">Schedule</span>
            <span class="hint">
              {current.schedule ? `Runs by itself: ${scheduleText(current.schedule)}.` : "Runs only when you ask for it."}
            </span>
          </span>
          {#if !picking}
            <span class="buttons">
              {#if current.schedule}
                <button type="button" class="vx-btn vx-sm" onclick={() => saveSchedule(null)} disabled={scheduling || opening}>
                  Turn off
                </button>
              {/if}
              <button
                type="button"
                class="vx-btn vx-sm"
                onclick={() => (picking = { ...((current.schedule && fromCron(current.schedule)) || DEFAULT_SCHEDULE) })}
                disabled={scheduling || opening}
              >
                <VxIcon name="clock" size={12} /> {current.schedule ? "Change" : "Set a time"}
              </button>
            </span>
          {/if}
        </div>
        {#if picking}
          <div class="schedule-row pick">
            <span class="days" role="group" aria-label="Days">
              {#each [1, 2, 3, 4, 5, 6, 0] as day (day)}
                <button
                  type="button"
                  class="vx-btn vx-sm"
                  class:vx-primary={picking.days.includes(day)}
                  aria-pressed={picking.days.includes(day)}
                  aria-label={DAY_NAMES[day]}
                  onclick={() => toggleDay(day)}
                >
                  {DAY_NAMES[day].slice(0, 2)}
                </button>
              {/each}
            </span>
            <input type="time" aria-label="Time" bind:value={picking.time} />
            <span class="buttons">
              <button type="button" class="vx-btn vx-sm" onclick={() => (picking = null)} disabled={scheduling}>Cancel</button>
              <button
                type="button"
                class="vx-btn vx-primary vx-sm"
                onclick={() => picking && saveSchedule(toCron(picking))}
                disabled={scheduling || picking.days.length === 0 || !picking.time}
              >
                {#if scheduling}<span class="vx-spinner"></span>{/if} Save time
              </button>
            </span>
          </div>
        {/if}
        <label class="schedule-row here">
          <span class="copy">
            <span class="label">Run on this computer</span>
            <span class="hint">
              Skills with a schedule run from here while VoxCtrl is open, and the answer arrives as a notification.
              Each run counts as one of your plan's turns, so turn this on for one device only.
              {#if current.schedule && !cfg.agent.run_schedules}
                <strong>{current.name} won't run by itself until one of your devices has this on.</strong>
              {/if}
            </span>
          </span>
          <input
            type="checkbox"
            checked={cfg.agent.run_schedules}
            onchange={runHere}
            data-testid="agent-run-schedules"
          />
        </label>
      </div>
    {/if}

    {#if open}
      <textarea
        class="full mono skill-text"
        rows="14"
        bind:value={draft}
        oninput={() => {
          note = null;
          confirmingDelete = false;
        }}
        disabled={saving || opening || deleting}
        spellcheck="true"
        aria-label={isNew ? "New skill" : `Skill ${current?.name ?? ""}`}
        data-testid="agent-skill-text"
      ></textarea>
    {/if}

    <div class="actions">
      <span class="hint" class:bad-text={tooLong}>
        {#if open}{bytes.toLocaleString()} of {MAX_BYTES.toLocaleString()} bytes{/if}
      </span>
      <span class="buttons">
        {#if changed}
          <button type="button" class="vx-btn" onclick={discard} disabled={saving}>Discard</button>
          <button
            type="button"
            class="vx-btn vx-primary"
            onclick={save}
            disabled={saving || tooLong || !draft.trim()}
            data-testid="agent-skill-save"
          >
            {#if saving}<span class="vx-spinner"></span>{:else}<VxIcon name="upload" size={14} />{/if} Save skill
          </button>
        {:else}
          {#if open?.id && current && !confirmingDelete}
            <button
              type="button"
              class="vx-btn"
              onclick={() => {
                confirmingDelete = true;
                note = null;
              }}
              disabled={loading || opening || deleting}
              data-testid="agent-skill-delete"
            >
              <VxIcon name="trash" size={14} /> Delete skill
            </button>
          {/if}
          <button type="button" class="vx-btn" onclick={() => load()} disabled={loading || !canLoad || deleting}>
            {#if loading}<span class="vx-spinner"></span>{:else}<VxIcon name="refresh" size={14} />{/if} Fetch again
          </button>
        {/if}
      </span>
    </div>

    {#if confirmingDelete && current && !changed}
      <div class="vx-banner warn confirm" role="alertdialog" aria-label="Delete {current.name}?">
        <span>
          Delete <strong>{current.name}</strong>? {name} forgets this skill and its earlier versions, here and on your
          phone. This can't be undone.
        </span>
        <span class="buttons">
          <button type="button" class="vx-btn" onclick={() => (confirmingDelete = false)} disabled={deleting}>
            Keep it
          </button>
          <button
            type="button"
            class="vx-btn vx-danger"
            onclick={deleteSkill}
            disabled={deleting}
            data-testid="agent-skill-delete-confirm"
          >
            {#if deleting}<span class="vx-spinner"></span>{:else}<VxIcon name="trash" size={14} />{/if} Delete
          </button>
        </span>
      </div>
    {/if}

    {#if error}
      <span class="hint bad-text" role="alert">{error}</span>
    {:else if note}
      <span class="hint" role="status">{note}</span>
    {:else if changed}
      <span class="hint">Not saved yet. Press <strong>Save skill</strong> to send it to {name}; save or discard it before picking another skill.</span>
    {:else if atLimit}
      <span class="hint">You have reached your plan's limit of skills. Edit or delete one of them instead.</span>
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
  .picker {
    display: flex;
    align-items: center;
    gap: 8px;
  }
  .select {
    flex: 1;
    min-width: 0;
  }
  .grow {
    flex: 1;
  }
  .gallery {
    display: flex;
    flex-direction: column;
    max-height: 300px;
    overflow-y: auto;
    margin: 10px 0 4px;
    padding: 0 12px;
    list-style: none;
    border: 1px solid var(--vx-line);
    border-radius: var(--vx-r-md);
  }
  .gallery li {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 14px;
    padding: 9px 0;
  }
  .gallery li + li {
    border-top: 1px solid var(--vx-line);
  }
  .gallery .copy {
    padding: 0;
  }
  .state {
    display: block;
    padding: 6px 0 2px;
  }
  .schedule {
    display: flex;
    flex-direction: column;
    gap: 10px;
    margin: 8px 0 4px;
    padding: 11px 12px;
    border: 1px solid var(--vx-line);
    border-radius: var(--vx-r-md);
  }
  .schedule .copy {
    padding: 0;
  }
  .schedule-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 14px;
  }
  .schedule-row.pick {
    flex-wrap: wrap;
    justify-content: flex-start;
    gap: 10px;
  }
  .pick input[type="time"] {
    padding: 5px 9px;
    font: inherit;
    font-size: 13px;
    color: var(--vx-txt-0);
    color-scheme: dark;
    background: var(--vx-bg-0);
    border: 1px solid var(--vx-line-2);
    border-radius: var(--vx-r-md);
  }
  .days {
    display: flex;
    flex-wrap: wrap;
    gap: 4px;
  }
  .here {
    padding-top: 10px;
    border-top: 1px solid var(--vx-line);
  }
  .skill-text {
    margin-top: 8px;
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
  .confirm {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    flex-wrap: wrap;
    margin-top: 8px;
  }
</style>
