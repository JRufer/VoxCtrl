<script lang="ts">
  import { onMount } from "svelte";
  import { invoke } from "@tauri-apps/api/core";
  import { QUESTIONS, SYSTEM_ACTIONS, type OutputTarget } from "./routing-types";
  import { system } from "../system.svelte";
  import RoutineSteps from "./RoutineSteps.svelte";
  import CustomSelect from "./CustomSelect.svelte";
  import VxModal from "../ui/VxModal.svelte";
  import VxIcon from "../ui/VxIcon.svelte";
  import { autoResize } from "../actions";
  import { config } from "../../stores/config";
  import { agentUnlocked, voxAiUnlocked, wakeName } from "../../stores/agentAccess";

  let validationBanner = $state<string | null>(null);
  /** The wake phrase: "Hey" and the agent's name while the agent is on and unlocked, else "Hey Vox". */
  const wake = $derived("Hey " + wakeName($config?.agent, $agentUnlocked));

  let {
    editingTarget = $bindable(),
    isNew,
    existingTargets,
    isNested = false,
    onSave,
    onCancel
  }: {
    editingTarget: OutputTarget | null;
    isNew: boolean;
    existingTargets: OutputTarget[];
    isNested?: boolean;
    onSave: () => void;
    onCancel: () => void;
  } = $props();

  // Flat edit states to ensure absolute Svelte 5 reactivity for target processing overrides
  let editMcpArgsString = $state("");
  let editHttpTemplateString = $state("");
  let editWebhookTemplateString = $state("");

  // Chat target connection state
  interface ChatTestResult {
    success: boolean;
    message: string;
    models: string[];
  }
  let chatModels = $state<string[]>([]);
  let chatTesting = $state(false);
  let chatStatus = $state("");
  let chatStatusOk = $state(false);

  // Timestamp format preview for the file target. chrono decides what a
  // strftime pattern means, so the backend renders it and we show the result —
  // a preview when the pattern works, the reason when it does not.
  const DEFAULT_TIMESTAMP_FORMAT = "%Y-%m-%dT%H:%M:%SZ";
  let timestampPreview = $state("");
  let timestampError = $state<string | null>(null);

  $effect(() => {
    const fmt = editingTarget?.file_timestamp_format ?? "";
    if (!editingTarget || editingTarget.delivery !== "file" || !editingTarget.file_timestamp) {
      timestampError = null;
      timestampPreview = "";
      return;
    }

    let cancelled = false;
    invoke<string>("preview_timestamp_format", { format: fmt })
      .then(preview => {
        if (cancelled) return;
        timestampPreview = preview;
        timestampError = null;
      })
      .catch(e => {
        if (cancelled) return;
        timestampPreview = "";
        timestampError = `${e}`;
      });

    return () => {
      cancelled = true;
    };
  });

  /** Deliveries that can do something without any words: the rest only carry text. */
  const RUNS_ON_NAME = ["exec", "http", "webhook", "mcp", "socket", "pipe", "dbus"];
  let canRunOnName = $derived(RUNS_ON_NAME.includes(editingTarget?.delivery ?? ""));
  /** This command ignores what is said after its name, so it needs no {text}. */
  let noWords = $derived(canRunOnName && editingTarget?.words === "none");

  /** Whether an Open, Press Keys or System Control command takes words follows from what it does. */
  function impliedWords(t: OutputTarget): OutputTarget["words"] {
    if (t.delivery === "open") return (t.open ?? "").includes("{text}") ? "required" : "none";
    if (["keys", "answer", "routine"].includes(t.delivery)) return "none";
    if (t.delivery === "system") return t.system_action === "set_volume" ? "required" : "none";
    return canRunOnName ? t.words : "required";
  }

  let openError = $derived.by(() => {
    if (editingTarget?.delivery !== "open") return null;
    const what = (editingTarget.open ?? "").trim();
    if (!what) return "Enter a web address, folder or file.";
    if (what.includes("{text}") && !/^https?:\/\/[^/?#{]+[/?#]/i.test(what)) {
      return "Spoken words can only go into a web address, after the site's name.";
    }
    return null;
  });

  /** The "Also say" field, one phrase per comma. */
  let alsoSay = $state("");

  /** Programs that may run what they are given as code. */
  const SHELL = /(^|[\\/"'])(sh|bash|dash|zsh|fish|ksh|cmd|powershell|pwsh)(\.exe)?["']?\s/i;
  let shellWarning = $derived(
    editingTarget?.delivery === "exec" && !noWords && SHELL.test(`${editingTarget.command ?? ""} `),
  );

  // Derived validation for Terminal Command
  let commandError = $derived.by(() => {
    if (!editingTarget || editingTarget.delivery !== "exec") return null;
    const cmd = editingTarget.command || "";
    if (!cmd.trim()) return "Enter the command to run.";
    if (!noWords && !cmd.includes("{text}")) {
      return "Command must contain '{text}' placeholder.";
    }
    return null;
  });

  // Derived JSON and placeholder validation for MCP custom arguments
  let mcpArgsError = $derived.by(() => {
    if (!editMcpArgsString.trim()) return null;
    try {
      JSON.parse(editMcpArgsString);
    } catch (e: any) {
      return "Invalid JSON format: " + e.message;
    }
    if (!noWords && !editMcpArgsString.includes("{text}")) {
      return "Arguments must contain '{text}' placeholder.";
    }
    return null;
  });

  // Derived JSON and placeholder validation for HTTP custom template
  let httpTemplateError = $derived.by(() => {
    if (!editHttpTemplateString.trim()) return null;
    try {
      JSON.parse(editHttpTemplateString);
    } catch (e: any) {
      return "Invalid JSON format: " + e.message;
    }
    if (!noWords && !editHttpTemplateString.includes("{text}")) {
      return "JSON template must contain '{text}' placeholder.";
    }
    return null;
  });

  // Derived JSON and placeholder validation for Webhook custom template
  let webhookTemplateError = $derived.by(() => {
    if (!editWebhookTemplateString.trim()) return null;
    try {
      JSON.parse(editWebhookTemplateString);
    } catch (e: any) {
      return "Invalid JSON format: " + e.message;
    }
    if (!noWords && !editWebhookTemplateString.includes("{text}")) {
      return "JSON template must contain '{text}' placeholder.";
    }
    return null;
  });

  /** A Chat target answered by the Vox AI Agent: no server, model or key of its own. */
  let chatVoxAi = $derived(editingTarget?.delivery === "chat" && editingTarget?.chat_provider === "voxai");

  // Chat targets saved before 1.0.50 have no provider: they talk to a server.
  $effect(() => {
    if (editingTarget?.delivery === "chat" && !editingTarget.chat_provider) editingTarget.chat_provider = "openai";
  });

  let chatUrlError = $derived.by(() => {
    if (!editingTarget || editingTarget.delivery !== "chat" || chatVoxAi) return null;
    const url = (editingTarget.chat_url || "").trim();
    if (!url) return "A server base URL is required.";
    if (!/^https?:\/\//i.test(url)) return "URL must start with http:// or https://";
    return null;
  });

  let chatModelError = $derived.by(() => {
    if (!editingTarget || editingTarget.delivery !== "chat" || chatVoxAi) return null;
    if (!(editingTarget.chat_model || "").trim()) return "A model name is required.";
    return null;
  });

  /// Probe the server and pull its model list, so the user picks rather than
  /// guessing the exact model id. Goes through Rust — the endpoint is a
  /// third-party server that need not send CORS headers to the webview.
  async function testChatConnection() {
    if (!editingTarget) return;
    chatTesting = true;
    try {
      const res = await invoke<ChatTestResult>("test_chat_target", { target: editingTarget });
      chatModels = res.models;
      chatStatus = res.message;
      chatStatusOk = res.success;
      if (res.success && !editingTarget.chat_model && res.models.length > 0) {
        editingTarget.chat_model = res.models[0];
      }
    } catch (e: any) {
      chatModels = [];
      chatStatus = String(e);
      chatStatusOk = false;
    } finally {
      chatTesting = false;
    }
  }

  async function resetChatConversation() {
    if (!editingTarget) return;
    try {
      const dropped = await invoke<number>("reset_chat_conversation", {
        targetId: editingTarget.id
      });
      chatStatus = `Conversation cleared (${dropped} message(s) discarded).`;
      chatStatusOk = true;
    } catch (e: any) {
      chatStatus = String(e);
      chatStatusOk = false;
    }
  }

  // Load flat states from editingTarget
  onMount(() => {
    void system.load();
    if (editingTarget) {
      if (!editingTarget.processing) {
        editingTarget.processing = {};
      }
      if (!editingTarget.file_mode) {
        editingTarget.file_mode = "append";
      }
      // Targets saved before the timestamp format was configurable carry none.
      if (!editingTarget.file_timestamp_format) {
        editingTarget.file_timestamp_format = DEFAULT_TIMESTAMP_FORMAT;
      }
      // Targets saved before the Chat delivery type existed have no chat fields.
      editingTarget.words ??= "required";
      alsoSay = (editingTarget.also_say ?? []).join(", ");
      editingTarget.chat_max_history ??= 20;
      editingTarget.chat_timeout_secs ??= 120;
      editingTarget.chat_reply_mode ||= "speak";
      editMcpArgsString = editingTarget.mcp_args ? JSON.stringify(editingTarget.mcp_args, null, 2) : '{\n  "text": "{text}"\n}';
      editHttpTemplateString = editingTarget.http_json_template ? JSON.stringify(editingTarget.http_json_template, null, 2) : '{\n  "text": "{text}"\n}';
      editWebhookTemplateString = editingTarget.webhook_json_template ? JSON.stringify(editingTarget.webhook_json_template, null, 2) : '{\n  "text": "{text}"\n}';
    }
  });

  function failValidation(msg: string) {
    validationBanner = msg;
  }

  function handleSave() {
    if (!editingTarget) return;
    validationBanner = null;
    editingTarget.also_say = alsoSay.split(",").map((p) => p.trim()).filter(Boolean);
    editingTarget.words = impliedWords(editingTarget);

    if (openError) {
      failValidation(openError);
      return;
    }
    if (editingTarget.delivery === "keys" && !(editingTarget.keys ?? "").trim()) {
      failValidation("Enter the shortcut to press.");
      return;
    }
    if (editingTarget.delivery === "system" && !editingTarget.system_action) {
      failValidation("Choose what this command controls.");
      return;
    }
    if (editingTarget.delivery === "answer" && !editingTarget.question) {
      failValidation("Choose what this command answers.");
      return;
    }
    if (editingTarget.delivery === "routine") {
      const silent = (editingTarget.steps ?? []).find((s) => {
        const command = existingTargets.find((t) => t.id === s.target);
        return !command || ((command.words ?? "required") === "required" && !s.text?.trim());
      });
      if (!editingTarget.steps?.length) {
        failValidation("Add at least one step.");
        return;
      }
      if (silent) {
        const label = existingTargets.find((t) => t.id === silent.target)?.label;
        failValidation(label ? `Fill in what to say to “${label}”.` : "A step's command was deleted. Choose another.");
        return;
      }
    }
    if (editingTarget.id.trim() === "") {
      failValidation("Target ID cannot be empty.");
      return;
    }

    if (editingTarget.delivery === "file" && editingTarget.file_timestamp && timestampError) {
      failValidation("Validation Error: " + timestampError);
      return;
    }

    if (editingTarget.delivery === "exec") {
      if (commandError) {
        failValidation("Validation Error: " + commandError);
        return;
      }
    }

    if (editingTarget.delivery === "mcp") {
      if (mcpArgsError) {
        failValidation("Validation Error: " + mcpArgsError);
        return;
      }
      try {
        editingTarget.mcp_args = JSON.parse(editMcpArgsString);
      } catch (e) {
        failValidation("Invalid JSON format in MCP Custom Tool Arguments.");
        return;
      }
    }

    if (editingTarget.delivery === "http") {
      if (httpTemplateError) {
        failValidation("Validation Error: " + httpTemplateError);
        return;
      }
      try {
        editingTarget.http_json_template = JSON.parse(editHttpTemplateString);
      } catch (e) {
        failValidation("Invalid JSON format in HTTP Custom Post Body.");
        return;
      }
    }

    if (editingTarget.delivery === "webhook") {
      if (webhookTemplateError) {
        failValidation("Validation Error: " + webhookTemplateError);
        return;
      }
      try {
        editingTarget.webhook_json_template = JSON.parse(editWebhookTemplateString);
      } catch (e) {
        failValidation("Invalid JSON format in Webhook Custom Post Body.");
        return;
      }
    }

    if (editingTarget.delivery === "chat") {
      const err = chatUrlError || chatModelError;
      if (err) {
        failValidation("Validation Error: " + err);
        return;
      }
      editingTarget.chat_max_history = Number(editingTarget.chat_max_history) || 0;
      editingTarget.chat_timeout_secs = Number(editingTarget.chat_timeout_secs) || 120;
    }

    onSave();
  }
</script>

{#if editingTarget}
  <VxModal
    title={isNew ? "Create Target" : "Edit Target"}
    eyebrow="// output commands · editor"
    titleId="target-editor-title"
    nested={isNested}
    onClose={onCancel}
  >
    {#if validationBanner}
      <div class="vx-banner bad" role="alert">
        <VxIcon name="alert" size={15} />
        <span>{validationBanner}</span>
      </div>
    {/if}
        {#if !isNested}
          {#if isNew}
            <label class="field">
              <span>Target ID</span>
              <input type="text" bind:value={editingTarget.id} placeholder="e.g. obsidian_vault" />
            </label>
          {:else}
            <div class="field readonly">
              <span>Target ID</span>
              <span class="field-value" data-testid="target-id">{editingTarget.id}</span>
            </div>
          {/if}
        {/if}

        <label class="field">
          <span>Command Name</span>
          <input
            type="text"
            class="longer-display-label"
            bind:value={editingTarget.label}
            placeholder="e.g. Obsidian Notes"
          />
        </label>
        <p class="hint">
          Names this target in the app, and is what you say to send dictation here through a
          Voice Command Router target: &ldquo;{wake}, <em>{editingTarget.label || "Obsidian Notes"}</em>,
          buy milk tomorrow&rdquo; (or &ldquo;Vox Control, <em>{editingTarget.label || "Obsidian Notes"}</em>...&rdquo;). The Target ID works as a spoken name too, so pick something
          easy to say and easy for speech recognition to catch.
        </p>

        {#if editingTarget.delivery !== "command"}
          <label class="field">
            <span>Also Say</span>
            <input
              type="text"
              class="longer-display-label"
              bind:value={alsoSay}
              placeholder="e.g. my notes, jot this down"
            />
          </label>
          <p class="hint">Other phrases for the same command, separated by commas. Optional.</p>
        {/if}

        <label class="field col">
          <span class="field-title">Delivery System</span>
          <CustomSelect
            bind:value={editingTarget.delivery}
            options={[
              { value: "command", label: `Voice Command Router (${wake} / Vox Control keyword)` },
              { value: "inject", label: "Inject Text Directly (Simulate keyboard)" },
              { value: "clipboard", label: "Save to Clipboard" },
              { value: "open", label: "Open a Website, Folder or File" },
              { value: "keys", label: "Press Keys" },
              { value: "system", label: "System Control (sound, media, lock, screenshot)" },
              { value: "answer", label: "Answer a Question (time, battery, disk space)" },
              { value: "routine", label: "Routine (run several commands)" },
              { value: "exec", label: "Execute Command" },
              { value: "file", label: "Write to File" },
              { value: "pipe", label: system.windows ? "Named Pipe" : "FIFO Named Pipe" },
              { value: "socket", label: system.windows ? "TCP Socket" : "TCP / Unix Socket" },
              // Linux only; a target brought over from Linux still shows what it is.
              ...(system.windows && editingTarget.delivery !== "dbus" ? [] : [{ value: "dbus", label: "DBus Signal" }]),
              { value: "http", label: "HTTP Custom Client" },
              { value: "webhook", label: "Send Webhook Event" },
              { value: "mcp", label: "Call MCP Server Tool" },
              { value: "speak", label: "Speak Text Aloud (TTS)" },
              { value: "chat", label: "Chat with LLM (Hermes, OpenAI-compatible, Vox AI)" },
            ]}
          />
        </label>

        {#if canRunOnName}
          <label class="field col">
            <span class="field-title">Words After the Name</span>
            <CustomSelect
              bind:value={editingTarget.words}
              options={[
                { value: "required", label: "Needed (“notes, buy milk”)" },
                { value: "optional", label: "Optional (“switch audio” or “switch audio, headphones”)" },
                { value: "none", label: "None, the name is the whole command (“lock my screen”)" },
              ]}
            />
          </label>
        {/if}

        <!-- Dynamic morphing options based on delivery type -->
        {#if editingTarget.delivery === "command"}
          <div class="morph-section mcp-container">
            <h5>Voice Command Router Settings</h5>
            <p class="hint">
              Types dictated text into your active application by default. If your dictation contains <code>{wake} &lt;target_name&gt; &lt;text&gt;</code> or <code>Vox Control &lt;target_name&gt; &lt;text&gt;</code> (for example, <em>"{wake}, Notes Hello world"</em> or <em>"Vox Control Notes Hello world"</em>), VoxCtrl dynamically reroutes the text to that target instead.
            </p>
          </div>
        {/if}
        {#if editingTarget.delivery === "open"}
          <div class="morph-section">
            <label class="field">
              <span>What to Open</span>
              <input
                type="text"
                class="longer-display-label"
                bind:value={editingTarget.open}
                placeholder={system.windows ? "e.g. C:\\Users\\me\\Downloads" : "e.g. ~/Downloads"}
              />
            </label>
            <p class="hint">
              A web address, folder or file. In a web address, <code>{"{text}"}</code> is what you say after the
              name: <code>{"https://duckduckgo.com/?q={text}"}</code>.
            </p>
            {#if openError && editingTarget.open}
              <span class="validation-error-msg">⚠️ {openError}</span>
            {/if}
          </div>
        {/if}
        {#if editingTarget.delivery === "keys"}
          <div class="morph-section">
            <label class="field">
              <span>Shortcut</span>
              <input
                type="text"
                class="longer-display-label"
                bind:value={editingTarget.keys}
                placeholder="e.g. ctrl+shift+t"
              />
            </label>
            <p class="hint">
              Pressed in whatever window is focused. Modifiers are <code>ctrl</code>, <code>shift</code>,
              <code>alt</code> and <code>super</code> (the Windows key). For shortcuts one after another, put a space
              between them: <code>ctrl+k ctrl+s</code>.
            </p>
          </div>
        {/if}
        {#if editingTarget.delivery === "system"}
          <div class="morph-section">
            <label class="field col">
              <span class="field-title">What It Controls</span>
              <CustomSelect bind:value={editingTarget.system_action} options={SYSTEM_ACTIONS} />
            </label>
          </div>
        {/if}
        {#if editingTarget.delivery === "answer"}
          <div class="morph-section">
            <label class="field col">
              <span class="field-title">What It Answers</span>
              <CustomSelect bind:value={editingTarget.question} options={QUESTIONS} />
            </label>
            {#if editingTarget.question !== "commands"}
              <label class="field col">
                <span class="field-title">How It Answers</span>
                <CustomSelect
                  bind:value={() => editingTarget?.answer_mode ?? "both", (v) => editingTarget && (editingTarget.answer_mode = v)}
                  options={[
                    { value: "both", label: "Out loud and on screen" },
                    { value: "speak", label: "Out loud" },
                    { value: "show", label: "On screen" },
                  ]}
                />
              </label>
              <p class="hint">Out loud needs Text-to-Speech turned on. Without it, the answer is shown.</p>
            {/if}
          </div>
        {/if}
        {#if editingTarget.delivery === "routine"}
          <div class="morph-section">
            <span class="field-title">Steps, in Order</span>
            <RoutineSteps
              bind:steps={() => editingTarget?.steps ?? [], (v) => editingTarget && (editingTarget.steps = v)}
              commands={existingTargets.filter((t) => t.id !== editingTarget?.id)}
            />
          </div>
        {/if}
        {#if editingTarget.delivery === "exec"}
          <div class="morph-section mcp-container">
            <h5>Shell Executor Settings</h5>
            <div class="field col">
              <div class="field-label-row">
                <span class="field-title">Terminal Command</span>
                <span class="field-tag">Shell command</span>
              </div>
              <input
                type="text"
                bind:value={editingTarget.command}
                placeholder={system.windows ? "e.g. explorer {text}" : "e.g. xdg-open {text}"}
                class="full-width-input {commandError ? 'border-red-500! ring-2! ring-red-500/20! focus:border-red-500! focus:ring-red-500/20!' : ''}"
              />
              <p class="hint">
                {#if noWords}
                  Runs exactly as written. Put quotes around a path or value that contains spaces.
                {:else}
                  Use <code>{"{text}"}</code> inside the command string as a placeholder to substitute transcribed speech. Put quotes around a path or value that contains spaces.
                {/if}
              </p>
              {#if shellWarning}
                <span class="validation-error-msg" data-testid="shell-warning">
                  ⚠️ This starts a shell, which can run spoken words as code. It's safer to run the program directly.
                </span>
              {/if}
              {#if commandError}
                <span class="validation-error-msg">
                  ⚠️ {commandError}
                </span>
              {/if}
            </div>
          </div>
        {/if}

        {#if editingTarget.delivery === "file"}
          <div class="morph-section">
            <h5>Local File Writer Settings</h5>
            <label class="field">
              <span>File Absolute Path</span>
              <input
                type="text"
                bind:value={editingTarget.file_path}
                placeholder={system.windows ? "e.g. C:\\Users\\me\\notes.md" : "e.g. /home/user/notes.md"}
              />
            </label>
            <label class="field">
              <span>Write Mode</span>
              <CustomSelect
                bind:value={editingTarget.file_mode}
                options={[
                  { value: "append", label: "Append (Add to end of file)" },
                  { value: "prepend", label: "Prepend (Add to beginning of file)" }
                ]}
              />
            </label>
            <label class="field">
              <span>Text Prefix</span>
              <input
                type="text"
                bind:value={editingTarget.file_prefix}
                placeholder="e.g. - "
              />
            </label>
            <label class="checkbox-field">
              <input type="checkbox" bind:checked={editingTarget.file_timestamp} />
              <span>Prepend date & time timestamp</span>
            </label>
            {#if editingTarget.file_timestamp}
              <label class="field">
                <span>Timestamp Format</span>
                <input
                  type="text"
                  bind:value={editingTarget.file_timestamp_format}
                  placeholder={DEFAULT_TIMESTAMP_FORMAT}
                  class={timestampError ? 'border-red-500! ring-2! ring-red-500/20! focus:border-red-500! focus:ring-red-500/20!' : ''}
                />
              </label>
              <p class="hint">
                A <code>strftime</code> pattern, written in UTC. Common pieces:
                <code>%Y</code> year (2026), <code>%m</code> month (09),
                <code>%d</code> day (04), <code>%H</code> hour (17),
                <code>%M</code> minute, <code>%S</code> second,
                <code>%b</code> month name (Sep), <code>%a</code> weekday (Fri),
                <code>%p</code> AM/PM, <code>%Z</code> zone (UTC),
                <code>%%</code> a literal percent. Anything else is written as typed.
                Default: <code>{DEFAULT_TIMESTAMP_FORMAT}</code>
              </p>
              {#if timestampError}
                <span class="validation-error-msg">⚠️ {timestampError}</span>
              {:else if timestampPreview}
                <p class="hint">Each line starts with: <code>[{timestampPreview}]</code></p>
              {/if}
            {/if}
          </div>
        {/if}

        {#if editingTarget.delivery === "socket"}
          <div class="morph-section">
            <h5>Network Socket settings</h5>
            <label class="field">
              <span>Socket Host (TCP)</span>
              <input type="text" bind:value={editingTarget.socket_host} placeholder="localhost" />
            </label>
            <label class="field">
              <span>Socket Port (TCP)</span>
              <input type="number" bind:value={editingTarget.socket_port} placeholder="9000" />
            </label>
            {#if !system.windows}
              <label class="field">
                <span>Unix Socket Path (Optional fallback)</span>
                <input type="text" bind:value={editingTarget.socket_unix} placeholder="/tmp/app.sock" />
              </label>
            {/if}
          </div>
        {/if}

        {#if editingTarget.delivery === "pipe"}
          <div class="morph-section">
            <h5>{system.windows ? "Named Pipe settings" : "FIFO Named Pipe settings"}</h5>
            <label class="field">
              <span>{system.windows ? "Pipe Path (Input)" : "FIFO Pipe Path (Input)"}</span>
              <input type="text" bind:value={editingTarget.pipe_path} placeholder={system.windows ? "e.g. \\\\.\\pipe\\agent-in" : "e.g. /tmp/agent.in"} />
            </label>
            <label class="field">
              <span>Response Pipe Path (Optional TTS Loopback)</span>
              <input type="text" bind:value={editingTarget.response_pipe} placeholder={system.windows ? "e.g. \\\\.\\pipe\\agent-out" : "e.g. /tmp/agent.out"} />
            </label>
          </div>
        {/if}

        {#if editingTarget.delivery === "dbus"}
          <div class="morph-section">
            <h5>Linux DBus emitter settings</h5>
            <label class="field">
              <span>Signal Method ID</span>
              <input type="text" bind:value={editingTarget.dbus_signal} placeholder="com.voxctrl.TextReady" />
            </label>
          </div>
        {/if}

        {#if editingTarget.delivery === "http" || editingTarget.delivery === "webhook"}
          <div class="morph-section mcp-container">
            <h5>API Endpoint Client settings</h5>
            <div class="field col">
              <div class="field-label-row">
                <span class="field-title">REST endpoint URL</span>
              </div>
              {#if editingTarget.delivery === 'http'}
                <input
                  type="text"
                  bind:value={editingTarget.http_url}
                  placeholder="https://api.example.com/transcribe"
                  class="full-width-input"
                />
              {:else}
                <input
                  type="text"
                  bind:value={editingTarget.webhook_url}
                  placeholder="https://api.example.com/transcribe"
                  class="full-width-input"
                />
              {/if}
            </div>

            {#if editingTarget.delivery === "http"}
              <div class="field col mt-2">
                <div class="field-label-row">
                  <span class="field-title">Method</span>
                </div>
              <CustomSelect
                bind:value={editingTarget.http_method}
                options={[
                  { value: "POST", label: "POST" },
                  { value: "GET", label: "GET" },
                  { value: "PUT", label: "PUT" }
                ]}
              />
              </div>

              <div class="field col mt-2">
                <div class="field-label-row">
                  <span class="field-title">Custom Post Body</span>
                  <span class="field-tag">JSON Template</span>
                </div>
                <textarea
                  rows="4"
                  bind:value={editHttpTemplateString}
                  class={httpTemplateError ? 'border-red-500! ring-2! ring-red-500/20! focus:border-red-500! focus:ring-red-500/20!' : ''}
                  placeholder={'{"text": "{text}"}'}
                  use:autoResize
                ></textarea>
                <p class="hint">Must be valid JSON. Use <code>{"{text}"}</code> to substitute transcribed speech.</p>
                {#if httpTemplateError}
                  <span class="validation-error-msg">
                    ⚠️ {httpTemplateError}
                  </span>
                {/if}
              </div>
            {:else}
              <div class="field col mt-2">
                <div class="field-label-row">
                  <span class="field-title">Webhook Secret Token (HMAC)</span>
                </div>
                <input type="password" bind:value={editingTarget.webhook_secret} placeholder="Secret salt" class="full-width-input" />
              </div>

              <div class="field col mt-2">
                <div class="field-label-row">
                  <span class="field-title">Custom Webhook Body</span>
                  <span class="field-tag">JSON Template</span>
                </div>
                <textarea
                  rows="4"
                  bind:value={editWebhookTemplateString}
                  class={webhookTemplateError ? 'border-red-500! ring-2! ring-red-500/20! focus:border-red-500! focus:ring-red-500/20!' : ''}
                  placeholder={'{"text": "{text}"}'}
                  use:autoResize
                ></textarea>
                <p class="hint">Must be valid JSON. Use <code>{"{text}"}</code> to substitute transcribed speech.</p>
                {#if webhookTemplateError}
                  <span class="validation-error-msg">
                    ⚠️ {webhookTemplateError}
                  </span>
                {/if}
              </div>
            {/if}
          </div>
        {/if}

        {#if editingTarget.delivery === "mcp"}
          <div class="morph-section mcp-container">
            <h5>MCP Server Client settings</h5>
            
            <div class="field col">
              <div class="field-label-row">
                <span class="field-title">Custom Socket/Pipe Path</span>
                <span class="field-tag">Optional override</span>
              </div>
              <input
                type="text"
                bind:value={editingTarget.mcp_path}
                placeholder={system.windows ? "e.g. \\\\.\\pipe\\my-server" : "e.g. /run/user/1000/voxctrl-mcp.sock"}
                class="full-width-input"
              />
              <p class="hint">Leave empty for VoxCtrl's own server (<code>{system.windows ? "\\\\.\\pipe\\voxctrl-mcp" : "$XDG_RUNTIME_DIR/voxctrl-mcp.sock"}</code>).</p>
            </div>

            <div class="field col">
              <div class="field-label-row">
                <span class="field-title">MCP Tool Name</span>
              </div>
              <input
                type="text"
                bind:value={editingTarget.mcp_tool}
                placeholder="speak_text"
                class="full-width-input"
              />
            </div>

            <div class="field col mt-2">
              <div class="field-label-row">
                <span class="field-title">Custom Tool Arguments</span>
                <span class="field-tag">JSON Template</span>
              </div>
              <textarea
                rows="4"
                bind:value={editMcpArgsString}
                class={mcpArgsError ? 'border-red-500! ring-2! ring-red-500/20! focus:border-red-500! focus:ring-red-500/20!' : ''}
                placeholder={'{"text": "{text}"}'}
                use:autoResize
              ></textarea>
              <p class="hint">Must be valid JSON. Use <code>{"{text}"}</code> to substitute transcribed speech.</p>
              {#if mcpArgsError}
                <span class="validation-error-msg">
                  ⚠️ {mcpArgsError}
                </span>
              {/if}
            </div>
          </div>
        {/if}

        {#if editingTarget.delivery === "chat"}
          <div class="morph-section mcp-container">
            <h5>Chat with LLM settings</h5>
            <div class="field col">
              <div class="field-label-row">
                <span class="field-title">Who answers</span>
              </div>
              <CustomSelect
                bind:value={editingTarget.chat_provider}
                options={[
                  { value: "openai", label: "Hermes or another OpenAI-compatible server" },
                  { value: "voxai", label: "Vox AI (your Vox AI Agent)" }
                ]}
              />
            </div>
            {#if chatVoxAi}
              <p class="hint" data-testid="chat-voxai-hint">
                Sends each dictation to your Vox AI Agent, in the same conversation as
                &ldquo;{wake}&rdquo;. Its name, voice and reply settings are under
                <strong>Settings &rarr; Vox AI Agent</strong>. Saying &ldquo;Write &hellip;&rdquo; types
                the rest at your cursor instead.
              </p>
              {#if !$voxAiUnlocked}
                <div class="vx-banner warn" role="status" data-testid="chat-voxai-locked">
                  <VxIcon name="lock" size={15} />
                  <span>Vox AI is part of Vox Services. Sign in under <strong>Account</strong> and switch on <strong>Use the VoxCtrl service</strong> to use it. For your own Hermes, pick &ldquo;Hermes or another OpenAI-compatible server&rdquo; above.</span>
                </div>
              {/if}
            {:else}
            <p class="hint">
              Sends each dictation to an OpenAI-compatible
              <code>/v1/chat/completions</code> endpoint — Hermes, Ollama, llama.cpp, a hosted
              API — carrying the running conversation so the model keeps its context between turns.
            </p>

            <div class="field col">
              <div class="field-label-row">
                <span class="field-title">Server Base URL</span>
              </div>
              <input
                type="text"
                bind:value={editingTarget.chat_url}
                placeholder="http://localhost:8080"
                class="full-width-input {chatUrlError ? 'border-red-500! ring-2! ring-red-500/20!' : ''}"
              />
              <p class="hint">The <code>/v1</code> suffix is optional — it is added automatically.</p>
              {#if chatUrlError}
                <span class="validation-error-msg">⚠️ {chatUrlError}</span>
              {/if}
            </div>

            <div class="field col">
              <div class="field-label-row">
                <span class="field-title">Model</span>
                <button class="btn-action small" onclick={testChatConnection} disabled={chatTesting}>
                  {chatTesting ? "Connecting…" : "Test & fetch models"}
                </button>
              </div>
              {#if chatModels.length > 0}
                <CustomSelect
                  bind:value={editingTarget.chat_model}
                  options={chatModels.map((m) => ({ value: m, label: m }))}
                />
              {:else}
                <input
                  type="text"
                  bind:value={editingTarget.chat_model}
                  placeholder="e.g. hermes-4-14b"
                  class="full-width-input {chatModelError ? 'border-red-500! ring-2! ring-red-500/20!' : ''}"
                />
              {/if}
              <p class="hint">
                Press <strong>Test &amp; fetch models</strong> to confirm the server is reachable and
                pick from the ids it reports.
              </p>
              {#if chatModelError}
                <span class="validation-error-msg">⚠️ {chatModelError}</span>
              {/if}
              {#if chatStatus}
                <span class="chat-status {chatStatusOk ? 'ok' : 'bad'}">{chatStatus}</span>
              {/if}
            </div>

            <div class="field col">
              <div class="field-label-row">
                <span class="field-title">API Key</span>
                <span class="field-tag">Optional</span>
              </div>
              <input
                type="password"
                bind:value={editingTarget.chat_api_key}
                placeholder="Usually not needed for a local server"
                class="full-width-input"
              />
            </div>

            <div class="field col">
              <div class="field-label-row">
                <span class="field-title">System Prompt</span>
              </div>
              <textarea
                rows="3"
                bind:value={editingTarget.chat_system_prompt}
                placeholder="You are a concise voice assistant. Answer in one or two spoken sentences."
                use:autoResize
              ></textarea>
              <p class="hint">Sent ahead of every turn and never trimmed from the history window.</p>
            </div>

            <div class="field col">
              <div class="field-label-row">
                <span class="field-title">Reply Handling</span>
              </div>
              <CustomSelect
                bind:value={editingTarget.chat_reply_mode}
                options={[
                  { value: "speak", label: "Speak the reply aloud (TTS)" },
                  { value: "inject", label: "Type the reply into the focused window" },
                  { value: "clipboard", label: "Copy the reply to the clipboard" },
                  { value: "none", label: "Discard the reply (fire and forget)" }
                ]}
              />
              <p class="hint">Speaking the reply requires TTS to be enabled in the TTS tab.</p>
            </div>

            <div class="field col">
              <div class="field-label-row">
                <span class="field-title">Conversation Memory</span>
                <span class="field-tag">Messages</span>
              </div>
              <input
                type="number"
                min="0"
                bind:value={editingTarget.chat_max_history}
                placeholder="20"
                class="full-width-input"
              />
              <p class="hint">Most recent messages sent with each turn. <code>0</code> sends the whole conversation.</p>
            </div>

            <div class="field col">
              <div class="field-label-row">
                <span class="field-title">Request Timeout</span>
                <span class="field-tag">Seconds</span>
              </div>
              <input
                type="number"
                min="1"
                bind:value={editingTarget.chat_timeout_secs}
                placeholder="120"
                class="full-width-input"
              />
            </div>

            <div class="field col">
              <div class="field-label-row">
                <span class="field-title">Spoken Reset Phrase</span>
                <span class="field-tag">Optional</span>
              </div>
              <input
                type="text"
                bind:value={editingTarget.chat_reset_phrase}
                placeholder="e.g. new conversation"
                class="full-width-input"
              />
              <p class="hint">
                Saying exactly this clears the conversation instead of sending it to the model.
                Casing and punctuation are ignored.
              </p>
            </div>

            {#if !isNew}
              <div class="field col">
                <div class="chat-actions">
                  <button class="btn-action small" onclick={resetChatConversation}>
                    Reset conversation
                  </button>
                </div>
                <p class="hint">
                  Discards this target's stored conversation so the next dictation starts a new
                  thread. History is in-memory only and is never written to disk.
                </p>
              </div>
            {/if}
            {/if}
          </div>
        {/if}

        {#if editingTarget.delivery === "inject" || editingTarget.delivery === "command"}
          <div class="processing-toggles">
            <h5>Output</h5>
            <label class="checkbox-field">
              <input type="checkbox" bind:checked={editingTarget.strip_newlines} />
              <span>Strip newlines and carriage returns (Single-line mode)</span>
            </label>
          </div>
        {/if}

        <div class="processing-toggles">
          <h5>Privacy</h5>
          <label class="checkbox-field">
            <input type="checkbox" bind:checked={editingTarget.skip_history} />
            <span>Don't keep in history</span>
          </label>
          <p class="hint">
            Dictation sent to this target is never added to History.
          </p>
        </div>
    {#snippet footer()}
      <button type="button" class="vx-btn vx-ghost" onclick={onCancel}>Cancel</button>
      <button type="button" class="vx-btn vx-primary" onclick={handleSave}>Done</button>
    {/snippet}
  </VxModal>
{/if}

<style>
  .morph-section {
    background: var(--vx-bg-0);
    border: 1px solid var(--vx-line);
    border-radius: 8px;
    padding: 14px;
    display: flex;
    flex-direction: column;
    gap: 10px;
  }

  .morph-section h5,
  .processing-toggles h5 {
    margin: 0 0 2px;
    font-family: var(--vx-mono);
    font-size: 11px;
    font-weight: 600;
    text-transform: uppercase;
    letter-spacing: 0.1em;
    color: var(--vx-cyan-2);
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

  .chat-actions {
    display: flex;
    gap: 8px;
    align-items: center;
  }

  .chat-status {
    display: block;
    margin-top: 4px;
    font-size: 11.5px;
    line-height: 1.45;
  }
  .chat-status.ok { color: var(--vx-good); }
  .chat-status.bad { color: var(--vx-bad); }

  .full-width-input {
    width: 100%;
    min-width: 0;
  }

  textarea {
    width: 100%;
    font-family: var(--vx-mono);
    font-size: 12.5px;
    resize: vertical;
  }

  .mcp-container {
    gap: 12px;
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
    letter-spacing: 0.06em;
  }

  .validation-error-msg {
    display: block;
    margin-top: 4px;
    font-size: 12px;
    font-weight: 500;
    color: var(--vx-bad);
    line-height: 1.45;
  }

  .longer-display-label {
    min-width: 240px;
  }
</style>
