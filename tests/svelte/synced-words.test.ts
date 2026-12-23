import { describe, test, expect, vi, beforeEach } from "vitest";
import { render, screen, fireEvent, waitFor } from "@testing-library/svelte";
import { invoke } from "@tauri-apps/api/core";
import { get } from "svelte/store";
import FeaturesTab from "../../src/lib/Settings/FeaturesTab.svelte";
import { config } from "../../src/stores/config";

let handlers: Record<string, (event: { payload: unknown }) => void> = {};
vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn(async (name: string, handler: any) => {
    handlers[name] = handler;
    return () => {};
  }),
}));

const cfg = (on?: boolean) =>
  ({
    engine: { backend: "parakeet", remote_openai: {}, s1_mini: { enabled: false, styling: "casual", gpu: true, app_styles: [] } },
    features: { custom_vocabulary: ["Waylin"], sync_vocabulary: on, snippets: {} },
  }) as any;

let words = true;
let problem: string | null = null;

beforeEach(() => {
  words = true;
  problem = null;
  vi.mocked(invoke).mockReset();
  vi.mocked(invoke).mockImplementation(async (cmd: string) => {
    if (cmd === "daily_offers") return { words };
    if (cmd === "words_sync_problem") return problem;
    if (cmd === "accelerator_support") return { s1_mini_gpu: null };
    return true;
  });
});

describe("Custom Dictionary: Sync with my account", () => {
  test("is off until turned on, and turning it on is saved", async () => {
    render(FeaturesTab, { cfg: cfg() });
    const box = (await screen.findByTestId("sync-words")) as HTMLInputElement;
    expect(box.checked).toBe(false);
    await fireEvent.click(box);
    expect(get(config).features.sync_vocabulary).toBe(true);
  });

  test("is not shown when the agent keeps no word list", async () => {
    words = false;
    render(FeaturesTab, { cfg: cfg() });
    await waitFor(() => expect(invoke).toHaveBeenCalledWith("words_sync_problem"));
    expect(screen.queryByTestId("sync-words")).toBeNull();
  });

  test("can still be turned off without the agent", async () => {
    words = false;
    render(FeaturesTab, { cfg: cfg(true) });
    expect(((await screen.findByTestId("sync-words")) as HTMLInputElement).checked).toBe(true);
  });

  test("says why it is not synced, and when that is over", async () => {
    problem = "Vox could not be reached.";
    render(FeaturesTab, { cfg: cfg(true) });
    expect((await screen.findByRole("alert")).textContent).toContain("Vox could not be reached.");
    handlers["words-sync-changed"]({ payload: null });
    await waitFor(() => expect(screen.queryByRole("alert")).toBeNull());
  });
});
