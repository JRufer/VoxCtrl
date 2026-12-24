<script lang="ts">
  import { onMount } from "svelte";
  import { invoke } from "@tauri-apps/api/core";
  import { listen } from "@tauri-apps/api/event";
  import type { OutputTarget, HotkeyBinding } from "./routing-types";
  import { config } from "../../stores/config";
  import TargetEditorModal from "./TargetEditorModal.svelte";
  import CustomSelect from "./CustomSelect.svelte";
  import HotkeyBackendBanners from "./HotkeyBackendBanners.svelte";
  import VxModal from "../ui/VxModal.svelte";
  import VxKeycap from "../ui/VxKeycap.svelte";
  import VxIcon from "../ui/VxIcon.svelte";
  import { newOutputTarget } from "./routing-types";
  import {
    GESTURE_LABELS,
    GESTURE_ORDER,
    bindingSignature,
    bindingTargetsLabel,
    duplicateSignatures,
    sameKeys,
    targetOptionLabel,
    type BoundShortcut,
    type GestureType,
    type HotkeyStatus,
    type KeysCheck,
  } from "./hotkeys";
  import { isModifiersOnly, mapBrowserKeyToEvdev } from "../keys";
  import { autoResize } from "../actions";

  let targets = $state<OutputTarget[]>([]);
  let bindings = $state<HotkeyBinding[]>([]);
  let saving = $state(false);

  // Hotkey Modal state
  let editingBinding = $state<HotkeyBinding | null>(null);
  let isEditingBindingNew = $state(false);
  let recordingTarget = $state<"keys" | null>(null);
  let confirmDeleteBindingId = $state<string | null>(null);

  // Nested Target Modal state inside Hotkey Binding creation
  let editingTarget = $state<OutputTarget | null>(null);
  let isEditingTargetNew = $state(false);
  let targetIndexTriggeredNew = $state<number | null>(null);
  let activeDropdownIdx = $state<number | null>(null);

  // S1-mini cleanup state
  let editS1MiniEnabled = $state(false);

  // OpenAI LLM flat edit states
  let editOpenaiEnabled = $state(false);
  let editOpenaiModel = $state("");
  let editOpenaiMode = $state("custom");
  let editOpenaiPrompt = $state("");
  let editOpenaiSystemPrompt = $state("");

  // Signatures shared by two or more bindings, and by two or more enabled ones.
  let conflictingSignatures = $derived(duplicateSignatures(bindings));
  let activeConflictingSignatures = $derived(duplicateSignatures(bindings, true));

  // Derived check: does the current edited binding in the modal conflict with another existing binding?
  // Excludes self-conflict: comparing a binding against the same binding ID never counts.
  // Also excludes the original keys of the binding being edited: re-using the same combination
  // that a binding already had is not a conflict with itself.
  let editingBindingConflict = $derived.by(() => {
    if (!editingBinding || !editingBinding.keys || editingBinding.keys.length === 0) return false;
    const editSig = bindingSignature(editingBinding.keys, editingBinding.gesture);
    // Only flag as a conflict if another *different* binding (different ID) uses the same signature
    return bindings.some(b => b.id !== editingBinding!.id && bindingSignature(b.keys, b.gesture) === editSig);
  });

  let hotkeyStatus = $state<HotkeyStatus | null>(null);
  async function refreshHotkeyStatus() {
    try {
      hotkeyStatus = await invoke<HotkeyStatus>("check_hotkey_status");
    } catch (e) {
      console.error("Failed to read hotkey status:", e);
    }
  }

  // The compositor may rename or reject a shortcut when bindings are saved, so
  // the panel is refreshed after every write rather than only on mount.
  let shortcutByBinding = $derived.by(() => {
    const map = new Map<string, BoundShortcut>();
    for (const s of hotkeyStatus?.shortcuts ?? []) {
      for (const id of s.binding_ids) map.set(id, s);
    }
    return map;
  });

  // Only the gestures this machine can actually deliver are offered. Showing a
  // style the running backend cannot serve is worse than not showing it: the
  // user picks it, the shortcut does nothing, and nothing says why.
  const supportedGestures = $derived<GestureType[]>(
    hotkeyStatus?.supported_gestures?.length
      ? GESTURE_ORDER.filter(g => hotkeyStatus!.supported_gestures.includes(g))
      : GESTURE_ORDER,
  );

  const hiddenGestureCount = $derived(GESTURE_ORDER.length - supportedGestures.length);

  // A binding saved before the backend changed may use a gesture that no longer
  // works. It stays in the list, marked, rather than being silently rewritten:
  // the user's configuration is theirs, and a quiet change to it would be a
  // second invisible failure on top of the first.
  const gestureOptions = $derived.by(() => {
    const options = supportedGestures.map(g => ({ value: g, label: GESTURE_LABELS[g] }));
    const current = editingBinding?.gesture as GestureType | undefined;
    if (current && !supportedGestures.includes(current)) {
      options.push({
        value: current,
        label: `${GESTURE_LABELS[current] ?? current} — not supported on this system`,
      });
    }
    return options;
  });

  onMount(async () => {
    targets = await invoke<OutputTarget[]>("get_targets");
    bindings = await invoke<HotkeyBinding[]>("get_bindings");
    await refreshHotkeyStatus();
  });

  async function persistTargets() {
    try {
      await invoke("save_targets", { targets });
      console.log("Targets auto-saved successfully!");
    } catch (e) {
      console.error("Failed to save targets:", e);
    }
  }

  async function persistBindings() {
    try {
      await invoke("save_bindings", { bindings });
      console.log("Bindings auto-saved successfully!");
      await refreshHotkeyStatus();
    } catch (e) {
      console.error("Failed to save bindings:", e);
    }
  }

  const formatBindingTargets = (b: HotkeyBinding) => bindingTargetsLabel(b, targets);
  const getTargetLabel = (id: string) => targetOptionLabel(id, targets);

  // --- CRUD Hotkey Bindings ---
  function addNewBinding() {
    if (targets.length === 0) {
      alert("Please create at least one Output Command before making a hotkey binding.");
      return;
    }
    isEditingBindingNew = true;
    keysCheck = null;
    originalBindingKeys = [];
    editS1MiniEnabled = $config?.engine?.s1_mini?.enabled ?? false;
    editOpenaiEnabled = false;
    editOpenaiModel = "";
    editOpenaiMode = "custom";
    editOpenaiPrompt = "";
    editOpenaiSystemPrompt = "";
    editingBinding = {
      id: "binding_" + Math.random().toString(36).substring(2, 6),
      label: "New Binding",
      // Starts uncaptured rather than pre-filled with the shipped default
      // combo: a pre-filled binding that the user never touches (only
      // renaming the label or picking a target before saving) would silently
      // duplicate whatever else already uses that combo. `saveBindingModal`
      // already requires a non-empty capture before it lets a new binding
      // save, so this just makes that the only way in.
      keys: [],
      // Never offer a new binding a gesture this backend cannot serve.
      gesture: supportedGestures.includes("hold") ? "hold" : supportedGestures[0],
      target_id: targets[0].id,
      target_ids: [targets[0].id],
      tap_ms: 300,
      hold_threshold_ms: 200,
      disabled: false,
      openai_enabled: false,
      openai_model: "",
      openai_mode: "custom",
      openai_prompt: "",
      openai_system_prompt: "",
      s1_mini_enabled: editS1MiniEnabled,
    };
  }

  function editBinding(b: HotkeyBinding) {
    isEditingBindingNew = false;
    keysCheck = null;
    // Track the keys the binding opened with so we can detect a no-op re-record
    // (user captures the exact same combo the binding already had) and avoid
    // showing a stale rejection from a different capture earlier in the session.
    originalBindingKeys = [...b.keys];
    const clone = JSON.parse(JSON.stringify(b));
    if (!clone.target_ids) {
      clone.target_ids = clone.target_id ? [clone.target_id] : [];
    }
    if (clone.s1_mini_enabled !== undefined && clone.s1_mini_enabled !== null) {
      editS1MiniEnabled = clone.s1_mini_enabled;
    } else {
      editS1MiniEnabled = $config?.engine?.s1_mini?.enabled ?? false;
    }
    editOpenaiEnabled = clone.openai_enabled === true;
    editOpenaiModel = clone.openai_model || "";
    editOpenaiMode = clone.openai_mode || "custom";
    editOpenaiPrompt = clone.openai_prompt || "";
    editOpenaiSystemPrompt = clone.openai_system_prompt || "";
    editingBinding = clone;
  }

  async function toggleBindingDisabled(id: string) {
    bindings = bindings.map(b => b.id === id ? { ...b, disabled: !b.disabled } : b);
    await persistBindings();
  }

  function addBindingTarget() {
    if (!editingBinding) return;
    if (!editingBinding.target_ids) {
      editingBinding.target_ids = [editingBinding.target_id];
    }
    const available = targets.find(t => !editingBinding!.target_ids!.includes(t.id));
    const nextId = available ? available.id : targets[0].id;
    editingBinding.target_ids = [...editingBinding.target_ids, nextId];
  }

  function removeBindingTarget(index: number) {
    if (!editingBinding || !editingBinding.target_ids) return;
    editingBinding.target_ids = editingBinding.target_ids.filter((_, i) => i !== index);
  }

  async function saveBindingModal() {
    if (!editingBinding) return;
    if (editingBinding.id.trim() === "") {
      alert("Binding ID cannot be empty.");
      return;
    }
    if (editingBinding.keys.length === 0) {
      alert("Please capture at least one hotkey before saving.");
      return;
    }

    // Re-checked here, not just at capture time: a binding created by an older
    // VoxCtrl (or on a machine without the desktop portal) can be sitting in
    // the editor without ever passing through the recorder.
    //
    // Exception: if the keys haven't changed from what the binding opened with,
    // skip the structural check. The binding was already saved with these keys,
    // so rejecting them here would be a false error — especially when the user
    // is only editing the label or output target.
    const keysUnchanged = !isEditingBindingNew && sameKeys(editingBinding.keys, originalBindingKeys);

    if (!keysUnchanged) {
      try {
        const check = await invoke<KeysCheck>("check_hotkey_keys", {
          keys: editingBinding.keys,
        });
        if (!check.accepted) {
          keysCheck = check;
          alert(check.message ?? "This key combination cannot be used as a shortcut.");
          return;
        }
      } catch (e) {
        console.error("Failed to validate hotkey keys before saving:", e);
      }
    }
    if (editOpenaiEnabled) {
      if (editOpenaiMode === "custom") {
        if (!editOpenaiPrompt.includes("{text}")) {
          alert("LLM Configuration Error:\nYour custom prompt template MUST contain the '{text}' placeholder so the model knows where to insert the transcribed text.\n\nExample:\nwrite a haiku about {text}");
          return;
        }
      }
    }

    editingBinding.openai_enabled = editOpenaiEnabled;
    editingBinding.openai_model = editOpenaiModel;
    editingBinding.openai_mode = editOpenaiMode;
    editingBinding.openai_prompt = editOpenaiPrompt;
    editingBinding.openai_system_prompt = editOpenaiSystemPrompt;
    editingBinding.s1_mini_enabled = editS1MiniEnabled;

    if (editingBinding.target_ids && editingBinding.target_ids.length > 0) {
      editingBinding.target_ids = editingBinding.target_ids.filter(id => id.trim() !== "");
      if (editingBinding.target_ids.length === 0) {
        alert("Please assign at least one Output Command.");
        return;
      }
      const uniqueIds = new Set(editingBinding.target_ids);
      if (uniqueIds.size !== editingBinding.target_ids.length) {
        alert("Duplicate commands detected.\nYou cannot assign the same Output Command multiple times to a single keybind.");
        return;
      }
      editingBinding.target_id = editingBinding.target_ids[0];
    } else {
      editingBinding.target_id = "";
      editingBinding.target_ids = [];
    }

    if (isEditingBindingNew) {
      if (bindings.some(b => b.id === editingBinding!.id)) {
        alert("Binding with this ID already exists.");
        return;
      }
      bindings = [...bindings, editingBinding];
    } else {
      bindings = bindings.map(b => b.id === editingBinding!.id ? editingBinding! : b);
    }
    editingBinding = null;
    recordingTarget = null;
    await persistBindings();
  }

  async function deleteBinding(id: string) {
    bindings = bindings.filter(b => b.id !== id);
    await persistBindings();
  }

  // --- Keyboard Event Capture / Recorder ---
  let currentlyPressedKeys = $state<string[]>([]);
  // The keys the binding had when the edit modal was opened. Used to detect
  // a no-op re-record so we don't show stale rejection state when the user
  // re-captures the exact same combo the binding already had.
  let originalBindingKeys = $state<string[]>([]);

  // Suppress all hotkey gestures while the recorder is active so the user
  // cannot accidentally trigger dictation while pressing keys for a new binding.
  $effect(() => {
    const recording = recordingTarget === "keys";
    invoke("set_hotkeys_inhibited", { inhibited: recording }).catch(
      (e: unknown) => console.error("Failed to set hotkeys inhibited:", e),
    );
    // Leaving the tab (or Settings) mid-recording tears this effect down
    // without running it again, so the release has to happen here.
    return () => {
      if (recording) {
        invoke("set_hotkeys_inhibited", { inhibited: false }).catch(() => {});
      }
    };
  });

  // Where the desktop owns the key grab, a shortcut VoxCtrl already holds never
  // reaches this window: only its modifiers do. The backend reports the press.
  $effect(() => {
    const unlisten = listen<string[]>("hotkey-recorded", (e) => {
      if (recordingTarget !== "keys") return;
      currentlyPressedKeys = [];
      recordingTarget = null;
      void commitCapture(e.payload);
    });
    return () => void unlisten.then((off) => off()).catch(() => {});
  });

  // Result of validating the last captured combination (see `KeysCheck`).
  let keysCheck = $state<KeysCheck | null>(null);

  // `isModifiersOnly` is presentational only — used for the live "keep going"
  // hint while keys are still held, and for the badge on saved bindings. The
  // authoritative verdict always comes from the backend, so drift here cannot
  // let an invalid combination through.

  // Whether a bare-modifier binding is actually broken on this machine, as
  // opposed to merely fragile. Only the portal cannot deliver them.
  let portalEnforced = $derived(
    hotkeyStatus === null ||
    hotkeyStatus.backend === "portal" ||
    hotkeyStatus.backend === "starting",
  );

  // A shortcut needs a regular key. Say so while the user is still holding
  // modifiers, rather than letting them lift and get rejected.
  let liveCaptureHint = $derived.by(() => {
    if (recordingTarget !== "keys") return null;
    if (!isModifiersOnly(currentlyPressedKeys)) return null;
    if (!portalEnforced) return null;
    return "Keep holding and add a regular key — modifiers alone cannot be a shortcut.";
  });

  /// Validate a captured combination and commit it if the backend allows.
  async function commitCapture(keys: string[]): Promise<void> {
    if (!editingBinding || keys.length === 0) return;

    // If the user re-recorded the exact same combination the binding already
    // had, treat it as a no-op: clear any stale rejection from a previous
    // capture in this session and keep the current keys unchanged.
    if (sameKeys(keys, originalBindingKeys)) {
      keysCheck = null;
      editingBinding.keys = [...keys];
      return;
    }

    let check: KeysCheck;
    try {
      check = await invoke<KeysCheck>("check_hotkey_keys", { keys });
    } catch (e) {
      console.error("Failed to validate hotkey keys:", e);
      // A validation call that fails must not silently discard the user's
      // capture; the save-time check still guards the real constraint.
      editingBinding.keys = [...keys];
      return;
    }
    keysCheck = check;
    if (check.accepted && editingBinding) {
      editingBinding.keys = [...keys];
    }
  }

  function handleRecordKeyDown(e: KeyboardEvent) {
    if (!recordingTarget || !editingBinding) return;
    e.preventDefault();
    e.stopPropagation();

    const evdevKey = mapBrowserKeyToEvdev(e.key, e.code);
    if (recordingTarget === "keys") {
      if (!currentlyPressedKeys.includes(evdevKey)) {
        currentlyPressedKeys = [...currentlyPressedKeys, evdevKey];
      }
      if (e.key === "Escape") {
        const captured = [...currentlyPressedKeys];
        currentlyPressedKeys = [];
        recordingTarget = null;
        void commitCapture(captured);
      }
    }
  }

  function handleRecordKeyUp(e: KeyboardEvent) {
    if (!recordingTarget || !editingBinding) return;
    e.preventDefault();
    e.stopPropagation();

    if (recordingTarget === "keys") {
      const captured = [...currentlyPressedKeys];
      currentlyPressedKeys = [];
      // Deliberately leaves recording mode even when the capture is refused.
      // Dropping straight back into "press your combination now" would hide the
      // shortcut the binding still has, and the user needs to see that their
      // working keybind survived the rejection.
      recordingTarget = null;
      void commitCapture(captured);
    }
  }

  function handleRecordKeyBlur() {
    if (!recordingTarget) return;
    if (recordingTarget === "keys" && currentlyPressedKeys.length > 0) {
      const captured = [...currentlyPressedKeys];
      currentlyPressedKeys = [];
      void commitCapture(captured);
    }
    recordingTarget = null;
  }

  // --- Nested Target Modal Handling ---
  function triggerNewTarget(idx: number) {
    targetIndexTriggeredNew = idx;
    isEditingTargetNew = true;

    editingTarget = newOutputTarget();
  }

  function cancelTargetModal() {
    editingTarget = null;
    targetIndexTriggeredNew = null;
  }

  async function saveTargetModal() {
    if (!editingTarget) return;
    if (targets.some(t => t.id === editingTarget!.id)) {
      alert("Target with this ID already exists.");
      return;
    }

    targets = [...targets, editingTarget];

    if (targetIndexTriggeredNew !== null && editingBinding) {
      if (!editingBinding.target_ids) {
        editingBinding.target_ids = [];
      }
      editingBinding.target_ids[targetIndexTriggeredNew] = editingTarget.id;
    }

    editingTarget = null;
    targetIndexTriggeredNew = null;
    await persistTargets();
  }
