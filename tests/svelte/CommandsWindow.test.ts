import { describe, test, expect, vi } from "vitest";
import { render, screen, fireEvent } from "@testing-library/svelte";
import CommandsWindow from "../../src/lib/Commands/CommandsWindow.svelte";

const targets = [
  { id: "default", label: "Focused Window", delivery: "inject" },
  { id: "cmd", label: "Command", delivery: "command" },
  { id: "notes", label: "take a note", also_say: ["note to self"], delivery: "file", file_path: "~/Notes.md" },
  { id: "mute", label: "mute the sound", delivery: "system", system_action: "mute", words: "none" },
  { id: "away", label: "stepping away", delivery: "routine", words: "none", steps: [{ target: "mute" }] },
  { id: "hook", label: "tell the team", delivery: "http", http_url: "https://hooks.example.com/services/SECRET" },
];
vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(async (cmd: string) => (cmd === "get_targets" ? targets : null)),
}));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn(async () => () => {}), emit: vi.fn() }));

describe("What can I say?", () => {
  test("lists what can be said and what it does, but no secrets", async () => {
    const { container } = render(CommandsWindow);
    expect(await screen.findByText("“Hey Vox, take a note …”")).toBeTruthy();
    expect(screen.getByText("Also: note to self")).toBeTruthy();
    expect(screen.getByText("“Hey Vox, mute the sound”")).toBeTruthy();
    expect(screen.getByText("Runs mute the sound")).toBeTruthy();
    expect(screen.getByText("Sends your words to hooks.example.com")).toBeTruthy();
    expect(screen.getByText("“Scratch that”")).toBeTruthy();
    expect(container.textContent).not.toMatch(/SECRET|Focused Window/);
  });

  test("search looks at every phrase", async () => {
    render(CommandsWindow);
    await screen.findByText(/take a note/);
    await fireEvent.input(screen.getByLabelText("Search your commands"), { target: { value: "to self" } });
    expect(screen.getByText(/take a note/)).toBeTruthy();
    expect(screen.queryByText(/mute the sound/)).toBeNull();
  });
});
