// Stand-in for @tauri-apps/api/core in the capture harness. Commands the
// harness has an answer for (see main.svelte.ts) get it; every other command
// fails, which the stores already handle, as they would a backend error.
export const answers: Record<string, unknown> = {};

export async function invoke<T>(cmd: string, _args?: unknown): Promise<T> {
  if (cmd in answers) return answers[cmd] as T;
  throw new Error(`capture harness: no answer for "${cmd}"`);
}