</script>

<section class="hotkeys-section">
  <div class="vx-page-head">
    <div>
      <span class="vx-eyebrow">// control &amp; ui · hotkeys</span>
      <h2 class="vx-page-title">Hotkey Bindings</h2>
      <p class="vx-page-sub">
        Bind keyboard combinations to your output targets. Each hotkey supports customizable triggers (hold, toggle, double-tap).
      </p>
    </div>
    <button type="button" class="vx-btn vx-primary" onclick={addNewBinding}>
      <VxIcon name="plus" size={14} /> Add New Hotkey Binding
    </button>
  </div>

  <HotkeyBackendBanners status={hotkeyStatus} />

  {#if conflictingSignatures.size > 0}
    <div class="vx-banner warn" role="alert">
      <VxIcon name="alert" size={15} />
      <span>
        <strong>Conflict detected:</strong> Some key bindings share the same key combination and gesture type. Disabling one of the conflicting binds will fix the problem.
      </span>
    </div>
  {/if}

  <div class="bindings-list">
    {#each bindings as b}
      {@const isActiveConflict = !b.disabled && b.keys && b.keys.length > 0 && activeConflictingSignatures.has(bindingSignature(b.keys, b.gesture))}
      <div
        class="vx-card binding-item"
        class:disabled={b.disabled}
        class:has-conflict={b.keys && b.keys.length > 0 && conflictingSignatures.has(bindingSignature(b.keys, b.gesture))}
        class:active-conflict={isActiveConflict}
      >
        <div class="binding-content">
          <div class="binding-header-row">
            <div class="binding-title-group">
              <div class="binding-title" class:has-conflict={isActiveConflict}>
                {b.label || b.id}
              </div>
              {#if b.disabled}
                <span class="vx-pill">Disabled</span>
              {/if}
              {#if b.openai_enabled}
                <span class="vx-pill gold">LLM</span>
              {/if}
              {#if b.s1_mini_enabled ?? $config?.engine?.s1_mini?.enabled}
                <span class="vx-pill cyan">S1-mini</span>
              {/if}
              {#if isActiveConflict}
                <span class="vx-pill warn">CONFLICT</span>
              {/if}
            </div>

            {#if hotkeyStatus?.backend === "portal" && !b.disabled && shortcutByBinding.get(b.id)}
              {@const sc = shortcutByBinding.get(b.id)!}
              {#if !sc.bound}
                <span class="vx-pill warn" title="Your desktop did not accept this shortcut.">
                  not bound by your desktop
                </span>
              {:else if sc.trigger_description}
                <span class="vx-pill good" title="The keys your desktop actually assigned.">
                  <VxIcon name="check" size={12} /> desktop: {sc.trigger_description}
                </span>
              {/if}
            {/if}
          </div>

          <div class="binding-row2">
            <div class="keys-display">
              <VxKeycap keys={b.keys} formatEvdev />
            </div>
            <span class="vx-pill">{b.gesture}</span>
            {#if portalEnforced && isModifiersOnly(b.keys)}
              <span
                class="vx-pill warn"
                title="Modifiers on their own cannot be registered with your desktop. Edit this binding and add a regular key."
              >
                needs a regular key
              </span>
            {/if}
            <span class="binding-targets">→ <strong>{formatBindingTargets(b)}</strong></span>
          </div>

          <div class="binding-actions">
            <button type="button" class="vx-btn vx-sm" class:vx-cyan-outline={b.disabled} onclick={() => toggleBindingDisabled(b.id)}>
              {b.disabled ? "Enable" : "Disable"}
            </button>
            <button type="button" class="vx-btn vx-sm" onclick={() => editBinding(b)}>Edit</button>
            {#if confirmDeleteBindingId === b.id}
              <span class="confirm-label">Delete?</span>
              <button
                type="button"
                class="vx-btn vx-sm vx-danger"
                onclick={() => {
                  deleteBinding(b.id);
                  confirmDeleteBindingId = null;
                }}>Yes</button
              >
              <button type="button" class="vx-btn vx-sm" onclick={() => (confirmDeleteBindingId = null)}>No</button>
            {:else}
              <button type="button" class="vx-btn vx-sm vx-danger" onclick={() => (confirmDeleteBindingId = b.id)}>
                Delete
              </button>
            {/if}
          </div>
        </div>
      </div>
    {:else}
      <div class="empty-state">
        <VxIcon name="keyboard" size={28} />
        <p style="margin-top: 8px;">No keyboard bindings defined. Create a binding to link a physical hotkey to a routing target!</p>
      </div>
    {/each}
  </div>
</section>

<!-- ========================================== -->
<!-- MODAL: Hotkey Binding Editor               -->
<!-- ========================================== -->
{#if editingBinding}
  <VxModal
    title={isEditingBindingNew ? "Create Hotkey Binding" : "Edit Hotkey Binding"}
    eyebrow="// hotkeys · editor"
    titleId="hotkey-editor-title"
    onClose={() => {
      editingBinding = null;
      recordingTarget = null;
    }}
  >
        {#if isEditingBindingNew}
          <label class="field">
            <span>Binding Identifier</span>
            <input type="text" bind:value={editingBinding.id} placeholder="e.g. dictation_shortcut" />
          </label>
        {:else}
          <div class="field readonly">
            <span>Binding Identifier</span>
            <span class="field-value" data-testid="binding-id">{editingBinding.id}</span>
          </div>
        {/if}

        <label class="field">
          <span>Display Label</span>
          <input
            type="text"
            class="longer-display-label"
            bind:value={editingBinding.label}
            placeholder="e.g. Global Speech to Text shortcut"
          />
        </label>

        <div class="field col">
          <div class="field-label-row">
            <span class="field-title">Assign to Output Commands</span>
            <button class="btn-add-inline" type="button" onclick={addBindingTarget}>
              ＋ Add Target
            </button>
          </div>

          <div class="target-selects-list">
            {#each editingBinding.target_ids || [] as tid, idx}
              <div class="target-select-row">
                <div class="custom-select-wrapper">
                  <button
                    type="button"
                    class="custom-select-trigger"
                    onclick={() => activeDropdownIdx = activeDropdownIdx === idx ? null : idx}
                  >
                    {getTargetLabel(tid)}
                  </button>
                  {#if activeDropdownIdx === idx}
                    <div class="custom-select-backdrop" role="presentation" onclick={() => activeDropdownIdx = null}></div>
                    <div class="custom-dropdown-menu">
                      {#each targets as t}
                        <button
                          type="button"
                          class="custom-dropdown-item"
                          disabled={editingBinding!.target_ids!.includes(t.id) && t.id !== tid}
                          onclick={(e) => {
                            e.preventDefault();
                            e.stopPropagation();
                            editingBinding!.target_ids![idx] = t.id;
                            activeDropdownIdx = null;
                          }}
                        >
                          {t.label} ({t.delivery})
                        </button>
                      {/each}
                      <button
                        type="button"
                        class="custom-dropdown-item create-new"
                        onclick={(e) => {
                          e.preventDefault();
                          e.stopPropagation();
                          activeDropdownIdx = null;
                          triggerNewTarget(idx);
                        }}
                      >
                        <span class="plus-icon">＋</span> Create New Target
                      </button>
                    </div>
                  {/if}
                </div>
                {#if idx > 0}
                  <button
                    class="btn-remove-inline"
                    type="button"
                    onclick={() => removeBindingTarget(idx)}
                    title="Remove Target"
                  >
                    ✕
                  </button>
                {/if}
              </div>
            {/each}
          </div>
        </div>

        <label class="field col">
          <span class="field-title">Input Gesture Style</span>
          <CustomSelect bind:value={editingBinding.gesture} options={gestureOptions} />
          {#if hiddenGestureCount > 0}
            <span class="hint">
              {hotkeyStatus?.backend === "mint_dbus"
                ? "Your desktop delivers VoxCtrl's shortcuts itself and only reports the key going down, never coming back up — so hold and double-tap styles cannot work here and are not offered."
                : `${hiddenGestureCount} gesture style${hiddenGestureCount === 1 ? "" : "s"} are hidden because the way this system delivers shortcuts cannot produce them.`}
            </span>
          {/if}
          {#if editingBinding.gesture && !supportedGestures.includes(editingBinding.gesture as GestureType)}
            <span class="warn-note">
              ⚠️ This binding uses a gesture this system cannot deliver, so it will not fire.
              Pick one of the styles above.
            </span>
          {/if}
        </label>

        <!-- Timings dynamic displays -->
        {#if editingBinding.gesture === "hold" || editingBinding.gesture === "double_tap_hold"}
          <label class="field morph-section">
            <span>Hold Threshold (ms)</span>
            <input type="number" bind:value={editingBinding.hold_threshold_ms} placeholder="200" />
            <span class="hint">
              {editingBinding.gesture === "double_tap_hold"
                ? "How long the second tap must stay held before recording starts. Keeps a plain double-tap from being read as a double-tap-and-hold."
                : "Minimum duration to keep keys pressed to count as a 'hold'."}
            </span>
          </label>
        {/if}

        {#if editingBinding.gesture === "double_tap" || editingBinding.gesture === "double_tap_hold"}
          <label class="field morph-section">
            <span>Double-Tap Interval (ms)</span>
            <input type="number" bind:value={editingBinding.tap_ms} placeholder="300" />
            <span class="hint">
              Longest gap between releasing the first tap and pressing the second. Raise it if
              double-taps get missed; lower it if they fire when you did not mean them to.
            </span>
          </label>
        {/if}

        <!-- Premium Hotkey Recording Widget -->
        <div class="border-t border-white/5 pt-[14px] flex flex-col gap-3">
          <div class="flex flex-col gap-1.5">
            <h5 class="text-[11px] font-bold uppercase text-accent-blue tracking-[0.06em]">
              Hotkey Keybind Selection
            </h5>
            <div
              class={[
                "border-2 rounded-desktop p-4 text-center cursor-pointer outline-none transition-all duration-200 flex flex-col items-center justify-center min-h-[70px]",
                recordingTarget === "keys"
                  ? "border-solid border-[#f43f5e] bg-[rgba(244,63,94,0.05)] animate-border-pulse"
                  : (editingBindingConflict
                    ? "border-solid border-[#fbbf24] bg-[rgba(251,191,36,0.05)] hover:border-[#fbbf24]/80"
                    : "border-dashed border-white/5 bg-black/25 hover:border-accent-blue hover:bg-black/35 focus:border-accent-blue focus:bg-black/35")
              ].join(" ")}
              tabindex="0"
              role="button"
              aria-label="Base Hotkey recorder input"
              onclick={() => recordingTarget = "keys"}
              onfocus={() => recordingTarget = "keys"}
              onblur={() => handleRecordKeyBlur()}
              onkeydown={handleRecordKeyDown}
              onkeyup={handleRecordKeyUp}
            >
              {#if recordingTarget === "keys"}
                <div class="flex items-center gap-[10px]">
                  <span class="w-2 h-2 bg-accent-blue rounded-full animate-flash"></span>
                  <span class="text-[13px] font-semibold text-accent-blue">
                    {currentlyPressedKeys.length > 0
                      ? currentlyPressedKeys.join(" + ").replace(/KEY_/g, "")
                      : "Press your physical shortcut combination now..."}
                  </span>
                </div>
                {#if liveCaptureHint}
                  <span class="text-[11px] text-amber-300/90 mt-1.5">{liveCaptureHint}</span>
                {/if}
              {:else}
                <span class="text-[12px] text-obsidian-300 flex flex-col gap-1.5 items-center">
                  {#if editingBinding.keys.length > 0}
                    <div class="flex gap-1.5">
                      {#each editingBinding.keys as k}
                        <kbd class="px-1.5! py-0.5! text-[12px]! bg-accent-blue! text-black! border-none! font-extrabold! rounded!">{k.replace("KEY_", "")}</kbd>
                      {/each}
                    </div>
                    <span class="text-[10px] text-accent-blue opacity-80">(Click / Tab here to record)</span>
                  {:else}
                    ⚠️ Click/Focus here to press keys!
                  {/if}
                </span>
              {/if}
            </div>
          </div>

          {#if keysCheck && !keysCheck.accepted}
            <div class="keys-rejected" role="alert">
              <span class="shrink-0">🚫</span>
              <span>
                <strong>That combination was not accepted.</strong>
                {keysCheck.message}
              </span>
            </div>
          {:else if keysCheck && keysCheck.problem}
            <div class="keys-fragile" role="status">
              <span class="shrink-0">⚠️</span>
              <span>{keysCheck.message}</span>
            </div>
          {:else if keysCheck?.accelerator && portalEnforced}
            <span class="keys-accepted">
              Your desktop will register this as <code>{keysCheck.accelerator}</code>.
            </span>
          {/if}

          {#if editingBindingConflict}
            <span class="validation-error-msg" style="color: #fbbf24; font-weight: 500; margin-top: 4px;">
              ⚠️ Warning: This key combination and gesture type conflicts with another existing binding.
            </span>
          {/if}
        </div>

        <!-- LLM Post-Processing Settings -->
        <div class="processing-toggles border-t border-white/5 pt-[14px] mt-4">
          <h5>OpenAI API LLM Post-Processing</h5>
          <label class="checkbox-field">
            <input type="checkbox" bind:checked={editOpenaiEnabled} />
            <span>Enable LLM post-processing for this hotkey</span>
          </label>

          {#if editOpenaiEnabled}
            <div class="openai-target-settings pl-4 mt-2 ml-4">
              <label class="field">
                <span>Model Override (leave empty for global default)</span>
                <input
                  type="text"
                  bind:value={editOpenaiModel}
                  placeholder="e.g. llama3.2:1b"
                />
              </label>

              <div class="field col mt-2">
                <div class="field-label-row">
                  <span class="field-title">System Prompt Override</span>
                  <span class="field-tag">LLM Prompt</span>
                </div>
                <textarea
                  rows="3"
                  bind:value={editOpenaiSystemPrompt}
                  placeholder="Leave empty to use the default system prompt from Settings → OpenAI API"
                  use:autoResize
                ></textarea>
                <p class="hint">Overrides the default system prompt configured in Settings → OpenAI API. Leave empty to inherit it.</p>
              </div>

              <div class="field col mt-2">
                <div class="field-label-row">
                  <span class="field-title">User Prompt Template</span>
                  <span class="field-tag">LLM Prompt</span>
                </div>
                <textarea
                  rows="3"
                  bind:value={editOpenaiPrompt}
                  class={editOpenaiPrompt && !editOpenaiPrompt.includes("{text}") ? 'border-red-500! ring-2! ring-red-500/20! focus:border-red-500! focus:ring-red-500/20!' : ''}
                  placeholder="e.g. write a haiku about {'{text}'}"
                  use:autoResize
                ></textarea>
                {#if editOpenaiPrompt && !editOpenaiPrompt.includes("{text}")}
                  <span class="validation-error-msg">
                    ⚠️ Validation Error: Prompt template MUST contain the <code>{"{text}"}</code> placeholder.
                  </span>
                {:else}
                  <p class="hint">Prompt template MUST contain the <code>{"{text}"}</code> placeholder. Leave empty to inherit the default user prompt.</p>
                {/if}
              </div>
            </div>
          {/if}
        </div>

        <!-- S1-mini Dictation Cleanup Settings -->
        <div class="processing-toggles border-t border-white/5 pt-[14px] mt-4">
          <h5>S1-mini Dictation Cleanup</h5>
          <label class="checkbox-field">
            <input type="checkbox" bind:checked={editS1MiniEnabled} />
            <span>Enable S1-mini dictation cleanup for this keybind</span>
          </label>
          <p class="hint mt-1">
            When enabled, remaining text after command processing is normalized by S1-mini before delivery.
          </p>
        </div>
    {#snippet footer()}
      <button
        type="button"
        class="vx-btn vx-ghost"
        onclick={() => {
          editingBinding = null;
          recordingTarget = null;
        }}>Cancel</button
      >
      <button type="button" class="vx-btn vx-primary" onclick={saveBindingModal}>Done</button>
    {/snippet}
  </VxModal>
{/if}

{#if editingTarget}
  <TargetEditorModal
    bind:editingTarget
    isNew={true}
    existingTargets={targets}
    isNested={true}
    onSave={saveTargetModal}
    onCancel={cancelTargetModal}
  />
{/if}

<style>
  .keys-rejected {
    display: flex;
    align-items: flex-start;
    gap: 8px;
    padding: 10px 12px;
    border-radius: 8px;
    background: var(--vx-bad-bg);
    border: 1px solid var(--vx-bad-border);
    font-size: 12px;
    line-height: 1.48;
    color: var(--vx-bad);
  }

  .keys-fragile {
    display: flex;
    align-items: flex-start;
    gap: 8px;
    padding: 10px 12px;
    border-radius: 8px;
    background: var(--vx-warn-bg);
    border: 1px solid var(--vx-warn-border);
    font-size: 12px;
    line-height: 1.48;
    color: var(--vx-warn);
  }

  .keys-accepted {
    font-size: 12px;
    color: var(--vx-good);
  }

  .keys-accepted code {
    background: var(--vx-bg-0);
    color: var(--vx-cyan-1);
    border: 1px solid var(--vx-line);
    padding: 1px 5px;
    border-radius: 4px;
    font-family: var(--vx-mono);
  }

  .hotkeys-section {
    padding-bottom: 24px;
  }

  .bindings-list {
    display: flex;
    flex-direction: column;
    gap: 10px;
  }

  .binding-item {
    padding: 14px 16px;
  }

  .binding-item:hover {
    border-color: var(--vx-line-2);
  }

  .binding-item.disabled {
    opacity: 0.56;
  }

  .binding-item.has-conflict {
    border-color: var(--vx-warn-border);
  }

  .binding-item.active-conflict {
    background: var(--vx-warn-bg);
  }

  .binding-content {
    display: flex;
    flex-direction: column;
    gap: 10px;
    min-width: 0;
  }

  .binding-header-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    flex-wrap: wrap;
  }

  .binding-title-group {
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

  .binding-row2 {
    display: flex;
    align-items: center;
    gap: 10px;
    flex-wrap: wrap;
  }

  .keys-display {
    display: inline-flex;
    align-items: center;
  }

  .binding-targets {
    font-size: 12.5px;
    color: var(--vx-txt-2);
  }

  .binding-targets strong {
    color: var(--vx-txt-0);
    font-weight: 500;
  }

  .binding-actions {
    display: flex;
    justify-content: flex-end;
    align-items: center;
    gap: 6px;
    border-top: 1px solid var(--vx-line-subtle);
    padding-top: 10px;
  }

  .confirm-label {
    font-size: 11.5px;
    color: var(--vx-txt-2);
  }

  .warn-note {
    font-size: 12px;
    line-height: 1.48;
    color: var(--vx-warn);
  }

  .morph-section {
    background: var(--vx-bg-0);
    border: 1px solid var(--vx-line);
    border-radius: 8px;
    padding: 12px 14px;
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .processing-toggles {
    background: var(--vx-bg-0);
    border: 1px solid var(--vx-line);
    border-radius: 8px;
    padding: 12px 14px;
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .processing-toggles h5 {
    margin: 0;
    font-family: var(--vx-mono);
    font-size: 11px;
    font-weight: 600;
    text-transform: uppercase;
    letter-spacing: 0.1em;
    color: var(--vx-cyan-2);
  }

  .checkbox-field {
    display: flex;
    align-items: center;
    gap: 10px;
    cursor: pointer;
    font-size: 12.5px;
    color: var(--vx-txt-1);
  }

  .checkbox-field:hover {
    color: var(--vx-txt-0);
  }

  .target-selects-list {
    display: flex;
    flex-direction: column;
    gap: 8px;
    width: 100%;
    margin-top: 4px;
  }

  .target-select-row {
    display: flex;
    align-items: center;
    gap: 8px;
    width: 100%;
  }

  .longer-display-label {
    min-width: 240px;
  }

  .openai-target-settings {
    border-left: 2px solid var(--vx-cyan-border);
    padding-left: 14px;
    margin-left: 6px;
    margin-top: 6px;
    display: flex;
    flex-direction: column;
    gap: 10px;
  }

  textarea {
    width: 100%;
    font-family: var(--vx-mono);
    font-size: 12.5px;
    resize: vertical;
  }

  .field-tag {
    font-family: var(--vx-mono);
    font-size: 10px;
    padding: 2px 6px;
    background: var(--vx-cyan-bg);
    color: var(--vx-cyan-1);
    border: 1px solid var(--vx-cyan-border);
    border-radius: 4px;
    text-transform: uppercase;
    font-weight: 600;
  }

  .validation-error-msg {
    display: block;
    margin-top: 4px;
    font-size: 12px;
    font-weight: 500;
    color: var(--vx-bad);
  }

  .custom-select-wrapper {
    position: relative;
    flex: 1;
    min-width: 190px;
  }

  .custom-select-trigger {
    width: 100%;
    height: 36px;
    text-align: left;
    background: var(--vx-bg-2) url("data:image/svg+xml;utf8,<svg xmlns='http://www.w3.org/2000/svg' width='12' height='12' fill='none' stroke='%238a95a5' stroke-width='2' stroke-linecap='round' stroke-linejoin='round'><path d='m3 5 3 3 3-3'/></svg>") no-repeat right 12px center;
    background-size: 11px;
    color: var(--vx-txt-0);
    border: 1px solid var(--vx-line-2);
    border-radius: var(--vx-r-sm);
    padding: 0 34px 0 11px;
    cursor: pointer;
    font-size: 13px;
    font-weight: 500;
  }

  .custom-select-trigger:hover {
    border-color: var(--vx-txt-3);
    background-color: var(--vx-bg-3);
  }

  .custom-select-backdrop {
    position: fixed;
    inset: 0;
    z-index: 199;
  }

  .custom-dropdown-menu {
    position: absolute;
    left: 0;
    right: 0;
    margin-top: 4px;
    max-height: 240px;
    overflow-y: auto;
    background: var(--vx-bg-2);
    border: 1px solid var(--vx-line-2);
    border-radius: 8px;
    box-shadow: 0 14px 36px rgba(0, 0, 0, 0.6);
    z-index: 200;
    display: flex;
    flex-direction: column;
    padding: 4px;
    gap: 2px;
  }

  .custom-dropdown-item {
    width: 100%;
    text-align: left;
    background: transparent;
    border: none;
    border-radius: var(--vx-r-sm);
    padding: 7px 10px;
    font-size: 13px;
    color: var(--vx-txt-1);
    cursor: pointer;
  }

  .custom-dropdown-item:hover:not(:disabled) {
    background: rgba(255, 255, 255, 0.06);
    color: var(--vx-txt-0);
  }

  .custom-dropdown-item:disabled {
    opacity: 0.4;
    cursor: not-allowed;
  }

  .custom-dropdown-item.create-new {
    background: var(--vx-good-bg);
    border: 1px solid var(--vx-good-border);
    color: var(--vx-good);
    font-weight: 600;
    margin-top: 4px;
  }

  .custom-dropdown-item.create-new:hover {
    background: rgba(106, 212, 138, 0.2);
  }
</style>
