import { describe, test, expect, vi, beforeEach } from "vitest";
import { render, screen, fireEvent, waitFor } from "@testing-library/svelte";

const { invoke, handlers } = vi.hoisted(() => ({
  invoke: vi.fn(async (..._args: any[]): Promise<any> => null),
  handlers: new Map<string, () => void>(),
}));
vi.mock("@tauri-apps/api/core", () => ({ invoke }));
vi.mock("@tauri-apps/plugin-dialog", () => ({ save: vi.fn() }));
vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn(async (name: string, h: () => void) => {
    handlers.set(name, h);
    return () => {};
  }),
  emit: vi.fn(),
}));

import NotesWindow from "../../src/lib/Notes/NotesWindow.svelte";
import { conversationTitle, fromCron, grouped, scheduleText, toCron, toLocalInput, type Todo } from "../../src/lib/Notes/daily";

const todo = (id: string, due: Date | null, more: Partial<Todo> = {}): Todo => ({
  id,
  title: id,
  notes: null,
  due_at: due?.toISOString() ?? null,
  repeat: null,
  ...more,
});

describe("daily helpers", () => {
  test("to-dos are grouped by when they are due", () => {
    const now = new Date(2026, 11, 23, 12, 0);
    const groups = grouped(
      [
        todo("late", new Date(2026, 11, 23, 9)),
        todo("tonight", new Date(2026, 11, 23, 20)),
        todo("tomorrow", new Date(2026, 11, 24, 9)),
        todo("some day", null),
      ],
      now,
    );
    expect(groups.map((g) => [g.label, g.todos[0].title])).toEqual([
      ["Overdue", "late"],
      ["Today", "tonight"],
      ["Later", "tomorrow"],
      ["No date", "some day"],
    ]);
    expect(grouped([todo("x", null)], now).length).toBe(1);
  });

  test("a date survives the box it is edited in", () => {
    const due = new Date(2026, 11, 23, 17, 5);
    expect(toLocalInput(due.toISOString())).toBe("2026-12-23T17:05");
    expect(new Date(toLocalInput(due.toISOString())).getTime()).toBe(due.getTime());
    expect(toLocalInput(null)).toBe("");
  });

  test("a schedule goes to a cron line and back", () => {
    expect(toCron({ days: [5, 1, 2, 4, 3], time: "08:05" })).toBe("5 8 * * 1-5");
    expect(toCron({ days: [0, 1, 2, 3, 4, 5, 6], time: "21:30" })).toBe("30 21 * * *");
    expect(toCron({ days: [6, 0], time: "09:00" })).toBe("0 9 * * 0,6");
    expect(fromCron("5 8 * * 1-5")).toEqual({ days: [1, 2, 3, 4, 5], time: "08:05" });
    expect(fromCron("0 9 * * 6,7")).toEqual({ days: [0, 6], time: "09:00" });
    // What days and a time cannot say is shown as it is.
    for (const odd of ["0 9 1 * *", "*/5 * * * *", "0 9 * * 5-1"]) expect(fromCron(odd)).toBeNull();
    expect(scheduleText("0 9 1 * *")).toContain("0 9 1 * *");
    expect(scheduleText("0 8 * * 1-5")).toMatch(/^Weekdays at 8:00/);
    expect(scheduleText("0 8 * * 1,3")).toMatch(/^Mon, Wed at/);
  });

  test("a scheduled run is called by its skill", () => {
    const c = { session_id: "s", preview: "Scheduled: morning-briefing", last_used_at: "" };
    expect(conversationTitle(c)).toBe("Morning briefing (scheduled)");
    expect(conversationTitle({ ...c, preview: null })).toBe("Conversation");
  });
});

