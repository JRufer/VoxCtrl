import { describe, test, expect, vi, afterEach } from "vitest";
import { render, fireEvent, within, waitFor } from "@testing-library/svelte";
import { tick } from "svelte";
import TargetEditorModal from "../../src/lib/Settings/TargetEditorModal.svelte";

const invokeMock = vi.hoisted(() => vi.fn(async () => true as any));

vi.mock("@tauri-apps/api/core", () => ({
  invoke: invokeMock,
}));

function newTarget() {
  return {
    id: "new_target",
    label: "New Target",
    delivery: "inject",
    file_prefix: "",
    file_timestamp: false,
    http_method: "POST",
    chat_max_history: 20,
    chat_timeout_secs: 120,
    chat_reply_mode: "speak",
    strip_newlines: false,
    skip_history: false,
    file_timestamp_format: "%Y-%m-%dT%H:%M:%SZ",
    processing: {},
  } as any;
}

function renderModal(overrides: Record<string, unknown> = {}) {
  return render(TargetEditorModal, {
    editingTarget: { ...newTarget(), ...overrides },
    isNew: true,
    existingTargets: [],
    onSave: () => {},
    onCancel: () => {},
  });
}

/** Open the Delivery System select and return its option labels, in order. */
async function deliveryOptions(container: HTMLElement) {
  const triggers = container.querySelectorAll(".custom-select-trigger");
  const trigger = triggers[0] as HTMLElement;
  await fireEvent.click(trigger);
  const menu = container.querySelector(".custom-dropdown-menu") as HTMLElement;
  return {
    menu,
    labels: within(menu)
      .getAllByRole("button")
      .map(b => b.textContent?.trim() ?? ""),
  };
}

afterEach(() => {
  vi.restoreAllMocks();
});

describe("TargetEditorModal delivery selector", () => {
  test("lists Voice Command Router first", async () => {
    const { container } = renderModal();
    const { labels } = await deliveryOptions(container);

    expect(labels[0]).toContain("Voice Command Router");
  });

  test("offers every delivery type", async () => {
    const { container } = renderModal();
    const { labels } = await deliveryOptions(container);

    for (const expected of [
      "Voice Command Router",
      "Inject Text Directly",
      "Save to Clipboard",
      "Execute Command",
      "Write to File",
      "FIFO Named Pipe",
      "TCP / Unix Socket",
      "DBus Signal",
      "HTTP Custom Client",
      "Send Webhook Event",
      "Call MCP Server Tool",
      "Speak Text Aloud",
      "Chat with LLM (Hermes, OpenAI-compatible, Vox AI)",
    ]) {
      expect(labels.some(l => l.includes(expected))).toBe(true);
    }
  });

  /**
   * The modal body scrolls, so a menu positioned inside it was clipped — the
   * lower half of this list used to be unreachable.
   */
  test("opens the list outside the scrolling modal body", async () => {
    const { container } = renderModal();
    const { menu } = await deliveryOptions(container);

    expect(menu.style.position).toBe("fixed");
  });
});

describe("TargetEditorModal Chat with LLM", () => {
  test("asks for a server and model when a server answers", () => {
    const { container } = renderModal({ delivery: "chat", chat_provider: "openai" });

    expect(container.textContent).toContain("Server Base URL");
    expect(container.textContent).toContain("Model");
    expect(container.querySelector('[data-testid="chat-voxai-hint"]')).toBeNull();
  });

  test("hides the server fields when Vox AI answers", () => {
    const { container } = renderModal({ delivery: "chat", chat_provider: "voxai" });

    expect(container.textContent).not.toContain("Server Base URL");
    expect(container.textContent).not.toContain("API Key");
    expect(container.querySelector('[data-testid="chat-voxai-hint"]')?.textContent).toContain("Vox AI Agent");
  });

  test("a chat target saved before providers existed talks to a server", async () => {
    const target = { ...newTarget(), delivery: "chat" };
    render(TargetEditorModal, {
      editingTarget: target,
      isNew: true,
      existingTargets: [],
      onSave: () => {},
      onCancel: () => {},
    });
    await tick();
    expect(target.chat_provider).toBe("openai");
  });
});

describe("TargetEditorModal command name", () => {
  test("labels the target's name as the Command Name and explains what it is for", () => {
    const { container } = renderModal();

    expect(container.textContent).toContain("Command Name");
    expect(container.textContent).not.toContain("Display Label");
    // The note tells the user this is the spoken name.
    expect(container.textContent).toMatch(/Vox Control,/);
  });
});

