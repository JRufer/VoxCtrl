import { describe, test, expect, vi } from "vitest";
import { get } from "svelte/store";

const invokeMock = vi.hoisted(() => vi.fn(async (): Promise<any> => null));
vi.mock("@tauri-apps/api/core", () => ({ invoke: invokeMock }));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn(async () => () => {}) }));

import { agentUnlocked, wakeName } from "../../src/stores/agentAccess";

describe("wakeName", () => {
  test("is the agent's name only while the agent is on and unlocked", () => {
    expect(wakeName({ enabled: true, name: "Carl" }, true)).toBe("Carl");
  });

  test("is Vox when signed out or not a subscriber, even with a name set", () => {
    expect(wakeName({ enabled: true, name: "Carl" }, false)).toBe("Vox");
  });

  test("is Vox with the agent off or unnamed", () => {
    expect(wakeName({ enabled: false, name: "Carl" }, true)).toBe("Vox");
    expect(wakeName({ enabled: true, name: "  " }, true)).toBe("Vox");
    expect(wakeName(undefined, true)).toBe("Vox");
  });
});

describe("agentUnlocked", () => {
  test("follows the account: a signed-in subscriber with Vox Services on unlocks it", async () => {
    invokeMock.mockResolvedValueOnce({ signed_in: true, account: { subscriber: true }, hosted_mode: true });
    const seen: boolean[] = [];
    const stop = agentUnlocked.subscribe((v) => seen.push(v));
    await vi.waitFor(() => expect(seen.at(-1)).toBe(true));
    stop();
  });

  test("stays locked for a subscriber with Vox Services off", async () => {
    invokeMock.mockResolvedValueOnce({ signed_in: true, account: { subscriber: true }, hosted_mode: false });
    const stop = agentUnlocked.subscribe(() => {});
    await new Promise((r) => setTimeout(r, 0));
    expect(get(agentUnlocked)).toBe(false);
    stop();
  });

  test("stays locked when signed out", async () => {
    invokeMock.mockResolvedValueOnce({ signed_in: false, account: null });
    const stop = agentUnlocked.subscribe(() => {});
    await new Promise((r) => setTimeout(r, 0));
    expect(get(agentUnlocked)).toBe(false);
    stop();
  });
});
