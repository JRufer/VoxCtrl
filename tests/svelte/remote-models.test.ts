import { describe, test, expect } from "vitest";
import { render, screen, fireEvent } from "@testing-library/svelte";
import {
  CUSTOM_MODEL,
  REMOTE_MODEL_CATALOG,
  discoveredLabel,
  isListedModel,
  remoteModelOptions,
} from "../../src/lib/Settings/remote-models";
import RemoteModelPicker from "../../src/lib/Settings/RemoteModelPicker.svelte";

describe("remote model catalogue", () => {
  test("every id is unique and every engine has detail levels", () => {
    const ids = REMOTE_MODEL_CATALOG.flatMap((g) => g.models.map((m) => m.id));
    expect(new Set(ids).size).toBe(ids.length);
    for (const g of REMOTE_MODEL_CATALOG) expect(g.models.length).toBeGreaterThan(0);
  });

  test("the server's models come first, are not repeated, and Other is last", () => {
    const opts = remoteModelOptions(["whisper-large-v3-turbo", "my-model"]);
    expect(opts[0]).toMatchObject({ value: "whisper-large-v3-turbo", group: "On this server" });
    expect(opts[1]).toMatchObject({ value: "my-model", group: "On this server" });
    expect(opts.filter((o) => o.value === "whisper-large-v3-turbo")).toHaveLength(1);
    expect(opts.at(-1)?.value).toBe(CUSTOM_MODEL);
  });

  test("a VoxCtrl server's model reads as what the server runs", () => {
    expect(discoveredLabel("parakeet/tdt-0.6b-v3")).toBe("Parakeet TDT · tdt-0.6b-v3 (runs on the server)");
    expect(discoveredLabel("whisper-1")).toContain("(whisper-1)");
    expect(discoveredLabel("Somebody/odd-model")).toBe("Somebody/odd-model");
  });

  test("listed ids are known; others need the text field", () => {
    expect(isListedModel("Systran/faster-whisper-small", [])).toBe(true);
    expect(isListedModel("my-model", ["my-model"])).toBe(true);
    expect(isListedModel("my-model", [])).toBe(false);
  });
});

describe("RemoteModelPicker", () => {
  test("shows the detail level, not the raw id, and hides the text field", () => {
    render(RemoteModelPicker, { props: { value: "Systran/faster-whisper-small" } });
    expect(screen.getByRole("button", { name: /Whisper Small: balanced/ })).toBeTruthy();
    expect(screen.queryByTestId("remote-model-custom")).toBeNull();
  });

  test("lists engines as headings when opened", async () => {
    render(RemoteModelPicker, { props: { value: "whisper-1" } });
    await fireEvent.click(screen.getByRole("button", { name: /whisper-1/ }));
    for (const g of REMOTE_MODEL_CATALOG) expect(screen.getByText(g.engine)).toBeTruthy();
  });

  test("an id the list doesn't know opens in the text field", () => {
    render(RemoteModelPicker, { props: { value: "some/custom-model" } });
    const input = screen.getByTestId("remote-model-custom") as HTMLInputElement;
    expect(input.value).toBe("some/custom-model");
  });

  test("picking a level sets the model and reports the change", async () => {
    let changed = 0;
    const r = render(RemoteModelPicker, {
      props: { value: "whisper-1", onchange: () => changed++ },
    });
    await fireEvent.click(screen.getByRole("button", { name: /whisper-1/ }));
    // Groq's entry; vLLM lists the same level under its own heading.
    await fireEvent.click(screen.getAllByRole("button", { name: /Whisper Large v3 Turbo: fast/ })[0]);
    expect(changed).toBe(1);
    expect(screen.getByRole("button", { name: /Whisper Large v3 Turbo: fast/ })).toBeTruthy();
    r.unmount();
  });

  test("Other model… reveals the text field", async () => {
    render(RemoteModelPicker, { props: { value: "whisper-1" } });
    await fireEvent.click(screen.getByRole("button", { name: /whisper-1/ }));
    await fireEvent.click(screen.getByRole("button", { name: /Other model/ }));
    expect(screen.getByTestId("remote-model-custom")).toBeTruthy();
  });
});
