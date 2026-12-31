/// <reference types="vite/client" />
import { newOutputTarget, type OutputTarget } from "./routing-types";

/**
 * The Output Command Library: ready-made output commands, one JSON file each in
 * `library/commands/<category>/<id>.json`, built into the app. The rules they
 * meet are tested in `crates/voxctrl-routing/src/library_check.rs`.
 */

/** Something the person fills in before adding a command: `{{key}}` in its target. */
export interface LibrarySetting {
  key: string;
  label: string;
  /** What it starts as; without one the person has to fill it in. */
  value?: string;
  example?: string;
  hint?: string;
  /** "number": digits only. "name": letters, digits, dashes and underscores. */
  kind?: "number" | "name";
  options?: { value: string; label: string }[];
}

export interface LibraryCommand {
  id: string;
  category: string;
  title: string;
  about: string;
  /** What to say, best first; the first becomes the command's name. */
  say: string[];
  /** Example words after the name. Missing when the command takes none. */
  sample?: string;
  tags?: string[];
  platforms?: Platform[];
  /** Per system, groups of programs; one of each group has to be installed. */
  needs?: Partial<Record<Platform, string[][]>>;
  settings?: LibrarySetting[];
  target: Partial<OutputTarget>;
}

export type Platform = "linux" | "windows";

export const CATEGORIES: { id: string; label: string }[] = [
  { id: "search", label: "Look things up" },
  { id: "open", label: "Open things" },
  { id: "write", label: "Notes and lists" },
  { id: "sound", label: "Sound and music" },
  { id: "screen", label: "Screen and windows" },
  { id: "keys", label: "Tabs and editing" },
  { id: "connect", label: "Phone, home and timers" },
];

const files = import.meta.glob<Omit<LibraryCommand, "id" | "category">>("../../../library/commands/*/*.json", {
  eager: true,
  import: "default",
});

export const LIBRARY: LibraryCommand[] = Object.entries(files)
  .map(([path, command]) => {
    const [category, file] = path.split("/").slice(-2);
    return { ...command, id: file.replace(/\.json$/, ""), category };
  })
  .sort(
    (a, b) =>
      CATEGORIES.findIndex((c) => c.id === a.category) - CATEGORIES.findIndex((c) => c.id === b.category) ||
      a.title.localeCompare(b.title),
  );

export function runsOn(command: LibraryCommand, platform: Platform): boolean {
  return command.platforms?.includes(platform) ?? true;
}

/** The commands holding every word of `query` in their name, phrases, description or tags; name matches first. */
export function searchLibrary(commands: LibraryCommand[], query: string): LibraryCommand[] {
  const words = query.toLowerCase().split(/\s+/).filter(Boolean);
  if (words.length === 0) return commands;
  const inName = (c: LibraryCommand) => words.every((w) => c.title.toLowerCase().includes(w));
  const found = commands.filter((c) => {
    const category = CATEGORIES.find((k) => k.id === c.category)?.label ?? "";
    const all = [c.title, c.about, category, ...c.say, ...(c.tags ?? [])].join(" ").toLowerCase();
    return words.every((w) => all.includes(w));
  });
  return [...found.filter(inName), ...found.filter((c) => !inName(c))];
}

/** The command's settings as they start out. */
export function startingValues(command: LibraryCommand): Record<string, string> {
  return Object.fromEntries((command.settings ?? []).map((s) => [s.key, s.value ?? ""]));
}

/** What is wrong with a setting's value, or null. */
export function settingError(setting: LibrarySetting, value: string): string | null {
  const v = value.trim();
  if (!v) return "Fill this in.";
  if (setting.kind === "number" && !/^[1-9]\d{0,3}$/.test(v)) return "Enter a whole number from 1 to 9999.";
  if (setting.kind === "name" && !/^[\w-]+$/.test(v)) return "Use letters, digits, dashes and underscores only.";
  if (/[{}]/.test(v)) return "Curly brackets can't be used here.";
  const start = (setting.value || setting.example || "").match(/^https?:\/\//);
  if (start && !/^https?:\/\/[^\s/]+/i.test(v)) return "Start with https:// or http://.";
  return null;
}

/** The parts of an existing command's name that a new one can't use too. */
export function takenPhrases(phrases: string[], existing: OutputTarget[]): string[] {
  const norm = (p: string) => p.trim().toLowerCase();
  const taken = new Set(existing.flatMap((t) => [t.id, t.label, ...(t.also_say ?? [])]).map(norm));
  return phrases.filter((p) => taken.has(norm(p)));
}

/** The output command to save: `command` with the person's phrases and settings, under an id not in use. */
export function buildTarget(
  command: LibraryCommand,
  say: string[],
  values: Record<string, string>,
  existing: OutputTarget[],
): OutputTarget {
  const fill = (v: unknown): unknown => {
    if (typeof v === "string") {
// "http://home:8123/" before "/api" would double the slash.
      return v.replace(/\{\{(\w+)\}\}(\/?)/g, (_, key, slash) => {
        const value = (values[key] ?? "").trim();
        return slash ? value.replace(/\/+$/, "") + slash : value;
      });
    }
    if (Array.isArray(v)) return v.map(fill);
    if (v && typeof v === "object") return Object.fromEntries(Object.entries(v).map(([k, x]) => [k, fill(x)]));
    return v;
  };
  let id = command.id;
  for (let n = 2; existing.some((t) => t.id === id); n++) id = `${command.id}-${n}`;
  return {
    ...newOutputTarget(),
    ...(fill(command.target) as Partial<OutputTarget>),
    id,
    label: say[0],
    also_say: say.slice(1),
  } as OutputTarget;
}

/** Whether `target` came from this library command. */
export function isAdded(command: LibraryCommand, existing: OutputTarget[]): boolean {
  return existing.some((t) => t.id === command.id || new RegExp(`^${command.id}-\\d+$`).test(t.id));
}
