/** To-dos, past conversations and skill schedules, as the backend gives them
 * (`crates/voxctrl-agent/src/{daily,schedule}.rs`). */

export interface Offers {
  recording_notes: boolean;
  task_create: boolean;
  task_repeat: boolean;
  conversation_messages: boolean;
  skill_schedules: boolean;
  words?: boolean;
}

export type Repeat = "daily" | "weekdays" | "weekly" | "monthly";

export const REPEATS: { value: Repeat; label: string }[] = [
  { value: "daily", label: "Every day" },
  { value: "weekdays", label: "Weekdays" },
  { value: "weekly", label: "Every week" },
  { value: "monthly", label: "Every month" },
];

export interface Todo {
  id: string;
  title: string;
  notes: string | null;
  /** When; for a repeating one, the next time. */
  due_at: string | null;
  repeat: Repeat | null;
}

export interface PastConversation {
  session_id: string;
  preview: string | null;
  last_used_at: string;
}

export interface PastMessage {
  seq: number;
  role: string;
  content: string;
}

export interface PastMessages {
  messages: PastMessage[];
  before: number | null;
}

const sameDay = (a: Date, b: Date) => a.toDateString() === b.toDateString();
const timeOf = (d: Date) => d.toLocaleTimeString([], { hour: "numeric", minute: "2-digit" });

/** The to-dos under the headings they are shown with, leaving out empty ones. */
export function grouped(todos: Todo[], now = new Date()): { label: string; todos: Todo[] }[] {
  const groups = ["Overdue", "Today", "Later", "No date"].map((label) => ({ label, todos: [] as Todo[] }));
  for (const todo of todos) {
    const due = todo.due_at ? new Date(todo.due_at) : null;
    const at = !due ? 3 : due < now ? 0 : sameDay(due, now) ? 1 : 2;
    groups[at].todos.push(todo);
  }
  return groups.filter((g) => g.todos.length > 0);
}

/** "Today, 5:00 PM", "Tue, Dec 29, 9:00 AM". */
export function when(iso: string, now = new Date()): string {
  const d = new Date(iso);
  if (sameDay(d, now)) return `Today, ${timeOf(d)}`;
  const year = d.getFullYear() === now.getFullYear() ? undefined : ("numeric" as const);
  return `${d.toLocaleDateString([], { weekday: "short", month: "short", day: "numeric", year })}, ${timeOf(d)}`;
}

/** What a `datetime-local` box takes, in this computer's time. */
export function toLocalInput(iso: string | null): string {
  if (!iso) return "";
  const d = new Date(iso);
  return new Date(d.getTime() - d.getTimezoneOffset() * 60_000).toISOString().slice(0, 16);
}

/** What a scheduled run's first message starts with (`Agent::run_scheduled`). */
const SCHEDULED = /^Scheduled: (.+)$/;

export function conversationTitle(c: PastConversation): string {
  const preview = c.preview?.trim() || "Conversation";
  const skill = SCHEDULED.exec(preview)?.[1];
  if (!skill) return preview;
  const words = skill.replace(/[-_]/g, " ");
  return `${words[0].toUpperCase()}${words.slice(1)} (scheduled)`;
}

/** Days of the week (0 is Sunday) and a time, "08:00". */
export interface Schedule {
  days: number[];
  time: string;
}

export const DAY_NAMES = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
const WEEKDAYS = [1, 2, 3, 4, 5];
export const DEFAULT_SCHEDULE: Schedule = { days: WEEKDAYS, time: "08:00" };

/** The cron line for it. */
export function toCron({ days, time }: Schedule): string {
  const [hour, minute] = time.split(":").map(Number);
  const sorted = [...days].sort();
  const dow = sorted.length === 7 ? "*" : sorted.join() === WEEKDAYS.join() ? "1-5" : sorted.join();
  return `${minute} ${hour} * * ${dow}`;
}

/** A cron line as days and a time; null when it says something those cannot. */
export function fromCron(cron: string): Schedule | null {
  const m = /^(\d{1,2}) (\d{1,2}) \* \* ([\d,*-]+)$/.exec(cron.trim().replace(/\s+/g, " "));
  if (!m) return null;
  const days = new Set<number>();
  for (const part of m[3] === "*" ? ["0-6"] : m[3].split(",")) {
    const [from, to = from] = part.split("-").map(Number);
    if (!(from <= to && to <= 7)) return null;
    for (let d = from; d <= to; d++) days.add(d % 7);
  }
  return { days: [...days].sort(), time: `${m[2].padStart(2, "0")}:${m[1].padStart(2, "0")}` };
}

/** "Weekdays at 8:00 AM". */
export function scheduleText(cron: string): string {
  const s = fromCron(cron);
  if (!s) return `At set times (${cron})`;
  const [hour, minute] = s.time.split(":").map(Number);
  const time = timeOf(new Date(2000, 0, 1, hour, minute));
  if (s.days.length === 7) return `Every day at ${time}`;
  if (s.days.join() === WEEKDAYS.join()) return `Weekdays at ${time}`;
  return `${s.days.map((d) => DAY_NAMES[d].slice(0, 3)).join(", ")} at ${time}`;
}
