/**
 * The models the Remote Speech Engine's Model dropdown offers, grouped by the
 * engine (service) that understands them and ordered from the lightest detail
 * level to the most accurate.
 *
 * The `model` field is just a string the server matches against its own
 * catalogue, so a wrong guess fails only at the first dictation. The list
 * below spells out the ids each well-known OpenAI-compatible service
 * expects. Whatever the connected server lists at `/v1/models` comes first,
 * and "Other model…" still takes any id for a service not listed here.
 *
 * A VoxCtrl server runs the one model set up on the server and ignores this
 * field; its `/v1/models` id (`<backend>/<model>`) is shown so the choice reads
 * as what the server runs.
 */

export interface RemoteModel {
  /** The id sent as `model` in the transcription request. */
  id: string;
  /** The detail level, as shown in the dropdown. */
  label: string;
}

export interface RemoteModelGroup {
  /** The engine or service these ids belong to. */
  engine: string;
  models: RemoteModel[];
}

export const REMOTE_MODEL_CATALOG: RemoteModelGroup[] = [
  {
    engine: "OpenAI",
    models: [
      { id: "gpt-4o-mini-transcribe", label: "GPT-4o mini Transcribe: fast, low cost" },
      { id: "gpt-4o-transcribe", label: "GPT-4o Transcribe: high accuracy" },
      { id: "gpt-transcribe", label: "GPT Transcribe: newest, recommended" },
      { id: "whisper-1", label: "Whisper v2 (whisper-1): legacy" },
    ],
  },
  {
    engine: "Groq",
    models: [
      { id: "whisper-large-v3-turbo", label: "Whisper Large v3 Turbo: fast" },
      { id: "whisper-large-v3", label: "Whisper Large v3: most accurate" },
    ],
  },
  {
    engine: "Speaches / faster-whisper",
    models: [
      { id: "Systran/faster-whisper-tiny", label: "Whisper Tiny: fastest, rough" },
      { id: "Systran/faster-whisper-base", label: "Whisper Base: fast" },
      { id: "Systran/faster-whisper-small", label: "Whisper Small: balanced" },
      { id: "Systran/faster-whisper-medium", label: "Whisper Medium: accurate" },
      { id: "Systran/faster-distil-whisper-large-v3", label: "Distil-Whisper Large v3: accurate, quick (English)" },
      { id: "deepdml/faster-whisper-large-v3-turbo-ct2", label: "Whisper Large v3 Turbo: very accurate, quick" },
      { id: "Systran/faster-whisper-large-v3", label: "Whisper Large v3: most accurate" },
    ],
  },
  {
    engine: "vLLM / Hugging Face",
    models: [
      { id: "openai/whisper-large-v3-turbo", label: "Whisper Large v3 Turbo: fast" },
      { id: "openai/whisper-large-v3", label: "Whisper Large v3: most accurate" },
    ],
  },
];

/** The dropdown value that reveals the free-text field. Never sent to a server. */
export const CUSTOM_MODEL = "__custom__";

/** Names for the backends a VoxCtrl server reports in its `/v1/models` ids. */
const VOXCTRL_BACKENDS: Record<string, string> = {
  "whisper-cpp": "whisper.cpp",
  moonshine: "Moonshine",
  parakeet: "Parakeet TDT",
  cohere: "Cohere Transcribe",
};

/** How a model id the server listed is shown: friendlier for a VoxCtrl server's `<backend>/<model>`. */
export function discoveredLabel(id: string): string {
  const slash = id.indexOf("/");
  if (slash > 0) {
    const engine = VOXCTRL_BACKENDS[id.slice(0, slash)];
    if (engine) return `${engine} · ${id.slice(slash + 1)} (runs on the server)`;
  }
  const known = catalogModel(id);
  return known ? `${known.label} (${id})` : id;
}

function catalogModel(id: string): RemoteModel | undefined {
  for (const group of REMOTE_MODEL_CATALOG) {
    const hit = group.models.find((m) => m.id === id);
    if (hit) return hit;
  }
  return undefined;
}

/** Whether the dropdown has an entry for `id` (so the free-text field can stay hidden). */
export function isListedModel(id: string, discovered: string[]): boolean {
  return discovered.includes(id) || catalogModel(id) !== undefined;
}

export interface ModelOption {
  value: string;
  label: string;
  group: string;
}

/**
 * The dropdown's entries: the server's own models first, then each known
 * engine's detail levels, then "Other model…". An id the server listed is not
 * repeated under its engine.
 */
export function remoteModelOptions(discovered: string[]): ModelOption[] {
  const options: ModelOption[] = discovered.map((id) => ({
    value: id,
    label: discoveredLabel(id),
    group: "On this server",
  }));
  for (const group of REMOTE_MODEL_CATALOG) {
    for (const m of group.models) {
      if (discovered.includes(m.id)) continue;
      options.push({ value: m.id, label: m.label, group: group.engine });
    }
  }
  options.push({ value: CUSTOM_MODEL, label: "Other model… (type its id)", group: "Custom" });
  return options;
}
