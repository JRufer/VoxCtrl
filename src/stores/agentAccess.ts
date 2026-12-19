import { derived, readable } from "svelte/store";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

interface AccountAccess {
  signed_in: boolean;
  account: { subscriber: boolean } | null;
  hosted_mode?: boolean;
}

/** Signed in to a VoxCtrl account that is a subscriber, with Vox Services (hosted mode) on. */
export function voxAiAllowed(s: AccountAccess | null | undefined): boolean {
  return !!(s?.signed_in && s.account?.subscriber && s.hosted_mode);
}

/**
 * Whether the agent under Settings → Vox AI Agent may be used. Your own agent
 * (a Hermes you run, your own VoxCtrl server's agent) needs no account; only
 * Vox AI does, which is the agent while Vox Services (hosted mode) is on.
 * Mirrors src-tauri/src/account.rs `agent_unlocked`.
 */
export function agentAllowed(s: AccountAccess | null | undefined): boolean {
  return !s?.hosted_mode || voxAiAllowed(s);
}

/** `account_status` as a store that follows `account-changed`; null until known. */
const access = readable<AccountAccess | null>(null, (set) => {
  const load = () =>
    invoke<AccountAccess | null>("account_status", { refresh: false })
      .then((s) => set(s ?? { signed_in: false, account: null }))
      .catch(() => set({ signed_in: false, account: null }));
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
 * Whether the agent may be used now (see `agentAllowed`). The app only listens
 * for "Hey <agent name>" then (src-tauri/src/agent.rs `in_use`); otherwise the
 * wake phrase is "Hey Vox". False until the account is known.
 */
export const agentUnlocked = derived(access, (s) => s !== null && agentAllowed(s));

/** Whether Vox AI itself may be used (a "Chat with LLM" target set to Vox AI). */
export const voxAiUnlocked = derived(access, (s) => voxAiAllowed(s));

/**
 * The name said after "Hey" to wake VoxCtrl: the agent's name only while the
 * agent is on and unlocked, else "Vox". Text in the app uses this, so it
 * never shows an agent name that would not actually wake anything.
 */
export function wakeName(agent: { enabled?: boolean; name?: string } | undefined, unlocked: boolean): string {
  return (unlocked && agent?.enabled && agent.name?.trim()) || "Vox";
}
