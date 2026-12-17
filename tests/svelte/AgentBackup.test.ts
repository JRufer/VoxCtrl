import { describe, test, expect, vi, beforeEach } from "vitest";
import { render, screen, fireEvent, waitFor } from "@testing-library/svelte";
import { get } from "svelte/store";
import AgentBackup, { importSummary, exportFileName } from "../../src/lib/Settings/AgentBackup.svelte";
import { config, type AppConfig } from "../../src/stores/config";

const invoke = vi.fn();
vi.mock("@tauri-apps/api/core", () => ({
  invoke: (cmd: string, args?: unknown) => invoke(cmd, args),
}));
const save = vi.fn();
const open = vi.fn();
vi.mock("@tauri-apps/plugin-dialog", () => ({
  save: (opts: unknown) => save(opts),
  open: (opts: unknown) => open(opts),
}));

function hostedCfg(): AppConfig {
  const c = structuredClone(get(config));
  c.agent = { ...c.agent, enabled: true, on_server: false, kind: "voxagent" };
  return c;
}

const none = { soul: false, settings: false, memory: false, memories: 0, tasks: 0, skills_added: 0, skills_updated: 0, skipped: [] };

describe("Back up your agent", () => {
  beforeEach(() => {
    invoke.mockReset();
    save.mockReset();
    open.mockReset();
  });

  test("the summary says what came back", () => {
    expect(importSummary({ ...none, soul: true, memories: 2, skills_added: 1, tasks: 3 })).toBe(
      "Imported soul.md, 2 memories, 1 new skill and 3 to-dos.",
    );
    expect(importSummary({ ...none, memory: true })).toBe("Imported memory.");
    expect(importSummary(none)).toContain("Nothing new to import");
  });

  test("the export file is named after the agent and the day", () => {
    expect(exportFileName("Ada Lovelace", new Date(2026, 11, 17))).toBe("ada-lovelace-export-2026-12-17.json");
    expect(exportFileName("  ", new Date(2026, 0, 2))).toBe("agent-export-2026-01-02.json");
  });

  test("Export all saves to the picked file", async () => {
    save.mockResolvedValue("/home/me/ada.json");
    invoke.mockResolvedValue("/home/me/ada.json");
    const cfg = hostedCfg();
    render(AgentBackup, { cfg, name: "Ada", canLoad: true });
    await fireEvent.click(screen.getByTestId("agent-export"));
    await waitFor(() => expect(invoke).toHaveBeenCalledWith("export_agent", { config: cfg, path: "/home/me/ada.json" }));
    expect((await screen.findByTestId("agent-backup-note")).textContent).toContain("Saved everything Ada knows to /home/me/ada.json");
  });

  test("a cancelled save dialog sends nothing", async () => {
    save.mockResolvedValue(null);
    render(AgentBackup, { cfg: hostedCfg(), name: "Ada", canLoad: true });
    await fireEvent.click(screen.getByTestId("agent-export"));
    await waitFor(() => expect(save).toHaveBeenCalled());
    expect(invoke).not.toHaveBeenCalled();
  });

  test("Import shows what came back and what was left out, then refreshes", async () => {
    open.mockResolvedValue("/home/me/ada.json");
    invoke.mockResolvedValue({ ...none, soul: true, skills_added: 2, skipped: ["Skill broken: bad."] });
    const onImported = vi.fn();
    render(AgentBackup, { cfg: hostedCfg(), name: "Ada", canLoad: true, onImported });
    await fireEvent.click(screen.getByTestId("agent-import"));
    expect((await screen.findByTestId("agent-backup-note")).textContent).toContain("Imported soul.md and 2 new skills.");
    expect((screen.getByTestId("agent-backup-skipped")).textContent).toContain("Left out: Skill broken: bad.");
    expect(onImported).toHaveBeenCalledOnce();
  });

  test("an import refused by the agent shows its words", async () => {
    open.mockResolvedValue("/home/me/notes.json");
    invoke.mockRejectedValue("That file is not an agent export. Choose a file made by Export all.");
    const onImported = vi.fn();
    render(AgentBackup, { cfg: hostedCfg(), name: "Ada", canLoad: true, onImported });
    await fireEvent.click(screen.getByTestId("agent-import"));
    expect((await screen.findByRole("alert")).textContent).toContain("not an agent export");
    expect(onImported).not.toHaveBeenCalled();
  });
});
