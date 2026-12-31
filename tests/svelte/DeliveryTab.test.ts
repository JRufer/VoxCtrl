import { describe, test, expect, vi, beforeEach } from "vitest";
import { get } from "svelte/store";
import { render, screen, fireEvent } from "@testing-library/svelte";
import CommandsTab from "../../src/lib/Settings/CommandsTab.svelte";
import DeliveryTab from "../../src/lib/Settings/DeliveryTab.svelte";
import { config, configDirty } from "../../src/stores/config";

const invoke = vi.hoisted(() =>
  // Loading the config fails outside the app, which leaves the defaults in place.
  vi.fn(async (_cmd: string, _args?: unknown): Promise<unknown> => {
    throw new Error("not in the app");
  }),
);

vi.mock("@tauri-apps/api/core", () => ({
  invoke: (cmd: string, args?: unknown) => invoke(cmd, args),
}));

const PASTE = "Paste text instead of typing it";
const EARLY = "Recognise commands while you're still speaking";

describe("Text Delivery tab", () => {
  beforeEach(() => {
    invoke.mockReset();
    invoke.mockResolvedValue(null);
    configDirty.set(false);
  });

  test("holds the paste and listening settings, and Output Commands doesn't", async () => {
    const delivery = render(DeliveryTab);
    expect(screen.getByText(PASTE)).toBeTruthy();
    expect(screen.getByText(EARLY)).toBeTruthy();
    expect(screen.getByText(/Keep listening after/)).toBeTruthy();
    delivery.unmount();

    render(CommandsTab);
    expect(await screen.findByText("Output Commands")).toBeTruthy();
    expect(screen.queryByText(PASTE)).toBeNull();
    expect(screen.queryByText(EARLY)).toBeNull();
  });

  test("changing a setting updates the config", async () => {
    render(DeliveryTab);
    const before = get(config).features.early_command_detection;
    await fireEvent.click(screen.getByLabelText(new RegExp(EARLY)));
    expect(get(config).features.early_command_detection).toBe(!before);
    expect(get(configDirty)).toBe(true);
  });

  test("greys out pasting, with the reason, where it can't work", async () => {
    invoke.mockImplementation(async (cmd: string) =>
      cmd === "paste_support" ? { supported: false, reason: "Pasting isn't available here" } : null,
    );
    render(DeliveryTab);
    expect(await screen.findByText("Pasting isn't available here")).toBeTruthy();
    expect((screen.getByLabelText(new RegExp(PASTE)) as HTMLInputElement).disabled).toBe(true);
  });
});