describe("TargetEditorModal file timestamp format", () => {
  const fileTarget = { delivery: "file", file_path: "/tmp/notes.md", file_timestamp: true };

  test("shows a format field and the specifier note only while timestamps are on", async () => {
    invokeMock.mockResolvedValue("2026-09-04T17:05:09Z");

    const withStamp = renderModal(fileTarget);
    await tick();
    expect(withStamp.container.textContent).toContain("Timestamp Format");
    expect(withStamp.container.textContent).toContain("%Y");
    withStamp.unmount();

    const withoutStamp = renderModal({ ...fileTarget, file_timestamp: false });
    await tick();
    expect(withoutStamp.container.textContent).not.toContain("Timestamp Format");
  });

  test("previews the rendered timestamp returned by the backend", async () => {
    invokeMock.mockResolvedValue("2026-09-04T17:05:09Z");

    const { container } = renderModal(fileTarget);

    expect(invokeMock).toHaveBeenCalledWith("preview_timestamp_format", {
      format: "%Y-%m-%dT%H:%M:%SZ",
    });
    await waitFor(() => expect(container.textContent).toContain("2026-09-04T17:05:09Z"));
  });

  test("flags a format the backend rejects", async () => {
    invokeMock.mockRejectedValue("Not a valid timestamp format — check the % specifiers.");

    const { container } = renderModal({ ...fileTarget, file_timestamp_format: "%Q" });

    await waitFor(() =>
      expect(container.textContent).toContain("Not a valid timestamp format")
    );
    const input = container.querySelector("input.border-red-500\\!");
    expect(input, "the invalid format field should be marked").not.toBeNull();
  });
});

describe("TargetEditorModal Target ID", () => {
  test("is a text field for a new target", () => {
    const { getByPlaceholderText, queryByTestId } = renderModal();
    expect(getByPlaceholderText("e.g. obsidian_vault")).toBeTruthy();
    expect(queryByTestId("target-id")).toBeNull();
  });

  test("is plain text, not a field, for an existing target", () => {
    const { getByTestId, queryByPlaceholderText } = render(TargetEditorModal, {
      editingTarget: { ...newTarget(), id: "obsidian" },
      isNew: false,
      existingTargets: [],
      onSave: () => {},
      onCancel: () => {},
    });
    expect(getByTestId("target-id").textContent).toBe("obsidian");
    expect(queryByPlaceholderText("e.g. obsidian_vault")).toBeNull();
  });
});

describe("TargetEditorModal words after the name", () => {
  function openExec(overrides: Record<string, unknown>) {
    const target = { ...newTarget(), delivery: "exec", ...overrides } as any;
    const onSave = vi.fn();
    const view = render(TargetEditorModal, {
      editingTarget: target,
      isNew: true,
      existingTargets: [],
      onSave,
      onCancel: () => {},
    });
    return { ...view, target, onSave };
  }

  test("a command without words saves without {text}", async () => {
    const { getByText, onSave } = openExec({ command: "loginctl lock-session", words: "none" });
    await fireEvent.click(getByText("Done"));
    expect(onSave).toHaveBeenCalled();
  });

  test("a command that takes words still needs {text}", async () => {
    const { getByText, container, onSave } = openExec({ command: "loginctl lock-session" });
    await fireEvent.click(getByText("Done"));
    expect(onSave).not.toHaveBeenCalled();
    expect(container.textContent).toContain("must contain '{text}'");
  });

  test("other phrases are read and saved as a list", async () => {
    const { getByText, getByLabelText, target } = openExec({ command: "x {text}", also_say: ["good night"] });
    await tick();
    const field = getByLabelText("Also Say") as HTMLInputElement;
    expect(field.value).toBe("good night");
    await fireEvent.input(field, { target: { value: "good night, goodnight, " } });
    await fireEvent.click(getByText("Done"));
    expect(target.also_say).toEqual(["good night", "goodnight"]);
  });

  test("warns when a shell gets the words", () => {
    expect(openExec({ command: "/bin/bash -c {text}" }).queryByTestId("shell-warning")).not.toBeNull();
    document.body.innerHTML = "";
    expect(openExec({ command: "xdg-open {text}" }).queryByTestId("shell-warning")).toBeNull();
  });

  test("a delivery that only carries text offers no choice and needs words", async () => {
    const { getByText, container, target } = openExec({ delivery: "clipboard", words: "none" });
    expect(container.textContent).not.toContain("Words After the Name");
    await fireEvent.click(getByText("Done"));
    expect(target.words).toBe("required");
  });
});

describe("TargetEditorModal Open, Press Keys and System Control", () => {
  async function save(overrides: Record<string, unknown>) {
    const target = { ...newTarget(), ...overrides } as any;
    const onSave = vi.fn();
    const view = render(TargetEditorModal, {
      editingTarget: target, isNew: true, existingTargets: [], onSave, onCancel: () => {},
    });
    await fireEvent.click(view.getByText("Done"));
    view.unmount();
    return { target, saved: onSave.mock.calls.length > 0 };
  }

  test("whether words are needed follows from the command", async () => {
    for (const [overrides, words] of [
      [{ delivery: "open", open: "~/Downloads" }, "none"],
      [{ delivery: "open", open: "https://x.test/?q={text}" }, "required"],
      [{ delivery: "keys", keys: "ctrl+t" }, "none"],
      [{ delivery: "system", system_action: "mute" }, "none"],
      [{ delivery: "system", system_action: "set_volume" }, "required"],
    ] as const) {
      const { target, saved } = await save(overrides);
      expect(saved).toBe(true);
      expect(target.words).toBe(words);
    }
  });

  test("an unfinished command is not saved", async () => {
    for (const overrides of [
      { delivery: "open" },
      { delivery: "open", open: "~/{text}" },
      { delivery: "open", open: "https://{text}/" },
      { delivery: "keys" },
      { delivery: "system" },
    ]) {
      expect((await save(overrides)).saved).toBe(false);
    }
  });
});