describe("Notes and to-dos window", () => {
  let offers: any;
  let todos: Todo[];
  let conversations: any[];
  let opened: string | null;

  beforeEach(() => {
    offers = { recording_notes: true, task_create: true, task_repeat: true, conversation_messages: true };
    todos = [todo("Call mum", new Date(Date.now() - 60_000), { id: "t1", repeat: "weekly" })];
    conversations = [
      { session_id: "s1", preview: "What is a haiku?", last_used_at: "2026-12-20T10:00:00Z" },
      { session_id: "s2", preview: "Scheduled: morning-briefing", last_used_at: "2026-12-19T08:00:00Z" },
    ];
    opened = null;
    invoke.mockReset();
    invoke.mockImplementation(async (cmd: string, args?: any) => {
      switch (cmd) {
        case "get_status":
          return {};
        case "list_notes":
          return { offered: true, can_add: true, notes: [] };
        case "daily_offers":
          return offers;
        case "opened_conversation":
          return opened;
        case "list_todos":
          return todos;
        case "list_conversations":
          return conversations;
        case "delete_conversation":
          conversations = conversations.filter((c) => c.session_id !== args.id);
          return null;
        case "get_conversation":
          return args.before
            ? { messages: [{ seq: 1, role: "user", content: "Earlier question" }], before: null }
            : { messages: [{ seq: 3, role: "assistant", content: `Answer in ${args.id}` }], before: 3 };
        case "message_retention":
          return { message_retention_days: 90, max_message_retention_days: 90 };
        case "set_message_retention":
          return { message_retention_days: args.days, max_message_retention_days: 90 };
        default:
          return null;
      }
    });
  });

  test("an agent that keeps neither shows no tabs", async () => {
    offers = { recording_notes: true };
    render(NotesWindow);
    await screen.findByText(/No notes yet/);
    expect(screen.queryByRole("tab")).toBeNull();
  });

  test("a to-do is ticked, changed and added", async () => {
    render(NotesWindow);
    await fireEvent.click(await screen.findByRole("tab", { name: "To-dos" }));
    expect(await screen.findByText("Overdue")).toBeTruthy();
    expect(screen.getByText(/Every week/)).toBeTruthy();
    await fireEvent.click(screen.getByLabelText("Done this time: Call mum"));
    expect(invoke).toHaveBeenCalledWith("finish_todo", { id: "t1" });

    await waitFor(() => expect((screen.getByRole("checkbox") as HTMLInputElement).disabled).toBe(false));
    await fireEvent.click(screen.getByText("Call mum"));
    await fireEvent.input(screen.getByLabelText("To-do"), { target: { value: "Call dad" } });
    await fireEvent.change(screen.getByLabelText("Repeat"), { target: { value: "" } });
    await fireEvent.click(screen.getByText("Save"));
    await waitFor(() =>
      expect(invoke).toHaveBeenCalledWith("save_todo", {
        id: "t1",
        todo: expect.objectContaining({ title: "Call dad", repeat: null }),
      }),
    );

    await fireEvent.click(await screen.findByText("New to-do"));
    // Nothing repeats without a time.
    expect((screen.getByLabelText("Repeat") as HTMLSelectElement).disabled).toBe(true);
    await fireEvent.input(screen.getByLabelText("To-do"), { target: { value: "Buy milk" } });
    await fireEvent.click(screen.getByText("Add to-do"));
    await waitFor(() =>
      expect(invoke).toHaveBeenCalledWith("save_todo", {
        id: null,
        todo: { title: "Buy milk", notes: "", due_at: null, repeat: null },
      }),
    );
  });

  test("past conversations are read, searched, continued and deleted", async () => {
    render(NotesWindow);
    await fireEvent.click(await screen.findByRole("tab", { name: "Conversations" }));
    expect(await screen.findByText("Answer in s1")).toBeTruthy();
    await fireEvent.click(screen.getByText("Show earlier messages"));
    expect(await screen.findByText("Earlier question")).toBeTruthy();
    expect(screen.queryByText("Show earlier messages")).toBeNull();

    await fireEvent.input(screen.getByLabelText("Search conversations"), { target: { value: "MORNING" } });
    expect(screen.queryByRole("button", { name: /haiku/ })).toBeNull();
    await fireEvent.click(screen.getByRole("button", { name: /Morning briefing/ }));
    expect(await screen.findByText("Answer in s2")).toBeTruthy();

    await fireEvent.click(screen.getByText("Continue"));
    expect(invoke).toHaveBeenCalledWith("continue_conversation", { id: "s2" });
    expect(await screen.findByText(/goes on from here/)).toBeTruthy();

    await fireEvent.click(screen.getByText("Delete"));
    expect(invoke).not.toHaveBeenCalledWith("delete_conversation", expect.anything());
    await fireEvent.click(screen.getByText("Delete for good"));
    expect(await screen.findByText("Answer in s1")).toBeTruthy();
  });

  test("keeping messages for less asks first", async () => {
    render(NotesWindow);
    await fireEvent.click(await screen.findByRole("tab", { name: "Conversations" }));
    const keep = await screen.findByLabelText("Keep for");
    await fireEvent.change(keep, { target: { value: "7" } });
    expect(screen.getByText(/older than 7 days are deleted/)).toBeTruthy();
    expect(invoke).not.toHaveBeenCalledWith("set_message_retention", expect.anything());
    await fireEvent.click(screen.getByText("Shorten"));
    expect(invoke).toHaveBeenCalledWith("set_message_retention", { days: 7 });
  });

  test("a clicked notification opens its conversation", async () => {
    render(NotesWindow);
    await screen.findByRole("tab", { name: "Conversations" });
    opened = "s2";
    handlers.get("show-conversation")!();
    expect(await screen.findByText("Answer in s2")).toBeTruthy();
  });
});
