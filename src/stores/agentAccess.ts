import { readable } from "svelte/store";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

/**
 * Whether the Vox AI Agent may be used: signed in to a VoxCtrl account that
 * is a subscriber, with Vox Services (hosted mode) on. The app only listens for "Hey <agent name>" then
 * (src-tauri/src/agent.rs `in_use`); otherwise the wake phrase is "Hey Vox".
 * Starts false and follows `account-changed`.
 */
export const agentUnlocked = readable(false, (set) => {
  const load = () =>
    invoke<{ signed_in: boolean; account: { subscriber: boolean } | null; hosted_mode?: boolean } | null>(
      "account_status",
      { refresh: false },
    )
      .then((s) => set(!!(s?.signed_in && s.account?.subscriber && s.hosted_mode)))
      .catch(() => set(false));
  load();
  let stop: (() => void) | undefined;
  let stopped = false;
  listen("account-changed", load)
    .then((u) => (stopped ? u() : (stop = u)))
    .catch(() => {});
  return () => {
    stopped = true;
    stop?.();
  };
});

/**
 * The name said after "Hey" to wake VoxCtrl: the agent's name only while the
 * agent is on and unlocked, else "Vox". Text in the app uses this, so it
 * never shows an agent name that would not actually wake anything.
 */
export function wakeName(agent: { enabled?: boolean; name?: string } | undefined, unlocked: boolean): string {
  return (unlocked && agent?.enabled && agent.name?.trim()) || "Vox";
}
