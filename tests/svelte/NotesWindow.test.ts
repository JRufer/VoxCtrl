import { get } from "svelte/store";
import { describe, test, expect, vi, beforeEach } from "vitest";
import { render, screen, fireEvent } from "@testing-library/svelte";

const { invoke, handlers, save } = vi.hoisted(() => ({
  invoke: vi.fn(async (..._args: any[]): Promise<any> => null),
  save: vi.fn(),
  handlers: new Map<string, Set<(e: { payload: unknown }) => void>>(),
}));
vi.mock("@tauri-apps/api/core", () => ({ invoke }));
vi.mock("@tauri-apps/plugin-dialog", () => ({ save }));
vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn(async (name: string, h: (e: { payload: unknown }) => void) => {
    if (!handlers.has(name)) handlers.set(name, new Set());
    handlers.get(name)!.add(h);
    return () => handlers.get(name)?.delete(h);
  }),
  emit: vi.fn(),
}));

import NotesWindow from "../../src/lib/Notes/NotesWindow.svelte";
import { clock, fileName } from "../../src/lib/Notes/notes";
import { status } from "../../src/stores/status";

const STARTED = new Date(2026, 11, 22, 9, 30).getTime();
let view: any;
let note: any;

beforeEach(() => {
  handlers.clear();
  status.set({} as any);
  view = {
    offered: true,
    can_add: true,
    notes: [{ id: "1", started_at: STARTED, seconds: 1860, title: "Launch plan", problem: null, work: null }],
  };
  note = {
    started_at: STARTED,
    seconds: 1860,
    transcript: "We ship on Friday.",
    complete: true,
    missed: 0,
    notes: {
      title: "Launch plan",
      summary: "The team agreed a date.",
      decisions: ["Ship on Friday"],
      todos: ["Write the release notes", "Book the room"],
    },
    added: [],
    problem: null,
  };
  save.mockReset();
  invoke.mockReset();
  invoke.mockImplementation(async (cmd: string, args?: any) => {
    // The status store polls when no ticks arrive: leave what the test set.
    if (cmd === "get_status") return get(status);
    if (cmd === "list_notes") return view;
    if (cmd === "get_note") return note;
    if (cmd === "add_note_todos") return (note = { ...note, added: [...note.added, ...args.picked] });
    if (cmd === "delete_note") view = { ...view, notes: [] };
    return null;
  });
});

describe("the Notes window", () => {
  test("the newest note is open, with its to-dos to tick", async () => {
    render(NotesWindow);
    expect(await screen.findByText("The team agreed a date.")).toBeTruthy();
    expect(screen.getByText("Ship on Friday")).toBeTruthy();
    expect(screen.getByText("We ship on Friday.")).toBeTruthy();

    const add = screen.getByText("Add to my to-dos").closest("button")!;
    expect(add.disabled).toBe(true);
    await fireEvent.click(screen.getByLabelText("Book the room"));
    await fireEvent.click(add);
    expect(invoke).toHaveBeenCalledWith("add_note_todos", { id: "1", picked: [1] });
    expect(await screen.findByText("Added 1 to-do.")).toBeTruthy();
    // Once on the list it can't be added twice.
    const boxes = screen.getAllByRole("checkbox") as HTMLInputElement[];
    expect(boxes.map((b) => b.disabled)).toEqual([false, true]);
  });

  test("an agent that can't write notes shows no way to record, but keeps what is there", async () => {
    view = { ...view, offered: false, can_add: false };
    render(NotesWindow);
    expect(await screen.findByText("The team agreed a date.")).toBeTruthy();
    expect(screen.queryByText("Record notes")).toBeNull();
    expect(screen.queryByText("Shortcut")).toBeNull();
    expect(screen.queryAllByRole("checkbox")).toEqual([]);
  });

  test("recording shows its time and one button, and a refusal is said", async () => {
    render(NotesWindow);
    const record = await screen.findByText("Record notes");
    await screen.findByText("The team agreed a date.");
    invoke.mockRejectedValueOnce("A dictation is being recorded.");
    await fireEvent.click(record);
    expect(invoke).toHaveBeenCalledWith("start_notes");
    expect(await screen.findByText("A dictation is being recorded.")).toBeTruthy();
    status.set({ notes_secs: 65 } as any);
    expect((await screen.findByTestId("notes-recording")).textContent).toContain("1:05");
    expect(screen.queryByText("Record notes")).toBeNull();
    await fireEvent.click(screen.getByText("Stop"));
    expect(invoke).toHaveBeenCalledWith("stop_notes");
  });

  test("a note that could not be written says why and can be tried again", async () => {
    note = { ...note, notes: null, missed: 2, problem: "You have used today's turns." };
    view.notes[0] = { ...view.notes[0], title: "", problem: note.problem };
    render(NotesWindow);
    expect(await screen.findByText("You have used today's turns.")).toBeTruthy();
    expect(screen.getByText(/2 parts of the recording could not/)).toBeTruthy();
    await fireEvent.click(screen.getByText("Write the notes"));
    expect(invoke).toHaveBeenCalledWith("write_notes", { id: "1" });

    view = { ...view, notes: [{ ...view.notes[0], work: "writing" }] };
    handlers.get("notes-changed")!.forEach((h) => h({ payload: null }));
    expect(await screen.findByText("The agent is writing the notes…")).toBeTruthy();
    expect(screen.queryByText("Write the notes")).toBeNull();
  });

  test("saving asks where, and cancelling saves nothing", async () => {
    render(NotesWindow);
    const button = await screen.findByText("Save as Markdown");
    save.mockResolvedValueOnce(null);
    await fireEvent.click(button);
    await vi.waitFor(() => expect(save).toHaveBeenCalledWith(expect.objectContaining({ defaultPath: "Launch plan.md" })));
    expect(invoke).not.toHaveBeenCalledWith("save_note", expect.anything());
    save.mockResolvedValueOnce("/home/me/Launch plan.md");
    await fireEvent.click(button);
    expect(await screen.findByText("Saved to /home/me/Launch plan.md.")).toBeTruthy();
    expect(invoke).toHaveBeenCalledWith("save_note", { id: "1", title: "Launch plan", path: "/home/me/Launch plan.md" });
  });

  test("deleting asks first", async () => {
    render(NotesWindow);
    await fireEvent.click(await screen.findByText("Delete"));
    expect(invoke).not.toHaveBeenCalledWith("delete_note", expect.anything());
    await fireEvent.click(screen.getByText("Delete for good"));
    expect(invoke).toHaveBeenCalledWith("delete_note", { id: "1" });
    expect(await screen.findByText(/No notes yet/)).toBeTruthy();
  });
});

test("times and file names", () => {
  expect([clock(5), clock(65), clock(3729)]).toEqual(["0:05", "1:05", "1:02:09"]);
  expect(fileName("Q3: plan / budget?")).toBe("Q3 plan budget.md");
  expect(fileName("???")).toBe("Recording.md");
});
