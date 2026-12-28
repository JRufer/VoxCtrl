import { describe, test, expect, vi, beforeEach } from "vitest";
import { render, screen, fireEvent } from "@testing-library/svelte";
import { invoke } from "@tauri-apps/api/core";
import FeaturesTab from "../../src/lib/Settings/FeaturesTab.svelte";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn(async () => () => {}) }));

beforeEach(() => {
  vi.mocked(invoke).mockReset();
  vi.mocked(invoke).mockResolvedValue({});
});

function config(withoutInsert: boolean) {
  return {
    engine: {
      backend: "parakeet",
      remote_openai: {},
      s1_mini: { enabled: false, styling: "semi-formal", gpu: true, app_styles: [] },
    },
    features: { custom_vocabulary: [], snippets: { "my address": "12 Hill Rd" }, snippets_without_insert: withoutInsert },
  } as any;
}

describe("Snippets: said after insert", () => {
  test("the hint says how a snippet is said", () => {
    render(FeaturesTab, { cfg: config(false) });
    expect(screen.getByText(/such as “insert my address”/)).toBeTruthy();
    expect((screen.getByTestId("snippets-without-insert") as HTMLInputElement).checked).toBe(false);
  });

  test("expanding without insert can be turned off", async () => {
    const cfg = config(true);
    render(FeaturesTab, { cfg });
    expect(screen.getByText(/Say a snippet's name/)).toBeTruthy();
    await fireEvent.click(screen.getByTestId("snippets-without-insert"));
    expect(cfg.features.snippets_without_insert).toBe(false);
  });
});
