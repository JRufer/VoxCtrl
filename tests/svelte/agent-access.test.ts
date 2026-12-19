import { describe, test, expect, vi } from "vitest";
import { get } from "svelte/store";

const invokeMock = vi.hoisted(() => vi.fn(async (): Promise<any> => null));
vi.mock("@tauri-apps/api/core", () => ({ invoke: invokeMock }));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn(async () => () => {}) }));

import { agentAllowed, agentUnlocked, voxAiAllowed, voxAiUnlocked, wakeName } from "../../src/stores/agentAccess";

describe("wakeName", () => {
  test("is the agent's name only while the agent is on and unlocked", () => {
    expect(wakeName({ enabled: true, name: "Carl" }, true)).toBe("Carl");
  });

  test("is Vox while locked, even with a name set", () => {
    expect(wakeName({ enabled: true, name: "Carl" }, false)).toBe("Vox");
  });

  test("is Vox with the agent off or unnamed", () => {
    expect(wakeName({ enabled: false, name: "Carl" }, true)).toBe("Vox");
    expect(wakeName({ enabled: true, name: "  " }, true)).toBe("Vox");
    expect(wakeName(undefined, true)).toBe("Vox");
  });
});

describe("agentAllowed / voxAiAllowed", () => {
  test("your own agent needs no account; Vox AI needs a subscriber with Vox Services on", () => {
    expect(agentAllowed({ signed_in: false, account: null })).toBe(true);
    expect(agentAllowed({ signed_in: true, account: { subscriber: true }, hosted_mode: false })).toBe(true);
    expect(agentAllowed({ signed_in: true, account: { subscriber: true }, hosted_mode: true })).toBe(true);
    expect(agentAllowed({ signed_in: true, account: { subscriber: false }, hosted_mode: true })).toBe(false);
    expect(voxAiAllowed({ signed_in: false, account: null })).toBe(false);
    expect(voxAiAllowed({ signed_in: true, account: { subscriber: true }, hosted_mode: false })).toBe(false);
    expect(voxAiAllowed({ signed_in: true, account: { subscriber: true }, hosted_mode: true })).toBe(true);
  });
});

describe("agentUnlocked", () => {
  test("signed out (your own agent): unlocked", async () => {
    invokeMock.mockResolvedValueOnce({ signed_in: false, account: null });
    const seen: boolean[] = [];
    const stop = agentUnlocked.subscribe((v) => seen.push(v));
    await vi.waitFor(() => expect(seen.at(-1)).toBe(true));
    expect(get(voxAiUnlocked)).toBe(false);
    stop();
  });
});
