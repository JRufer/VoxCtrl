/** What the Notes window gets from the backend (`src-tauri/src/notes.rs`). */

export interface NoteLine {
  id: string;
  started_at: number;
  seconds: number;
  title: string;
  problem: string | null;
  /** What is still being done to it. */
  work: "transcribing" | "writing" | null;
}

export interface NotesView {
  /** The agent writes notes, so recording is possible. */
  offered: boolean;
  /** Suggested to-dos can be added to the user's list. */
  can_add: boolean;
  notes: NoteLine[];
}

export interface Note {
  started_at: number;
  seconds: number;
  transcript: string;
  complete: boolean;
  missed: number;
  notes: { title: string; summary: string; decisions: string[]; todos: string[] } | null;
  added: number[];
  problem: string | null;
}

/** "4:05", "1:02:09". */
export function clock(seconds: number): string {
  const two = (n: number) => String(n).padStart(2, "0");
  const h = Math.floor(seconds / 3600);
  const m = Math.floor((seconds % 3600) / 60);
  return h > 0 ? `${h}:${two(m)}:${two(seconds % 60)}` : `${m}:${two(seconds % 60)}`;
}

/** What a note is called until the agent has given it a title. */
export function fallbackTitle(startedAt: number): string {
  const when = new Date(startedAt).toLocaleString([], {
    month: "short",
    day: "numeric",
    hour: "numeric",
    minute: "2-digit",
  });
  return `Recording, ${when}`;
}

/** A name for the saved file that every system takes. */
export function fileName(title: string): string {
  const safe = title.replace(/[^\p{L}\p{N} ._-]+/gu, " ").replace(/\s+/g, " ").trim().slice(0, 80);
  return `${safe || "Recording"}.md`;
}
